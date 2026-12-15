use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn libreta_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_libreta"))
}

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

fn run_bin(bin: &Path, args: &[&str]) -> (i32, String, String) {
    let out: Output = Command::new(bin)
        .args(args)
        .current_dir(repo_root())
        .output()
        .unwrap_or_else(|e| panic!("failed to execute {}: {e}", bin.display()));
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn assert_parity(args: &[&str]) {
    let oracle = oracle_bin();
    if !oracle.exists() {
        eprintln!(
            "skipping parity check: C# oracle not found at {}",
            oracle.display()
        );
        return;
    }
    let (rc_rust, out_rust, err_rust) = run_bin(&libreta_bin(), args);
    let (rc_cs, out_cs, err_cs) = run_bin(&oracle, args);

    assert_eq!(
        rc_rust, rc_cs,
        "exit code mismatch for {args:?}\nrust stderr: {err_rust}\ncs stderr: {err_cs}"
    );
    assert_eq!(out_rust, out_cs, "stdout mismatch for {args:?}");
    assert_eq!(err_rust, err_cs, "stderr mismatch for {args:?}");
}

#[test]
fn standalone_help_version_and_docs_match_oracle() {
    assert_parity(&["--help"]);
    assert_parity(&["-h"]);
    assert_parity(&["--version"]);
    assert_parity(&["-v"]);
    assert_parity(&["--docs"]);
    for topic in [
        "facts",
        "formulas",
        "views",
        "checks",
        "formats",
        "composition",
        "sensitivities",
        "regions",
        "cli",
        "export",
    ] {
        assert_parity(&["--docs", topic]);
    }
}

#[test]
fn spacex_list_and_views_match_oracle_plain_and_json() {
    assert_parity(&["books/spacex", "--list"]);
    assert_parity(&["books/spacex", "--list", "--json"]);
    assert_parity(&["--list", "--json"]);

    let oracle = oracle_bin();
    if !oracle.exists() {
        return;
    }
    let (rc, list_plain, err) = run_bin(&oracle, &["books/spacex", "--list"]);
    assert_eq!(rc, 0, "oracle --list failed: {err}");
    let view_ids: Vec<&str> = list_plain.lines().collect();
    assert_eq!(view_ids.len(), 15, "expected 15 spacex views");

    for id in &view_ids {
        assert_parity(&["books/spacex", "--view", id, "--json"]);
        assert_parity(&["books/spacex", "--view", id]);
    }

    // Multi-view plain & json
    assert_parity(&[
        "books/spacex",
        "--view",
        "dcf/wacc",
        "dcf/terminal-value",
        "--json",
    ]);
    assert_parity(&["books/spacex", "--view", "dcf/wacc", "dcf/terminal-value"]);

    // Unknown view errors & suggestions
    assert_parity(&["books/spacex", "--view", "nonexistent"]);
    assert_parity(&["books/spacex", "--view", "dcf_wacc"]);
}

#[test]
fn spacex_value_resolved_unresolved_and_errors_match_oracle() {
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
        assert_parity(args);
    }
}

#[test]
fn spacex_lines_and_check_match_oracle() {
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
        &["books/spacex", "--check", "--json"],
        &["books/spacex", "--check"],
        &["books/spacex", "--check", "--verbose", "--json"],
        &["books/spacex", "--check", "--verbose"],
    ];

    for args in cases {
        assert_parity(args);
    }
}

#[test]
fn spacex_git_at_revision_matches_oracle() {
    assert_parity(&["books/spacex", "--list", "--at", "HEAD", "--json"]);
    assert_parity(&["books/spacex", "--view", "dcf", "--at", "HEAD", "--json"]);
    assert_parity(&["books/spacex", "--check", "--at", "HEAD", "--json"]);
    assert_parity(&[
        "books/spacex",
        "--lines",
        "--names",
        "--at",
        "HEAD",
        "--json",
    ]);
    assert_parity(&[
        "books/spacex",
        "--value",
        "dcf",
        "equity_value",
        "Value",
        "--at",
        "HEAD",
        "--json",
    ]);
    assert_parity(&["books/spacex", "--list", "--at", "nonexistent_rev_12345"]);
}
