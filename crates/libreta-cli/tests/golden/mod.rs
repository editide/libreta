use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[allow(dead_code)]
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Compares a command's exit code, stdout, and stderr with `fixtures/cli/<name>.txt`, after replacing each `(text, placeholder)`.
/// `LIBRETA_RECORD_FIXTURES=<libreta binary>` writes the fixture from that binary's output instead.
pub fn assert_matches(name: &str, cwd: &Path, args: &[&str], replacements: &[(&str, &str)]) {
    let recorder = std::env::var_os("LIBRETA_RECORD_FIXTURES");
    let binary = recorder
        .clone()
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_libreta").into());
    let output = Command::new(&binary)
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap_or_else(|e| panic!("failed to run {}: {e}", binary.display()));
    let mut actual = format!(
        "exit {}\n[stdout]\n{}[stderr]\n{}",
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap()
    )
    .replace("\r\n", "\n");
    for (text, placeholder) in replacements {
        actual = actual.replace(text, placeholder);
        if cfg!(windows) {
            let path = format!("{placeholder}\\");
            actual = actual
                .split_inclusive('\n')
                .map(|line| {
                    if line.contains(&path) {
                        line.replace('\\', "/")
                    } else {
                        line.to_string()
                    }
                })
                .collect();
        }
    }

    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/cli")
        .join(format!("{name}.txt"));
    if recorder.is_some() {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, actual).unwrap();
        return;
    }
    let expected = fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("{}: {e}", file.display()))
        .replace("\r\n", "\n");
    assert_eq!(actual, expected, "{args:?} differs from {}", file.display());
}
