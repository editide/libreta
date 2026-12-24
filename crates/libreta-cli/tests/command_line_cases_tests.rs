use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use libreta_core::docs::{self, DocumentationTopic};
use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempFolder {
    root: PathBuf,
}

impl TempFolder {
    fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir()
            .join("libreta-cli-cases-tests")
            .join(format!("{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out: Output = Command::new(env!("CARGO_BIN_EXE_libreta"))
            .arg(&self.root)
            .args(args)
            .current_dir(&self.root)
            .output()
            .expect("failed to execute libreta binary");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn check_book(formulas: &str, view: &str) -> TempFolder {
    let folder = TempFolder::new();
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
    folder
}

fn write_inputs(folder: &TempFolder, csv: &str) {
    folder.write("v/facts/inputs.csv", csv);
    folder.write(
        "v/facts/inputs.yaml",
        "table:\n  title: Inputs\ndefaults:\n  units: millions\nline_items:\n  input:\n    label: Input\n",
    );
}

fn explicit_check_book() -> TempFolder {
    let folder = check_book(
        "formulas:\n  result:\n    formula: 1\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
    );
    folder.write(
        "v/checks.yaml",
        "checks:\n  result:\n    formula: result\n    expect: 1\n",
    );
    folder
}

fn review_book() -> TempFolder {
    let folder = TempFolder::new();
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
    folder
}

fn lines_book() -> TempFolder {
    let folder = TempFolder::new();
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
    folder
}

#[test]
fn docs_index_lists_every_registered_topic_and_nothing_else() {
    let listed: Vec<&str> = docs::content(DocumentationTopic::Index)
        .lines()
        .filter_map(|line| line.strip_prefix("- `")?.split_once('`'))
        .map(|(name, _)| name)
        .collect();
    let registered: Vec<&str> = docs::TOPICS.iter().map(|(_, name)| *name).collect();

    assert_eq!(listed, registered);
}

#[test]
fn check_counts_a_single_repeated_line_in_the_singular() {
    let folder = check_book(
        "formulas:\n  picked:\n    formula: input[\"2024\"]\n  partly:\n    formula: input[\"2024\"]\n\ncell_overrides:\n  picked:\n    2025:\n      formula: input[\"2025\"]\n    2026:\n      blank: true\n  partly:\n    2026:\n      blank: true\n",
        "title: Review\ncolumns: [2024, 2025, 2026]\nrows:\n  - line: picked\n  - line: partly\n",
    );
    write_inputs(&folder, "line_item,2024,2025,2026\ninput,1,2,3\n");

    let (code, stdout, stderr) = folder.run(&["--check"]);

    assert_eq!(code, 0, "stderr={stderr}");
    assert!(
        !stdout.contains("repeated line: v.picked"),
        "stdout={stdout}"
    );
    assert!(
        stdout.contains("repeated line: v.partly, the same in every column"),
        "stdout={stdout}"
    );
    assert!(stdout.contains("1 repeated line"), "stdout={stdout}");
    assert!(!stdout.contains("repeated lines"), "stdout={stdout}");
}

#[test]
fn check_never_mentions_repeated_lines_when_the_only_pinned_formula_is_flat() {
    let folder = check_book(
        "formulas:\n  level:\n    formula: input[\"2024\"]\n    flat: true\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: level\n",
    );
    write_inputs(&folder, "line_item,2024,2025\ninput,1,2\n");

    let (code, stdout, stderr) = folder.run(&["--check"]);

    assert_eq!(code, 0, "stderr={stderr}");
    assert!(!stdout.contains("repeated line"), "stdout={stdout}");
}

#[test]
fn check_runs_each_explicit_check_once() {
    let folder = explicit_check_book();

    let (code, stdout, stderr) = folder.run(&["--check"]);

    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(
        stdout,
        "1 checks in 1 views: 1 passed, 0 failed, 0 views in error, 0 missing lines\n"
    );
}

#[test]
fn check_verbose_lists_the_one_passing_view_and_check() {
    let folder = explicit_check_book();

    let (quiet_code, quiet, _) = folder.run(&["--check", "--json"]);
    let (plain_code, plain, _) = folder.run(&["--check", "--verbose"]);
    let (json_code, json, _) = folder.run(&["--check", "--verbose", "--json"]);

    assert_eq!(quiet_code, 0);
    assert!(!quiet.trim_end().contains('\n'));
    let quiet: Value = serde_json::from_str(&quiet).unwrap();
    assert_eq!(quiet["views"], serde_json::json!([]));

    assert_eq!(plain_code, 0);
    assert!(plain.contains("v  1 passed"), "stdout={plain}");

    assert_eq!(json_code, 0);
    let verbose: Value = serde_json::from_str(&json).unwrap();
    let views = verbose["views"].as_array().unwrap();
    assert_eq!(views.len(), 1);
    let checks = views[0]["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["passed"], true);
    assert!(checks[0].get("expression").is_none());
}

#[test]
fn view_json_keeps_its_check_without_expression_spans() {
    let folder = review_book();

    let (code, stdout, stderr) = folder.run(&["--view", "cost-review", "--json"]);

    assert_eq!(code, 0, "stderr={stderr}");
    let view: Value = serde_json::from_str(&stdout).unwrap();
    let checks = view["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].get("expression").is_none());
}

#[test]
fn value_json_names_the_line_of_a_missing_prior_period_without_a_column() {
    let folder = review_book();

    let (code, stdout, stderr) =
        folder.run(&["--value", "cost-review", "change", "2024", "--json"]);

    assert_eq!(code, 1, "stderr={stderr}");
    let cell: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(cell["unresolved"], true);
    assert!(cell.get("value").is_none());
    assert_eq!(cell["calculation"], "3 − ?");
    let prior = &cell["inputs"][1];
    assert_eq!(prior["line"], "cost_review.result");
    assert!(prior.get("column").is_none());
    assert_eq!(prior["missing"], "no period before 2024");
}

#[test]
fn lines_print_in_request_order_with_a_trailing_unknown_name() {
    let folder = lines_book();

    let (code, stdout, _) = folder.run(&[
        "--lines",
        "historical.segments.total",
        "historical.segments.missing",
    ]);

    assert_eq!(code, 1);
    assert_eq!(
        stdout,
        "historical.segments.total  2024 9.3, 2025 14.5\nhistorical.segments.missing  error: Unknown line 'historical.segments.missing'.\n"
    );
}

#[test]
fn lines_names_list_a_line_once_however_it_is_spelled() {
    let folder = lines_book();

    let (code, stdout, stderr) = folder.run(&[
        "--lines",
        "historical/segments/cost",
        "historical.segments.co*",
        "historical.segments.cost",
        "--names",
    ]);

    assert_eq!(code, 0, "stderr={stderr}");
    assert_eq!(
        stdout,
        "historical.segments.cost\nhistorical.segments.connectivity\n"
    );
}

fn comparison_book(columns: &str, orientation: &str) -> TempFolder {
    let folder = TempFolder::new();
    folder.write(
        "book.yaml",
        "name: Comparison book\nshort_name: COMPS\nnavigation:\n  - comps\n  - book: alpha\n  - book: beta\nbooks:\n  - id: alpha\n    path: children/alpha\n  - id: beta\n    path: children/beta\n",
    );
    folder.write("formats.yaml", "formats:\n  millions: {}\n");
    for (id, short_name, prior, current) in
        [("alpha", "ALPHA", 90, 100), ("beta", "BETA", 250, 300)]
    {
        let child = format!("children/{id}");
        folder.write(
            &format!("{child}/book.yaml"),
            &format!("name: {id}\nshort_name: {short_name}\nnavigation: [metrics]\n"),
        );
        folder.write(
            &format!("{child}/metrics/facts/figures.csv"),
            &format!("line_item,2024,2025\nrevenue,{prior},{current}\n"),
        );
        folder.write(
            &format!("{child}/metrics/facts/figures.yaml"),
            "table:\n  title: Figures\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
        );
        folder.write(
            &format!("{child}/metrics/formulas.yaml"),
            "formulas:\n  doubled:\n    formula: revenue * 2\ncolumn_formulas:\n  double:\n    label: Double\n    formula: self[\"2025\"]\n",
        );
        folder.write(
            &format!("{child}/metrics/view.yaml"),
            "title: Metrics\ncolumns: [2024, 2025]\nrows:\n  - line: revenue\n  - line: doubled\n",
        );
    }
    folder.write(
        "comps/view.yaml",
        &format!(
            "title: Comparison\n{orientation}rows:\n  - book: alpha\n    label: Alpha\n  - book: beta\ncolumns:\n{columns}"
        ),
    );
    folder
}

const REVENUE_AND_DOUBLED: &str = "  - line: metrics.revenue\n    column: \"2025\"\n    label: Revenue\n  - line: metrics.doubled\n    column: double\n    label: Doubled\n";

#[test]
fn a_short_column_name_resolves_in_the_book_of_the_selected_line() {
    let folder = comparison_book(REVENUE_AND_DOUBLED, "");
    for (line, column, expected) in [
        ("alpha::metrics.doubled", "double", "200"),
        ("alpha::metrics.doubled", "alpha::metrics.double", "200"),
        ("beta::metrics.doubled", "double", "600"),
    ] {
        let (code, stdout, stderr) = folder.run(&["--value", "comps", line, column]);
        assert_eq!(code, 0, "{stderr}");
        assert_eq!(stdout.trim(), expected, "{line} {column}");
    }
}

#[test]
fn a_transposed_comparison_prints_as_displayed_and_keeps_its_addresses() {
    let folder = comparison_book(REVENUE_AND_DOUBLED, "transpose: true\n");
    let (code, stdout, stderr) = folder.run(&["--value", "comps", "beta::metrics.revenue", "2025"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout.trim(), "300");

    let (code, stdout, stderr) = folder.run(&["--view", "comps"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("| Alpha | BETA |"), "{stdout}");
    assert!(stdout.contains("| 100 | 300 |"), "{stdout}");
}

#[test]
fn a_value_carries_the_formulas_its_references_name() {
    let folder = comparison_book("  - line: metrics.doubled\n    column: double\n", "");
    let (code, stdout, stderr) = folder.run(&[
        "--value",
        "comps",
        "alpha::metrics.doubled",
        "double",
        "--json",
    ]);
    assert_eq!(code, 0, "{stderr}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["inputs"][0]["formula"], "revenue * 2");
}

#[test]
fn check_validates_every_coordinate_a_comparison_displays() {
    let folder = comparison_book("  - line: metrics.nowhere\n    column: \"2025\"\n", "");
    let (code, stdout, _) = folder.run(&["--check"]);
    assert_eq!(code, 1);
    for book in ["alpha", "beta"] {
        assert!(
            stdout.contains(&format!("missing line: {book}::metrics.nowhere")),
            "{stdout}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_fact_table_is_found_when_the_book_is_given_through_a_symlink() {
    let folder = lines_book();
    let link = folder.root.with_extension("link");
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(&folder.root, &link).unwrap();
    folder.write("regions.json", "{\"regions\": {}}");

    let out = Command::new(env!("CARGO_BIN_EXE_libreta"))
        .arg(&link)
        .args([
            "--set-regions",
            "historical/segments/facts/segments.yaml",
            "regions.json",
        ])
        .current_dir(&folder.root)
        .output()
        .unwrap();
    fs::remove_file(&link).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stderr.contains("is not a fact table"), "{stderr}");
}
