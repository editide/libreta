use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(program: &str, folder: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(program)
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn book(name: &str, units: &str, csv: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("libreta-at-{}-{name}", std::process::id()));
    fs::create_dir_all(root.join("ratings/facts")).unwrap();
    fs::write(
        root.join("book.yaml"),
        "name: Test\nshort_name: Test\nnavigation: []\n",
    )
    .unwrap();
    fs::write(root.join("ratings/facts/facts.csv"), csv).unwrap();
    fs::write(
        root.join("ratings/facts/facts.yaml"),
        format!("table:\n  title: Facts\n{units}"),
    )
    .unwrap();
    root
}

#[test]
fn lines_at_a_commit_ignore_the_working_tree() {
    let root = book("lines", "", "line_item,2025\nrevenue,100\n");
    for args in [
        vec!["init", "--quiet"],
        vec!["add", "--all"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--quiet",
            "-m",
            "book",
        ],
    ] {
        assert_eq!(run("git", &root, &args).0, 0);
    }
    fs::write(
        root.join("ratings/facts/facts.csv"),
        "line_item,2025\nrevenue,200\n",
    )
    .unwrap();

    let (code, stdout, stderr) = run(
        env!("CARGO_BIN_EXE_libreta"),
        &root,
        &[".", "--lines", "ratings.revenue", "--json", "--at", "HEAD"],
    );
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("\"100\""), "{stdout}");
}

#[test]
fn lines_print_text_as_written() {
    let root = book(
        "text",
        "defaults:\n  units: text\n",
        "line_item,2024,2025\nmoodys,Ba3,Ba2\n",
    );
    let (code, stdout, stderr) = run(
        env!("CARGO_BIN_EXE_libreta"),
        &root,
        &[".", "--lines", "ratings.moodys"],
    );
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout, "ratings.moodys  2024 Ba3, 2025 Ba2\n");
}

#[test]
fn at_is_refused_outside_headless_reads() {
    for option in [
        vec!["--cell", "revenue", "2025"],
        vec!["--url"],
        vec!["--port", "5200"],
    ] {
        let mut args = vec!["books/acme", "--at", "HEAD~1"];
        args.extend(option);
        let (code, _, stderr) = run(env!("CARGO_BIN_EXE_libreta"), &std::env::temp_dir(), &args);
        assert_eq!(code, 1);
        assert!(stderr.contains("--at"), "{stderr}");
    }
}
