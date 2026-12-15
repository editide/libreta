mod common;

use std::collections::HashMap;

use common::{TempFolder, ViewFixture};
use libreta_core::{
    Book, Check, Engine, PayloadBuilder, View, expr, to_json_html_safe, to_json_terminal,
};

struct BookFixture {
    folder: TempFolder,
}

impl BookFixture {
    fn new(override_fact: bool) -> Self {
        let folder = TempFolder::new();
        folder.write(
            "book.yaml",
            "name: Test\nshort_name: Test\nunits: millions\nnavigation: []\n",
        );
        folder.write(
            "formats.yaml",
            "defaults:\n  units: millions\n  unresolved: \"\"\n  dash: \"-\"\nformats:\n  millions:\n    decimals: 0\n  percent:\n    scale: 100\n    decimals: 1\n    suffix: \"%\"\n",
        );
        folder.write(
            "analysis/facts/inputs.csv",
            "line_item,2023,2025\nrevenue,100,121\n",
        );
        folder.write_bytes("analysis/facts/source.png", &[1, 2, 3]);
        folder.write(
            "analysis/facts/inputs.yaml",
            "table:\n  title: Inputs\nsource:\n  image: source.png\n  note: Source context.\n  details:\n    Page: F-6\n    Document: test\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    note: Fact rationale.\n    cell_notes:\n      2025: Fact cell rationale.\n    image_regions:\n      2023: { x: 10, y: 20, width: 30, height: 40 }\n",
        );
        let mut formulas = "\
formulas:
  doubled:
    formula: revenue * 2
    note: Formula rationale.
    cell_notes:
      2025: Formula cell rationale.
  spread:
    formula: revenue[\"2025\"] - revenue[\"2023\"]
  invalid:
    formula: (-4) ^ 0.5
  range_total:
    formula: sum(revenue[\"2023\":\"2025\"])
  range_average:
    formula: average(revenue[\"2023\":\"2025\"])
  even_median:
    formula: median(revenue[\"2023\":\"2025\"])
  odd_median:
    formula: median(revenue[\"2023\":\"2025\"], 90)
  bounded:
    formula: min(max(revenue, 0), 10)
  comparison:
    formula: revenue >= 100
  conditional_true:
    formula: if(revenue >= 100, 7, 1 / 0)
  conditional_false:
    formula: if(revenue < 100, 1 / 0, 8)
  broken:
    formula: broken
  conditional_cycle:
    formula: if(1, 7, broken)
  conditional_invalid_range:
    formula: if(1, 7, sum(revenue[\"missing\":\"periods\"]))
  linked_growth:
    formula: model_assumptions.revenue_growth[\"2023\"]
    units: percent
  positive_revenue:
    formula: max(revenue, 0)
  taxed:
    formula: positive_revenue * model_assumptions.revenue_growth[\"2023\"]
  override_link:
    formula: revenue
  seeded:
    formula: prior(seeded) + 1
  stub_base:
    formula: 100

column_formulas:
  cagr:
    label: CAGR
    formula: (self[\"2025\"] / self[\"2023\"]) ^ (1 / 2) - 1
    units: percent
    note: Calculated column rationale.
  stub:
    label: Stub
    formula: self[\"2023\"] + summary.self[\"2025\"]
  pointer:
    label: Pointer
    formula: summary.self[\"2025\"]
  latest:
    label: Latest
    formula: self[\"2025\"]

cell_overrides:
  doubled:
    cagr:
      blank: true
  spread:
    cagr:
      formula: revenue[\"2025\"] - revenue[\"2023\"]
      units: millions
      note: Override rationale.
  override_link:
    2023:
      formula: model_assumptions.revenue_growth[\"2023\"]
      units: percent
  seeded:
    2023:
      value: 1
"
        .to_string();
        if override_fact {
            formulas = formulas.replace(
                "doubled:\n    cagr:\n      blank: true",
                "revenue:\n    2023:\n      blank: true",
            );
        }
        folder.write("analysis/formulas.yaml", &formulas);
        folder.write(
            "analysis/checks.yaml",
            "checks:\n  missing input:\n    formula: does_not_exist\n    expect: 0\n  change:\n    formula: revenue - prior(revenue)\n    expect: 21\n  invalid change:\n    formula: prior(revenue) + (1 / 0)\n    expect: 0\n",
        );
        folder.write(
            "model-assumptions/formulas.yaml",
            "formulas:\n  revenue_growth:\n    formula: 0.1\n    units: percent\n",
        );
        folder.write(
            "model-assumptions/view.yaml",
            "title: Assumptions\ncolumns: [2023, 2025]\nrows:\n  - line: revenue_growth\n",
        );
        folder.write(
            "analysis/summary/formulas.yaml",
            "formulas:\n  tripled:\n    formula: revenue * 3\n  stub_base:\n    formula: 50\n",
        );
        folder.write(
            "analysis/summary/view.yaml",
            "title: Summary\ncolumns: [2023, 2025]\nrows:\n  - line: revenue\n  - line: doubled\n  - line: tripled\n  - line: model_assumptions.revenue_growth\n",
        );
        folder.write(
            "analysis/view.yaml",
            "title: Analysis\ncolumns: [2023, 2025, cagr, pointer]\nrows:\n  - line: revenue\n  - line: doubled\n    sign: contra\n  - line: spread\n  - line: invalid\n  - line: range_total\n  - line: range_average\n  - line: even_median\n  - line: odd_median\n  - line: bounded\n  - line: comparison\n  - line: conditional_true\n  - line: conditional_false\n  - line: conditional_cycle\n  - line: conditional_invalid_range\n  - line: linked_growth\n  - line: taxed\n  - line: override_link\n  - line: seeded\n  - line: model_assumptions.revenue_growth\n  - line: stub_base\n",
        );
        Self { folder }
    }
}

#[test]
fn engine_trials_sensitivities_overrides_and_payloads() {
    let fixture = BookFixture::new(false);
    let book = Book::load_disk(&fixture.folder.root).unwrap();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();

    // Trial substitutions preserve coordinate units
    let mut subs = HashMap::new();
    subs.insert(
        ("analysis.override_link".to_string(), "2023".to_string()),
        0.25,
    );
    subs.insert(("analysis.revenue".to_string(), "2023".to_string()), 25.0);
    let mut trial = Engine::with_substitutions(&view, subs);
    let c = trial.cell("override_link", "2023").unwrap();
    let f = trial.cell("revenue", "2023").unwrap();
    assert_eq!(c.value, Some(0.25));
    assert_eq!(c.units.as_deref(), Some("percent"));
    assert_eq!(c.kind, "trial");
    assert_eq!(f.units.as_deref(), Some("millions"));
    assert_eq!(f.kind, "trial");

    // Base engine unaffected
    let mut base = Engine::new(&view);
    assert_eq!(base.value("doubled", "2023").unwrap(), Some(200.0));

    // Facts, row formulas, column formulas, cell overrides
    assert_eq!(base.cell("revenue", "2023").unwrap().kind, "fact");
    assert_eq!(base.cell("doubled", "2023").unwrap().value, Some(200.0));
    let cagr = base.cell("revenue", "cagr").unwrap();
    assert!((cagr.value.unwrap() - 0.1).abs() < 1e-12);
    assert_eq!(cagr.units.as_deref(), Some("percent"));
    let overridden = base.cell("doubled", "cagr").unwrap();
    assert_eq!(overridden.kind, "blank");
    assert_eq!(overridden.value, None);
    let formula_over = base.cell("spread", "cagr").unwrap();
    assert_eq!(formula_over.value, Some(21.0));
    let hardcode_over = base.cell("seeded", "2023").unwrap();
    assert_eq!(hardcode_over.kind, "fact");
    assert_eq!(hardcode_over.value, Some(1.0));
    assert_eq!(hardcode_over.formula, None);

    // Non-finite exponentiation -> None
    assert_eq!(base.cell("invalid", "2023").unwrap().value, None);

    // Ranges, functions, comparisons, conditional short-circuiting
    assert_eq!(base.cell("range_total", "2023").unwrap().value, Some(221.0));
    assert_eq!(
        base.cell("range_average", "2023").unwrap().value,
        Some(110.5)
    );
    assert_eq!(base.cell("even_median", "2023").unwrap().value, Some(110.5));
    assert_eq!(base.cell("odd_median", "2023").unwrap().value, Some(100.0));
    assert_eq!(base.cell("bounded", "2023").unwrap().value, Some(10.0));
    assert_eq!(base.cell("comparison", "2023").unwrap().value, Some(1.0));
    assert_eq!(
        base.cell("conditional_true", "2023").unwrap().value,
        Some(7.0)
    );
    assert_eq!(
        base.cell("conditional_false", "2023").unwrap().value,
        Some(8.0)
    );

    // Scoped self resolution
    assert_eq!(base.cell("stub_base", "stub").unwrap().value, Some(150.0));
    assert_eq!(base.cell("spread", "stub").unwrap().value, None);

    // Payload provenance, notes, dependents, links
    let mut pe = Engine::new(&view);
    let payload = PayloadBuilder::build(&view, &mut pe, 1).unwrap();
    let rev = payload
        .rows
        .iter()
        .find(|r| r.name == "analysis.revenue")
        .unwrap();
    assert_eq!(rev.note.as_deref(), Some("Fact rationale."));
    assert_eq!(
        rev.source.as_ref().unwrap().note.as_deref(),
        Some("Source context.")
    );
    assert_eq!(rev.cells[0].note.as_deref(), Some("Fact rationale."));
    assert_eq!(
        rev.cells[1].note.as_deref(),
        Some("Fact cell rationale.\n\nFact rationale.")
    );
    assert_eq!(rev.cells[2].note, None);
    assert_eq!(
        rev.cells[0]
            .source
            .as_ref()
            .unwrap()
            .details
            .keys()
            .collect::<Vec<_>>(),
        vec!["Page", "Document"]
    );

    let doubled = payload
        .rows
        .iter()
        .find(|r| r.name == "analysis.doubled")
        .unwrap();
    assert!(doubled.cells[0].contra);
    assert_eq!(doubled.cells[0].display, "(200)");
    assert_eq!(doubled.cells[0].exact.as_deref(), Some("200"));
    assert_eq!(doubled.cells[0].display_exact.as_deref(), Some("-200"));

    // Dependents
    assert!(
        rev.cells[0]
            .dependents
            .iter()
            .any(|d| d.line == "analysis.summary.tripled"
                && d.source_view.as_deref() == Some("analysis/summary"))
    );
    assert!(
        rev.cells[0]
            .dependents
            .iter()
            .any(|d| d.line == "analysis.positive_revenue" && d.hidden)
    );

    // Checks
    let mut ce = Engine::new(&view);
    let checks = ce.run_checks(None).unwrap();
    assert!(
        !checks
            .iter()
            .find(|c| c.name == "missing input" && c.period == "2023")
            .unwrap()
            .passed
    );
    assert!(
        !checks
            .iter()
            .any(|c| c.name == "change" && c.period == "2023")
    );
    assert!(
        checks
            .iter()
            .find(|c| c.name == "change" && c.period == "2025")
            .unwrap()
            .passed
    );
    assert!(
        !checks
            .iter()
            .find(|c| c.name == "invalid change" && c.period == "2023")
            .unwrap()
            .passed
    );

    // Override on sourced fact rejected
    let bad = BookFixture::new(true);
    let err = Book::load_disk(&bad.folder.root).err().unwrap().message();
    assert!(err.contains("cannot replace sourced fact"));
}

#[test]
fn sensitivities_and_duplicate_checks() {
    let fixture = BookFixture::new(false);
    fixture.folder.write(
        "sensitivities.yaml",
        "sensitivities:\n  value_grid:\n    title: Value grid\n    output:\n      line: analysis.doubled\n      column: 2023\n    inputs:\n      - line: analysis.revenue\n        column: 2023\n        label: Revenue\n        values: [5, 10]\n      - line: analysis.doubled\n        column: 2025\n        label: Limit\n        values: [9, 21]\n    valid: analysis.revenue[\"2023\"] < analysis.doubled[\"2025\"]\n",
    );
    fixture
        .folder
        .append("analysis/view.yaml", "\nsensitivities: [value_grid]");
    let book = Book::load_disk(&fixture.folder.root).unwrap();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let mut engine = Engine::new(&view);
    let payload = PayloadBuilder::build(&view, &mut engine, 1).unwrap();
    let sens = &payload.sensitivities[0];
    assert_eq!(sens.cells[0][0].exact.as_deref(), Some("10"));
    assert!(!sens.cells[0][1].valid);
    assert_eq!(sens.cells[1][1].exact.as_deref(), Some("20"));
    assert_eq!(sens.output_line, "analysis.doubled");

    // Duplicate check names kept independent
    let dup_checks = vec![
        Check {
            name: "dup".to_string(),
            scope: view.scope.clone(),
            expression: expr::parse("1").unwrap(),
            text: "1".to_string(),
            expect: 1.0,
            tolerance: 0.0,
            note: None,
        },
        Check {
            name: "dup".to_string(),
            scope: view.scope.clone(),
            expression: expr::parse("2").unwrap(),
            text: "2".to_string(),
            expect: 1.0,
            tolerance: 0.0,
            note: None,
        },
    ];
    let cp =
        PayloadBuilder::build_checks(&view, &mut Engine::new(&view), Some(&dup_checks)).unwrap();
    assert!(cp[0].passed);
    assert!(!cp[1].passed);
}

#[test]
fn view_axis_transpose_comparison_and_labels() {
    let f = ViewFixture::new();
    f.write_statement();
    let upright = f.payload("statement").unwrap();
    f.append("statement/view.yaml", "transpose: true");
    let transposed = f.payload("statement").unwrap();

    assert_eq!(
        upright
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Revenue", "Cost of revenue", "Gross profit"]
    );
    assert_eq!(
        transposed
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        vec!["2024", "2025"]
    );
    assert_eq!(
        transposed
            .columns
            .iter()
            .map(|c| c.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["fact", "fact", "formula"]
    );

    let f2 = ViewFixture::new();
    f2.write_comparison(None);
    let comps = f2.payload("comps").unwrap();
    assert_eq!(
        comps
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Alpha", "BETA"]
    );
    assert_eq!(comps.rows[0].cells[0].line, "alpha::metrics.revenue");
    assert_eq!(comps.rows[1].cells[0].line, "beta::metrics.revenue");
    assert_eq!(comps.rows[0].cells[1].column, "alpha::metrics.double");
    assert_eq!(comps.rows[1].cells[1].column, "beta::metrics.double");
    assert_eq!(comps.columns[1].kind, "metric");
    assert!(comps.columns[1].formula.is_none());
}

#[test]
fn formula_inspection_and_wildcards() {
    let f = ViewFixture::new();
    f.write_comparison(None);
    f.write_spread("median(books::metrics.revenue[\"2025\"])");
    let payload = f.payload("summary").unwrap();
    assert_eq!(payload.rows[0].cells[0].exact.as_deref(), Some("200"));
    let fp = payload.rows[0].cells[0].formula.as_ref().unwrap();
    assert_eq!(
        fp.text,
        "median(alpha::metrics.revenue[\"2025\"], beta::metrics.revenue[\"2025\"])"
    );
    assert_eq!(
        fp.references
            .iter()
            .map(|r| r.line.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha::metrics.revenue", "beta::metrics.revenue"]
    );

    // Wildcard outside aggregate rejected
    let f2 = ViewFixture::new();
    f2.write_comparison(None);
    f2.write_spread("books::metrics.revenue[\"2025\"] * 2");
    let err = f2.payload("summary").unwrap_err().message();
    assert!(err.contains("only sum, min, max, average, or median"));
}

#[test]
fn json_encoding_terminal_vs_html_safe() {
    #[derive(serde::Serialize)]
    struct Sample {
        a: f64,
        b: f64,
        f: f64,
        s: String,
    }
    let sample = Sample {
        a: 1.0,
        b: 100.0,
        f: -0.0,
        s: "\"\\/\x08\x0C\n\r\t\0\x01\x1F\x7Fa<b&c+d'eé🚀".to_string(),
    };
    let html_json = to_json_html_safe(&sample).unwrap();
    let term_json = to_json_terminal(&sample).unwrap();
    assert_eq!(
        html_json,
        r#"{"a":1,"b":100,"f":-0,"s":"\u0022\\/\b\f\n\r\t\u0000\u0001\u001F\u007Fa\u003Cb\u0026c\u002Bd\u0027e\u00E9\uD83D\uDE80"}"#
    );
    assert_eq!(
        term_json,
        "{\"a\":1,\"b\":100,\"f\":-0,\"s\":\"\\\"\\\\/\\b\\f\\n\\r\\t\\u0000\\u0001\\u001F\x7Fa<b&c+d'eé🚀\"}"
    );
}

#[test]
fn formula_line_note_preserved_under_applies_to_facts_column_formula() {
    let f = ViewFixture::new();
    f.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nunits: millions\nnavigation: [s]\n",
    );
    f.write(
        "s/facts/f.csv",
        "line_item,FY,H1_prior,H1_curr\nrev,100,40,60\n",
    );
    f.write(
        "s/facts/f.yaml",
        "table:\n  title: F\ndefaults:\n  units: millions\n",
    );
    f.write(
        "s/formulas.yaml",
        "formulas:\n  adj:\n    formula: rev * 2\n    note: Adjusted note.\ncolumn_formulas:\n  ltm:\n    formula: self[\"FY\"] - self[\"H1_prior\"] + self[\"H1_curr\"]\n    applies_to: facts\n    note: Column note.\n",
    );
    f.write(
        "s/view.yaml",
        "title: S\ncolumns: [FY, ltm]\nrows:\n  - line: rev\n  - line: adj\n",
    );

    let payload = f.payload("s").unwrap();
    let rev = payload.rows.iter().find(|r| r.name == "s.rev").unwrap();
    let adj = payload.rows.iter().find(|r| r.name == "s.adj").unwrap();
    assert_eq!(rev.cells[1].note, None);
    assert_eq!(adj.cells[0].note.as_deref(), Some("Adjusted note."));
    assert_eq!(adj.cells[1].note.as_deref(), Some("Adjusted note."));
}
