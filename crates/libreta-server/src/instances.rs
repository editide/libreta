use std::fs;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use libreta_core::{RequestedCell, full_path};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInstance {
    #[serde(rename = "ProcessId")]
    pub process_id: u32,
    #[serde(rename = "Root")]
    pub root: String,
    #[serde(rename = "Port")]
    pub port: u16,
}

impl ServerInstance {
    pub fn new(process_id: u32, root: impl Into<String>, port: u16) -> Self {
        Self {
            process_id,
            root: root.into(),
            port,
        }
    }

    pub fn url(&self) -> String {
        format!("http://localhost:{}", self.port)
    }
}

/// One file per running server, so a second launch of the same book reuses the first rather than
/// starting another on the next port. A server killed without cleanup leaves its file for the
/// next lookup to prune.
#[derive(Clone, Debug)]
pub struct InstanceRegistry {
    folder: PathBuf,
}

impl InstanceRegistry {
    const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);

    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    pub fn default_registry() -> Self {
        Self::new(local_data_dir().join("libreta").join("servers"))
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn register(&self, instance: &ServerInstance) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let path = self.record_path(instance);
        let pending = self
            .folder
            .join(format!("{}.json.tmp", instance.process_id));
        let json = serde_json::to_string(instance).map_err(io::Error::other)?;
        fs::write(&pending, json)?;
        fs::rename(&pending, &path)?;
        Ok(())
    }

    pub fn unregister(&self, instance: &ServerInstance) {
        let _ = fs::remove_file(self.record_path(instance));
    }

    pub fn find(&self, root: &Path) -> Option<ServerInstance> {
        if !self.folder.is_dir() {
            return None;
        }
        let wanted = normalize_root(root);
        let entries = fs::read_dir(&self.folder).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") || !path.is_file() {
                continue;
            }
            let Some(instance) = read_instance(&path) else {
                try_delete(&path);
                continue;
            };
            if !answers(&instance) {
                try_delete(&path);
                continue;
            }
            if normalize_root(Path::new(&instance.root)) == wanted {
                return Some(instance);
            }
        }
        None
    }

    fn record_path(&self, instance: &ServerInstance) -> PathBuf {
        self.folder.join(format!("{}.json", instance.process_id))
    }
}

fn local_data_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(folder) = std::env::var_os("LOCALAPPDATA").filter(|folder| !folder.is_empty()) {
        return PathBuf::from(folder);
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.is_empty()
        && Path::new(&xdg).is_absolute()
    {
        return PathBuf::from(xdg);
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(".local").join("share");
    }
    std::env::temp_dir()
}

fn normalize_root(root: &Path) -> PathBuf {
    let resolved = full_path(root).unwrap_or_else(|_| root.to_path_buf());
    let text = resolved.to_string_lossy();
    if text.len() > 1 && text.ends_with('/') {
        PathBuf::from(text.trim_end_matches('/'))
    } else {
        resolved
    }
}

fn read_instance(path: &Path) -> Option<ServerInstance> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn answers(instance: &ServerInstance) -> bool {
    if !process_alive(instance.process_id) {
        return false;
    }
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, instance.port));
    if TcpStream::connect_timeout(&v4, InstanceRegistry::CONNECT_TIMEOUT).is_ok() {
        return true;
    }
    let v6 = SocketAddr::from((Ipv6Addr::LOCALHOST, instance.port));
    TcpStream::connect_timeout(&v6, InstanceRegistry::CONNECT_TIMEOUT).is_ok()
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    #[cfg(target_os = "linux")]
    if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat"))
        && let Some((_, state)) = stat.rsplit_once(')')
        && state.trim_start().starts_with(['Z', 'X'])
    {
        return false;
    }
    process_exists(pid)
}

#[cfg(unix)]
fn process_exists(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let sent = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    sent || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn process_exists(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // SAFETY: the handle is checked before use and closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let mut code = 0;
        let read = GetExitCodeProcess(process, &mut code) != 0;
        CloseHandle(process);
        read && code == STILL_ACTIVE as u32
    }
}

fn try_delete(path: &Path) {
    let _ = fs::remove_file(path);
}

struct ViewersState {
    count: usize,
    deadline: Option<Instant>,
    disposed: bool,
}

struct ViewersInner {
    grace: Duration,
    state: Mutex<ViewersState>,
    cvar: Condvar,
}

/// Counts the pages holding the event stream open and stops the server once the last has been gone
/// for the grace period, which a page reload reconnects well within. Nothing counts down until a
/// first page connects.
pub struct Viewers {
    inner: Arc<ViewersInner>,
}

impl Viewers {
    pub fn new<F>(grace: Duration, stop: F) -> Self
    where
        F: Fn() + Send + Sync + 'static,
    {
        let inner = Arc::new(ViewersInner {
            grace,
            state: Mutex::new(ViewersState {
                count: 0,
                deadline: None,
                disposed: false,
            }),
            cvar: Condvar::new(),
        });

        let thread_inner = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("libreta-viewers".to_string())
            .spawn(move || {
                let mut guard = thread_inner.state.lock().unwrap();
                loop {
                    if guard.disposed {
                        return;
                    }
                    if guard.count == 0
                        && let Some(deadline) = guard.deadline
                    {
                        let now = Instant::now();
                        if now >= deadline {
                            guard.deadline = None;
                            drop(guard);
                            stop();
                            guard = thread_inner.state.lock().unwrap();
                            continue;
                        }
                        let (next_guard, _) = thread_inner
                            .cvar
                            .wait_timeout(guard, deadline - now)
                            .unwrap();
                        guard = next_guard;
                    } else {
                        guard = thread_inner.cvar.wait(guard).unwrap();
                    }
                }
            })
            .expect("spawn viewers timer thread");

        Self { inner }
    }

    /// Counts down now rather than from a first page, for a server whose caller opens the page
    /// itself and may never do so.
    pub fn expect(&self) {
        let mut guard = self.inner.state.lock().unwrap();
        if guard.count == 0 && !guard.disposed {
            guard.deadline = Some(Instant::now() + self.inner.grace);
            self.inner.cvar.notify_all();
        }
    }

    pub fn connect(&self) -> ViewerConnection {
        let mut guard = self.inner.state.lock().unwrap();
        guard.count += 1;
        guard.deadline = None;
        self.inner.cvar.notify_all();
        ViewerConnection {
            inner: Arc::clone(&self.inner),
            disposed: AtomicBool::new(false),
        }
    }

    pub fn dispose(&self) {
        let mut guard = self.inner.state.lock().unwrap();
        guard.disposed = true;
        guard.deadline = None;
        self.inner.cvar.notify_all();
    }
}

impl Drop for Viewers {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct ViewerConnection {
    inner: Arc<ViewersInner>,
    disposed: AtomicBool,
}

impl ViewerConnection {
    pub fn dispose(&self) {
        if !self.disposed.swap(true, Ordering::AcqRel) {
            let mut guard = self.inner.state.lock().unwrap();
            guard.count = guard.count.saturating_sub(1);
            if guard.count == 0 && !guard.disposed {
                guard.deadline = Some(Instant::now() + self.inner.grace);
                self.inner.cvar.notify_all();
            }
        }
    }
}

impl Drop for ViewerConnection {
    fn drop(&mut self) {
        self.dispose();
    }
}

struct PagesState {
    count: usize,
    version: i64,
    latest: Option<RequestedCell>,
}

/// The pages holding the event stream open, and the latest cell a tool asked them to select, so a
/// tool tracing numbers into an open page moves its selection rather than opening a tab per number.
pub struct Pages {
    state: Mutex<PagesState>,
    notify: Arc<Notify>,
}

impl Default for Pages {
    fn default() -> Self {
        Self::new()
    }
}

impl Pages {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(PagesState {
                count: 0,
                version: 0,
                latest: None,
            }),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn count(&self) -> usize {
        self.state.lock().unwrap().count
    }

    pub fn version(&self) -> i64 {
        self.state.lock().unwrap().version
    }

    pub fn notify(&self) -> &Arc<Notify> {
        &self.notify
    }

    pub fn connect(self: &Arc<Self>) -> PageConnection {
        let mut guard = self.state.lock().unwrap();
        guard.count += 1;
        PageConnection {
            pages: Arc::clone(self),
            disposed: AtomicBool::new(false),
        }
    }

    pub fn request(&self, cell: RequestedCell) {
        {
            let mut guard = self.state.lock().unwrap();
            guard.latest = Some(cell);
            guard.version += 1;
        }
        self.notify.notify_waiters();
    }

    /// The cell requested since `seen`, if any, moving it to the latest request.
    pub fn since(&self, seen: &mut i64) -> Option<RequestedCell> {
        let guard = self.state.lock().unwrap();
        if *seen == guard.version {
            return None;
        }
        *seen = guard.version;
        guard.latest.clone()
    }
}

pub struct PageConnection {
    pages: Arc<Pages>,
    disposed: AtomicBool,
}

impl PageConnection {
    pub fn dispose(&self) {
        if !self.disposed.swap(true, Ordering::AcqRel) {
            let mut guard = self.pages.state.lock().unwrap();
            guard.count = guard.count.saturating_sub(1);
        }
    }
}

impl Drop for PageConnection {
    fn drop(&mut self) {
        self.dispose();
    }
}

pub struct Browser;

impl Browser {
    pub fn open(url: &str) {
        for opener in openers() {
            let spawned = Command::new(opener)
                .arg(url)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if spawned.is_ok() {
                return;
            }
        }
        println!("  could not open a browser; visit {url}");
    }
}

fn openers() -> &'static [&'static str] {
    if cfg!(target_os = "windows") {
        &["explorer.exe"]
    } else if cfg!(target_os = "macos") {
        &["open"]
    } else if std::env::var_os("WSL_DISTRO_NAME").is_some() {
        &["wslview", "explorer.exe"]
    } else {
        &["xdg-open"]
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "libreta-instance-test-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path_to(&self, rel: &str) -> PathBuf {
            self.0.join(rel)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_the_server_running_a_book() {
        let folder = TempDir::new("find");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let registry = InstanceRegistry::new(folder.path_to("registry"));
        let spacex_path = folder.path_to("books/spacex");
        let spacex = ServerInstance::new(
            std::process::id(),
            spacex_path.to_string_lossy().into_owned(),
            port,
        );
        registry.register(&spacex).unwrap();

        let found = registry.find(&folder.path_to("books/spacex/"));
        let other = registry.find(&folder.path_to("books/acme"));

        assert_eq!(found.as_ref(), Some(&spacex));
        assert_eq!(found.unwrap().url(), format!("http://localhost:{port}"));
        assert!(other.is_none());
    }

    #[test]
    fn forgets_a_server_once_it_unregisters() {
        let folder = TempDir::new("unregister");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let registry = InstanceRegistry::new(folder.path_to("registry"));
        let root = folder.path_to("books/spacex");
        let spacex = ServerInstance::new(
            std::process::id(),
            root.to_string_lossy().into_owned(),
            port,
        );
        registry.register(&spacex).unwrap();

        registry.unregister(&spacex);

        assert!(registry.find(&root).is_none());
        let remaining: Vec<_> = fs::read_dir(registry.folder()).unwrap().collect();
        assert!(remaining.is_empty());
    }

    #[test]
    fn discards_records_of_servers_that_no_longer_answer() {
        let folder = TempDir::new("discard");
        let closed_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);
        let live_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let live_port = live_listener.local_addr().unwrap().port();

        let registry = InstanceRegistry::new(folder.path_to("registry"));
        let root = folder.path_to("books/spacex");
        let root_str = root.to_string_lossy().into_owned();
        registry
            .register(&ServerInstance::new(
                i32::MAX as u32,
                root_str.clone(),
                live_port,
            ))
            .unwrap();
        registry
            .register(&ServerInstance::new(
                std::process::id(),
                root_str,
                closed_port,
            ))
            .unwrap();
        fs::write(registry.folder().join("garbled.json"), "{").unwrap();

        let found = registry.find(&root);

        assert!(found.is_none());
        let remaining: Vec<_> = fs::read_dir(registry.folder()).unwrap().collect();
        assert!(remaining.is_empty());
    }

    #[test]
    fn stops_once_the_last_page_has_been_gone_for_the_grace_period() {
        let (tx, rx) = mpsc::channel();
        let viewers = Viewers::new(Duration::from_millis(50), move || {
            let _ = tx.send(());
        });
        let first = viewers.connect();
        let second = viewers.connect();

        first.dispose();
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        second.dispose();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn keeps_running_when_a_page_reconnects_within_the_grace_period() {
        let (tx, rx) = mpsc::channel();
        let viewers = Viewers::new(Duration::from_millis(300), move || {
            let _ = tx.send(());
        });
        viewers.connect().dispose();

        let _reloaded = viewers.connect();

        assert!(rx.recv_timeout(Duration::from_millis(600)).is_err());
    }

    #[test]
    fn waits_for_a_first_page_before_counting_down() {
        let (tx, rx) = mpsc::channel();
        let _viewers = Viewers::new(Duration::from_millis(50), move || {
            let _ = tx.send(());
        });

        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn stops_when_no_first_page_comes_after_expect() {
        let (tx, rx) = mpsc::channel();
        let viewers = Viewers::new(Duration::from_millis(50), move || {
            let _ = tx.send(());
        });

        viewers.expect();

        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn counts_the_pages_holding_the_stream_open() {
        let pages = Arc::new(Pages::new());
        let first = pages.connect();
        let _second = pages.connect();

        first.dispose();
        first.dispose();

        assert_eq!(pages.count(), 1);
    }

    #[test]
    fn passes_the_latest_requested_cell_on_to_a_page_once() {
        let pages = Pages::new();
        let mut seen = pages.version();
        pages.request(RequestedCell {
            view: "statement".to_string(),
            line: "statement.revenue".to_string(),
            column: "2024".to_string(),
        });
        pages.request(RequestedCell {
            view: "statement".to_string(),
            line: "statement.revenue".to_string(),
            column: "2025".to_string(),
        });

        let first = pages.since(&mut seen);
        let second = pages.since(&mut seen);

        assert_eq!(
            first,
            Some(RequestedCell {
                view: "statement".to_string(),
                line: "statement.revenue".to_string(),
                column: "2025".to_string(),
            })
        );
        assert!(second.is_none());
    }

    #[test]
    fn a_page_connecting_later_misses_earlier_requests() {
        let pages = Pages::new();
        pages.request(RequestedCell {
            view: "statement".to_string(),
            line: "statement.revenue".to_string(),
            column: "2025".to_string(),
        });

        let mut seen = pages.version();

        assert!(pages.since(&mut seen).is_none());
    }

    #[test]
    fn serializes_instance_in_pascal_case() {
        let instance = ServerInstance::new(1234, "/tmp/book".to_string(), 5173);
        let json = serde_json::to_string(&instance).unwrap();
        assert_eq!(json, r#"{"ProcessId":1234,"Root":"/tmp/book","Port":5173}"#);
    }
}
