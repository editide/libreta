use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use libreta_server::{
    BookStore, InstanceRegistry, LibretaServer, ServerInstance, choose_port, post_cell,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static COUNTER: AtomicU64 = AtomicU64::new(1);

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
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn wait_until(mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cond() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(cond(), "condition timed out");
}

#[test]
fn bookstore_watches_inherited_formats_above_book_root() {
    let dir = TempDir::new("libreta-inherited-fmt");
    fs::create_dir_all(dir.root.join(".git")).unwrap();
    dir.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
    dir.write("assets/index.html", "<!doctype html>");
    dir.write(
        "sub/book/book.yaml",
        "name: Inherited\nshort_name: INH\nunits: millions\nnavigation: [v]\n",
    );
    dir.write("sub/book/v/facts/f.csv", "line_item,2024\nrev,12.34\n");
    dir.write(
        "sub/book/v/facts/f.yaml",
        "table:\n  title: F\ndefaults:\n  units: millions\nline_items:\n  rev:\n    label: Revenue\n",
    );
    dir.write(
        "sub/book/v/view.yaml",
        "title: V\ncolumns: [2024]\nrows:\n  - line: rev\n",
    );

    let store = BookStore::new(dir.root.join("sub/book"), dir.root.join("assets"));
    let v1 = store.try_get_view("v").unwrap();
    assert_eq!(v1.rows[0].cells[0].display, "12");

    // Modify inherited formats.yaml two levels above book root
    dir.write("formats.yaml", "formats:\n  millions:\n    decimals: 2\n");
    wait_until(|| {
        store
            .try_get_view("v")
            .is_some_and(|v| v.rows[0].cells[0].display == "12.34")
    });
    store.dispose();
}

#[tokio::test]
async fn post_cell_returns_503_when_book_failed_initial_load() {
    let dir = TempDir::new("libreta-broken-cell");
    dir.write("assets/index.html", "<!doctype html>");
    dir.write(
        "book/book.yaml",
        "name: Broken\nshort_name: BRK\nnavigation: [missing_view]\n",
    );

    let store = Arc::new(BookStore::new(
        dir.root.join("book"),
        dir.root.join("assets"),
    ));
    assert!(store.book().is_none());
    assert!(store.catalog().error.is_some());

    let server = LibretaServer::bind(
        Arc::clone(&store),
        dir.root.join("assets"),
        0,
        false,
        true,
        true,
    )
    .await
    .unwrap();
    let port = server.port;
    let shutdown = Arc::clone(&server.shutdown);
    let handle = tokio::spawn(server.serve());

    let (status, body) = tokio::task::spawn_blocking(move || post_cell(port, "a", "2024"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, 503);
    assert!(body.contains("unknown view"), "got: {body}");

    // Verify /api/export/html returns 500 Internal Server Error when the book failed to load
    let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    stream
        .write_all(
            format!("GET /api/export/html HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut resp = String::new();
    stream.read_to_string(&mut resp).await.unwrap();
    assert!(resp.starts_with("HTTP/1.1 500"), "got: {resp}");

    shutdown.notify_waiters();
    handle.await.unwrap().unwrap();
    store.dispose();
}

#[test]
fn instance_registry_ignores_non_json_and_prunes_dead_entries() {
    let dir = TempDir::new("libreta-registry-edge");
    let reg_dir = dir.root.join("servers");
    fs::create_dir_all(&reg_dir).unwrap();
    fs::write(reg_dir.join("readme.txt"), "keep").unwrap();
    fs::write(reg_dir.join("bad.json"), "not-json").unwrap();

    let live = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = live.local_addr().unwrap().port();
    let registry = InstanceRegistry::new(&reg_dir);

    let inst = ServerInstance::new(
        std::process::id(),
        dir.root.join("book").to_string_lossy().into_owned(),
        port,
    );
    registry.register(&inst).unwrap();

    // Lookup with trailing slash succeeds; scanning another book prunes bad.json, leaving readme.txt untouched
    let found = registry.find(&dir.root.join("book/"));
    assert_eq!(found.as_ref(), Some(&inst));
    assert!(registry.find(&dir.root.join("other_book")).is_none());
    assert!(!reg_dir.join("bad.json").exists());
    assert!(reg_dir.join("readme.txt").exists());

    // Explicit choose_port fails on taken port
    let err = choose_port(port, true).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);

    registry.unregister(&inst);
    assert!(registry.find(&dir.root.join("book")).is_none());
}
