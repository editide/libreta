use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::Local;
use indexmap::IndexMap;
use libreta_core::files::{normalize_lexical, rebase};
use libreta_core::{
    Book, BookStructure, CatalogLoader, DiskFiles, Engine, Formatter, PayloadBuilder, View,
    ViewCatalog, ViewPayload, full_path, image_content_type, is_within, to_json_html_safe,
};
use notify::event::{MetadataKind, ModifyKind};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::Notify;

const RELOAD_DELAY: Duration = Duration::from_millis(120);

struct CachedView {
    payload: Arc<ViewPayload>,
    json: Arc<String>,
}

struct BookSnapshot {
    catalog: ViewCatalog,
    views: Mutex<HashMap<String, Arc<OnceLock<Arc<CachedView>>>>>,
    source_images: HashSet<String>,
    book: Option<Arc<Book>>,
    book_version: i64,
}

struct DebounceState {
    deadline: Option<Instant>,
    disposed: bool,
}

struct BookStoreInner {
    root: PathBuf,
    snapshot: Mutex<Arc<BookSnapshot>>,
    version: AtomicI64,
    asset_version: AtomicI64,
    owned_directories: Mutex<Option<HashSet<PathBuf>>>,
    watched_roots: Mutex<Vec<PathBuf>>,
    book_watcher: Mutex<Option<RecommendedWatcher>>,
    aux_watchers: Mutex<Vec<RecommendedWatcher>>,
    rebuild_gate: Mutex<()>,
    debounce_state: Mutex<DebounceState>,
    debounce_cvar: Condvar,
    notify: Arc<Notify>,
}

/// Holds the book's payloads and rebuilds them when its files change on disk.
pub struct BookStore {
    inner: Arc<BookStoreInner>,
}

impl BookStore {
    pub fn new(root: impl AsRef<Path>, assets: impl AsRef<Path>) -> Self {
        let root_path = full_path(root.as_ref()).unwrap_or_else(|_| root.as_ref().to_path_buf());
        let assets_path =
            full_path(assets.as_ref()).unwrap_or_else(|_| assets.as_ref().to_path_buf());

        let initial_snapshot = Arc::new(BookSnapshot {
            catalog: ViewCatalog {
                name: String::new(),
                short_name: String::new(),
                views: Vec::new(),
                version: 0,
                error: None,
            },
            views: Mutex::new(HashMap::new()),
            source_images: HashSet::new(),
            book: None,
            book_version: 0,
        });

        let inner = Arc::new(BookStoreInner {
            root: root_path.clone(),
            snapshot: Mutex::new(initial_snapshot),
            version: AtomicI64::new(0),
            asset_version: AtomicI64::new(0),
            owned_directories: Mutex::new(None),
            watched_roots: Mutex::new(Vec::new()),
            book_watcher: Mutex::new(None),
            aux_watchers: Mutex::new(Vec::new()),
            rebuild_gate: Mutex::new(()),
            debounce_state: Mutex::new(DebounceState {
                deadline: None,
                disposed: false,
            }),
            debounce_cvar: Condvar::new(),
            notify: Arc::new(Notify::new()),
        });

        spawn_debounce_thread(Arc::clone(&inner));
        refresh_book_watchers(&inner);
        rebuild(&inner);

        watch_assets(&inner, &assets_path);

        // Inherited formats usually sit above the book root, so they need watching where they actually are.
        if let Ok(formats_paths) =
            Formatter::locate_all(&root_path, &root_path, &DiskFiles::INSTANCE)
        {
            for formats in formats_paths {
                if !is_within(&root_path, &formats)
                    && let Some(parent) = formats.parent()
                {
                    watch_inherited_formats(&inner, parent);
                }
            }
        }

        Self { inner }
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    pub fn catalog(&self) -> ViewCatalog {
        self.snapshot().catalog.clone()
    }

    /// The last book that loaded, kept through a load that fails.
    pub fn book(&self) -> Option<Arc<Book>> {
        self.snapshot().book.clone()
    }

    pub fn version(&self) -> i64 {
        self.inner.version.load(Ordering::Acquire)
    }

    /// Bumped when the page's own files change; the browser reloads itself in response.
    pub fn asset_version(&self) -> i64 {
        self.inner.asset_version.load(Ordering::Acquire)
    }

    pub fn notify(&self) -> &Arc<Notify> {
        &self.inner.notify
    }

    /// A view of the book's, or a line no table shows, built on first request and cached for this version.
    pub fn try_get_view(&self, id: &str) -> Option<Arc<ViewPayload>> {
        self.try_get_cached_view(id)
            .map(|cached| Arc::clone(&cached.payload))
    }

    /// The cached JSON for a view, built once per book version.
    pub fn try_get_view_json(&self, id: &str) -> Option<Arc<String>> {
        self.try_get_cached_view(id)
            .map(|cached| Arc::clone(&cached.json))
    }

    pub fn try_get_source_image(&self, image: &str) -> Option<(PathBuf, &'static str)> {
        let current = self.snapshot();
        if !current.source_images.contains(image) {
            return None;
        }
        let mut path = self.inner.root.clone();
        for part in image.split('/') {
            if !part.is_empty() {
                path.push(part);
            }
        }
        let content_type = image_content_type(&path)?;
        if path.is_file() {
            Some((path, content_type))
        } else {
            None
        }
    }

    pub fn source_images(book: &Book) -> HashSet<String> {
        book.facts
            .values()
            .flat_map(|fact| fact.cells.values())
            .map(|cell| cell.source_image.clone())
            .filter(|image| !image.is_empty())
            .collect()
    }

    pub fn dispose(&self) {
        {
            let mut debounce = self.inner.debounce_state.lock().unwrap();
            debounce.disposed = true;
            debounce.deadline = None;
            self.inner.debounce_cvar.notify_all();
        }
        {
            let mut watcher = self.inner.book_watcher.lock().unwrap();
            *watcher = None;
        }
        {
            let mut aux = self.inner.aux_watchers.lock().unwrap();
            aux.clear();
        }
        // Wait for any in-flight rebuild to complete before returning.
        let _gate = self.inner.rebuild_gate.lock().unwrap();
    }

    /// Exposed for unit testing disposal races (`DoesNotRebuildAfterDisposal`).
    pub fn rebuild_now(&self) {
        rebuild(&self.inner);
    }

    fn snapshot(&self) -> Arc<BookSnapshot> {
        Arc::clone(&self.inner.snapshot.lock().unwrap())
    }

    fn try_get_cached_view(&self, id: &str) -> Option<Arc<CachedView>> {
        let current = self.snapshot();
        let book = current.book.as_ref()?;
        if book.views.contains_key(id) {
            let cell = {
                let mut map = current.views.lock().unwrap();
                Arc::clone(
                    map.entry(id.to_string())
                        .or_insert_with(|| Arc::new(OnceLock::new())),
                )
            };
            let cached = cell.get_or_init(|| Arc::new(build_view(&current, book, id)));
            return Some(Arc::clone(cached));
        }

        let line = id.strip_prefix(libreta_core::LINE_PREFIX)?;
        if line.is_empty() || !(book.formulas.contains_key(line) || book.facts.contains_key(line)) {
            return None;
        }
        let cell = {
            let mut map = current.views.lock().unwrap();
            Arc::clone(
                map.entry(id.to_string())
                    .or_insert_with(|| Arc::new(OnceLock::new())),
            )
        };
        let cached = cell.get_or_init(|| Arc::new(build_line_view(&current, book, line)));
        Some(Arc::clone(cached))
    }
}

impl Drop for BookStore {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn spawn_debounce_thread(inner: Arc<BookStoreInner>) {
    std::thread::Builder::new()
        .stack_size(libreta_core::CALCULATION_STACK)
        .name("libreta-store-debounce".to_string())
        .spawn(move || {
            let mut guard = inner.debounce_state.lock().unwrap();
            loop {
                if guard.disposed {
                    return;
                }
                if let Some(deadline) = guard.deadline {
                    let now = Instant::now();
                    if now >= deadline {
                        guard.deadline = None;
                        drop(guard);
                        rebuild(&inner);
                        guard = inner.debounce_state.lock().unwrap();
                        continue;
                    }
                    let (next_guard, _) = inner
                        .debounce_cvar
                        .wait_timeout(guard, deadline - now)
                        .unwrap();
                    guard = next_guard;
                } else {
                    guard = inner.debounce_cvar.wait(guard).unwrap();
                }
            }
        })
        .expect("spawn book store debounce thread");
}

fn schedule_reload(inner: &Arc<BookStoreInner>) {
    let mut guard = inner.debounce_state.lock().unwrap();
    if guard.disposed {
        return;
    }
    guard.deadline = Some(Instant::now() + RELOAD_DELAY);
    inner.debounce_cvar.notify_all();
}

fn watch_assets(inner: &Arc<BookStoreInner>, assets_path: &Path) {
    if !assets_path.is_dir() {
        return;
    }
    let assets_owned = normalize_lexical(assets_path);
    let inner_cb = Arc::clone(inner);
    let Ok(mut watcher) = notify::recommended_watcher(move |res: notify::Result<Event>| {
        let Ok(event) = res else {
            return;
        };
        if !is_relevant_kind(&event.kind) {
            return;
        }
        let touches_child = event.paths.iter().any(|p| {
            let p = rebase(p, &assets_owned);
            p != assets_owned && normalize_lexical(&p).parent() == Some(assets_owned.as_path())
        });
        if touches_child {
            inner_cb.asset_version.fetch_add(1, Ordering::AcqRel);
            inner_cb.notify.notify_waiters();
        }
    }) else {
        return;
    };
    if watcher
        .watch(assets_path, RecursiveMode::NonRecursive)
        .is_ok()
    {
        let mut aux = inner.aux_watchers.lock().unwrap();
        aux.push(watcher);
    }
}

fn watch_inherited_formats(inner: &Arc<BookStoreInner>, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    let inner_cb = Arc::clone(inner);
    let Ok(mut watcher) =
        notify::recommended_watcher(move |res: notify::Result<Event>| match res {
            Ok(event) => {
                if !is_relevant_kind(&event.kind) {
                    return;
                }
                if event
                    .paths
                    .iter()
                    .any(|p| p.file_name().and_then(|n| n.to_str()) == Some("formats.yaml"))
                {
                    schedule_reload(&inner_cb);
                }
            }
            Err(_) => schedule_reload(&inner_cb),
        })
    else {
        return;
    };
    if watcher.watch(dir, RecursiveMode::NonRecursive).is_ok() {
        let mut aux = inner.aux_watchers.lock().unwrap();
        aux.push(watcher);
    }
}

fn refresh_book_watchers(inner: &Arc<BookStoreInner>) {
    let owned: Option<HashSet<PathBuf>> = BookStructure::load_disk(&inner.root).ok().map(|s| {
        s.owned_directories(&DiskFiles::INSTANCE)
            .into_iter()
            .map(|p| normalize_dir(&p))
            .collect()
    });

    let mut roots: Vec<PathBuf> = match &owned {
        None => vec![inner.root.clone()],
        Some(set) => {
            let mut top: Vec<PathBuf> = set
                .iter()
                .filter(|dir| {
                    dir.parent()
                        .map(|parent| !set.contains(&normalize_dir(parent)))
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            top.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
            top
        }
    };
    if roots.is_empty() {
        roots.push(inner.root.clone());
    }

    *inner.owned_directories.lock().unwrap() = owned;

    {
        let watched = inner.watched_roots.lock().unwrap();
        if *watched == roots {
            return;
        }
    }

    let inner_cb = Arc::clone(inner);
    let given_roots = roots.clone();
    let Ok(mut replacement) =
        notify::recommended_watcher(move |res: notify::Result<Event>| match res {
            Ok(mut event) => {
                for path in &mut event.paths {
                    for root in &given_roots {
                        *path = rebase(path, root);
                    }
                }
                if affects_book(&inner_cb, &event) {
                    schedule_reload(&inner_cb);
                }
            }
            Err(_) => schedule_reload(&inner_cb),
        })
    else {
        return;
    };

    let mut watched_ok = Vec::new();
    for root in &roots {
        if replacement.watch(root, RecursiveMode::Recursive).is_ok() {
            watched_ok.push(root.clone());
        } else if root.is_dir() {
            println!("  error     {}  cannot watch {}", now_hms(), root.display());
        }
    }

    if inner.debounce_state.lock().unwrap().disposed {
        return;
    }

    *inner.book_watcher.lock().unwrap() = Some(replacement);
    let mut watched = inner.watched_roots.lock().unwrap();
    if watched_ok.len() == roots.len() {
        *watched = roots;
    } else {
        watched.clear();
    }
}

fn affects_book(inner: &BookStoreInner, event: &Event) -> bool {
    if !is_relevant_kind(&event.kind) {
        return false;
    }

    let owned_guard = inner.owned_directories.lock().unwrap();
    if let Some(owned) = owned_guard.as_ref() {
        let any_owned = event.paths.iter().any(|p| in_owned_directory(owned, p));
        if !any_owned {
            return false;
        }
    }
    drop(owned_guard);

    if event.paths.iter().any(|p| is_book_file(p)) {
        return true;
    }

    event.paths.iter().any(|p| p.is_dir())
        || matches!(
            event.kind,
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        )
}

fn is_relevant_kind(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any => true,
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)) => false,
        EventKind::Modify(_) => true,
        EventKind::Access(_) | EventKind::Other => false,
    }
}

fn in_owned_directory(owned: &HashSet<PathBuf>, path: &Path) -> bool {
    path.parent()
        .is_some_and(|parent| owned.contains(&normalize_dir(parent)))
}

fn normalize_dir(path: &Path) -> PathBuf {
    let norm = normalize_lexical(path);
    let text = norm.to_string_lossy();
    if text.len() > 1 && text.ends_with('/') {
        PathBuf::from(text.trim_end_matches('/'))
    } else {
        norm
    }
}

fn is_book_file(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && (ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("csv"))
    {
        return true;
    }
    image_content_type(path).is_some()
}

fn rebuild(inner: &Arc<BookStoreInner>) {
    let _gate = inner.rebuild_gate.lock().unwrap();
    if inner.debounce_state.lock().unwrap().disposed {
        return;
    }

    refresh_book_watchers(inner);
    let next = inner.version.load(Ordering::Acquire) + 1;

    let loaded = (|| -> libreta_core::Result<(Book, ViewCatalog)> {
        let book = Book::load_disk(&inner.root)?;
        let catalog = CatalogLoader::load(&book, next)?;
        Ok((book, catalog))
    })();

    match loaded {
        Err(err) => {
            // Keep the last good navigation so the page can show the error without losing its place.
            let mut snap_guard = inner.snapshot.lock().unwrap();
            let previous = Arc::clone(&snap_guard);
            let mut next_catalog = previous.catalog.clone();
            next_catalog.version = next;
            next_catalog.error = Some(err.message());
            let mut new_views = HashMap::new();
            {
                let old_views = previous.views.lock().unwrap();
                for (k, v) in old_views.iter() {
                    new_views.insert(k.clone(), Arc::clone(v));
                }
            }
            *snap_guard = Arc::new(BookSnapshot {
                catalog: next_catalog,
                views: Mutex::new(new_views),
                source_images: previous.source_images.clone(),
                book: previous.book.clone(),
                book_version: previous.book_version,
            });
            drop(snap_guard);
            inner.version.store(next, Ordering::Release);
            inner.notify.notify_waiters();
            println!("  error     {}  book: {}", now_hms(), err.message());
        }
        Ok((book, catalog)) => {
            let view_count = book.views.len();
            let source_images = BookStore::source_images(&book);
            let next_snapshot = Arc::new(BookSnapshot {
                catalog,
                views: Mutex::new(HashMap::new()),
                source_images,
                book: Some(Arc::new(book)),
                book_version: next,
            });
            *inner.snapshot.lock().unwrap() = next_snapshot;
            inner.version.store(next, Ordering::Release);
            inner.notify.notify_waiters();
            println!("  reloaded  {}  {} views", now_hms(), view_count);
        }
    }
}

fn build_view(current: &BookSnapshot, book: &Book, id: &str) -> CachedView {
    let payload = match (|| -> libreta_core::Result<ViewPayload> {
        let view = book
            .view(id)
            .ok_or_else(|| libreta_core::Error::InvalidData(format!("Unknown view '{id}'")))?;
        PayloadBuilder::build(&view, &mut Engine::new(&view), current.book_version)
    })() {
        Ok(p) => p,
        Err(err) => {
            let title = current
                .catalog
                .views
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| entry.title.clone())
                .unwrap_or_else(|| id.to_string());
            println!("  error     {}  {id}: {}", now_hms(), err.message());
            error_view_payload(title, err.message(), current.book_version)
        }
    };
    let json = to_json_html_safe(&payload).expect("ViewPayload serialization succeeds");
    CachedView {
        payload: Arc::new(payload),
        json: Arc::new(json),
    }
}

fn build_line_view(current: &BookSnapshot, book: &Book, line: &str) -> CachedView {
    let payload = match (|| -> libreta_core::Result<ViewPayload> {
        let view = View::for_line(book, line)?;
        PayloadBuilder::build(&view, &mut Engine::new(&view), current.book_version)
    })() {
        Ok(p) => p,
        Err(err) => error_view_payload(line.to_string(), err.message(), current.book_version),
    };
    let json = to_json_html_safe(&payload).expect("ViewPayload serialization succeeds");
    CachedView {
        payload: Arc::new(payload),
        json: Arc::new(json),
    }
}

fn error_view_payload(title: String, error: String, version: i64) -> ViewPayload {
    ViewPayload {
        title,
        subtitle: String::new(),
        columns: Vec::new(),
        period_columns: Vec::new(),
        rows: Vec::new(),
        checks: Vec::new(),
        sensitivities: Vec::new(),
        calculations: IndexMap::new(),
        formulas: IndexMap::new(),
        units: IndexMap::new(),
        error: Some(error),
        version,
    }
}

pub(crate) fn now_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct StoreFixture {
        root: PathBuf,
        assets: PathBuf,
        source_image: PathBuf,
    }

    impl StoreFixture {
        fn new(navigation: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir()
                .join(format!("libreta-store-test-{}-{nanos}", std::process::id()));
            let assets = root.join("assets");
            fs::create_dir_all(&assets).unwrap();
            let fixture = Self {
                source_image: root.join("analysis/facts/source.png"),
                root,
                assets,
            };
            fixture.write_book(navigation);
            fixture.write(
                "formats.yaml",
                "defaults:\n  units: millions\n  unresolved: \"\"\n  dash: \"-\"\nformats: {}\n",
            );
            fixture.write("analysis/facts/source.csv", "line_item,2024\nrevenue,1\n");
            fixture.write(
                "analysis/facts/source.yaml",
                "table:\n  title: Source\nsource:\n  image: source.png\nline_items:\n  revenue:\n    label: Revenue\n",
            );
            fs::write(&fixture.source_image, [1u8, 2, 3]).unwrap();
            fixture.write_view("Analysis");
            fixture
        }

        fn path_to(&self, rel: &str) -> PathBuf {
            self.root.join(rel)
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.path_to(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, content).unwrap();
        }

        fn write_bytes(&self, rel: &str, bytes: &[u8]) {
            let path = self.path_to(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, bytes).unwrap();
        }

        fn write_book(&self, navigation: &str) {
            self.write(
                "book.yaml",
                &format!("name: Test Book\nshort_name: TEST\nunits: millions\nnavigation:\n  - {navigation}\n"),
            );
        }

        fn write_view(&self, title: &str) {
            self.write(
                "analysis/view.yaml",
                &format!("title: {title}\ncolumns: [2024]\nrows:\n  - line: revenue\n"),
            );
        }

        fn write_source_fragment(&self) -> PathBuf {
            self.write(
                "analysis/facts/second-source.csv",
                "line_item,2025\nrevenue,2\n",
            );
            self.write(
                "analysis/facts/second-source.yaml",
                "table:\n  title: Second source\nsource:\n  image: second-source.png\nline_items:\n  revenue:\n    label: Revenue\n",
            );
            self.write_bytes("analysis/facts/second-source.png", &[4, 5, 6]);
            self.path_to("analysis/facts/second-source.png")
        }
    }

    impl Drop for StoreFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    struct ComposedFixture {
        root: PathBuf,
        assets: PathBuf,
    }

    impl ComposedFixture {
        fn new(include_child: bool) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "libreta-composed-store-test-{}-{nanos}",
                std::process::id()
            ));
            let assets = root.join("assets");
            fs::create_dir_all(&assets).unwrap();
            let fixture = Self { root, assets };
            fixture.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
            fixture.write(
                "children/alpha/book.yaml",
                "name: Alpha\nshort_name: Alpha\nunits: millions\nnavigation: [analysis]\n",
            );
            fixture.write(
                "children/alpha/analysis/formulas.yaml",
                "formulas:\n  result:\n    formula: 1\n",
            );
            fixture.write_child_view("Child");
            fixture.write_parent(include_child);
            fixture
        }

        fn write(&self, rel: &str, content: &str) {
            let path = self.root.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(path, content).unwrap();
        }

        fn write_parent(&self, include_child: bool) {
            self.write(
                "book.yaml",
                if include_child {
                    "name: Parent\nshort_name: Parent\nunits: millions\nnavigation:\n  - book: alpha\nbooks:\n  - id: alpha\n    path: children/alpha\n"
                } else {
                    "name: Parent\nshort_name: Parent\nunits: millions\nnavigation: []\n"
                },
            );
        }

        fn write_child_view(&self, title: &str) {
            self.write(
                "children/alpha/analysis/view.yaml",
                &format!("title: {title}\ncolumns: [2025]\nrows:\n  - line: result\n"),
            );
        }
    }

    impl Drop for ComposedFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn wait_until(mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cond() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(cond(), "condition not satisfied before timeout");
    }

    #[test]
    fn reports_catalog_errors_and_recovers_after_book_is_fixed() {
        let fixture = StoreFixture::new("missing");
        let store = BookStore::new(&fixture.root, &fixture.assets);

        let initial_error = store.catalog().error;
        fixture.write_book("analysis");
        wait_until(|| store.catalog().error.is_none());

        let err = initial_error.expect("initial error");
        assert!(err.contains("unknown view"), "got: {err}");
        let ids: Vec<_> = store.catalog().views.into_iter().map(|v| v.id).collect();
        assert_eq!(ids, vec!["analysis"]);
    }

    #[test]
    fn keeps_last_navigation_while_book_fails_to_load() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);

        fixture.write(
            "analysis/formulas.yaml",
            "formulas:\n  broken:\n    formula: revenue +\n",
        );
        wait_until(|| store.catalog().error.is_some());

        let err = store.catalog().error.unwrap();
        assert!(err.contains("ended unexpectedly"), "got: {err}");
        let ids: Vec<_> = store.catalog().views.into_iter().map(|v| v.id).collect();
        assert_eq!(ids, vec!["analysis"]);
        assert!(store.try_get_view("analysis").is_some());
    }

    #[test]
    fn serves_a_line_no_table_shows_on_its_own() {
        let fixture = StoreFixture::new("analysis");
        fixture.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
        fixture.write(
            "analysis/formulas.yaml",
            "formulas:\n  doubled:\n    formula: revenue * 2\n",
        );
        let store = BookStore::new(&fixture.root, &fixture.assets);

        let payload = store.try_get_view("line:analysis.doubled").unwrap();
        assert!(payload.error.is_none());
        let row_names: Vec<&str> = payload.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(row_names, vec!["analysis.doubled", "", "analysis.revenue"]);
        assert!(store.try_get_view("line:analysis.missing").is_none());
    }

    #[test]
    fn coalesces_file_save_burst_into_one_reload() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let initial_version = store.version();

        for i in 0..5 {
            fixture.write_view(&format!("Analysis {i}"));
        }
        wait_until(|| store.version() > initial_version);
        std::thread::sleep(Duration::from_millis(300));

        assert_eq!(store.version(), initial_version + 1);
        assert_eq!(store.catalog().views[0].title, "Analysis 4");
    }

    #[test]
    fn reloads_book_with_more_folders_than_system_allows_watchers() {
        let fixture = StoreFixture::new("analysis");
        for i in 0..200 {
            fs::create_dir_all(fixture.path_to(&format!("notes/{i}"))).unwrap();
        }
        let store = BookStore::new(&fixture.root, &fixture.assets);

        fixture.write_view("Edited");
        wait_until(|| store.catalog().views[0].title == "Edited");

        assert!(store.catalog().error.is_none());
    }

    #[test]
    fn reloads_view_added_in_new_nested_folder() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);

        fixture.write(
            "analysis/nested/view.yaml",
            "title: Nested\ncolumns: [2024]\nrows:\n  - line: analysis.revenue\n",
        );
        fixture.write_book("analysis\n  - analysis/nested");
        wait_until(|| store.catalog().views.len() == 2);

        assert!(store.catalog().error.is_none());
        let titles: Vec<_> = store.catalog().views.into_iter().map(|v| v.title).collect();
        assert_eq!(titles, vec!["Analysis", "Nested"]);
    }

    /// macOS can report files created shortly before the watch began, so waits until those have been handled.
    fn settled_version(store: &BookStore) -> i64 {
        std::thread::sleep(Duration::from_secs(1));
        store.version()
    }

    #[test]
    fn ignores_files_that_cannot_affect_book() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let initial_version = settled_version(&store);

        fixture.write("notes.txt", "draft");
        std::thread::sleep(Duration::from_millis(300));

        assert_eq!(store.version(), initial_version);
    }

    #[test]
    fn reloads_when_view_file_is_renamed_away() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let view = fixture.path_to("analysis/view.yaml");

        fs::rename(view, fixture.path_to("analysis/view.backup")).unwrap();
        wait_until(|| store.catalog().error.is_some());

        let err = store.catalog().error.unwrap();
        assert!(err.contains("unknown view"), "got: {err}");
    }

    #[test]
    fn reloads_when_populated_view_directory_moves() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let view_dir = fixture.path_to("analysis");

        fs::rename(view_dir, fixture.path_to("moved")).unwrap();
        wait_until(|| store.catalog().error.is_some());

        let err = store.catalog().error.unwrap();
        assert!(err.contains("unknown view"), "got: {err}");
    }

    #[test]
    fn does_not_rebuild_after_disposal() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let version = store.version();

        store.dispose();
        store.rebuild_now();

        assert_eq!(store.version(), version);
    }

    #[test]
    fn serves_only_images_registered_by_book() {
        let fixture = StoreFixture::new("analysis");
        let second_source_image = fixture.write_source_fragment();
        let store = BookStore::new(&fixture.root, &fixture.assets);

        let first = store.try_get_source_image("analysis/facts/source.png");
        let second = store.try_get_source_image("analysis/facts/second-source.png");
        let unregistered = store.try_get_source_image("book.yaml");
        let traversal = store.try_get_source_image("../source.png");

        assert_eq!(
            first,
            Some((fixture.path_to("analysis/facts/source.png"), "image/png"))
        );
        assert_eq!(second, Some((second_source_image, "image/png")));
        assert!(unregistered.is_none());
        assert!(traversal.is_none());
    }

    #[test]
    fn reloads_when_registered_source_image_changes() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let initial_version = store.version();

        fs::write(&fixture.source_image, [4u8, 5, 6]).unwrap();
        wait_until(|| store.version() > initial_version);

        assert_eq!(store.version(), initial_version + 1);
    }

    #[test]
    fn reloads_included_children_and_refreshes_changed_inclusions() {
        let fixture = ComposedFixture::new(true);
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let initial_version = store.version();

        fixture.write_child_view("Updated child");
        wait_until(|| {
            store
                .catalog()
                .views
                .first()
                .is_some_and(|v| v.title == "Updated child")
        });
        fixture.write_parent(false);
        wait_until(|| store.version() > initial_version + 1 && store.catalog().views.is_empty());

        assert!(store.catalog().error.is_none());
        assert!(store.catalog().views.is_empty());
    }

    #[test]
    fn does_not_reload_for_changes_inside_excluded_child_book() {
        let fixture = ComposedFixture::new(false);
        let store = BookStore::new(&fixture.root, &fixture.assets);
        let initial_version = settled_version(&store);

        fixture.write_child_view("Ignored update");
        std::thread::sleep(Duration::from_millis(300));

        assert_eq!(store.version(), initial_version);
    }

    #[test]
    fn caches_built_view_payloads_and_json_until_next_reload() {
        let fixture = StoreFixture::new("analysis");
        let store = BookStore::new(&fixture.root, &fixture.assets);

        let first = store.try_get_view("analysis").unwrap();
        let second = store.try_get_view("analysis").unwrap();
        let first_json = store.try_get_view_json("analysis").unwrap();
        let second_json = store.try_get_view_json("analysis").unwrap();

        fixture.write_view("Updated");
        wait_until(|| store.catalog().views[0].title == "Updated");

        let reloaded = store.try_get_view("analysis").unwrap();
        let reloaded_json = store.try_get_view_json("analysis").unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        assert!(Arc::ptr_eq(&first_json, &second_json));
        assert!(first_json.contains("\"title\":\"Analysis\""));
        assert_eq!(reloaded.title, "Updated");
        assert!(reloaded_json.contains("\"title\":\"Updated\""));
        assert!(!Arc::ptr_eq(&first, &reloaded));
    }
}
