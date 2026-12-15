use std::convert::Infallible;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use libreta_core::files::normalize_lexical;
use libreta_core::payloads::url_encode;
use libreta_core::{
    CellAnswer, CellLink, XLSX_CONTENT_TYPE, build_html, export_xlsx_bytes, to_json_html_safe,
};
use serde::Deserialize;
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc};
use tokio_stream::wrappers::ReceiverStream;

use crate::instances::{Pages, Viewers};
use crate::store::{BookStore, now_hms};

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<BookStore>,
    pub assets_dir: PathBuf,
    pub viewers: Arc<Viewers>,
    pub pages: Arc<Pages>,
    pub watched: bool,
    pub shutdown: Arc<Notify>,
}

pub struct LibretaServer {
    pub port: u16,
    pub store: Arc<BookStore>,
    pub viewers: Arc<Viewers>,
    pub pages: Arc<Pages>,
    pub shutdown: Arc<Notify>,
    v4_listener: TcpListener,
    v6_listener: Option<TcpListener>,
    assets_dir: PathBuf,
    watched: bool,
}

impl LibretaServer {
    pub async fn bind(
        store: Arc<BookStore>,
        assets_dir: PathBuf,
        requested_port: u16,
        port_specified: bool,
        no_open: bool,
        watched: bool,
    ) -> io::Result<Self> {
        let (port, v4_listener, v6_listener) =
            bind_localhost(requested_port, port_specified).await?;
        let shutdown = Arc::new(Notify::new());
        let shutdown_cb = Arc::clone(&shutdown);
        let viewers = Arc::new(Viewers::new(Duration::from_secs(10), move || {
            println!("  stopped   {}  no page open", now_hms());
            shutdown_cb.notify_waiters();
        }));
        if no_open && !watched {
            viewers.expect();
        }
        let pages = Arc::new(Pages::new());
        Ok(Self {
            port,
            store,
            viewers,
            pages,
            shutdown,
            v4_listener,
            v6_listener,
            assets_dir,
            watched,
        })
    }

    pub fn router(&self) -> Router {
        build_router(AppState {
            store: Arc::clone(&self.store),
            assets_dir: self.assets_dir.clone(),
            viewers: Arc::clone(&self.viewers),
            pages: Arc::clone(&self.pages),
            watched: self.watched,
            shutdown: Arc::clone(&self.shutdown),
        })
    }

    pub async fn serve(self) -> io::Result<()> {
        let app = self.router();
        serve_with_listeners(self.v4_listener, self.v6_listener, app, self.shutdown).await
    }
}

pub async fn serve_with_listeners(
    v4_listener: TcpListener,
    v6_listener: Option<TcpListener>,
    app: Router,
    shutdown: Arc<Notify>,
) -> io::Result<()> {
    let shutdown_v4 = Arc::clone(&shutdown);
    let app_v4 = app.clone();
    let v4_fut = axum::serve(v4_listener, app_v4).with_graceful_shutdown(async move {
        shutdown_v4.notified().await;
    });

    if let Some(v6) = v6_listener {
        let shutdown_v6 = Arc::clone(&shutdown);
        let v6_fut = axum::serve(v6, app).with_graceful_shutdown(async move {
            shutdown_v6.notified().await;
        });
        let (r4, r6) = tokio::join!(v4_fut, v6_fut);
        r4?;
        r6?;
    } else {
        v4_fut.await?;
    }
    Ok(())
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/catalog", get(catalog_handler))
        .route("/api/view", get(view_handler))
        .route("/api/source-image", get(source_image_handler))
        .route("/api/export/{format}", get(export_handler))
        .route("/api/cell", post(cell_handler))
        .route("/api/events", get(events_handler))
        .route("/", get(index_handler))
        .fallback(get(static_handler))
        .with_state(state)
}

/// Resolves `src/Libreta/wwwroot` dynamically so page edits require no rebuild, falling back to
/// `<exe_dir>/wwwroot`.
pub fn interface_folder() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor.join("src").join("Libreta").join("wwwroot");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let candidate = ancestor.join("src").join("Libreta").join("wwwroot");
            if candidate.is_dir() {
                return candidate;
            }
        }
        if let Some(exe_dir) = exe.parent() {
            let candidate = exe_dir.join("wwwroot");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }

    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let candidate = normalize_lexical(
            &Path::new(manifest_dir)
                .join("..")
                .join("..")
                .join("..")
                .join("src")
                .join("Libreta")
                .join("wwwroot"),
        );
        if candidate.is_dir() {
            return candidate;
        }
    }

    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("wwwroot")))
        .unwrap_or_else(|| PathBuf::from("wwwroot"))
}

/// An explicit port fails if taken; a default steps upward from `requested`.
pub fn choose_port(requested: u16, specified: bool) -> io::Result<u16> {
    for candidate in requested..=u16::MAX {
        let v4 = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, candidate));
        match v4 {
            Ok(v4_sock) => {
                let actual = v4_sock.local_addr()?.port();
                match std::net::TcpListener::bind((Ipv6Addr::LOCALHOST, actual)) {
                    Ok(_v6_sock) => return Ok(actual),
                    Err(err) if is_v6_unavailable(&err) => return Ok(actual),
                    Err(_) => {
                        if specified {
                            return Err(io::Error::new(
                                io::ErrorKind::AddrInUse,
                                format!(
                                    "port {actual} is already in use; another instance may be running."
                                ),
                            ));
                        }
                    }
                }
            }
            Err(_) => {
                if specified {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!(
                            "port {candidate} is already in use; another instance may be running."
                        ),
                    ));
                }
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!("no free port at or above {requested}."),
    ))
}

pub async fn bind_localhost(
    requested: u16,
    specified: bool,
) -> io::Result<(u16, TcpListener, Option<TcpListener>)> {
    for candidate in requested..=u16::MAX {
        let v4_std = match std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, candidate)) {
            Ok(sock) => sock,
            Err(_) => {
                if specified {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!(
                            "port {candidate} is already in use; another instance may be running."
                        ),
                    ));
                }
                continue;
            }
        };
        let actual = v4_std.local_addr()?.port();

        let v6_std = match std::net::TcpListener::bind((Ipv6Addr::LOCALHOST, actual)) {
            Ok(sock) => Some(sock),
            Err(err) if is_v6_unavailable(&err) => None,
            Err(_) => {
                if specified {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!(
                            "port {actual} is already in use; another instance may be running."
                        ),
                    ));
                }
                continue;
            }
        };

        v4_std.set_nonblocking(true)?;
        let v4 = TcpListener::from_std(v4_std)?;
        let v6 = match v6_std {
            Some(sock) => {
                sock.set_nonblocking(true)?;
                Some(TcpListener::from_std(sock)?)
            }
            None => None,
        };
        return Ok((actual, v4, v6));
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!("no free port at or above {requested}."),
    ))
}

fn is_v6_unavailable(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::AddrNotAvailable | io::ErrorKind::Unsupported
    ) || matches!(err.raw_os_error(), Some(97 | 99))
}

async fn catalog_handler(State(state): State<AppState>) -> Response {
    let catalog = state.store.catalog();
    let json = to_json_html_safe(&catalog).expect("ViewCatalog serialization");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        json,
    )
        .into_response()
}

#[derive(Deserialize)]
struct ViewQuery {
    id: String,
}

async fn view_handler(State(state): State<AppState>, Query(query): Query<ViewQuery>) -> Response {
    match state.store.try_get_view_json(&query.id) {
        Some(json) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            (*json).clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
struct SourceImageQuery {
    path: String,
}

async fn source_image_handler(
    State(state): State<AppState>,
    Query(query): Query<SourceImageQuery>,
    headers: HeaderMap,
) -> Response {
    let Some((file_path, content_type)) = state.store.try_get_source_image(&query.path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(bytes) = tokio::fs::read(&file_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let len = bytes.len();

    if let Some(range_header) = headers.get(header::RANGE).and_then(|v| v.to_str().ok())
        && let Some(parsed) = parse_byte_range(range_header, len)
    {
        return match parsed {
            ByteRange::Satisfiable { start, end } => {
                let slice = bytes[start..=end].to_vec();
                let content_range = format!("bytes {start}-{end}/{len}");
                let slice_len = slice.len().to_string();
                (
                    StatusCode::PARTIAL_CONTENT,
                    [
                        (header::CONTENT_TYPE, content_type.to_string()),
                        (header::ACCEPT_RANGES, "bytes".to_string()),
                        (header::CONTENT_RANGE, content_range),
                        (header::CONTENT_LENGTH, slice_len),
                    ],
                    slice,
                )
                    .into_response()
            }
            ByteRange::Unsatisfiable => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{len}"))],
            )
                .into_response(),
        };
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (header::ACCEPT_RANGES, "bytes".to_string()),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        bytes,
    )
        .into_response()
}

enum ByteRange {
    Satisfiable { start: usize, end: usize },
    Unsatisfiable,
}

fn parse_byte_range(header_val: &str, total_len: usize) -> Option<ByteRange> {
    let spec = header_val.trim();
    let rest = spec
        .strip_prefix("bytes=")
        .or_else(|| spec.strip_prefix("BYTES="))?;
    if rest.contains(',') {
        return None;
    }
    let (start_str, end_str) = rest.split_once('-')?;
    if total_len == 0 {
        return Some(ByteRange::Unsatisfiable);
    }
    if start_str.is_empty() {
        let suffix: usize = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return Some(ByteRange::Unsatisfiable);
        }
        let start = total_len.saturating_sub(suffix);
        return Some(ByteRange::Satisfiable {
            start,
            end: total_len - 1,
        });
    }
    let start: usize = start_str.trim().parse().ok()?;
    if start >= total_len {
        return Some(ByteRange::Unsatisfiable);
    }
    let end = if end_str.trim().is_empty() {
        total_len - 1
    } else {
        let parsed_end: usize = end_str.trim().parse().ok()?;
        if parsed_end < start {
            return Some(ByteRange::Unsatisfiable);
        }
        parsed_end.min(total_len - 1)
    };
    Some(ByteRange::Satisfiable { start, end })
}

async fn export_handler(
    State(state): State<AppState>,
    AxumPath(format): AxumPath<String>,
) -> Response {
    let book_dir = state
        .store
        .root()
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("book");
    let name = format!("{book_dir}.{format}");
    let disposition = content_disposition_attachment(&name);

    match format.as_str() {
        "xlsx" => {
            let root = state.store.root().to_path_buf();
            let res = tokio::task::spawn_blocking(move || export_xlsx_bytes(&root, None)).await;
            match res {
                Ok(Ok(bytes)) => (
                    StatusCode::OK,
                    [
                        (header::CONTENT_TYPE, XLSX_CONTENT_TYPE.to_string()),
                        (header::CONTENT_DISPOSITION, disposition),
                        (header::CONTENT_LENGTH, bytes.len().to_string()),
                    ],
                    bytes,
                )
                    .into_response(),
                Ok(Err(err)) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    err.message(),
                )
                    .into_response(),
                Err(err) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    err.to_string(),
                )
                    .into_response(),
            }
        }
        "html" => {
            let root = state.store.root().to_path_buf();
            let assets = state.assets_dir.clone();
            let res =
                tokio::task::spawn_blocking(move || build_html(&root, &assets, None, None)).await;
            match res {
                Ok(Ok(html)) => {
                    let bytes = html.into_bytes();
                    (
                        StatusCode::OK,
                        [
                            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
                            (header::CONTENT_DISPOSITION, disposition),
                            (header::CONTENT_LENGTH, bytes.len().to_string()),
                        ],
                        bytes,
                    )
                        .into_response()
                }
                Ok(Err(err)) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    err.message(),
                )
                    .into_response(),
                Err(err) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    err.to_string(),
                )
                    .into_response(),
            }
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn content_disposition_attachment(name: &str) -> String {
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        format!("attachment; filename={name}")
    } else {
        let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
        format!(
            "attachment; filename=\"{escaped}\"; filename*=UTF-8''{}",
            url_encode(name)
        )
    }
}

#[derive(Deserialize)]
struct CellQuery {
    line: String,
    column: String,
}

async fn cell_handler(State(state): State<AppState>, Query(query): Query<CellQuery>) -> Response {
    let Some(book) = state.store.book() else {
        let msg = state
            .store
            .catalog()
            .error
            .unwrap_or_else(|| "the book has not loaded".to_string());
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain")],
            msg,
        )
            .into_response();
    };

    match CellLink::resolve(&book, &query.line, &query.column) {
        Ok(cell) => {
            let open = state.pages.count();
            if open > 0 {
                state.pages.request(cell.clone());
            }
            let answer = CellAnswer {
                query: cell.query(),
                pages: open,
            };
            let json = to_json_html_safe(&answer).expect("CellAnswer serialization");
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                json,
            )
                .into_response()
        }
        Err(err) => (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain")],
            err.message(),
        )
            .into_response(),
    }
}

async fn events_handler(State(state): State<AppState>) -> Response {
    let viewer_guard = if state.watched {
        None
    } else {
        Some(state.viewers.connect())
    };
    let page_guard = state.pages.connect();

    let mut seen = state.store.version();
    let mut seen_cell = state.pages.version();
    let mut seen_assets = state.store.asset_version();

    let (tx, rx) = mpsc::channel::<Result<Event, Infallible>>(32);
    let _ = tx.try_send(Ok(Event::default().data(seen.to_string())));

    let store = Arc::clone(&state.store);
    let pages = Arc::clone(&state.pages);
    let shutdown = Arc::clone(&state.shutdown);
    let store_notify = Arc::clone(store.notify());
    let pages_notify = Arc::clone(pages.notify());

    tokio::spawn(async move {
        let _viewer = viewer_guard;
        let _page = page_guard;
        loop {
            let store_notified = store_notify.notified();
            let pages_notified = pages_notify.notified();
            let shutdown_notified = shutdown.notified();
            tokio::pin!(store_notified);
            tokio::pin!(pages_notified);
            tokio::pin!(shutdown_notified);
            store_notified.as_mut().enable();
            pages_notified.as_mut().enable();
            shutdown_notified.as_mut().enable();

            if store.asset_version() != seen_assets {
                seen_assets = store.asset_version();
                let ev = Event::default()
                    .event("assets")
                    .data(seen_assets.to_string());
                if tx.send(Ok(ev)).await.is_err() {
                    break;
                }
            }
            if let Some(cell) = pages.since(&mut seen_cell)
                && let Ok(json) = to_json_html_safe(&cell)
            {
                let ev = Event::default().event("cell").data(json);
                if tx.send(Ok(ev)).await.is_err() {
                    break;
                }
            }
            if store.version() != seen {
                seen = store.version();
                let ev = Event::default().data(seen.to_string());
                if tx.send(Ok(ev)).await.is_err() {
                    break;
                }
            }

            tokio::select! {
                _ = tx.closed() => break,
                _ = &mut shutdown_notified => break,
                _ = &mut store_notified => {}
                _ = &mut pages_notified => {}
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
        }
    });

    let stream = ReceiverStream::new(rx);
    let sse = Sse::new(stream);
    let mut response = sse.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-cache".parse().unwrap());
    response
}

async fn index_handler(State(state): State<AppState>) -> Response {
    serve_static_file(&state.assets_dir.join("index.html")).await
}

async fn static_handler(State(state): State<AppState>, uri: axum::http::Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    if raw_path.is_empty() {
        return serve_static_file(&state.assets_dir.join("index.html")).await;
    }
    let mut rel = PathBuf::new();
    for component in Path::new(raw_path).components() {
        match component {
            Component::Normal(seg) => rel.push(seg),
            _ => return StatusCode::NOT_FOUND.into_response(),
        }
    }
    let target = state.assets_dir.join(rel);
    serve_static_file(&target).await
}

async fn serve_static_file(path: &Path) -> Response {
    let Ok(bytes) = tokio::fs::read(path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = static_content_type(path);
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        bytes,
    )
        .into_response()
}

fn static_content_type(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("svg") => "image/svg+xml",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("txt") => "text/plain; charset=utf-8",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

/// Sends `POST /api/cell?line=...&column=...` to a local running Libreta server (either C# or Rust).
pub fn post_cell(port: u16, line: &str, column: &str) -> io::Result<(u16, String)> {
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&v4, Duration::from_secs(5)).or_else(|_| {
        let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
        TcpStream::connect_timeout(&v6, Duration::from_secs(5))
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;

    let request = format!(
        "POST /api/cell?line={}&column={} HTTP/1.1\r\nHost: localhost:{port}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        url_encode(line),
        url_encode(column)
    );
    stream.write_all(request.as_bytes())?;
    stream.flush()?;

    read_http_response(stream)
}

fn read_http_response(stream: TcpStream) -> io::Result<(u16, String)> {
    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid HTTP status line"))?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            let name_lower = name.trim().to_ascii_lowercase();
            let val_trimmed = val.trim();
            if name_lower == "content-length" {
                content_length = val_trimmed.parse().ok();
            } else if name_lower == "transfer-encoding"
                && val_trimmed.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }

    let body_bytes = if chunked {
        read_chunked_body(&mut reader)?
    } else if let Some(len) = content_length {
        let mut buf = vec![0u8; len];
        reader.read_exact(&mut buf)?;
        buf
    } else {
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        buf
    };

    Ok((status, String::from_utf8_lossy(&body_bytes).into_owned()))
}

fn read_chunked_body<R: BufRead>(reader: &mut R) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut size_line = String::new();
        let read = reader.read_line(&mut size_line)?;
        if read == 0 {
            break;
        }
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(hex, 16)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if size == 0 {
            break;
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk)?;
        out.extend_from_slice(&chunk);
        let mut crlf = String::new();
        reader.read_line(&mut crlf)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};

    use super::*;

    struct TempBook {
        root: PathBuf,
        assets: PathBuf,
    }

    impl TempBook {
        fn new() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "libreta-server-test-{}-{nanos}",
                std::process::id()
            ));
            let assets = root.join("assets");
            fs::create_dir_all(assets.join("fonts")).unwrap();
            fs::write(assets.join("index.html"), "<!doctype html><html></html>").unwrap();
            fs::write(assets.join("app.js"), "console.log('ok');").unwrap();
            fs::write(assets.join("app.css"), "body{}").unwrap();
            fs::write(assets.join("favicon.png"), [137u8, 80, 78, 71]).unwrap();
            fs::write(assets.join("fonts/inter.woff2"), [0u8, 1, 2, 3]).unwrap();

            fs::create_dir_all(root.join("analysis/facts")).unwrap();
            fs::write(
                root.join("book.yaml"),
                "name: Test Book\nshort_name: TEST\nunits: millions\nnavigation:\n  - analysis\n",
            )
            .unwrap();
            fs::write(
                root.join("formats.yaml"),
                "formats:\n  millions:\n    decimals: 0\n",
            )
            .unwrap();
            fs::write(
                root.join("analysis/facts/source.csv"),
                "line_item,2024\nrevenue,42\n",
            )
            .unwrap();
            fs::write(
                root.join("analysis/facts/source.yaml"),
                "table:\n  title: Source\nsource:\n  image: source.png\nline_items:\n  revenue:\n    label: Revenue\n",
            )
            .unwrap();
            fs::write(
                root.join("analysis/facts/source.png"),
                [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9],
            )
            .unwrap();
            fs::write(
                root.join("analysis/formulas.yaml"),
                "formulas:\n  doubled:\n    formula: revenue * 2\n",
            )
            .unwrap();
            fs::write(
                root.join("analysis/view.yaml"),
                "title: Analysis\ncolumns: [2024]\nrows:\n  - line: revenue\n",
            )
            .unwrap();
            Self { root, assets }
        }
    }

    impl Drop for TempBook {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn resolves_interface_folder_from_repo() {
        let folder = interface_folder();
        assert!(
            folder.join("index.html").is_file(),
            "got: {}",
            folder.display()
        );
        assert!(folder.join("app.js").is_file());
    }

    #[test]
    fn choose_port_handles_taken_explicit_and_stepping() {
        let bound = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let taken_port = bound.local_addr().unwrap().port();

        let err = choose_port(taken_port, true).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);

        if taken_port < u16::MAX {
            let stepped = choose_port(taken_port, false).unwrap();
            assert!(stepped > taken_port);
        }
    }

    #[tokio::test]
    async fn serves_static_api_range_cell_and_sse() {
        let fixture = TempBook::new();
        let store = Arc::new(BookStore::new(&fixture.root, &fixture.assets));
        let server = LibretaServer::bind(
            Arc::clone(&store),
            fixture.assets.clone(),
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

        // Static / and /app.js with Cache-Control: no-cache
        let (status, headers, body) = raw_get(port, "/").await;
        assert_eq!(status, 200);
        assert!(headers.contains("cache-control: no-cache"));
        assert!(headers.contains("content-type: text/html"));
        assert!(body.contains("<!doctype html>"));

        let (status, headers, _) = raw_get(port, "/fonts/inter.woff2").await;
        assert_eq!(status, 200);
        assert!(headers.contains("content-type: font/woff2"));
        assert!(headers.contains("cache-control: no-cache"));

        // /api/catalog
        let (status, headers, body) = raw_get(port, "/api/catalog").await;
        assert_eq!(status, 200);
        assert!(headers.contains("application/json"));
        assert!(body.contains("\"shortName\":\"TEST\""));

        // /api/view + line: + 404
        let (status, _, body) = raw_get(port, "/api/view?id=analysis").await;
        assert_eq!(status, 200);
        assert!(body.contains("\"title\":\"Analysis\""));

        let (status, _, body) = raw_get(port, "/api/view?id=line:analysis.doubled").await;
        assert_eq!(status, 200);
        assert!(body.contains("analysis.doubled"));

        let (status, _, _) = raw_get(port, "/api/view?id=missing").await;
        assert_eq!(status, 404);

        // /api/source-image with 200 and 206 Range
        let (status, headers, body_bytes) = raw_get_bytes(
            port,
            "/api/source-image?path=analysis/facts/source.png",
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert!(headers.contains("image/png"));
        assert_eq!(body_bytes.len(), 10);

        let (status, headers, body_bytes) = raw_get_bytes(
            port,
            "/api/source-image?path=analysis/facts/source.png",
            Some("bytes=2-5"),
        )
        .await;
        assert_eq!(status, 206);
        assert!(headers.contains("content-range: bytes 2-5/10"));
        assert_eq!(body_bytes, vec![2, 3, 4, 5]);

        let (status, _, _) = raw_get_bytes(
            port,
            "/api/source-image?path=analysis/facts/source.png",
            Some("bytes=99-100"),
        )
        .await;
        assert_eq!(status, 416);

        let (status, _, _) = raw_get(port, "/api/source-image?path=book.yaml").await;
        assert_eq!(status, 404);

        // /api/export/{format}
        let (status, headers, body_bytes) = raw_get_bytes(port, "/api/export/xlsx", None).await;
        assert_eq!(status, 200);
        assert!(
            headers.contains("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
        );
        assert!(headers.contains("content-disposition: attachment; filename="));
        assert!(body_bytes.starts_with(b"PK"));
        let (status, _, _) = raw_get(port, "/api/export/pdf").await;
        assert_eq!(status, 404);

        // POST /api/cell with 0 open pages
        let (status, body) =
            tokio::task::spawn_blocking(move || post_cell(port, "analysis.revenue", "2024"))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(status, 200);
        assert!(body.contains("\"pages\":0"));

        // Connect SSE /api/events and verify initial data, cell event, assets event, reload event
        let mut sse_stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        sse_stream
            .write_all(
                format!("GET /api/events HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n").as_bytes(),
            )
            .await
            .unwrap();
        let mut sse_reader = tokio::io::BufReader::new(sse_stream);
        let mut resp_headers = String::new();
        loop {
            let mut line = String::new();
            sse_reader.read_line(&mut line).await.unwrap();
            resp_headers.push_str(&line.to_ascii_lowercase());
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        assert!(resp_headers.contains("text/event-stream"));
        assert!(resp_headers.contains("cache-control: no-cache"));

        // Initial version event
        let mut ev_buf = String::new();
        read_sse_chunk_until(&mut sse_reader, &mut ev_buf, "data: 1").await;

        // POST /api/cell while SSE page is open -> pages: 1 + SSE event: cell
        let (status, body) =
            tokio::task::spawn_blocking(move || post_cell(port, "analysis.revenue", "2024"))
                .await
                .unwrap()
                .unwrap();
        assert_eq!(status, 200);
        assert!(body.contains("\"pages\":1"), "got: {body}");
        read_sse_chunk_until(&mut sse_reader, &mut ev_buf, "event: cell").await;
        read_sse_chunk_until(&mut sse_reader, &mut ev_buf, "analysis.revenue").await;

        // Touch asset -> SSE event: assets
        fs::write(fixture.assets.join("app.css"), "body{color:red}").unwrap();
        read_sse_chunk_until(&mut sse_reader, &mut ev_buf, "event: assets").await;

        // Touch view.yaml -> SSE data: 2
        fs::write(
            fixture.root.join("analysis/view.yaml"),
            "title: Analysis Updated\ncolumns: [2024]\nrows:\n  - line: revenue\n",
        )
        .unwrap();
        read_sse_chunk_until(&mut sse_reader, &mut ev_buf, "data: 2").await;

        // Clean shutdown
        drop(sse_reader);
        shutdown.notify_waiters();
        handle.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn export_endpoints_serve_xlsx_html_and_errors() {
        let fixture = TempBook::new();
        fs::write(
            fixture.assets.join("index.html"),
            "<!doctype html><html><head><link rel=\"icon\" href=\"favicon.png\" type=\"image/png\"><link rel=\"stylesheet\" href=\"app.css\"></head><body><script src=\"app.js\"></script></body></html>",
        )
        .unwrap();
        fs::copy(
            interface_folder().join("favicon.png"),
            fixture.root.join("analysis/facts/source.png"),
        )
        .unwrap();

        let store = Arc::new(BookStore::new(&fixture.root, &fixture.assets));
        let server = LibretaServer::bind(
            Arc::clone(&store),
            fixture.assets.clone(),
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

        let book_dir = fixture.root.file_name().unwrap().to_str().unwrap();

        let (status, headers, xlsx_bytes) = raw_get_bytes(port, "/api/export/xlsx", None).await;
        assert_eq!(status, 200);
        assert!(
            headers.contains("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
        );
        assert!(headers.contains(&format!(
            "content-disposition: attachment; filename={book_dir}.xlsx"
        )));
        assert!(xlsx_bytes.starts_with(b"PK"));

        let (status, headers, html_body) = raw_get(port, "/api/export/html").await;
        assert_eq!(status, 200);
        assert!(headers.contains("text/html; charset=utf-8"));
        assert!(headers.contains(&format!(
            "content-disposition: attachment; filename={book_dir}.html"
        )));
        assert!(html_body.contains("id=\"libreta-snapshot\""));

        let (status, _, _) = raw_get(port, "/api/export/pdf").await;
        assert_eq!(status, 404);

        // Break the book on disk -> /api/export/{xlsx,html} returns 500 text/plain
        fs::write(
            fixture.root.join("analysis/formulas.yaml"),
            "formulas:\n  broken:\n    formula: missing_line + 1\n",
        )
        .unwrap();
        // Actually Book::load fails on syntax error in formulas.yaml:
        fs::write(
            fixture.root.join("analysis/formulas.yaml"),
            "formulas:\n  broken:\n    formula: revenue +\n",
        )
        .unwrap();

        let (status, headers, err_body) = raw_get(port, "/api/export/xlsx").await;
        assert_eq!(status, 500);
        assert!(headers.contains("text/plain"));
        assert!(!err_body.is_empty());

        let (status, headers, err_body) = raw_get(port, "/api/export/html").await;
        assert_eq!(status, 500);
        assert!(headers.contains("text/plain"));
        assert!(!err_body.is_empty());

        shutdown.notify_waiters();
        handle.await.unwrap().unwrap();
    }

    async fn read_sse_chunk_until(
        reader: &mut tokio::io::BufReader<tokio::net::TcpStream>,
        acc: &mut String,
        needle: &str,
    ) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !acc.contains(needle) {
            let mut line = String::new();
            let res = tokio::time::timeout_at(deadline, reader.read_line(&mut line)).await;
            match res {
                Ok(Ok(0)) => panic!("SSE stream closed before '{needle}', buffer:\n{acc}"),
                Ok(Ok(_)) => acc.push_str(&line),
                Ok(Err(e)) => panic!("SSE read error: {e}"),
                Err(_) => panic!("timed out waiting for '{needle}', buffer:\n{acc}"),
            }
        }
    }

    async fn raw_get(port: u16, path: &str) -> (u16, String, String) {
        let (status, headers, bytes) = raw_get_bytes(port, path, None).await;
        (
            status,
            headers,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    async fn raw_get_bytes(port: u16, path: &str, range: Option<&str>) -> (u16, String, Vec<u8>) {
        let mut stream = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        let range_hdr = range.map(|r| format!("Range: {r}\r\n")).unwrap_or_default();
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\n{range_hdr}Connection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.unwrap();
        let sep = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("HTTP header separator");
        let head = String::from_utf8_lossy(&buf[..sep]).to_string();
        let status: u16 = head
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, head.to_ascii_lowercase(), buf[sep + 4..].to_vec())
    }
}
