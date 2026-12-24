use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const UNUSED_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Keeps each picture's encoding on disk by a hash of its bytes and of the build that encoded it, so
/// exporting again encodes only the pictures that changed, and a build whose code changed encodes
/// afresh. An entry unused for a month is deleted.
pub struct PictureCache {
    folder: PathBuf,
    build: [u8; 16],
    pruned: AtomicBool,
}

impl PictureCache {
    pub fn new(folder: impl Into<PathBuf>, build: Option<[u8; 16]>) -> Self {
        Self {
            folder: folder.into(),
            build: build.unwrap_or_else(default_build_id),
            pruned: AtomicBool::new(false),
        }
    }

    pub fn user() -> &'static Self {
        static USER_CACHE: OnceLock<PictureCache> = OnceLock::new();
        USER_CACHE.get_or_init(|| Self::new(user_cache_dir(), None))
    }

    /// What `encode` returns for `picture`, `None` included, from the cache when it holds the answer.
    /// `encoding` tells apart the encodings one build makes of the same picture.
    pub fn get<F>(&self, picture: &[u8], encoding: &str, encode: F) -> Option<Vec<u8>>
    where
        F: FnOnce() -> Option<Vec<u8>>,
    {
        self.prepare();
        let mut hasher = Sha256::new();
        hasher.update(self.build);
        hasher.update(encoding.as_bytes());
        hasher.update(b"\n");
        hasher.update(picture);
        let digest = hasher.finalize();
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        let entry = self.folder.join(hex);

        // A file holds an encoding; an empty one records that there is none.
        if let Ok(cached) = fs::read(&entry) {
            if let Ok(file) = fs::OpenOptions::new().write(true).open(&entry) {
                let _ = file.set_modified(SystemTime::now());
            }
            return if cached.is_empty() {
                None
            } else {
                Some(cached)
            };
        }

        let encoded = encode();
        store(&entry, encoded.as_deref().unwrap_or(&[]));
        encoded
    }

    fn prepare(&self) {
        if self.pruned.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.prepare_inner();
    }

    fn prepare_inner(&self) -> std::io::Result<()> {
        #[cfg(unix)]
        restrict(&self.folder)?;
        #[cfg(not(unix))]
        fs::create_dir_all(&self.folder)?;

        let Some(cutoff) = SystemTime::now().checked_sub(UNUSED_TTL) else {
            return Ok(());
        };
        for entry in fs::read_dir(&self.folder)? {
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_file()
                && let Ok(modified) = meta.modified()
                && modified < cutoff
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

fn user_cache_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        let base = match std::env::var_os("XDG_CACHE_HOME") {
            Some(v) if !v.is_empty() => PathBuf::from(v),
            _ => std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join(".cache"),
        };
        base.join("libreta").join("pictures")
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::temp_dir().join("libreta").join("pictures")
    }
}

fn default_build_id() -> [u8; 16] {
    static BUILD_ID: OnceLock<[u8; 16]> = OnceLock::new();
    *BUILD_ID.get_or_init(|| {
        let mut hasher = Sha256::new();
        hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
        if let Some(ver) = option_env!("LIBRETA_VERSION") {
            hasher.update(ver.as_bytes());
        }
        if let Ok(exe) = std::env::current_exe()
            && let Ok(meta) = fs::metadata(&exe)
        {
            hasher.update(meta.len().to_le_bytes());
            if let Ok(modified) = meta.modified()
                && let Ok(dur) = modified.duration_since(UNIX_EPOCH)
            {
                hasher.update(dur.as_nanos().to_le_bytes());
            }
        }
        let digest = hasher.finalize();
        let mut out = [0u8; 16];
        out.copy_from_slice(&digest[..16]);
        out
    })
}

fn store(entry: &Path, encoded: &[u8]) {
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let partial = PathBuf::from(format!(
        "{}.{}.{}.{seq}.partial",
        entry.display(),
        std::process::id(),
        nanos
    ));
    if fs::write(&partial, encoded).is_err() {
        let _ = fs::remove_file(&partial);
        return;
    }
    if fs::rename(&partial, entry).is_err() {
        let _ = fs::remove_file(&partial);
    }
}

#[cfg(unix)]
fn restrict(folder: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    if let Some(parent) = folder.parent().and_then(Path::parent) {
        fs::create_dir_all(parent)?;
    }
    let libreta = folder.parent();
    for path in libreta.into_iter().chain(std::iter::once(folder)) {
        if !path.exists() {
            fs::DirBuilder::new().mode(0o700).create(path)?;
        } else {
            let mode = fs::metadata(path)?.permissions().mode() & 0o777;
            if mode != 0o700 {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
        }
    }
    Ok(())
}
