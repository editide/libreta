mod golden;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use golden::{assert_matches, repo_root};

fn assert_book_matches(args: &[&str]) {
    assert_book_matches_in(&repo_root(), args, &[]);
}

/// Names the fixture after the arguments that follow the book, leaving out `extra`, which must not change the output.
fn assert_book_matches_in(cwd: &Path, args: &[&str], extra: &[&str]) {
    let name = args[1..]
        .iter()
        .map(|arg| {
            arg.trim_start_matches("--")
                .replace(['/', ' '], "-")
                .replace('*', "all")
        })
        .collect::<Vec<_>>()
        .join("_");
    assert_matches(&format!("spacex/{name}"), cwd, &[args, extra].concat(), &[]);
}

#[test]
fn help_matches() {
    assert_matches("help", &repo_root(), &["--help"], &[]);
    assert_matches("help", &repo_root(), &["-h"], &[]);
}

#[test]
fn lists_and_views_match() {
    assert_book_matches(&["books/spacex", "--list"]);
    assert_book_matches(&["books/spacex", "--list", "--json"]);
    assert_matches("spacex/list_json", &repo_root(), &["--list", "--json"], &[]);

    let list = fs::read_to_string(repo_root().join("tests/fixtures/cli/spacex/list.txt")).unwrap();
    let views: Vec<&str> = list
        .lines()
        .skip_while(|line| *line != "[stdout]")
        .skip(1)
        .take_while(|line| *line != "[stderr]")
        .collect();
    assert_eq!(views.len(), 15);
    for view in views {
        assert_book_matches(&["books/spacex", "--view", view, "--json"]);
        assert_book_matches(&["books/spacex", "--view", view]);
    }

    assert_book_matches(&[
        "books/spacex",
        "--view",
        "dcf/wacc",
        "dcf/terminal-value",
        "--json",
    ]);
    assert_book_matches(&["books/spacex", "--view", "dcf/wacc", "dcf/terminal-value"]);
    assert_book_matches(&["books/spacex", "--view", "nonexistent"]);
    assert_book_matches(&["books/spacex", "--view", "dcf_wacc"]);
}

#[test]
fn values_and_their_errors_match() {
    let cases: &[&[&str]] = &[
        &[
            "books/spacex",
            "--value",
            "dcf",
            "equity_value",
            "Value",
            "--json",
        ],
        &["books/spacex", "--value", "dcf", "equity_value", "Value"],
        &[
            "books/spacex",
            "--value",
            "dcf",
            "valuation_date",
            "Value",
            "--json",
        ],
        &[
            "books/spacex",
            "--value",
            "dcf/wacc",
            "wacc",
            "Value",
            "--json",
        ],
        &[
            "books/spacex",
            "--value",
            "historical/segments",
            "total_revenue",
            "H1 2026",
            "--json",
        ],
        &[
            "books/spacex",
            "--value",
            "historical/segments",
            "total_revenue",
            "ltm",
            "--json",
        ],
        &[
            "books/spacex",
            "--value",
            "historical/segments/revenue",
            "space_revenue_growth",
            "2023",
            "--json",
        ],
        &[
            "books/spacex",
            "--value",
            "historical/segments/revenue",
            "space_revenue_growth",
            "2023",
        ],
        &[
            "books/spacex",
            "--value",
            "dcf",
            "nonexistent",
            "Value",
            "--json",
        ],
        &[
            "books/spacex",
            "--value",
            "dcf",
            "equity_value",
            "2025",
            "--json",
        ],
    ];

    for args in cases {
        assert_book_matches(args);
    }
}

#[test]
fn lines_match() {
    let cases: &[&[&str]] = &[
        &["books/spacex", "--lines", "--json"],
        &["books/spacex", "--lines"],
        &["books/spacex", "--lines", "--names", "--json"],
        &["books/spacex", "--lines", "--names"],
        &["books/spacex", "--lines", "dcf.*", "--json"],
        &["books/spacex", "--lines", "dcf.wacc.*", "--names"],
        &["books/spacex", "--lines", "dcf.nonexistent", "--json"],
        &["books/spacex", "--lines", "dcf.nonexistent"],
        &[
            "books/spacex",
            "--lines",
            "dcf.nonexistent",
            "--names",
            "--json",
        ],
        &["books/spacex", "--lines", "nonexistent.*", "--json"],
        &[
            "books/spacex",
            "--lines",
            "nonexistent.*",
            "--names",
            "--json",
        ],
    ];

    for args in cases {
        assert_book_matches(args);
    }
}

#[test]
fn checks_match() {
    assert_book_matches(&["books/spacex", "--check", "--json"]);
    assert_book_matches(&["books/spacex", "--check"]);
    assert_book_matches(&["books/spacex", "--check", "--verbose", "--json"]);
    assert_book_matches(&["books/spacex", "--check", "--verbose"]);
}

#[test]
fn a_committed_book_reads_the_same_at_its_revision() {
    let repository = CommittedBook::new();
    let at = ["--at", "HEAD"];
    for args in [
        &["books/spacex", "--list", "--json"][..],
        &["books/spacex", "--view", "dcf", "--json"],
        &["books/spacex", "--check", "--json"],
        &["books/spacex", "--lines", "--names", "--json"],
        &[
            "books/spacex",
            "--value",
            "dcf",
            "equity_value",
            "Value",
            "--json",
        ],
    ] {
        assert_book_matches_in(&repository.root, args, &at);
    }
    assert_book_matches_in(
        &repository.root,
        &["books/spacex", "--list", "--at", "nonexistent_rev_12345"],
        &[],
    );
}

struct CommittedBook {
    root: PathBuf,
}

impl CommittedBook {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("libreta-committed-{}", std::process::id()));
        copy_folder(
            &repo_root().join("books/spacex"),
            &root.join("books/spacex"),
        );
        for args in [
            &["init", "--quiet"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "--quiet",
                "-m",
                "book",
            ],
        ] {
            let status = Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        }
        Self { root }
    }
}

impl Drop for CommittedBook {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
