use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use libreta_core::BookDiscovery;
use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(1);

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

struct TempFolder {
    root: PathBuf,
}

impl TempFolder {
    fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let root = std::env::temp_dir()
            .join("libreta-cli-tests")
            .join(format!("{pid}-{id}"));
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn path_to(&self, rel: &str) -> PathBuf {
        let mut p = self.root.clone();
        for seg in rel.split('/') {
            if !seg.is_empty() {
                p.push(seg);
            }
        }
        p
    }

    fn write(&self, rel: &str, content: &str) {
        let p = self.path_to(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let body = if content.ends_with('\n') {
            content.to_string()
        } else {
            format!("{content}\n")
        };
        fs::write(p, body).unwrap();
    }

    fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let p = self.path_to(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, bytes).unwrap();
    }

    fn mkdir(&self, rel: &str) {
        fs::create_dir_all(self.path_to(rel)).unwrap();
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_cli(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let out: Output = Command::new(libreta_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to execute libreta binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn run_oracle(cwd: &Path, args: &[&str]) -> (i32, String, String) {
    let out: Output = Command::new(oracle_bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("failed to execute C# oracle binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn write_check_book(
    folder: &TempFolder,
    formulas: &str,
    view: &str,
    facts_csv: Option<&str>,
    checks: Option<&str>,
) {
    folder.write(
        "book.yaml",
        "name: Review\nshort_name: Review\nnavigation: [v]\n",
    );
    folder.write(
        "formats.yaml",
        "defaults:\n  decimals: 2\nformats:\n  millions: {}\n",
    );
    folder.write("v/view.yaml", view);
    folder.write("v/formulas.yaml", formulas);
    if let Some(c) = checks {
        folder.write("v/checks.yaml", c);
    }
    if let Some(csv) = facts_csv {
        folder.write("v/facts/inputs.csv", csv);
        folder.write(
            "v/facts/inputs.yaml",
            "table:\n  title: Inputs\ndefaults:\n  units: millions\nline_items:\n  input:\n    label: Input\n",
        );
    }
}

fn write_review_book(folder: &TempFolder) {
    folder.write(
        "book.yaml",
        "name: Review\nshort_name: Review\nnavigation: [cost-review]\n",
    );
    folder.write(
        "cost-review/view.yaml",
        "title: Growth YoY's review\ncolumns: [2024, 2025, growth]\nrows:\n  - line: result\n  - line: change\n  - line: shifted\n",
    );
    folder.write(
        "cost-review/formulas.yaml",
        "formulas:\n  result:\n    formula: 1 + 2\n  change:\n    formula: result - prior(result)\n  doubled:\n    formula: result * 2\n  shifted:\n    formula: doubled + 1\ncolumn_formulas:\n  growth:\n    label: Growth YoY\n    formula: self[\"2025\"] - self[\"2024\"]\n",
    );
    folder.write(
        "cost-review/checks.yaml",
        "checks:\n  sum:\n    formula: 1 + 2 - result\n",
    );
}

fn write_lines_book(folder: &TempFolder) {
    folder.write(
        "book.yaml",
        "name: Lines\nshort_name: Lines\nnavigation: []\n",
    );
    folder.write(
        "formats.yaml",
        "defaults:\n  unresolved: \"—\"\nformats:\n  millions:\n    decimals: 1\n",
    );
    folder.write(
        "historical/segments/facts/segments.csv",
        "line_item,2024,2025\nspace,2,3\nconnectivity,7.34,11.5\ncost,4,5\n",
    );
    folder.write(
        "historical/segments/facts/segments.yaml",
        "table:\n  title: Segments\ndefaults:\n  units: millions\nline_items:\n  space:\n    label: Space\n  connectivity:\n    label: Connectivity\n  cost:\n    label: Cost\n    sign: contra\n",
    );
    folder.write(
        "historical/segments/formulas.yaml",
        "formulas:\n  total:\n    formula: space + connectivity\n    units: millions\n  change:\n    formula: total - prior(total)\n    units: millions\n",
    );
}

#[test]
fn rejects_invalid_flag_combinations_and_prints_usage_hint() {
    let cases: &[(&[&str], &str)] = &[
        (&["books/spacex", "--check", "--no-open"], "--no-open"),
        (&["books/spacex", "--cell", "a", "2025", "--list"], "--cell"),
        (&["books/spacex", "--list", "--verbose"], "--verbose"),
        (&["books/spacex", "--list", "--names"], "--names"),
        (&["books/spacex", "--check", "--list"], "Use only one of"),
        (&["books/spacex", "--check", "--port", "5200"], "--port"),
        (&["books/spacex", "--json"], "--json requires"),
        (
            &["books/spacex", "--value", "dcf/wacc", "beta"],
            "requires 3 value(s)",
        ),
        (&["books/spacex", "--export"], "requires 1 value(s)"),
        (&["books/spacex", "--export", "spacex.csv"], ".html"),
        (&["books/spacex", "--export", "spacex"], ".html"),
        (
            &["books/spacex", "--export", "spacex.html", "--json"],
            "--json requires",
        ),
        (
            &["books/spacex", "--export", "spacex.html", "--check"],
            "Use only one of",
        ),
        (
            &["books/spacex", "--export", "spacex.html", "--port", "5200"],
            "--port",
        ),
        (&["books/spacex", "--url", "--json"], "--json requires"),
        (&["books/spacex", "--url", "--port", "5200"], "--port"),
        (&["books/spacex", "--url", "--check"], "Use only one of"),
        (
            &["books/spacex", "--at", "HEAD", "--url"],
            "--at reads a book",
        ),
        (&["--docs", "unknown"], "Unknown documentation topic"),
        (&["--docs", "format"], "Unknown documentation topic"),
        (&["--docs", "running"], "Unknown documentation topic"),
        (&["books/spacex", "--docs"], "--docs cannot be combined"),
        (&["--docs", "--check"], "--docs cannot be combined"),
        (&["--docs", "--json"], "--json requires"),
        (
            &["books/spacex", "--bogus", "--help"],
            "Unknown option '--bogus'",
        ),
    ];

    let root = repo_root();
    for (args, expected) in cases {
        let (code, stdout, stderr) = run_cli(&root, args);
        assert_eq!(
            code, 1,
            "expected exit 1 for {args:?}, got stdout={stdout:?}"
        );
        assert!(
            stdout.is_empty(),
            "expected empty stdout for {args:?}, got {stdout:?}"
        );
        assert!(
            stderr.contains(expected) && stderr.contains("Run 'libreta --help' for usage."),
            "unexpected stderr for {args:?}: {stderr:?}"
        );
    }
}

#[test]
fn help_and_version_short_circuit_post_loop_checks() {
    let root = repo_root();

    let (code, stdout, stderr) = run_cli(&root, &["books/spacex", "--json", "--help"]);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(stdout.starts_with("usage:\n"));

    let (code_h, stdout_h, _) = run_cli(&root, &["-h"]);
    assert_eq!(code_h, 0);
    assert_eq!(stdout, stdout_h);

    let (code_v, stdout_v, stderr_v) = run_cli(&root, &["-v"]);
    assert_eq!(code_v, 0);
    assert!(stderr_v.is_empty());
    assert!(
        stdout_v.trim().starts_with("1.0.0+"),
        "unexpected version {stdout_v:?}"
    );

    let (code_ver, stdout_ver, _) = run_cli(&root, &["books/spacex", "--json", "--version"]);
    assert_eq!(code_ver, 0);
    assert_eq!(stdout_v, stdout_ver);
}

#[test]
fn docs_prints_index_and_every_topic() {
    let root = repo_root();
    let (code, index, stderr) = run_cli(&root, &["--docs"]);
    assert_eq!(code, 0);
    assert!(stderr.is_empty());
    assert!(index.contains("# Libreta documentation"));

    let topics = [
        ("facts", "# Facts", "## The two sign conventions"),
        ("formulas", "# Formulas", "## Cell resolution order"),
        ("views", "# Views", "## Cross-book comparison views"),
        ("checks", "# Checks", "## Running `--check`"),
        ("formats", "# Formats", "## Built-in units"),
        (
            "composition",
            "# Book Layout & Composition",
            "## Wildcard `books::`",
        ),
        (
            "sensitivities",
            "# Sensitivities",
            "## `sensitivities.yaml`",
        ),
        (
            "regions",
            "# Source Images & Regions",
            "## Recording regions (`--set-regions`)",
        ),
        (
            "cli",
            "# CLI & Headless Commands",
            "## `--json` payload summary",
        ),
        ("export", "# Export", "## Excel workbook (`.xlsx`)"),
    ];

    let listed: Vec<&str> = index
        .lines()
        .filter_map(|line| line.strip_prefix("- `")?.split('`').next())
        .collect();
    let expected_names: Vec<&str> = topics.iter().map(|(name, _, _)| *name).collect();
    assert_eq!(listed, expected_names);

    for (topic, heading, section) in topics {
        let (tcode, out, terr) = run_cli(&root, &["--docs", topic]);
        assert_eq!(tcode, 0, "--docs {topic} failed: {terr}");
        assert!(out.contains(heading), "{topic} missing {heading}");
        assert!(out.contains(section), "{topic} missing {section}");
    }
}

#[test]
fn book_discovery_finds_within_three_levels_and_cli_reports_zero_or_multiple() {
    let cases: &[(&[&str], &[&str])] = &[
        (&["books/spacex"], &["books/spacex"]),
        (&[""], &[""]),
        (
            &["books/spacex", "books/spacex/historical"],
            &["books/spacex"],
        ),
        (
            &["books/spacex", "books/acme"],
            &["books/acme", "books/spacex"],
        ),
        (&["one/two/three"], &["one/two/three"]),
        (&["one/two/three/four"], &[]),
        (&["bin/spacex", "obj/spacex", ".git/spacex"], &[]),
    ];

    for (books, expected) in cases {
        let folder = TempFolder::new();
        for b in *books {
            let rel = if b.is_empty() {
                "book.yaml".to_string()
            } else {
                format!("{b}/book.yaml")
            };
            folder.write(&rel, "name: Book\nshort_name: Book\nnavigation: []\n");
        }
        let found = BookDiscovery::find(&folder.root);
        let exp_paths: Vec<PathBuf> = expected
            .iter()
            .map(|b| {
                if b.is_empty() {
                    folder.root.clone()
                } else {
                    folder.path_to(b)
                }
            })
            .collect();
        assert_eq!(found, exp_paths, "for books {books:?}");
    }

    // Skips symlinks
    let sym_folder = TempFolder::new();
    sym_folder.write(
        "target_dir/book.yaml",
        "name: Target\nshort_name: T\nnavigation: []\n",
    );
    symlink(
        sym_folder.path_to("target_dir"),
        sym_folder.path_to("linked"),
    )
    .unwrap();
    assert_eq!(
        BookDiscovery::find(&sym_folder.root),
        vec![sym_folder.path_to("target_dir")]
    );

    // CLI with 0 books
    let empty = TempFolder::new();
    let (code0, _, err0) = run_cli(&empty.root, &["--list"]);
    assert_eq!(code0, 1);
    assert!(err0.contains("no book found under"));

    // CLI with >1 books
    let multi = TempFolder::new();
    multi.write(
        "books/alpha/book.yaml",
        "name: A\nshort_name: A\nnavigation: []\n",
    );
    multi.write(
        "books/beta/book.yaml",
        "name: B\nshort_name: B\nnavigation: []\n",
    );
    let (code2, _, err2) = run_cli(&multi.root, &["--list"]);
    assert_eq!(code2, 1);
    assert!(err2.contains("several books under"));
    assert!(err2.contains("books/alpha") && err2.contains("books/beta"));

    // Explicit missing book.yaml
    let missing_dir = empty.path_to("nope");
    let (codem, _, errm) = run_cli(&empty.root, &[missing_dir.to_str().unwrap(), "--list"]);
    assert_eq!(codem, 1);
    assert!(errm.contains("book root does not contain book.yaml:"));
}

#[test]
fn check_rejects_broken_formula_graphs_and_invalid_units() {
    let broken_cases: &[(&str, &str, &str, &str)] = &[
        (
            "formulas:\n  result:\n    formula: result + 1\n",
            "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
            "Circular reference",
            "v.result[2024]",
        ),
        (
            "formulas:\n  result:\n    formula: intermediate + 1\n  intermediate:\n    formula: typo + 1\n",
            "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
            "typo",
            "v.result[2024]",
        ),
        (
            "formulas:\n  result:\n    formula: 1\ncolumn_formulas:\n  ratio:\n    formula: typo + 1\n",
            "title: Review\ncolumns: [2024, ratio]\nrows:\n  - line: result\n",
            "typo",
            "v.result[v.ratio]",
        ),
        (
            "formulas:\n  result:\n    formula: 1\ncell_overrides:\n  result:\n    2025:\n      formula: typo + 1\n",
            "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
            "typo",
            "v.result[2025]",
        ),
        (
            "formulas:\n  result:\n    formula: if(1, 7, broken)\n  broken:\n    formula: sum(result[\"missing\":\"2025\"])\n",
            "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n  - line: broken\n",
            "unknown column",
            "v.broken[2024]",
        ),
    ];

    for (formulas, view, defect, coord) in broken_cases {
        let folder = TempFolder::new();
        write_check_book(&folder, formulas, view, None, None);
        let (code, stdout, stderr) =
            run_cli(&folder.root, &[folder.root.to_str().unwrap(), "--check"]);
        assert_eq!(code, 1, "stderr={stderr}");
        assert!(stdout.contains(defect), "stdout={stdout}");
        assert!(stdout.contains(coord), "stdout={stdout}");
    }

    // Check JSON reports presented defect
    let f_json = TempFolder::new();
    write_check_book(
        &f_json,
        "formulas:\n  result:\n    formula: typo + 1\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        None,
        None,
    );
    let (code, stdout, _) = run_cli(
        &f_json.root,
        &[f_json.root.to_str().unwrap(), "--check", "--json"],
    );
    assert_eq!(code, 1);
    assert!(stdout.contains("\"ok\":false"));
    assert!(stdout.contains("typo"));
    assert!(stdout.contains("v.result[2024]"));

    // Rejects units with no format
    let f_unit = TempFolder::new();
    write_check_book(
        &f_unit,
        "formulas:\n  result:\n    formula: 1\n    units: percnt\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        None,
        None,
    );
    let (code_u, stdout_u, _) = run_cli(&f_unit.root, &[f_unit.root.to_str().unwrap(), "--check"]);
    assert_eq!(code_u, 1);
    assert!(stdout_u.contains("percnt"));
}

#[test]
fn check_allows_missing_data_and_unused_branches_and_explicit_check_fails_when_selected() {
    let f = TempFolder::new();
    write_check_book(
        &f,
        "formulas:\n  from_empty:\n    formula: input\n  first_prior:\n    formula: prior(input)\n  blanked:\n    formula: input\n  counterpart:\n    formula: missing.self\n  selected:\n    formula: if(1, 7, broken)\n  broken:\n    formula: sum(selected[\"missing\":\"2025\"])\ncell_overrides:\n  blanked:\n    2024:\n      blank: true\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: from_empty\n  - line: first_prior\n  - line: blanked\n  - line: counterpart\n  - line: selected\n",
        Some("line_item,2024,2025\ninput,,2\n"),
        None,
    );
    let (code, stdout, stderr) = run_cli(&f.root, &[f.root.to_str().unwrap(), "--check"]);
    assert_eq!(code, 0, "stderr={stderr} stdout={stdout}");
    assert!(stdout.contains("0 views in error"));

    let f2 = TempFolder::new();
    write_check_book(
        &f2,
        "formulas:\n  result:\n    formula: if(1, 7, broken)\n  broken:\n    formula: sum(result[\"missing\":\"2025\"])\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        None,
        Some("checks:\n  broken:\n    formula: broken\n    expect: 0\n"),
    );
    let (code2, stdout2, _) = run_cli(&f2.root, &[f2.root.to_str().unwrap(), "--check"]);
    assert_eq!(code2, 1);
    assert!(stdout2.contains("unknown column"));
}

#[test]
fn check_repeated_lines_and_unboxed_facts_and_verbose_behavior() {
    // Pinned warning vs flat vs override
    let f = TempFolder::new();
    write_check_book(
        &f,
        "formulas:\n  result:\n    formula: input[\"2025\"] / input[\"2024\"] - 1\n  growth:\n    formula: input / prior(input) - 1\n  total:\n    formula: sum(input[\"2024\":\"2025\"])\n  flat_line:\n    formula: input[\"2024\"]\n    flat: true\n  picked:\n    formula: input[\"2024\"]\n  partly:\n    formula: input[\"2024\"]\ncell_overrides:\n  picked:\n    2025:\n      formula: input[\"2025\"]\n    2026:\n      blank: true\n  partly:\n    2026:\n      blank: true\n",
        "title: Review\ncolumns: [2024, 2025, 2026]\nrows:\n  - line: result\n  - line: growth\n  - line: total\n  - line: flat_line\n  - line: picked\n  - line: partly\n",
        Some("line_item,2024,2025,2026\ninput,1,2,3\n"),
        None,
    );
    let (code, stdout, _) = run_cli(&f.root, &[f.root.to_str().unwrap(), "--check"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("repeated line: v.result, the same in every column"));
    assert!(stdout.contains("repeated line: v.total, the same in every column"));
    assert!(stdout.contains("repeated line: v.partly, the same in every column"));
    assert!(!stdout.contains("repeated line: v.growth"));
    assert!(!stdout.contains("repeated line: v.flat_line"));
    assert!(!stdout.contains("repeated line: v.picked"));
    assert!(stdout.contains("3 repeated lines"));

    // Unboxed facts summary (+3 more)
    let u = TempFolder::new();
    write_check_book(
        &u,
        "formulas:\n  result:\n    formula: input\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        Some("line_item,2024,2025\ninput,1,2\nother,3,4\nthird,5,6\nfourth,7,8\n"),
        None,
    );
    u.write("v/facts/inputs.yaml", "source:\n  image: inputs.png\n");
    u.write_bytes("v/facts/inputs.png", &[1, 2, 3]);
    let (ucode, uout, _) = run_cli(&u.root, &[u.root.to_str().unwrap(), "--check"]);
    let (ujcode, ujson, _) = run_cli(&u.root, &[u.root.to_str().unwrap(), "--check", "--json"]);
    assert_eq!(ucode, 0);
    assert_eq!(ujcode, 0);
    assert!(uout.contains("unboxed: v/facts/inputs.yaml fourth[2024], fourth[2025], input[2024], input[2025], other[2024] (+3 more)"));
    assert!(uout.contains(", 8 unboxed facts"));
    assert!(ujson.contains("\"line\":\"third\""));

    // Verbose vs quiet checks
    let c = TempFolder::new();
    write_check_book(
        &c,
        "formulas:\n  result:\n    formula: 1\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        None,
        Some("checks:\n  result:\n    formula: result\n    expect: 1\n"),
    );
    let (_, qjson, _) = run_cli(&c.root, &[c.root.to_str().unwrap(), "--check", "--json"]);
    let (_, vplain, _) = run_cli(&c.root, &[c.root.to_str().unwrap(), "--check", "--verbose"]);
    let (_, vjson, _) = run_cli(
        &c.root,
        &[c.root.to_str().unwrap(), "--check", "--verbose", "--json"],
    );
    assert_eq!(qjson.trim_end().matches('\n').count(), 0);
    let qv: Value = serde_json::from_str(&qjson).unwrap();
    assert_eq!(qv["views"].as_array().unwrap().len(), 0);
    assert!(vplain.contains("v  1 passed"));
    let vv: Value = serde_json::from_str(&vjson).unwrap();
    let check = &vv["views"][0]["checks"][0];
    assert_eq!(check["passed"], true);
    assert!(check.get("expression").is_none());
}

#[test]
fn view_markdown_json_contra_and_unknown_view_suggestions() {
    let f = TempFolder::new();
    write_review_book(&f);
    let root = f.root.to_str().unwrap();

    // Unknown view suggestions
    let (c1, _, e1) = run_cli(&f.root, &[root, "--view", "cost_review"]);
    assert_eq!(c1, 1);
    assert_eq!(
        e1.trim(),
        "Unknown view 'cost_review'. Did you mean: cost-review? Run with --list to list all views."
    );
    let (c2, _, e2) = run_cli(&f.root, &[root, "--view", "nowhere"]);
    assert_eq!(c2, 1);
    assert_eq!(
        e2.trim(),
        "Unknown view 'nowhere'. Run with --list to list all views."
    );

    // View JSON strips expression spans & leaves punctuation unescaped
    let (cv, vjson, _) = run_cli(&f.root, &[root, "--view", "cost-review", "--json"]);
    assert_eq!(cv, 0);
    assert!(!vjson.contains("\\u00"));
    assert!(vjson.contains("Growth YoY's"));
    let vv: Value = serde_json::from_str(&vjson).unwrap();
    assert!(vv["checks"][0].get("expression").is_none());

    // Markdown drops all-empty columns & shortens scope
    let m = TempFolder::new();
    write_check_book(
        &m,
        "formulas:\n  result:\n    formula: input\n",
        "title: Summary\ncolumns: [2024, 2025, 2026]\nrows:\n  - line: input\n  - line: result\n",
        Some("line_item,2024,2025,2026\ninput,10,20,\n"),
        None,
    );
    let (cm, md, _) = run_cli(&m.root, &[m.root.to_str().unwrap(), "--view", "v"]);
    assert_eq!(cm, 0);
    assert!(md.contains("Scope: v\n"));
    assert!(md.contains("| Row | Label | 2024 | 2025 |"));
    assert!(!md.contains("| 2026 |"));
    assert!(md.contains("| input | Input | 10.00 | 20.00 |"));
    assert!(!md.contains("| v.input |"));

    // Contra keeps exact in natural direction
    let con = TempFolder::new();
    write_check_book(
        &con,
        "formulas:\n  result:\n    formula: 7\n    units: millions\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n    sign: contra\n",
        None,
        None,
    );
    let (cc, cjson, _) = run_cli(
        &con.root,
        &[con.root.to_str().unwrap(), "--view", "v", "--json"],
    );
    assert_eq!(cc, 0);
    let cv: Value = serde_json::from_str(&cjson).unwrap();
    assert_eq!(cv["rows"][0]["exact"], serde_json::json!(["7", "7"]));
    assert_eq!(
        cv["rows"][0]["display"],
        serde_json::json!(["(7.00)", "(7.00)"])
    );
    assert_eq!(cv["rows"][0]["contra"], serde_json::json!([true, true]));
    assert!(cv["rows"][0].get("cells").is_none());
}

#[test]
fn value_resolved_unresolved_deep_and_errors() {
    let f = TempFolder::new();
    write_review_book(&f);
    let root = f.root.to_str().unwrap();

    // Resolved JSON with inputs & dependents
    let (c, out, err) = run_cli(
        &f.root,
        &[root, "--value", "cost-review", "change", "2025", "--json"],
    );
    assert_eq!(c, 0, "err={err}");
    assert!(!out.contains("null"));
    assert!(!out.contains("\\u00"));
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["value"], "0");
    assert_eq!(v["calculation"], "3 − 3");
    assert_eq!(v["dependents"][0]["column"], "cost_review.growth");

    // Unresolved JSON prints to stdout and exits 1; plain prints to stderr and exits 1
    let (cu, uout, uerr) = run_cli(
        &f.root,
        &[root, "--value", "cost-review", "change", "2024", "--json"],
    );
    assert_eq!(cu, 1);
    assert!(uerr.is_empty());
    let uv: Value = serde_json::from_str(&uout).unwrap();
    assert_eq!(uv["unresolved"], true);
    assert!(uv.get("value").is_none());
    assert_eq!(uv["calculation"], "3 − ?");
    assert_eq!(uv["inputs"][1]["missing"], "no period before 2024");

    let (cup, uoutp, uerrp) = run_cli(&f.root, &[root, "--value", "cost-review", "change", "2024"]);
    assert_eq!(cup, 1);
    assert!(uoutp.is_empty());
    assert_eq!(uerrp.trim(), "Value 'change[2024]' is unresolved.");

    // Unpresented column & unknown line errors
    let (cb, _, eb) = run_cli(
        &f.root,
        &[root, "--value", "cost-review", "result", "Growth YoY"],
    );
    assert_eq!(cb, 1);
    assert_eq!(
        eb.trim(),
        "'result[Growth YoY]' is not presented by view 'cost-review'. Columns for this line: 2024, 2025, growth"
    );
    let (cl, _, el) = run_cli(
        &f.root,
        &[root, "--value", "cost-review", "missing", "2024"],
    );
    assert_eq!(cl, 1);
    assert_eq!(el.trim(), "Unknown line 'missing' in view 'cost-review'.");

    // Deep 40-step calculation
    let deep = TempFolder::new();
    let mut formulas = String::from("formulas:\n");
    for idx in 0..40 {
        let name = if idx == 0 {
            "result".to_string()
        } else {
            format!("step_{idx}")
        };
        formulas.push_str(&format!("  {name}:\n    formula: step_{} + 1\n", idx + 1));
    }
    formulas.push_str("  step_40:\n    formula: 1\n");
    write_check_book(
        &deep,
        &formulas,
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        None,
        None,
    );
    let (cd, dout, _) = run_cli(
        &deep.root,
        &[
            deep.root.to_str().unwrap(),
            "--value",
            "v",
            "result",
            "2024",
            "--json",
        ],
    );
    assert_eq!(cd, 0);
    assert!(dout.contains("\"value\":\"41\""));
}

#[test]
fn lines_wildcards_dedup_names_and_error_routing() {
    let f = TempFolder::new();
    write_lines_book(&f);
    let root = f.root.to_str().unwrap();

    // No names -> sorted ordinal
    let (c_all, all_out, _) = run_cli(&f.root, &[root, "--lines", "--json"]);
    assert_eq!(c_all, 0);
    let all_v: Value = serde_json::from_str(&all_out).unwrap();
    let names: Vec<&str> = all_v
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec![
            "historical.segments.change",
            "historical.segments.connectivity",
            "historical.segments.cost",
            "historical.segments.space",
            "historical.segments.total",
        ]
    );

    // Wildcard + dedup + slash/hyphen spelling
    let (c_w, w_out, _) = run_cli(
        &f.root,
        &[
            root,
            "--lines",
            "historical/segments/cost",
            "historical.segments.co*",
            "historical.segments.cost",
        ],
    );
    assert_eq!(c_w, 0);
    assert_eq!(
        w_out,
        "historical.segments.cost  2024 4.0, 2025 5.0\nhistorical.segments.connectivity  2024 7.3, 2025 11.5\n"
    );

    // Unknown line without --names -> inline stdout, exit 1
    let (c_u, u_out, u_err) = run_cli(
        &f.root,
        &[
            root,
            "--lines",
            "historical.segments.missing",
            "historical.segments.total",
        ],
    );
    assert_eq!(c_u, 1);
    assert!(u_err.is_empty());
    assert_eq!(
        u_out,
        "historical.segments.missing  error: Unknown line 'historical.segments.missing'.\nhistorical.segments.total  2024 9.3, 2025 14.5\n"
    );

    // Unmatched wildcard without --names -> inline stdout, exit 1
    let (c_mw, mw_out, mw_err) = run_cli(&f.root, &[root, "--lines", "missing.*"]);
    assert_eq!(c_mw, 1);
    assert!(mw_err.is_empty());
    assert_eq!(mw_out, "missing.*  error: No lines matching 'missing.*'.\n");

    // With --names -> errors go to stderr, valid names go to stdout, exit 1
    let (c_nm, nm_out, nm_err) = run_cli(
        &f.root,
        &[
            root,
            "--lines",
            "historical.segments.missing",
            "historical.segments.c*",
            "--names",
            "--json",
        ],
    );
    assert_eq!(c_nm, 1);
    assert_eq!(nm_err.trim(), "Unknown line 'historical.segments.missing'.");
    assert_eq!(
        nm_out.trim(),
        r#"["historical.segments.change","historical.segments.connectivity","historical.segments.cost"]"#
    );
}

#[test]
fn real_world_edge_cases_match_csharp_oracle() {
    if !oracle_bin().exists() {
        return;
    }

    // 1. formats.yaml above book root stopping at .git + unquoted leading-zero cik + formula-only folder + .NET "R" edge values
    let ws = TempFolder::new();
    ws.mkdir(".git");
    ws.write("formats.yaml", "formats:\n  millions:\n    decimals: 1\n");
    ws.write(
        "book/book.yaml",
        "name: Edge\nshort_name: EDGE\nidentifiers:\n  cik: 0000946581\nnavigation:\n  - Head:\n      - view_a\n",
    );
    ws.write(
        "book/view_a/facts/a.csv",
        "line_item,2024,2025\nzero_neg,0,0.00001\nbig,0.0001,10000000000000000\nhuge,100000000000000000,123\n",
    );
    ws.write(
        "book/view_a/facts/a.yaml",
        "table:\n  title: A\ndefaults:\n  units: millions\nline_items:\n  zero_neg:\n    printed: negated\n",
    );
    ws.write("book/view_a/view.yaml", "title: View A\ncolumns: [2024, 2025]\nrows:\n  - line: zero_neg\n  - line: big\n  - line: huge\n");
    // Formula-only folder without view.yaml, carrying checks and lines
    ws.write(
        "book/orphan/formulas.yaml",
        "formulas:\n  derived:\n    formula: view_a.big[\"2024\"] * 2\n",
    );
    ws.write(
        "book/orphan/checks.yaml",
        "checks:\n  ok_check:\n    formula: derived - 0.0002\n",
    );

    let book_path = ws.path_to("book");
    let book_arg = book_path.to_str().unwrap();

    for args in [
        vec![book_arg, "--list", "--json"],
        vec![book_arg, "--view", "view_a", "--json"],
        vec![book_arg, "--lines", "--json"],
        vec![book_arg, "--check", "--verbose", "--json"],
    ] {
        let (rc_r, out_r, err_r) = run_cli(&ws.root, &args);
        let (rc_c, out_c, err_c) = run_oracle(&ws.root, &args);
        assert_eq!(
            rc_r, rc_c,
            "exit mismatch for {args:?}: r_err={err_r} c_err={err_c}"
        );
        assert_eq!(out_r, out_c, "stdout mismatch for {args:?}");
        assert_eq!(err_r, err_c, "stderr mismatch for {args:?}");
    }

    // 2. Headings + child books (books:: wildcard + comparison view) match C# oracle
    let comp = TempFolder::new();
    comp.write(
        "book.yaml",
        "name: Comps\nshort_name: CMPS\nnavigation:\n  - Section:\n      - comps\n      - book: alpha\n      - book: beta\nbooks:\n  - id: alpha\n    path: children/alpha\n  - id: beta\n    path: children/beta\n",
    );
    for (id, val) in [("alpha", "100"), ("beta", "300")] {
        comp.write(
            &format!("children/{id}/book.yaml"),
            &format!("name: {id}\nshort_name: {id}\nnavigation: [m]\n"),
        );
        comp.write(
            &format!("children/{id}/m/facts/f.csv"),
            &format!("line_item,2025\nrev,{val}\n"),
        );
        comp.write(
            &format!("children/{id}/m/view.yaml"),
            "title: Metrics\ncolumns: [2025]\nrows:\n  - line: rev\n",
        );
    }
    comp.write(
        "comps/formulas.yaml",
        "formulas:\n  total_rev:\n    formula: sum(books::m.rev)\n",
    );
    comp.write(
        "comps/view.yaml",
        "title: Comps\nrows:\n  - book: alpha\n  - book: beta\n  - space: compact\n  - line: total_rev\n    column: \"2025\"\ncolumns:\n  - line: m.rev\n    column: \"2025\"\n    label: Rev\n",
    );

    let comp_arg = comp.root.to_str().unwrap();
    for args in [
        vec![comp_arg, "--list", "--json"],
        vec![comp_arg, "--view", "comps", "--json"],
        vec![comp_arg, "--check", "--json"],
    ] {
        let (rc_r, out_r, err_r) = run_cli(&comp.root, &args);
        let (rc_c, out_c, err_c) = run_oracle(&comp.root, &args);
        assert_eq!(
            rc_r, rc_c,
            "exit mismatch for {args:?}: r_err={err_r} c_err={err_c}"
        );
        assert_eq!(out_r, out_c, "stdout mismatch for {args:?}");
        assert_eq!(err_r, err_c, "stderr mismatch for {args:?}");
    }
}
