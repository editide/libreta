use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;

use crate::error::{Error, Result};

/// Lexically resolves a path against the current working directory without resolving symlinks
/// or requiring the path to exist on disk (matching .NET `Path.GetFullPath`).
pub fn full_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(normalize_lexical(path))
    } else {
        let cwd = std::env::current_dir()?;
        Ok(normalize_lexical(&cwd.join(path)))
    }
}

/// Lexically resolves `path` relative to `base` without resolving symlinks.
pub fn full_path_from(path: &Path, base: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_lexical(path)
    } else {
        normalize_lexical(&base.join(path))
    }
}

pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    // At root, `..` stays at root.
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

/// Spells `path` from `root` when it reaches a place inside it another way. The working folder and macOS's file events
/// name real folders, where `root` may go through a symlink.
pub fn rebase(path: &Path, root: &Path) -> PathBuf {
    if path.starts_with(root) {
        return path.to_path_buf();
    }
    let Ok(real_root) = root.canonicalize() else {
        return path.to_path_buf();
    };
    let real_path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    match path
        .strip_prefix(&real_root)
        .or_else(|_| real_path.strip_prefix(&real_root))
    {
        Ok(inside) if inside.as_os_str().is_empty() => root.to_path_buf(),
        Ok(inside) => root.join(inside),
        Err(_) => path.to_path_buf(),
    }
}

/// Computes relative path from `from_dir` to `to_path` lexically (matching .NET `Path.GetRelativePath`).
pub fn relative_path(from_dir: &Path, to_path: &Path) -> PathBuf {
    let from = normalize_lexical(from_dir);
    let to = normalize_lexical(to_path);

    let from_comps: Vec<Component<'_>> = from.components().collect();
    let to_comps: Vec<Component<'_>> = to.components().collect();

    let mut common = 0;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }

    if common == 0 && (from.is_absolute() || to.is_absolute()) {
        return to;
    }

    let mut result = PathBuf::new();
    for comp in &from_comps[common..] {
        if matches!(comp, Component::Normal(_)) {
            result.push("..");
        }
    }
    for comp in &to_comps[common..] {
        result.push(comp.as_os_str());
    }
    if result.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        result
    }
}

pub fn matches_simple_pattern(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = name.chars().collect();
    let (mut pi, mut si) = (0, 0);
    let (mut star_pi, mut star_si) = (None, 0);

    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_si = si;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub trait BookFiles: Send + Sync {
    fn file_exists(&self, path: &Path) -> bool;
    fn directory_exists(&self, path: &Path) -> bool;
    fn read_all_bytes(&self, path: &Path) -> Result<Vec<u8>>;

    fn read_all_text(&self, path: &Path) -> Result<String> {
        let bytes = self.read_all_bytes(path)?;
        let text = String::from_utf8(bytes).map_err(|e| {
            Error::InvalidData(format!("Invalid UTF-8 in '{}': {e}", path.display()))
        })?;
        Ok(text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_string())
    }

    fn files(&self, folder: &Path, pattern: &str) -> Result<Vec<PathBuf>>;
    fn directories(&self, folder: &Path) -> Result<Vec<PathBuf>>;
}

#[derive(Debug, Default)]
pub struct DiskFiles;

impl DiskFiles {
    pub const INSTANCE: DiskFiles = DiskFiles;
}

impl BookFiles for DiskFiles {
    fn file_exists(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn directory_exists(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn read_all_bytes(&self, path: &Path) -> Result<Vec<u8>> {
        fs::read(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::FileNotFound(format!("Could not find file '{}'.", path.display()))
            } else {
                Error::Io(e)
            }
        })
    }

    fn files(&self, folder: &Path, pattern: &str) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && matches_simple_pattern(pattern, name)
            {
                out.push(path);
            }
        }
        Ok(out)
    }

    fn directories(&self, folder: &Path) -> Result<Vec<PathBuf>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                out.push(path);
            }
        }
        Ok(out)
    }
}

struct GitBatchReader {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Drop for GitBatchReader {
    fn drop(&mut self) {
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct GitFiles {
    commit: String,
    blobs: HashMap<PathBuf, String>,
    files: HashMap<PathBuf, Vec<PathBuf>>,
    folders: HashMap<PathBuf, Vec<PathBuf>>,
    known: HashSet<PathBuf>,
    marker: PathBuf,
    reader: Mutex<GitBatchReader>,
}

impl GitFiles {
    pub fn open(root: &Path, revision: &str) -> Result<Self> {
        let root = full_path(root)?;
        let mut existing = root.clone();
        while !existing.is_dir() {
            existing = existing.parent().map(Path::to_path_buf).ok_or_else(|| {
                Error::InvalidData(format!("{} is not in a git repository", root.display()))
            })?;
        }

        let (exit, prefix, _) = run_git(&existing, &["rev-parse", "--show-prefix"])?;
        if exit != 0 {
            return Err(Error::InvalidData(format!(
                "{} is not in a git repository",
                root.display()
            )));
        }

        let mut top = existing;
        for segment in prefix.trim().split('/').filter(|s| !s.is_empty()) {
            let _ = segment;
            top = top.parent().map(Path::to_path_buf).ok_or_else(|| {
                Error::InvalidData(format!("{} is not in a git repository", root.display()))
            })?;
        }

        let rev_arg = format!("{revision}^{{commit}}");
        let (exit, commit_out, _) = run_git(
            &top,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &rev_arg,
            ],
        )?;
        if exit != 0 {
            return Err(Error::InvalidData(format!("no revision '{revision}'")));
        }
        let commit = commit_out.trim().to_string();

        let (exit, tree_out, tree_err) =
            run_git(&top, &["ls-tree", "-r", "-z", "--full-tree", &commit])?;
        if exit != 0 {
            return Err(Error::InvalidData(format!(
                "git ls-tree failed: {}",
                tree_err.trim()
            )));
        }

        let mut blobs = HashMap::new();
        for entry in tree_out.split('\0').filter(|s| !s.is_empty()) {
            let Some(tab) = entry.find('\t') else {
                continue;
            };
            let meta = &entry[..tab];
            let rel = &entry[tab + 1..];
            let mut fields = meta.split(' ');
            let _mode = fields.next();
            let kind = fields.next();
            let sha = fields.next();
            if kind == Some("blob")
                && let Some(sha) = sha
            {
                let mut full = top.clone();
                for part in rel.split('/') {
                    if !part.is_empty() {
                        full.push(part);
                    }
                }
                blobs.insert(full, sha.to_string());
            }
        }

        let mut files: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        let mut folders: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        let mut known: HashSet<PathBuf> = HashSet::new();
        known.insert(top.clone());

        for path in blobs.keys() {
            if let Some(folder) = path.parent() {
                files
                    .entry(folder.to_path_buf())
                    .or_default()
                    .push(path.clone());
                let mut cur = folder.to_path_buf();
                while known.insert(cur.clone()) {
                    if let Some(parent) = cur.parent() {
                        folders
                            .entry(parent.to_path_buf())
                            .or_default()
                            .push(cur.clone());
                        cur = parent.to_path_buf();
                    } else {
                        break;
                    }
                }
            }
        }

        let mut child = Command::new("git")
            .args(["cat-file", "--batch"])
            .current_dir(&top)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Error::InvalidData(
                        "reading a book at a revision needs git on the PATH".to_string(),
                    )
                } else {
                    Error::Io(e)
                }
            })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::InvalidData("failed to open git cat-file stdin".to_string()))?;
        let stdout =
            BufReader::new(child.stdout.take().ok_or_else(|| {
                Error::InvalidData("failed to open git cat-file stdout".to_string())
            })?);

        let marker = top.join(".git");
        Ok(Self {
            commit,
            blobs,
            files,
            folders,
            known,
            marker,
            reader: Mutex::new(GitBatchReader {
                child,
                stdin,
                stdout,
            }),
        })
    }

    pub fn commit(&self) -> &str {
        &self.commit
    }
}

impl BookFiles for GitFiles {
    fn file_exists(&self, path: &Path) -> bool {
        let Ok(full) = full_path(path) else {
            return false;
        };
        self.blobs.contains_key(&full) || full == self.marker
    }

    fn directory_exists(&self, path: &Path) -> bool {
        let Ok(full) = full_path(path) else {
            return false;
        };
        self.known.contains(&full)
    }

    fn read_all_bytes(&self, path: &Path) -> Result<Vec<u8>> {
        let full = full_path(path)?;
        let short_commit = &self.commit[..self.commit.len().min(7)];
        let Some(blob) = self.blobs.get(&full) else {
            return Err(Error::FileNotFound(format!(
                "Could not find file '{}' at {short_commit}.",
                path.display()
            )));
        };

        let mut guard = self.reader.lock().unwrap();
        writeln!(guard.stdin, "{blob}")?;
        guard.stdin.flush()?;

        let mut header_line = String::new();
        let read = guard.stdout.read_line(&mut header_line)?;
        if read == 0 {
            return Err(Error::InvalidData(
                "git cat-file stopped answering".to_string(),
            ));
        }
        let parts: Vec<&str> = header_line
            .trim_end_matches(['\r', '\n'])
            .split(' ')
            .collect();
        if parts.len() != 3 || parts[1] != "blob" {
            return Err(Error::InvalidData(format!(
                "git cat-file couldn't read {} at {short_commit}",
                path.display()
            )));
        }
        let size: usize = parts[2].parse().map_err(|_| {
            Error::InvalidData(format!(
                "git cat-file returned invalid size for {} at {short_commit}",
                path.display()
            ))
        })?;
        let mut content = vec![0u8; size];
        guard.stdout.read_exact(&mut content)?;
        let mut nl = [0u8; 1];
        guard.stdout.read_exact(&mut nl)?;
        Ok(content)
    }

    fn files(&self, folder: &Path, pattern: &str) -> Result<Vec<PathBuf>> {
        let full = full_path(folder)?;
        let Some(list) = self.files.get(&full) else {
            return Ok(Vec::new());
        };
        Ok(list
            .iter()
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| matches_simple_pattern(pattern, n))
            })
            .cloned()
            .collect())
    }

    fn directories(&self, folder: &Path) -> Result<Vec<PathBuf>> {
        let full = full_path(folder)?;
        Ok(self.folders.get(&full).cloned().unwrap_or_default())
    }
}

fn run_git(folder: &Path, args: &[&str]) -> Result<(i32, String, String)> {
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Error::InvalidData("reading a book at a revision needs git on the PATH".to_string())
            } else {
                Error::Io(e)
            }
        })?;
    let exit = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((exit, stdout, stderr))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn rebase_spells_real_paths_from_a_symlinked_root_even_once_deleted() {
        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("libreta-rebase-{}", std::process::id()));
        let (real, link) = (base.join("real"), base.join("link"));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        std::fs::write(real.join("kept.csv"), "").unwrap();

        let kept = rebase(&real.join("kept.csv"), &link);
        let deleted = rebase(&real.join("gone/deleted.csv"), &link);
        let outside = rebase(&base.join("other.csv"), &link);
        let itself = rebase(&real, &link);
        std::fs::remove_dir_all(&base).unwrap();

        assert_eq!(kept, link.join("kept.csv"));
        assert_eq!(deleted, link.join("gone/deleted.csv"));
        assert_eq!(outside, base.join("other.csv"));
        assert_eq!(itself, link);
    }
}
