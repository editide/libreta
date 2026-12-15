use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use libreta_server::{BookStore, LibretaServer, interface_folder, post_cell};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn oracle_bin() -> PathBuf {
    repo_root().join("src/Libreta/bin/Debug/net10.0/Libreta")
}

fn rust_cli_bin() -> PathBuf {
    // Check next to current test binary (target/debug/deps/.. -> target/debug/libreta)
    if let Ok(exe) = std::env::current_exe()
        && let Some(target_dir) = exe.parent().and_then(|p| p.parent())
    {
        let candidate = target_dir.join("libreta");
        if candidate.is_file() {
            return candidate;
        }
    }
    repo_root().join("rust/target/debug/libreta")
}

fn pick_free_port() -> u16 {
    let sock = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    sock.local_addr().unwrap().port()
}

struct TempDir {
    root: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("{prefix}-{}-{id}", std::process::id()));
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn write(&self, rel: &str, body: &str) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
    }

    fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct ChildGuard {
    child: Child,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn http_request(
    port: u16,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
) -> (u16, String, Vec<u8>) {
    let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap_or_else(|e| panic!("connect port {port} failed: {e}"));
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost:{port}\r\n");
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if method == "POST" {
        req.push_str("Content-Length: 0\r\n");
    }
    req.push_str("Connection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let sep = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");
    let head = String::from_utf8_lossy(&buf[..sep]).to_string();
    let head_lower = head.to_ascii_lowercase();
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let raw_body = &buf[sep + 4..];
    let body = if head_lower.contains("transfer-encoding: chunked") {
        decode_chunked(raw_body)
    } else {
        raw_body.to_vec()
    };
    (status, head_lower, body)
}

fn decode_chunked(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let Some(rel_end) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_str = std::str::from_utf8(&raw[pos..pos + rel_end])
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .trim();
        let size = usize::from_str_radix(size_str, 16).unwrap();
        pos += rel_end + 2;
        if size == 0 {
            break;
        }
        out.extend_from_slice(&raw[pos..pos + size]);
        pos += size + 2;
    }
    out
}

async fn http_get(port: u16, path: &str) -> (u16, String, String) {
    let (status, headers, body) = http_request(port, "GET", path, &[]).await;
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

async fn wait_for_server(port: u16) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(mut stream) = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
            let req = format!(
                "GET /api/catalog HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n"
            );
            if stream.write_all(req.as_bytes()).await.is_ok() {
                let mut buf = Vec::new();
                if stream.read_to_end(&mut buf).await.is_ok()
                    && String::from_utf8_lossy(&buf).starts_with("HTTP/1.1 200")
                {
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("server on port {port} did not become ready in time");
}

async fn read_sse_event_until(
    reader: &mut tokio::io::BufReader<tokio::net::TcpStream>,
    acc: &mut String,
    expected_event: Option<&str>,
    data_needle: &str,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        if let Some(end_idx) = acc.find("\n\n") {
            let block = acc[..end_idx].to_string();
            acc.drain(..end_idx + 2);
            let mut event_name: Option<&str> = None;
            let mut data_lines = Vec::new();
            for line in block.lines() {
                let line = line.trim_end_matches('\r');
                if let Some(ev) = line.strip_prefix("event:") {
                    event_name = Some(ev.trim());
                } else if let Some(data) = line.strip_prefix("data:") {
                    data_lines.push(data.trim());
                }
            }
            let data_joined = data_lines.join("\n");
            if event_name == expected_event && data_joined.contains(data_needle) {
                return;
            }
            continue;
        }
        let mut line = String::new();
        let res = tokio::time::timeout_at(deadline, reader.read_line(&mut line)).await;
        match res {
            Ok(Ok(0)) => panic!(
                "SSE closed before event={expected_event:?} data='{data_needle}', buffer:\n{acc}"
            ),
            Ok(Ok(_)) => acc.push_str(&line.replace("\r\n", "\n")),
            Ok(Err(e)) => panic!("SSE error: {e}"),
            Err(_) => panic!(
                "timed out waiting for event={expected_event:?} data='{data_needle}', buffer:\n{acc}"
            ),
        }
    }
}

#[tokio::test]
async fn spacex_axum_server_matches_csharp_oracle_and_serves_wwwroot() {
    let root = repo_root();
    let spacex = root.join("books/spacex");
    let wwwroot = root.join("src/Libreta/wwwroot");
    assert_eq!(interface_folder(), wwwroot);

    // Start Rust Axum server
    let store = Arc::new(BookStore::new(&spacex, &wwwroot));
    let rust_server =
        LibretaServer::bind(Arc::clone(&store), wwwroot.clone(), 0, false, true, true)
            .await
            .unwrap();
    let rust_port = rust_server.port;
    let shutdown = Arc::clone(&rust_server.shutdown);
    let handle = tokio::spawn(rust_server.serve());

    // Start C# oracle server with isolated XDG_DATA_HOME
    let oracle = oracle_bin();
    assert!(
        oracle.exists(),
        "C# oracle binary missing at {}",
        oracle.display()
    );
    let cs_xdg = TempDir::new("libreta-cs-xdg");
    let cs_port = pick_free_port();
    let cs_port_str = cs_port.to_string();
    let cs_child = Command::new(&oracle)
        .args(["books/spacex", "--port", &cs_port_str, "--no-open"])
        .current_dir(&root)
        .env("XDG_DATA_HOME", &cs_xdg.root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn C# oracle server");
    let _cs_guard = ChildGuard { child: cs_child };
    wait_for_server(cs_port).await;

    // 1. Static files served directly from src/Libreta/wwwroot/ with Cache-Control: no-cache
    let static_paths = [
        ("/", "index.html", "text/html"),
        ("/index.html", "index.html", "text/html"),
        ("/app.js", "app.js", "javascript"),
        ("/app.css", "app.css", "text/css"),
        ("/favicon.png", "favicon.png", "image/png"),
        ("/fonts/inter.woff2", "fonts/inter.woff2", "font/woff2"),
        (
            "/fonts/inter-italic.woff2",
            "fonts/inter-italic.woff2",
            "font/woff2",
        ),
        ("/fonts/OFL.txt", "fonts/OFL.txt", "text/plain"),
    ];
    for (url_path, disk_rel, expected_ct) in static_paths {
        let (status, headers, body) = http_request(rust_port, "GET", url_path, &[]).await;
        assert_eq!(status, 200, "GET {url_path}");
        assert!(
            headers.contains("cache-control: no-cache"),
            "missing Cache-Control: no-cache on {url_path}: {headers}"
        );
        assert!(
            headers.contains(expected_ct),
            "unexpected Content-Type on {url_path}: {headers}"
        );
        let disk_bytes = fs::read(wwwroot.join(disk_rel)).unwrap();
        assert_eq!(body, disk_bytes, "bytes mismatch for {url_path}");
    }
    let (s404, _, _) = http_get(rust_port, "/does-not-exist.js").await;
    assert_eq!(s404, 404);
    let (strav, _, _) = http_get(rust_port, "/../Program.cs").await;
    assert_eq!(strav, 404);

    // 2. GET /api/catalog byte-for-byte parity vs C# server
    let (r_cat_s, r_cat_h, r_cat_body) = http_get(rust_port, "/api/catalog").await;
    let (c_cat_s, _, c_cat_body) = http_get(cs_port, "/api/catalog").await;
    assert_eq!(r_cat_s, 200);
    assert_eq!(c_cat_s, 200);
    assert!(r_cat_h.contains("application/json"));
    assert_eq!(
        r_cat_body, c_cat_body,
        "/api/catalog JSON mismatch vs C# oracle"
    );

    // 3. GET /api/view?id=... byte-for-byte parity for ALL 15 views + line:... + 404
    let catalog_json: serde_json::Value = serde_json::from_str(&r_cat_body).unwrap();
    let views = catalog_json["views"].as_array().unwrap();
    assert_eq!(views.len(), 15);
    for entry in views {
        let id = entry["id"].as_str().unwrap();
        let path = format!("/api/view?id={id}");
        let (rs, rh, rb) = http_get(rust_port, &path).await;
        let (cs, _, cb) = http_get(cs_port, &path).await;
        assert_eq!(rs, 200, "Rust GET {path}");
        assert_eq!(cs, 200, "C# GET {path}");
        assert!(rh.contains("application/json"));
        assert_eq!(rb, cb, "/api/view?id={id} JSON mismatch vs C# oracle");
    }

    // line:... on-demand view parity (a formula line in books/spacex)
    let line_path = "/api/view?id=line:dcf.wacc.cost_of_equity";
    let (rls, _, rlb) = http_get(rust_port, line_path).await;
    let (cls, _, clb) = http_get(cs_port, line_path).await;
    assert_eq!(rls, 200);
    assert_eq!(cls, 200);
    assert_eq!(rlb, clb, "{line_path} mismatch vs C# oracle");

    let (r_miss, _, _) = http_get(rust_port, "/api/view?id=no-such-view").await;
    let (c_miss, _, _) = http_get(cs_port, "/api/view?id=no-such-view").await;
    assert_eq!(r_miss, 404);
    assert_eq!(c_miss, 404);

    // 4. GET /api/source-image (200, 206 Range, 416, 404)
    let img_rel = "dcf/facts/share-price.png";
    let img_url = format!("/api/source-image?path={img_rel}");
    let disk_img = fs::read(spacex.join(img_rel)).unwrap();
    let (is, ih, ib) = http_request(rust_port, "GET", &img_url, &[]).await;
    assert_eq!(is, 200);
    assert!(ih.contains("image/png"));
    assert!(ih.contains("accept-ranges: bytes"));
    assert_eq!(ib, disk_img);

    let (ps, ph, pb) = http_request(rust_port, "GET", &img_url, &[("Range", "bytes=0-99")]).await;
    assert_eq!(ps, 206);
    assert!(ph.contains(&format!("content-range: bytes 0-99/{}", disk_img.len())));
    assert_eq!(pb, disk_img[..100]);

    let (us, _, _) = http_request(
        rust_port,
        "GET",
        &img_url,
        &[("Range", "bytes=99999999-100000000")],
    )
    .await;
    assert_eq!(us, 416);

    let (unreg_s, _, _) = http_get(rust_port, "/api/source-image?path=book.yaml").await;
    assert_eq!(unreg_s, 404);

    // 5. POST /api/cell parity (200 + 404)
    let (r_cs, _, r_cb) = http_request(
        rust_port,
        "POST",
        "/api/cell?line=dcf.equity_value&column=Value",
        &[],
    )
    .await;
    let (c_cs, _, c_cb) = http_request(
        cs_port,
        "POST",
        "/api/cell?line=dcf.equity_value&column=Value",
        &[],
    )
    .await;
    assert_eq!(r_cs, 200);
    assert_eq!(c_cs, 200);
    assert_eq!(r_cb, c_cb, "POST /api/cell JSON mismatch vs C# oracle");

    let (r_c404, _, _) = http_request(
        rust_port,
        "POST",
        "/api/cell?line=missing&column=Value",
        &[],
    )
    .await;
    let (c_c404, _, _) =
        http_request(cs_port, "POST", "/api/cell?line=missing&column=Value", &[]).await;
    assert_eq!(r_c404, 404);
    assert_eq!(c_c404, 404);

    // 6. GET /api/export/{xlsx,html} returns 200 with attachment filename
    let (xs, xh, xb) = http_request(rust_port, "GET", "/api/export/xlsx", &[]).await;
    assert_eq!(xs, 200);
    assert!(
        xh.contains("attachment; filename=spacex.xlsx"),
        "headers: {xh}"
    );
    assert!(xb.starts_with(b"PK"));

    let (hs, hh, hb) = http_request(rust_port, "GET", "/api/export/html", &[]).await;
    assert_eq!(hs, 200);
    assert!(
        hh.contains("attachment; filename=spacex.html"),
        "headers: {hh}"
    );
    assert!(String::from_utf8_lossy(&hb).contains("libreta-snapshot"));

    let (es404, _, _) = http_get(rust_port, "/api/export/pdf").await;
    assert_eq!(es404, 404);

    shutdown.notify_waiters();
    handle.await.unwrap().unwrap();
    store.dispose();
}

#[tokio::test]
async fn sse_events_emit_initial_cell_assets_and_reload_on_temp_book() {
    let dir = TempDir::new("libreta-sse-parity");
    dir.write("assets/index.html", "<!doctype html><html></html>");
    dir.write("assets/app.js", "console.log('v1');");
    dir.write("assets/app.css", "body{}");
    dir.write_bytes("assets/favicon.png", &[137, 80, 78, 71]);
    dir.write(
        "book/book.yaml",
        "name: Temp\nshort_name: TMP\nunits: millions\nnavigation: [main]\n",
    );
    dir.write(
        "book/formats.yaml",
        "formats:\n  millions:\n    decimals: 0\n",
    );
    dir.write("book/main/facts/f.csv", "line_item,2024\nrev,100\n");
    dir.write(
        "book/main/facts/f.yaml",
        "table:\n  title: F\ndefaults:\n  units: millions\nline_items:\n  rev:\n    label: Revenue\n",
    );
    dir.write(
        "book/main/view.yaml",
        "title: Main\ncolumns: [2024]\nrows:\n  - line: rev\n",
    );

    let book_root = dir.root.join("book");
    let assets_dir = dir.root.join("assets");
    let store = Arc::new(BookStore::new(&book_root, &assets_dir));
    let server = LibretaServer::bind(Arc::clone(&store), assets_dir.clone(), 0, false, true, true)
        .await
        .unwrap();
    let port = server.port;
    let shutdown = Arc::clone(&server.shutdown);
    let handle = tokio::spawn(server.serve());

    let mut sse = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    sse.write_all(format!("GET /api/events HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut reader = tokio::io::BufReader::new(sse);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        headers.push_str(&line.to_ascii_lowercase());
        if line == "\r\n" || line.is_empty() {
            break;
        }
    }
    assert!(headers.contains("text/event-stream"));
    assert!(headers.contains("cache-control: no-cache"));

    let mut buf = String::new();
    read_sse_event_until(&mut reader, &mut buf, None, "1").await;

    // POST /api/cell -> pages: 1 + event: cell
    let (st, body) = tokio::task::spawn_blocking(move || post_cell(port, "main.rev", "2024"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(st, 200);
    assert!(body.contains("\"pages\":1"), "got: {body}");
    read_sse_event_until(&mut reader, &mut buf, Some("cell"), "main.rev").await;

    // Edit asset -> event: assets (inotify may batch 1+ fs events before SSE polls, so accept any positive version)
    dir.write("assets/app.js", "console.log('v2');");
    read_sse_event_until(&mut reader, &mut buf, Some("assets"), "").await;

    // Edit view.yaml -> default event data: 2 & updated title
    dir.write(
        "book/main/view.yaml",
        "title: Main Updated\ncolumns: [2024]\nrows:\n  - line: rev\n",
    );
    read_sse_event_until(&mut reader, &mut buf, None, "2").await;
    let (_, _, v2_body) = http_get(port, "/api/view?id=main").await;
    assert!(v2_body.contains("\"title\":\"Main Updated\""));

    // Break book -> default event data: 3, catalog has error while keeping previous views
    dir.write(
        "book/main/formulas.yaml",
        "formulas:\n  broken:\n    formula: rev +\n",
    );
    read_sse_event_until(&mut reader, &mut buf, None, "3").await;
    let (_, _, cat_err) = http_get(port, "/api/catalog").await;
    let cat_val: serde_json::Value = serde_json::from_str(&cat_err).unwrap();
    assert!(cat_val["error"].as_str().is_some());
    assert_eq!(cat_val["views"].as_array().unwrap().len(), 1);

    drop(reader);
    shutdown.notify_waiters();
    handle.await.unwrap().unwrap();
    store.dispose();
}

#[tokio::test]
async fn cli_url_and_cell_interact_with_running_rust_server() {
    let bin = rust_cli_bin();
    assert!(
        bin.is_file(),
        "libreta binary not found at {}; build libreta-cli first",
        bin.display()
    );

    let dir = TempDir::new("libreta-cli-srv");
    let xdg = dir.root.join("xdg");
    let book_dir = dir.root.join("book");
    fs::create_dir_all(&xdg).unwrap();
    dir.write(
        "book/book.yaml",
        "name: CliSrv\nshort_name: CS\nunits: millions\nnavigation: [analysis]\n",
    );
    dir.write(
        "book/formats.yaml",
        "formats:\n  millions:\n    decimals: 0\n",
    );
    dir.write("book/analysis/facts/f.csv", "line_item,2024\nrevenue,42\n");
    dir.write(
        "book/analysis/facts/f.yaml",
        "table:\n  title: F\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    dir.write(
        "book/analysis/view.yaml",
        "title: Analysis\ncolumns: [2024]\nrows:\n  - line: revenue\n",
    );

    // 1. --url when no server is running -> exit 1
    let no_srv = Command::new(&bin)
        .args([book_dir.to_str().unwrap(), "--url"])
        .env("XDG_DATA_HOME", &xdg)
        .output()
        .unwrap();
    assert_eq!(no_srv.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&no_srv.stderr).contains("no server is running"));

    // 2. Spawn live server with --port <port> --no-open
    let port = pick_free_port();
    let port_str = port.to_string();
    let child = Command::new(&bin)
        .args([book_dir.to_str().unwrap(), "--port", &port_str, "--no-open"])
        .env("XDG_DATA_HOME", &xdg)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _guard = ChildGuard { child };
    wait_for_server(port).await;

    // Wait briefly for InstanceRegistry file to be written after listen
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let out = Command::new(&bin)
            .args([book_dir.to_str().unwrap(), "--url"])
            .env("XDG_DATA_HOME", &xdg)
            .output()
            .unwrap();
        if out.status.success() {
            let url = String::from_utf8(out.stdout).unwrap();
            assert_eq!(url.trim(), format!("http://localhost:{port}"));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "--url did not see registered server"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 3. --cell with 0 open pages
    let cell_0 = Command::new(&bin)
        .args([
            book_dir.to_str().unwrap(),
            "--cell",
            "analysis.revenue",
            "2024",
            "--no-open",
            "--json",
        ])
        .env("XDG_DATA_HOME", &xdg)
        .output()
        .unwrap();
    assert!(
        cell_0.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cell_0.stderr)
    );
    let cell_0_json: serde_json::Value = serde_json::from_slice(&cell_0.stdout).unwrap();
    assert_eq!(
        cell_0_json["url"],
        format!("http://localhost:{port}/?view=analysis&line=analysis.revenue&column=2024")
    );
    assert_eq!(cell_0_json["pages"], 0);

    // 4. Open SSE viewer, then --cell reports pages: 1 and emits event: cell
    let mut sse = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    sse.write_all(format!("GET /api/events HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut reader = tokio::io::BufReader::new(sse);
    let mut buf = String::new();
    read_sse_event_until(&mut reader, &mut buf, None, "1").await;

    let bin2 = bin.clone();
    let book_arg = book_dir.to_str().unwrap().to_string();
    let xdg2 = xdg.clone();
    let cell_1 = tokio::task::spawn_blocking(move || {
        Command::new(&bin2)
            .args([
                &book_arg,
                "--cell",
                "analysis.revenue",
                "2024",
                "--no-open",
                "--json",
            ])
            .env("XDG_DATA_HOME", &xdg2)
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(cell_1.status.success());
    let cell_1_json: serde_json::Value = serde_json::from_slice(&cell_1.stdout).unwrap();
    assert_eq!(cell_1_json["pages"], 1);
    read_sse_event_until(&mut reader, &mut buf, Some("cell"), "analysis.revenue").await;

    // 5. Conflicting explicit --port while already serving -> exit 1
    let other_port = pick_free_port().to_string();
    let conflict = Command::new(&bin)
        .args([
            book_dir.to_str().unwrap(),
            "--port",
            &other_port,
            "--no-open",
        ])
        .env("XDG_DATA_HOME", &xdg)
        .output()
        .unwrap();
    assert_eq!(conflict.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("is already served at"));
}
