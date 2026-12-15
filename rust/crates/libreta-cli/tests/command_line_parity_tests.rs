#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use cli::{CommandLineOptions, HeadlessCommand, ViewQuery};
use libreta_core::docs::DocumentationTopic;
use libreta_core::{Book, CellLink, DiskFiles, Engine, PayloadBuilder, RequestedCell, View};
use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn libreta_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_libreta"))
}

struct TempFolder {
    root: PathBuf,
}

impl TempFolder {
    fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let root = std::env::temp_dir()
            .join("libreta-cli-parity-tests")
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

fn parse_args(args: &[&str]) -> libreta_core::Result<CommandLineOptions> {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();
    CommandLineOptions::parse(&owned)
}

struct ViewFixture {
    folder: TempFolder,
}

impl ViewFixture {
    fn new() -> Self {
        let folder = TempFolder::new();
        folder.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
        Self { folder }
    }

    fn root(&self) -> &Path {
        &self.folder.root
    }

    fn root_str(&self) -> &str {
        self.folder.root.to_str().unwrap()
    }

    fn write(&self, rel: &str, content: &str) {
        self.folder.write(rel, content);
    }

    fn write_statement(&self) {
        self.write(
            "book.yaml",
            "name: Statement book\nshort_name: STMT\nnavigation: [statement]\n",
        );
        self.write(
            "statement/facts/income.csv",
            "line_item,2024,2025\nrevenue,90,120\ncost_of_revenue,-40,-50\n",
        );
        self.write(
            "statement/facts/income.yaml",
            "table:\n  title: Income statement\ndefaults:\n  printed: negated\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    printed: as_is\n  cost_of_revenue:\n    label: Cost of revenue\n    sign: contra\n",
        );
        self.write(
            "statement/formulas.yaml",
            "formulas:\n  gross_profit:\n    formula: revenue - cost_of_revenue\n",
        );
        self.write(
            "statement/view.yaml",
            "title: Statement\ncolumns: [2024, 2025]\nrows:\n  - line: revenue\n  - line: cost_of_revenue\n  - line: gross_profit\n    label: Gross profit\n",
        );
    }

    fn write_child(&self, id: &str, name: &str, short_name: &str, prior: f64, current: f64) {
        self.write(
            &format!("children/{id}/book.yaml"),
            &format!("name: {name}\nshort_name: {short_name}\nnavigation: [metrics]\n"),
        );
        self.write(
            &format!("children/{id}/metrics/facts/figures.csv"),
            &format!("line_item,2024,2025\nrevenue,{prior},{current}\n"),
        );
        self.write(
            &format!("children/{id}/metrics/facts/figures.yaml"),
            "table:\n  title: Figures\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
        );
        self.write(
            &format!("children/{id}/metrics/formulas.yaml"),
            "formulas:\n  doubled:\n    formula: revenue * 2\ncolumn_formulas:\n  double:\n    label: Double\n    formula: self[\"2025\"]\n",
        );
        self.write(
            &format!("children/{id}/metrics/view.yaml"),
            "title: Metrics\ncolumns: [2024, 2025]\nrows:\n  - line: revenue\n  - line: doubled\n    label: Doubled\n",
        );
    }

    fn write_comparison_with_median(&self) {
        self.write(
            "book.yaml",
            "name: Comparison book\nshort_name: COMPS\nnavigation:\n  - comps\n  - book: alpha\n  - book: beta\nbooks:\n  - id: alpha\n    path: children/alpha\n  - id: beta\n    path: children/beta\n",
        );
        self.write_child("alpha", "Alpha book", "ALPHA", 90.0, 100.0);
        self.write_child("beta", "Beta book", "BETA", 250.0, 300.0);
        self.write(
            "comps/median/metrics/formulas.yaml",
            "formulas:\n  revenue:\n    formula: median(alpha::metrics.revenue[\"2025\"], beta::metrics.revenue[\"2025\"])\n  doubled:\n    formula: median(alpha::metrics.doubled[\"double\"], beta::metrics.doubled[\"double\"])\n",
        );
        self.write(
            "comps/view.yaml",
            "title: Comparison\nrows:\n  - book: alpha\n    label: Alpha\n  - book: beta\n  - space: compact\n  - scope: median\ncolumns:\n  - line: metrics.revenue\n    column: \"2025\"\n  - line: metrics.doubled\n    column: double\n",
        );
    }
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
fn command_line_options_parse_all_commands_flags_and_rejections() {
    // ParsesEachHeadlessCommand
    let listed = parse_args(&["books/spacex", "--list"]).unwrap();
    assert_eq!(listed.command, Some(HeadlessCommand::List));
    assert_eq!(listed.query, None);

    let viewed = parse_args(&["books/spacex", "--view", "dcf/wacc", "--json"]).unwrap();
    assert_eq!(viewed.command, Some(HeadlessCommand::View));
    assert_eq!(viewed.query, Some(ViewQuery::view("dcf/wacc")));
    assert!(viewed.json);

    let valued = parse_args(&["books/spacex", "--value", "dcf/wacc", "beta", "2025"]).unwrap();
    assert_eq!(valued.command, Some(HeadlessCommand::Value));
    assert_eq!(
        valued.query,
        Some(ViewQuery::cell("dcf/wacc", "beta", "2025"))
    );

    let check_only = parse_args(&["books/spacex", "--check"]).unwrap();
    assert_eq!(check_only.command, Some(HeadlessCommand::Check));

    // ParsesShowRegionsWithItsTableAndFolder / ParsesSetRegionsWithItsTableAndRegionsFile (M3)
    let show_regions = parse_args(&[
        "books/spacex",
        "--show-regions",
        "facts/10-k.yaml",
        "regions",
    ])
    .unwrap();
    assert_eq!(show_regions.command, Some(HeadlessCommand::ShowRegions));
    assert_eq!(
        show_regions.regions_table.as_deref(),
        Some("facts/10-k.yaml")
    );
    assert_eq!(show_regions.output.as_deref(), Some("regions"));

    let set_regions = parse_args(&[
        "books/spacex",
        "--set-regions",
        "facts/10-k.yaml",
        "regions.json",
    ])
    .unwrap();
    assert_eq!(set_regions.command, Some(HeadlessCommand::SetRegions));
    assert_eq!(
        set_regions.regions_table.as_deref(),
        Some("facts/10-k.yaml")
    );
    assert_eq!(set_regions.regions_file.as_deref(), Some("regions.json"));

    // ParsesAnExport / ParsesAWorkbookExport (M3)
    let html_export = parse_args(&["books/spacex", "--export", "spacex.html"]).unwrap();
    assert_eq!(html_export.command, Some(HeadlessCommand::Export));
    assert_eq!(html_export.output.as_deref(), Some("spacex.html"));
    assert_eq!(html_export.root.as_deref(), Some("books/spacex"));

    let xlsx_export = parse_args(&["books/spacex", "--export", "spacex.XLSX"]).unwrap();
    assert_eq!(xlsx_export.command, Some(HeadlessCommand::Export));
    assert_eq!(xlsx_export.output.as_deref(), Some("spacex.XLSX"));

    // ParsesLineNamesUpToTheNextOption / ParsesLinesWithNoNames / ParsesLinesWithNamesFlag
    let lines = parse_args(&[
        "books/spacex",
        "--lines",
        "historical.segments.revenue",
        "dcf.wacc",
        "--json",
    ])
    .unwrap();
    assert_eq!(lines.command, Some(HeadlessCommand::Lines));
    assert_eq!(
        lines.lines,
        Some(vec![
            "historical.segments.revenue".to_string(),
            "dcf.wacc".to_string()
        ])
    );
    assert!(lines.json);

    let no_names = parse_args(&["books/spacex", "--lines", "--json"]).unwrap();
    assert_eq!(no_names.command, Some(HeadlessCommand::Lines));
    assert_eq!(no_names.lines, Some(vec![]));
    assert!(no_names.json);

    let with_names = parse_args(&["books/spacex", "--lines", "historical.*", "--names"]).unwrap();
    assert_eq!(with_names.command, Some(HeadlessCommand::Lines));
    assert_eq!(with_names.lines, Some(vec!["historical.*".to_string()]));
    assert!(with_names.names);

    // ParsesTheCellALaunchOpensAt / ParsesACellForAToolThatOpensThePageItself
    let cell_launch = parse_args(&[
        "books/spacex",
        "--cell",
        "historical.segments.ai_revenue",
        "H1 2026",
    ])
    .unwrap();
    assert_eq!(cell_launch.command, None);
    assert_eq!(
        cell_launch.cell,
        Some((
            "historical.segments.ai_revenue".to_string(),
            "H1 2026".to_string()
        ))
    );

    let cell_tool = parse_args(&[
        "books/spacex",
        "--cell",
        "historical.segments.ai_revenue",
        "2025",
        "--no-open",
        "--json",
    ])
    .unwrap();
    assert_eq!(
        cell_tool.cell,
        Some((
            "historical.segments.ai_revenue".to_string(),
            "2025".to_string()
        ))
    );
    assert!(cell_tool.no_open);
    assert!(cell_tool.json);

    // ServesWhenNoHeadlessCommandIsGiven / LeavesTheRootUnsetWhenNoneIsGiven
    let served = parse_args(&["books/spacex", "--port", "5200"]).unwrap();
    assert_eq!(served.command, None);
    assert_eq!(served.root.as_deref(), Some("books/spacex"));
    assert_eq!(served.port, 5200);
    assert!(served.port_specified);

    let bare = parse_args(&[]).unwrap();
    assert_eq!(bare.root, None);
    assert_eq!(bare.command, None);

    let root_unset_check = parse_args(&["--check"]).unwrap();
    assert_eq!(root_unset_check.root, None);
    assert_eq!(root_unset_check.command, Some(HeadlessCommand::Check));

    // ParsesCheckWithVerboseFlag / ParsesMultipleViewIds / ParsesAUrlLookup / ParsesVersion / ParsesDocumentationCommands
    let check_verbose = parse_args(&["books/spacex", "--check", "--verbose"]).unwrap();
    assert_eq!(check_verbose.command, Some(HeadlessCommand::Check));
    assert!(check_verbose.verbose);

    let multi_view =
        parse_args(&["books/spacex", "--view", "dcf/wacc", "dcf/terminal-value"]).unwrap();
    assert_eq!(multi_view.command, Some(HeadlessCommand::View));
    assert_eq!(multi_view.query, Some(ViewQuery::view("dcf/wacc")));
    assert_eq!(
        multi_view.views,
        Some(vec![
            "dcf/wacc".to_string(),
            "dcf/terminal-value".to_string()
        ])
    );

    let url_opts = parse_args(&["books/spacex", "--url"]).unwrap();
    assert_eq!(url_opts.command, Some(HeadlessCommand::Url));
    assert_eq!(url_opts.root.as_deref(), Some("books/spacex"));

    for flag in ["--version", "-v"] {
        let v = parse_args(&[flag]).unwrap();
        assert!(v.version);
    }

    let doc_cases = [
        (&["--docs"][..], DocumentationTopic::Index),
        (&["--docs", "facts"], DocumentationTopic::Facts),
        (&["--docs", "formulas"], DocumentationTopic::Formulas),
        (&["--docs", "views"], DocumentationTopic::Views),
        (&["--docs", "checks"], DocumentationTopic::Checks),
        (&["--docs", "formats"], DocumentationTopic::Formats),
        (&["--docs", "composition"], DocumentationTopic::Composition),
        (
            &["--docs", "sensitivities"],
            DocumentationTopic::Sensitivities,
        ),
        (&["--docs", "regions"], DocumentationTopic::Regions),
        (&["--docs", "cli"], DocumentationTopic::Cli),
        (&["--docs", "export"], DocumentationTopic::Export),
    ];
    for (args, topic) in doc_cases {
        let parsed = parse_args(args).unwrap();
        assert_eq!(parsed.documentation, Some(topic));
        assert_eq!(parsed.root, None);
    }

    // Exact rejection messages for NoOpenCannotCombineWithAHeadlessCommand & CellCannotCombineWithAHeadlessCommand
    let no_open_err = parse_args(&["books/spacex", "--check", "--no-open"]).unwrap_err();
    assert_eq!(
        no_open_err.message(),
        "--no-open leaves the server's page to the caller, so it cannot be combined with a headless command."
    );

    let cell_err = parse_args(&[
        "books/spacex",
        "--cell",
        "historical.segments.ai_revenue",
        "2025",
        "--list",
    ])
    .unwrap_err();
    assert_eq!(
        cell_err.message(),
        "--cell opens the page, so it cannot be combined with a headless command."
    );

    // Additional rejections
    let invalid_cases: &[&[&str]] = &[
        &["books/spacex", "--list", "--verbose"],
        &["books/spacex", "--list", "--names"],
        &["--docs", "unknown"],
        &["--docs", "format"],
        &["--docs", "running"],
        &["books/spacex", "--docs"],
        &["--docs", "--check"],
        &["--docs", "--json"],
        &["books/spacex", "--export"],
        &["books/spacex", "--export", "spacex.csv"],
        &["books/spacex", "--export", "spacex"],
        &["books/spacex", "--export", "spacex.html", "--json"],
        &["books/spacex", "--export", "spacex.html", "--check"],
        &["books/spacex", "--export", "spacex.html", "--port", "5200"],
        &["books/spacex", "--url", "--json"],
        &["books/spacex", "--url", "--port", "5200"],
        &["books/spacex", "--url", "--check"],
        &["books/spacex", "--check", "--list"],
        &["books/spacex", "--check", "--port", "5200"],
        &["books/spacex", "--json"],
        &["books/spacex", "--value", "dcf/wacc", "beta"],
    ];
    for args in invalid_cases {
        assert!(parse_args(args).is_err(), "expected error for {args:?}");
    }
}

#[test]
fn cell_links_and_standalone_line_view_parity() {
    // ACellLinkOpensTheViewPresentingItAndSelectsIt & ACellLinkResolvesInABookAlreadyLoaded
    let stmt = ViewFixture::new();
    stmt.write_statement();
    assert_eq!(
        CellLink::query(stmt.root(), "statement.gross_profit", "2025").unwrap(),
        "/?view=statement&line=statement.gross_profit&column=2025"
    );

    let book = Book::load_disk(stmt.root()).unwrap();
    assert_eq!(
        CellLink::resolve(&book, "statement.gross_profit", "2025").unwrap(),
        RequestedCell {
            view: "statement".to_string(),
            line: "statement.gross_profit".to_string(),
            column: "2025".to_string(),
        }
    );

    // ACellLinkToAnUnknownLineFails
    let err = CellLink::query(stmt.root(), "statement.net_income", "2025").unwrap_err();
    assert_eq!(err.message(), "Unknown line 'statement.net_income'.");

    // ACellLinkNamesACalculatedColumnAsThePageKeysIt
    let calc_col = ViewFixture::new();
    calc_col.write_statement();
    calc_col.write(
        "statement/formulas.yaml",
        "formulas:\n  gross_profit:\n    formula: revenue - cost_of_revenue\ncolumn_formulas:\n  Growth:\n    formula: self[\"2025\"] - self[\"2024\"]\n",
    );
    calc_col.write(
        "statement/view.yaml",
        "title: Statement\ncolumns: [2024, 2025, Growth]\nrows:\n  - line: revenue\n  - line: gross_profit\n",
    );
    let calc_book = Book::load_disk(calc_col.root()).unwrap();
    assert_eq!(
        CellLink::resolve(&calc_book, "statement.gross_profit", "Growth").unwrap(),
        RequestedCell {
            view: "statement".to_string(),
            line: "statement.gross_profit".to_string(),
            column: "statement.Growth".to_string(),
        }
    );

    // ACellLinkToALineNoViewPresentsOpensTheLineOnItsOwn & ALineOnItsOwnShowsItAboveTheLinesItReads
    let solo = ViewFixture::new();
    solo.write_statement();
    solo.write(
        "statement/formulas.yaml",
        "formulas:\n  gross_profit:\n    formula: revenue - cost_of_revenue\n  gross_margin:\n    label: Gross margin\n    formula: gross_profit / revenue\n",
    );
    let solo_book = Book::load(solo.root(), std::sync::Arc::new(DiskFiles)).unwrap();
    assert_eq!(
        CellLink::resolve(&solo_book, "statement.gross_margin", "2025").unwrap(),
        RequestedCell {
            view: "line:statement.gross_margin".to_string(),
            line: "statement.gross_margin".to_string(),
            column: "2025".to_string(),
        }
    );

    let solo_view = View::for_line(&solo_book, "statement.gross_margin").unwrap();
    let mut engine = Engine::new(&solo_view);
    let payload = PayloadBuilder::build(&solo_view, &mut engine, 1).unwrap();
    assert_eq!(solo_view.id, "line:statement.gross_margin");
    assert_eq!(payload.title, "Gross margin");
    let col_names: Vec<&str> = payload.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(col_names, vec!["2024", "2025"]);
    let row_names: Vec<&str> = payload.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        row_names,
        vec![
            "statement.gross_margin",
            "",
            "statement.gross_profit",
            "statement.revenue",
        ]
    );
    assert_eq!(payload.rows[1].label, "Reads");

    // ACellLinkOpensACellOfAComparedBook & ACellLinkOpensACellOfAComparisonSummary
    let comps = ViewFixture::new();
    comps.write_comparison_with_median();
    assert_eq!(
        CellLink::query(
            comps.root(),
            "beta::metrics.doubled",
            "beta::metrics.double"
        )
        .unwrap(),
        "/?view=comps&line=beta%3A%3Ametrics.doubled&column=beta%3A%3Ametrics.double"
    );
    assert_eq!(
        CellLink::query(comps.root(), "comps.median.metrics.revenue", "2025").unwrap(),
        "/?view=comps&line=comps.median.metrics.revenue&column=2025"
    );
}

#[test]
fn check_singular_unboxed_fact_and_json_punctuation_parity() {
    // CheckReportsFactsWithoutARegionInTablesWithAnImage
    let u = TempFolder::new();
    write_check_book(
        &u,
        "formulas:\n  result:\n    formula: input\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        Some("line_item,2024,2025\ninput,1,2\n"),
        None,
    );
    u.write(
        "v/facts/inputs.yaml",
        "source:\n  image: inputs.png\nline_items:\n  input:\n    label: Input\n    image_regions:\n      2024: { x: 1, y: 1, width: 1, height: 1 }\n",
    );
    u.write_bytes("v/facts/inputs.png", &[1, 2, 3]);

    let root_u = u.root.to_str().unwrap();
    let (code, plain, _) = run_cli(&u.root, &[root_u, "--check"]);
    let (jcode, json_out, _) = run_cli(&u.root, &[root_u, "--check", "--json"]);
    assert_eq!(code, 0);
    assert_eq!(jcode, 0);
    assert!(
        plain.contains("unboxed: v/facts/inputs.yaml input[2025]"),
        "plain={plain}"
    );
    assert!(plain.contains(", 1 unboxed fact"), "plain={plain}");
    assert!(!plain.contains(", 1 unboxed facts"), "plain={plain}");
    assert!(json_out.contains("\"unboxed\":["));
    assert!(json_out.contains("\"table\":\"v/facts/inputs.yaml\""));

    // JsonLeavesFormulaPunctuationUnescaped (View, Value, Check)
    let r = TempFolder::new();
    write_review_book(&r);
    let root_r = r.root.to_str().unwrap();

    let (vc, vout, _) = run_cli(&r.root, &[root_r, "--view", "cost-review", "--json"]);
    assert_eq!(vc, 0);
    assert!(!vout.contains("\\u00"));
    assert!(vout.contains("Growth YoY's"));

    let (valc, valout, _) = run_cli(
        &r.root,
        &[root_r, "--value", "cost-review", "result", "2024", "--json"],
    );
    assert_eq!(valc, 0);
    assert!(!valout.contains("\\u00"));
    assert!(valout.contains("1 + 2"));

    let (cc, cout, _) = run_cli(&r.root, &[root_r, "--check", "--verbose", "--json"]);
    assert_eq!(cc, 0);
    assert!(!cout.contains("\\u00"));
    assert!(cout.contains("1 + 2"));
}

#[test]
fn view_json_compact_multiple_and_comparison_cells_parity() {
    // ListAndValueJsonAreCompactSingleLine
    let r = TempFolder::new();
    write_review_book(&r);
    let root_r = r.root.to_str().unwrap();

    let (lc, lout, _) = run_cli(&r.root, &[root_r, "--list", "--json"]);
    assert_eq!(lc, 0);
    assert!(!lout.trim_end().contains('\n'));

    let (vc, vout, _) = run_cli(
        &r.root,
        &[root_r, "--value", "cost-review", "result", "2024", "--json"],
    );
    assert_eq!(vc, 0);
    assert!(!vout.trim_end().contains('\n'));

    // ViewMultipleIdsRendersAllViewsInPlainAndJson
    let mv = ViewFixture::new();
    mv.write_statement();
    mv.write(
        "summary/view.yaml",
        "title: Summary\ncolumns: [2024, 2025]\nrows:\n  - line: statement.revenue\n",
    );
    mv.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nunits: millions\nnavigation: [statement, summary]\n",
    );
    let (mp_c, mp_out, _) = run_cli(
        mv.root(),
        &[mv.root_str(), "--view", "statement", "summary"],
    );
    assert_eq!(mp_c, 0);
    assert!(mp_out.contains("Statement"));
    assert!(mp_out.contains("---"));
    assert!(mp_out.contains("Summary"));

    let (mj_c, mj_out, _) = run_cli(
        mv.root(),
        &[mv.root_str(), "--view", "statement", "summary", "--json"],
    );
    assert_eq!(mj_c, 0);
    let mj_val: Value = serde_json::from_str(&mj_out).unwrap();
    let ids: Vec<&str> = mj_val
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["statement", "summary"]);

    // ViewJsonReturnsACompactRenderedTableAndSkipsAnInvalidUnusedConditionalInput
    let cond = TempFolder::new();
    write_check_book(
        &cond,
        "formulas:\n  result:\n    formula: if(1, 7, broken)\n  broken:\n    formula: sum(result[\"missing\":\"2025\"])\n",
        "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n",
        None,
        None,
    );
    let (cc, cout, _) = run_cli(
        &cond.root,
        &[cond.root.to_str().unwrap(), "--view", "v", "--json"],
    );
    assert_eq!(cc, 0);
    assert!(!cout.contains("unknown column"));
    let payload: Value = serde_json::from_str(&cout).unwrap();
    assert_eq!(payload["id"], "v");
    assert_eq!(payload["title"], "Review");
    let cols: Vec<&str> = payload["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(cols, vec!["2024", "2025"]);
    let row = &payload["rows"][0];
    assert_eq!(row["name"], "v.result");
    assert_eq!(row["kind"], "formula");
    assert_eq!(row["exact"], serde_json::json!(["7", "7"]));
    assert_eq!(row["display"], serde_json::json!(["7.00", "7.00"]));
    for absent_row_key in ["cells", "formula", "dependencies"] {
        assert!(
            row.get(absent_row_key).is_none(),
            "row had {absent_row_key}"
        );
    }
    for absent_payload_key in ["calculations", "formulas", "version"] {
        assert!(
            payload.get(absent_payload_key).is_none(),
            "payload had {absent_payload_key}"
        );
    }

    // ViewJsonNamesEachCellWhereItsRowAndColumnDoNot
    let comps = ViewFixture::new();
    comps.write_comparison_with_median();
    let (comp_c, comp_out, _) = run_cli(
        comps.root(),
        &[comps.root_str(), "--view", "comps", "--json"],
    );
    assert_eq!(comp_c, 0);
    let comp_val: Value = serde_json::from_str(&comp_out).unwrap();
    let rows = comp_val["rows"].as_array().unwrap();
    let cells_of = |row_idx: usize| -> Vec<(String, String)> {
        rows[row_idx]["cells"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["line"].as_str().unwrap().to_string(),
                    c["column"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    assert_eq!(
        cells_of(0),
        vec![
            ("alpha::metrics.revenue".to_string(), "2025".to_string()),
            (
                "alpha::metrics.doubled".to_string(),
                "alpha::metrics.double".to_string()
            ),
        ]
    );
    assert_eq!(
        cells_of(3),
        vec![
            (
                "comps.median.metrics.revenue".to_string(),
                "2025".to_string()
            ),
            (
                "comps.median.metrics.doubled".to_string(),
                "double".to_string()
            ),
        ]
    );
}

#[test]
fn value_json_compact_fields_and_hidden_inputs_parity() {
    let r = TempFolder::new();
    write_review_book(&r);
    let root_r = r.root.to_str().unwrap();

    // ValueJsonIsACompactCellWithItsCalculationInputsAndDependents
    let (c1, out1, err1) = run_cli(
        &r.root,
        &[root_r, "--value", "cost-review", "change", "2025", "--json"],
    );
    assert_eq!(c1, 0, "err={err1}");
    assert!(!out1.contains("null"));
    let cell: Value = serde_json::from_str(&out1).unwrap();
    assert_eq!(cell["view"], "cost-review");
    assert_eq!(cell["line"], "cost_review.change");
    assert_eq!(cell["column"], "2025");
    assert_eq!(cell["value"], "0");
    assert_eq!(cell["formula"], "result - prior(result)");
    assert_eq!(cell["calculation"], "3 \u{2212} 3");
    let inputs: Vec<String> = cell["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            format!(
                "{}[{}]",
                i["line"].as_str().unwrap(),
                i["column"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        inputs,
        vec![
            "cost_review.result[2025]".to_string(),
            "cost_review.result[2024]".to_string()
        ]
    );
    let dependents: Vec<&str> = cell["dependents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["column"].as_str().unwrap())
        .collect();
    assert_eq!(dependents, vec!["cost_review.growth"]);
    for page_only in [
        "cell",
        "formulas",
        "tokens",
        "references",
        "linked",
        "start",
        "region",
    ] {
        assert!(
            !out1.contains(&format!("\"{page_only}\"")),
            "found page-only key {page_only} in {out1}"
        );
    }

    // ValueJsonWritesOutAnInputNoViewPresents
    let (c2, out2, err2) = run_cli(
        &r.root,
        &[
            root_r,
            "--value",
            "cost-review",
            "shifted",
            "2024",
            "--json",
        ],
    );
    assert_eq!(c2, 0, "err={err2}");
    let shifted: Value = serde_json::from_str(&out2).unwrap();
    let doubled = &shifted["inputs"][0];
    assert_eq!(doubled["line"], "cost_review.doubled");
    assert_eq!(doubled["formula"], "result * 2");
    assert_eq!(doubled["calculation"], "3 \u{00D7} 2");
    assert_eq!(doubled["inputs"][0]["line"], "cost_review.result");
}

#[test]
fn lines_json_contra_unresolved_calculated_columns_and_plain_parity() {
    let f = TempFolder::new();
    write_lines_book(&f);
    let root = f.root.to_str().unwrap();

    // LinesJsonReadsEachLineByQualifiedNameAcrossItsPeriodsWithoutAView
    let (c1, out1, _) = run_cli(
        &f.root,
        &[
            root,
            "--lines",
            "historical.segments.connectivity",
            "historical.segments.total",
            "--json",
        ],
    );
    assert_eq!(c1, 0);
    let arr1: Value = serde_json::from_str(&out1).unwrap();
    let lines = arr1.as_array().unwrap();
    let line_names: Vec<&str> = lines.iter().map(|l| l["name"].as_str().unwrap()).collect();
    assert_eq!(
        line_names,
        vec![
            "historical.segments.connectivity",
            "historical.segments.total"
        ]
    );
    let conn = &lines[0];
    assert_eq!(conn["label"], "Connectivity");
    assert_eq!(conn["kind"], "fact");
    assert_eq!(conn["units"], "millions");
    assert_eq!(conn["columns"], serde_json::json!(["2024", "2025"]));
    assert_eq!(conn["exact"], serde_json::json!(["7.34", "11.5"]));
    assert_eq!(conn["display"], serde_json::json!(["7.3", "11.5"]));
    let total = &lines[1];
    assert_eq!(total["kind"], "formula");
    assert_eq!(total["exact"], serde_json::json!(["9.34", "14.5"]));
    assert!(total.get("unresolved").is_none());

    // LinesReadAContraLineInItsNaturalDirection
    let (c2, out2, _) = run_cli(
        &f.root,
        &[root, "--lines", "historical.segments.cost", "--json"],
    );
    assert_eq!(c2, 0);
    let arr2: Value = serde_json::from_str(&out2).unwrap();
    let cost = &arr2[0];
    assert_eq!(cost["contra"], true);
    assert_eq!(cost["exact"], serde_json::json!(["4", "5"]));
    assert_eq!(cost["display"], serde_json::json!(["4.0", "5.0"]));

    // LinesMarkAnUnresolvedCellWithoutFailing
    let (c3, out3, _) = run_cli(
        &f.root,
        &[root, "--lines", "historical.segments.change", "--json"],
    );
    assert_eq!(c3, 0);
    let arr3: Value = serde_json::from_str(&out3).unwrap();
    let change = &arr3[0];
    assert!(change["exact"][0].is_null());
    assert_eq!(change["display"], serde_json::json!(["\u{2014}", "5.2"]));
    assert_eq!(change["unresolved"], serde_json::json!([true, false]));

    // LinesReportAnUnknownNameInPlaceAndExitNonZero (JSON)
    let (c4, out4, _) = run_cli(
        &f.root,
        &[
            root,
            "--lines",
            "historical.segments.missing",
            "historical.segments.total",
            "--json",
        ],
    );
    assert_eq!(c4, 1);
    let arr4: Value = serde_json::from_str(&out4).unwrap();
    let missing = &arr4[0];
    assert_eq!(missing["name"], "historical.segments.missing");
    assert_eq!(
        missing["error"],
        "Unknown line 'historical.segments.missing'."
    );
    assert!(missing.get("exact").is_none());
    assert_eq!(arr4[1]["exact"].as_array().unwrap().len(), 2);

    // LinesPlainOutputOmitsUnresolvedColumns
    let (c5, out5, _) = run_cli(&f.root, &[root, "--lines", "historical.segments.change"]);
    assert_eq!(c5, 0);
    assert_eq!(out5, "historical.segments.change  2025 5.2\n");

    // LinesWildcardFiltersMatchingLinesAndDeduplicates
    let (c6, out6, _) = run_cli(
        &f.root,
        &[root, "--lines", "historical.segments.c*", "*cost"],
    );
    assert_eq!(c6, 0);
    assert_eq!(
        out6,
        "historical.segments.change  2025 5.2\nhistorical.segments.connectivity  2024 7.3, 2025 11.5\nhistorical.segments.cost  2024 4.0, 2025 5.0\n"
    );

    // LinesNamesListsMatchingLineNamesInPlainAndJson
    let (c7p, out7p, _) = run_cli(
        &f.root,
        &[root, "--lines", "historical.segments.c*", "--names"],
    );
    let (c7j, out7j, _) = run_cli(
        &f.root,
        &[
            root,
            "--lines",
            "historical.segments.c*",
            "--names",
            "--json",
        ],
    );
    assert_eq!(c7p, 0);
    assert_eq!(
        out7p,
        "historical.segments.change\nhistorical.segments.connectivity\nhistorical.segments.cost\n"
    );
    assert_eq!(c7j, 0);
    assert_eq!(
        out7j.trim(),
        r#"["historical.segments.change","historical.segments.connectivity","historical.segments.cost"]"#
    );

    // LinesJsonIsCompactSingleLine
    let (c8, out8, _) = run_cli(
        &f.root,
        &[root, "--lines", "historical.segments.total", "--json"],
    );
    assert_eq!(c8, 0);
    assert!(!out8.trim_end().contains('\n'));

    // LinesReadCalculatedColumnsAfterTheirPeriodsWithFormulaLinesEvaluatingTheirOwnFormula
    let cf = TempFolder::new();
    write_lines_book(&cf);
    cf.write(
        "historical/formulas.yaml",
        "column_formulas:\n  growth:\n    label: Growth\n    formula: self[\"2025\"] - self[\"2024\"]\n    applies_to: facts\n",
    );
    let (c9, out9, _) = run_cli(
        &cf.root,
        &[
            cf.root.to_str().unwrap(),
            "--lines",
            "historical.segments.connectivity",
            "historical.segments.total",
            "--json",
        ],
    );
    assert_eq!(c9, 0);
    let arr9: Value = serde_json::from_str(&out9).unwrap();
    assert_eq!(
        arr9[0]["columns"],
        serde_json::json!(["2024", "2025", "growth"])
    );
    assert_eq!(
        arr9[0]["exact"],
        serde_json::json!(["7.34", "11.5", "4.16"])
    );
    assert_eq!(
        arr9[1]["columns"],
        serde_json::json!(["2024", "2025", "growth"])
    );
    assert_eq!(
        arr9[1]["exact"],
        serde_json::json!(["9.34", "14.5", "5.16"])
    );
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

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in bytes {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn make_white_png(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB

    let row_len = 1 + (width as usize) * 3;
    let mut raw = Vec::with_capacity(row_len * (height as usize));
    for _ in 0..height {
        raw.push(0); // filter: None
        raw.resize(raw.len() + (width as usize) * 3, 0xFF);
    }

    assert!(raw.len() <= u16::MAX as usize);
    let len = raw.len() as u16;
    let mut zlib = Vec::with_capacity(raw.len() + 11);
    zlib.extend_from_slice(&[0x78, 0x01, 0x01]); // CMF/FLG + final uncompressed block
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &zlib);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

#[test]
fn export_html_xlsx_at_revision_and_error_parity() {
    let f = TempFolder::new();
    write_review_book(&f);
    let root = f.root.to_str().unwrap();

    let out_dir = TempFolder::new();
    let html_path = out_dir.path_to("review.html");
    let xlsx_path = out_dir.path_to("review.XLSX");

    // HTML export
    let (hc, hout, herr) = run_cli(&f.root, &[root, "--export", html_path.to_str().unwrap()]);
    assert_eq!(hc, 0, "stderr={herr}");
    assert!(herr.is_empty());
    let html_kb = fs::metadata(&html_path).unwrap().len() / 1024;
    assert_eq!(
        hout,
        format!("  wrote {} ({html_kb} KB)\n", html_path.display())
    );
    let html_body = fs::read_to_string(&html_path).unwrap();
    assert!(html_body.contains("<!DOCTYPE html") || html_body.contains("<html"));
    assert!(html_body.contains("Growth YoY"));
    assert!(html_body.contains("cost-review"));

    // XLSX export (case-insensitive .XLSX extension)
    let (xc, xout, xerr) = run_cli(&f.root, &[root, "--export", xlsx_path.to_str().unwrap()]);
    assert_eq!(xc, 0, "stderr={xerr}");
    assert!(xerr.is_empty());
    let xlsx_kb = fs::metadata(&xlsx_path).unwrap().len() / 1024;
    assert_eq!(
        xout,
        format!("  wrote {} ({xlsx_kb} KB)\n", xlsx_path.display())
    );
    let xlsx_bytes = fs::read(&xlsx_path).unwrap();
    assert!(xlsx_bytes.starts_with(b"PK\x03\x04"));
    let xlsx_ascii = String::from_utf8_lossy(&xlsx_bytes);
    assert!(xlsx_ascii.contains("[Content_Types].xml"));
    assert!(xlsx_ascii.contains("xl/workbook.xml"));
    assert!(xlsx_ascii.contains("xl/worksheets/sheet1.xml"));

    // --at HEAD --export on books/spacex
    let repo = repo_root();
    let spacex_html = out_dir.path_to("spacex-head.html");
    let spacex_xlsx = out_dir.path_to("spacex-head.xlsx");
    let (shc, shout, sherr) = run_cli(
        &repo,
        &[
            "books/spacex",
            "--export",
            spacex_html.to_str().unwrap(),
            "--at",
            "HEAD",
        ],
    );
    assert_eq!(shc, 0, "stderr={sherr}");
    assert!(shout.contains("wrote "));
    assert!(fs::metadata(&spacex_html).unwrap().len() > 1000);

    let (sxc, sxout, sxerr) = run_cli(
        &repo,
        &[
            "books/spacex",
            "--export",
            spacex_xlsx.to_str().unwrap(),
            "--at",
            "HEAD",
        ],
    );
    assert_eq!(sxc, 0, "stderr={sxerr}");
    assert!(sxout.contains("wrote "));
    assert!(fs::read(&spacex_xlsx).unwrap().starts_with(b"PK\x03\x04"));

    // Failing book leaves no file behind and exits 1
    let broken = TempFolder::new();
    broken.write(
        "book.yaml",
        "name: Broken\nshort_name: BRK\nnavigation: [missing]\n",
    );
    let broken_root = broken.root.to_str().unwrap();
    for ext in ["html", "xlsx"] {
        let target = out_dir.path_to(&format!("broken.{ext}"));
        let (ec, eout, eerr) = run_cli(
            &broken.root,
            &[broken_root, "--export", target.to_str().unwrap()],
        );
        assert_eq!(ec, 1);
        assert!(eout.is_empty());
        assert!(
            eerr.to_ascii_lowercase().contains("unknown view"),
            "stderr={eerr}"
        );
        assert!(!target.exists(), "broken export left {}", target.display());

        if oracle_bin().exists() {
            let (oc, oout, oerr) = run_oracle(
                &broken.root,
                &[broken_root, "--export", target.to_str().unwrap()],
            );
            assert_eq!(ec, oc);
            assert_eq!(eout, oout);
            assert_eq!(eerr, oerr);
        }
    }
}

#[test]
fn set_regions_and_show_regions_end_to_end_and_error_parity() {
    let f = TempFolder::new();
    f.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nnavigation: []\n",
    );
    f.write(
        "facts/facts.csv",
        "line_item,2024,2025\nrevenue,1.5,2\ncost,3,\n",
    );
    f.write(
        "facts/facts.yaml",
        "source:\n  image: facts.png\nline_items:\n  revenue:\n    label: Revenue\n  cost:\n    label: Cost\n",
    );
    f.write_bytes("facts/facts.png", &make_white_png(100, 60));

    let root = f.root.to_str().unwrap();
    let regions_json = f.path_to("regions.json");
    f.write(
        "regions.json",
        r#"{
  "image": "facts.png",
  "regions": {
    "revenue": {
      "2025": { "x": 10, "y": 10, "width": 15, "height": 10 },
      "2024": { "x": 40, "y": 20, "width": 20, "height": 10 }
    }
  }
}"#,
    );

    // --set-regions success + unboxed summary
    let set_args = [
        root,
        "--set-regions",
        "facts/facts.yaml",
        regions_json.to_str().unwrap(),
    ];
    let (sc, sout, serr) = run_cli(&f.root, &set_args);
    assert_eq!(sc, 0, "stderr={serr}");
    assert!(serr.is_empty());
    assert_eq!(
        sout,
        "  wrote 2 regions to facts/facts.yaml\n  unboxed: cost[2024]\n"
    );
    let updated_yaml = fs::read_to_string(f.path_to("facts/facts.yaml")).unwrap();
    assert!(updated_yaml.contains("2024: { x: 40, y: 20, width: 20, height: 10 }\n      2025: { x: 10, y: 10, width: 15, height: 10 }"));

    // Invalid --set-regions leaves table untouched and exits 1
    let bad_json = f.path_to("bad_regions.json");
    f.write(
        "bad_regions.json",
        r#"{ "regions": { "revenue": { "2025": { "x": 1, "y": 1, "width": 0, "height": 1 } } } }"#,
    );
    let (bc, bout, berr) = run_cli(
        &f.root,
        &[
            root,
            "--set-regions",
            "facts/facts.yaml",
            bad_json.to_str().unwrap(),
        ],
    );
    assert_eq!(bc, 1);
    assert!(bout.is_empty());
    assert!(berr.contains("width"), "stderr={berr}");
    assert_eq!(
        fs::read_to_string(f.path_to("facts/facts.yaml")).unwrap(),
        updated_yaml
    );

    // Non-fact-table rejected by both --set-regions and --show-regions
    let (nt_set_c, _, nt_set_err) = run_cli(
        &f.root,
        &[
            root,
            "--set-regions",
            "book.yaml",
            regions_json.to_str().unwrap(),
        ],
    );
    assert_eq!(nt_set_c, 1);
    assert!(
        nt_set_err.contains("not a fact table"),
        "stderr={nt_set_err}"
    );

    let (nt_show_c, _, nt_show_err) = run_cli(
        &f.root,
        &[
            root,
            "--show-regions",
            "book.yaml",
            f.path_to("bad-out").to_str().unwrap(),
        ],
    );
    assert_eq!(nt_show_c, 1);
    assert!(
        nt_show_err.contains("not a fact table"),
        "stderr={nt_show_err}"
    );

    // --show-regions success
    let crops_dir = f.path_to("regions");
    let show_args = [
        root,
        "--show-regions",
        "facts/facts.yaml",
        crops_dir.to_str().unwrap(),
    ];
    let (shc, shout, sherr) = run_cli(&f.root, &show_args);
    assert_eq!(shc, 0, "stderr={sherr}");
    assert!(sherr.is_empty());
    assert!(shout.contains("revenue[2024]"), "stdout={shout}");
    assert!(shout.contains("1.5"), "stdout={shout}");
    assert!(shout.contains("revenue.2024.png"), "stdout={shout}");
    assert!(shout.contains("revenue[2025]"), "stdout={shout}");
    assert!(shout.contains("revenue.2025.png"), "stdout={shout}");
    assert!(
        shout.contains(&format!("  2 regions written to {}", crops_dir.display())),
        "stdout={shout}"
    );
    assert!(
        fs::read(crops_dir.join("revenue.2024.png"))
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    assert!(
        fs::read(crops_dir.join("revenue.2025.png"))
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );

    if oracle_bin().exists() {
        let oracle_crops = f.path_to("oracle-regions");
        let (oc, oout, oerr) = run_oracle(
            &f.root,
            &[
                root,
                "--show-regions",
                "facts/facts.yaml",
                oracle_crops.to_str().unwrap(),
            ],
        );
        assert_eq!(shc, oc);
        assert_eq!(sherr, oerr);
        assert_eq!(
            shout.replace(crops_dir.to_str().unwrap(), "<DIR>"),
            oout.replace(oracle_crops.to_str().unwrap(), "<DIR>")
        );
    }

    // --show-regions out-of-bounds problem exits 1
    let oob = TempFolder::new();
    oob.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nnavigation: []\n",
    );
    oob.write("facts/facts.csv", "line_item,2024\nrevenue,1.5\n");
    oob.write(
        "facts/facts.yaml",
        "source:\n  image: facts.png\nline_items:\n  revenue:\n    image_regions:\n      2024: { x: 180, y: 100, width: 40, height: 20 }\n",
    );
    oob.write_bytes("facts/facts.png", &make_white_png(100, 60));
    let oob_crops = oob.path_to("regions");
    let oob_args = [
        oob.root.to_str().unwrap(),
        "--show-regions",
        "facts/facts.yaml",
        oob_crops.to_str().unwrap(),
    ];
    let (oob_c, oob_out, oob_err) = run_cli(&oob.root, &oob_args);
    assert_eq!(oob_c, 1);
    assert!(oob_err.is_empty());
    assert!(oob_out.contains("reaches past the 100"), "stdout={oob_out}");
    assert!(
        oob_out.contains(&format!("  0 regions written to {}", oob_crops.display())),
        "stdout={oob_out}"
    );
    if oracle_bin().exists() {
        let (oc, oout, oerr) = run_oracle(&oob.root, &oob_args);
        assert_eq!(oob_c, oc);
        assert_eq!(oob_out, oout);
        assert_eq!(oob_err, oerr);
    }
}
