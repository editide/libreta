mod common;

use common::{TempFolder, ViewFixture};
use libreta_core::expr::{self, Expr};
use libreta_core::{Book, Check, Engine, PayloadBuilder, RowPayload, View, ViewPayload};

struct BookFixture {
    folder: TempFolder,
}

impl BookFixture {
    fn new() -> Self {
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
        let formulas = "\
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
";
        folder.write("analysis/formulas.yaml", formulas);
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

    fn load(&self) -> Book {
        Book::load_disk(&self.folder.root).unwrap()
    }

    fn view<'a>(&self, book: &'a Book) -> View<'a> {
        View::load(book, &self.folder.path_to("analysis")).unwrap()
    }
}

fn build(view: &View) -> ViewPayload {
    PayloadBuilder::build(view, &mut Engine::new(view), 1).unwrap()
}

fn row<'a>(payload: &'a ViewPayload, name: &str) -> &'a RowPayload {
    payload.rows.iter().find(|r| r.name == name).unwrap()
}

#[test]
fn an_aggregate_takes_a_range_as_its_only_argument() {
    let Expr::Function { name, arguments } =
        expr::parse("max(revenue[\"2023\":\"2025\"])").unwrap()
    else {
        panic!("expected a function");
    };
    assert_eq!(name, "max");
    assert_eq!(arguments.len(), 1);
    assert!(matches!(arguments[0], Expr::Range { .. }));
}

#[test]
fn sensitivity_names_its_output_and_input_coordinates_and_leaves_the_book_alone() {
    let fixture = BookFixture::new();
    fixture.folder.write(
        "sensitivities.yaml",
        "sensitivities:\n  value_grid:\n    title: Value grid\n    output:\n      line: analysis.doubled\n      column: 2023\n    inputs:\n      - line: analysis.revenue\n        column: 2023\n        label: Revenue\n        values: [5, 10]\n      - line: analysis.doubled\n        column: 2025\n        label: Limit\n        values: [9, 21]\n    valid: analysis.revenue[\"2023\"] < analysis.doubled[\"2025\"]\n",
    );
    fixture
        .folder
        .append("analysis/view.yaml", "\nsensitivities: [value_grid]");
    let book = fixture.load();
    let view = fixture.view(&book);
    let payload = build(&view);

    assert_eq!(payload.sensitivities.len(), 1);
    let sensitivity = &payload.sensitivities[0];
    let view_id = Some(view.id.as_str());
    assert_eq!(sensitivity.output_line, "analysis.doubled");
    assert_eq!(sensitivity.output_column, "2023");
    assert_eq!(sensitivity.output_source_view.as_deref(), view_id);
    assert_eq!(sensitivity.inputs.len(), 2);
    assert_eq!(sensitivity.inputs[0].source_view.as_deref(), view_id);
    assert_eq!(sensitivity.inputs[1].source_view.as_deref(), view_id);
    assert_eq!(
        Engine::new(&view).value("doubled", "2023").unwrap(),
        Some(200.0)
    );
}

#[test]
fn cells_report_the_kind_and_units_of_whatever_defines_them() {
    let fixture = BookFixture::new();
    let book = fixture.load();
    let view = fixture.view(&book);
    let mut engine = Engine::new(&view);

    let fact = engine.cell("revenue", "2023").unwrap();
    assert_eq!(fact.kind, "fact");
    assert_eq!(fact.value, Some(100.0));
    assert_eq!(engine.cell("doubled", "2023").unwrap().kind, "formula");
    assert_eq!(engine.cell("revenue", "cagr").unwrap().kind, "formula");
    let blank = engine.cell("doubled", "cagr").unwrap();
    assert_eq!(blank.kind, "blank");
    assert_eq!(blank.units.as_deref(), Some("percent"));
    let formula_override = engine.cell("spread", "cagr").unwrap();
    assert_eq!(formula_override.kind, "formula");
    assert_eq!(formula_override.units.as_deref(), Some("millions"));
    let hardcode = engine.cell("seeded", "2023").unwrap();
    assert_eq!(hardcode.kind, "fact");
    assert!(hardcode.formula.is_none());
    assert!(hardcode.expression.is_none());

    assert_eq!(row(&build(&view), "analysis.revenue").cells[0].kind, "fact");
}

#[test]
fn a_reference_written_once_appears_once() {
    let fixture = BookFixture::new();
    fixture.folder.write(
        "checked/checks.yaml",
        "checks:\n  revenue_match:\n    formula: analysis.revenue - 100\n",
    );
    fixture.folder.write(
        "checked/view.yaml",
        "title: Checked\ncolumns: [2024]\nrows:\n  - line: analysis.revenue\n",
    );
    let book = fixture.load();
    let analysis = build(&fixture.view(&book));
    let linked = row(&analysis, "analysis.linked_growth");
    assert_eq!(linked.formula.as_ref().unwrap().references.len(), 1);
    assert_eq!(
        linked.cells[0].calculation.as_ref().unwrap().tokens.len(),
        1
    );
    let overridden = row(&analysis, "analysis.override_link");
    assert_eq!(
        overridden.cells[0]
            .calculation
            .as_ref()
            .unwrap()
            .tokens
            .len(),
        1
    );

    let summary_view = View::load(&book, &fixture.folder.path_to("analysis/summary")).unwrap();
    let summary = build(&summary_view);
    for name in ["analysis.summary.tripled", "analysis.doubled"] {
        let formula = row(&summary, name).formula.as_ref().unwrap();
        assert_eq!(formula.references.len(), 1, "{name}");
    }

    let checked_view = View::load(&book, &fixture.folder.path_to("checked")).unwrap();
    let checked = build(&checked_view);
    assert_eq!(checked.checks.len(), 1);
    let expression = checked.checks[0].expression.as_ref().unwrap();
    assert_eq!(expression.references.len(), 1);
}

#[test]
fn an_unresolved_check_has_no_delta() {
    let fixture = BookFixture::new();
    let book = fixture.load();
    let view = fixture.view(&book);
    let results = Engine::new(&view).run_checks(None).unwrap();

    let unresolved: Vec<_> = results
        .iter()
        .filter(|r| r.name == "missing input" && r.period == "2023")
        .collect();
    assert_eq!(unresolved.len(), 1);
    assert!(!unresolved[0].passed);
    assert_eq!(unresolved[0].delta, None);
}

#[test]
fn checks_sharing_a_name_each_report_every_period() {
    let fixture = BookFixture::new();
    let book = fixture.load();
    let view = fixture.view(&book);
    let checks = ["1", "2"].map(|text| Check {
        name: "duplicate".to_string(),
        scope: view.scope.clone(),
        expression: expr::parse(text).unwrap(),
        text: text.to_string(),
        expect: 1.0,
        tolerance: 0.0,
        note: None,
    });
    let payloads =
        PayloadBuilder::build_checks(&view, &mut Engine::new(&view), Some(&checks)).unwrap();

    assert_eq!(payloads.len(), 2);
    assert!(payloads[0].passed);
    assert_eq!(payloads[0].periods, vec!["2023", "2025"]);
    assert!(!payloads[1].passed);
    assert_eq!(payloads[1].periods, vec!["2023", "2025"]);
}

#[test]
fn a_line_item_marked_missing_zero_displays_as_the_dash() {
    let fixture = BookFixture::new();
    fixture.folder.write(
        "analysis/facts/charges.csv",
        "line_item,2023,2024\nfine,,7\n",
    );
    fixture.folder.write(
        "analysis/facts/charges.yaml",
        "table:\n  title: Charges\nline_items:\n  fine:\n    label: Fine\n    missing: zero\n",
    );
    fixture.folder.write(
        "analysis/view.yaml",
        "title: Charges\ncolumns: [2023, 2024]\nrows:\n  - line: fine\n",
    );
    let book = fixture.load();
    let payload = build(&fixture.view(&book));

    let fine = row(&payload, "analysis.fine");
    assert_eq!(fine.cells[0].display, "-");
    assert_eq!(fine.cells[0].exact.as_deref(), Some("0"));
    assert_eq!(fine.cells[1].display, "7");
}

#[test]
fn comparison_selects_the_same_line_inside_each_included_book() {
    let fixture = ViewFixture::new();
    fixture.write_comparison(None);
    let payload = fixture.payload("comps").unwrap();

    assert_eq!(
        payload
            .rows
            .iter()
            .map(|r| (r.kind.as_str(), r.name.as_str(), r.label.as_str()))
            .collect::<Vec<_>>(),
        vec![("book", "alpha", "Alpha"), ("book", "beta", "BETA")]
    );
    assert_eq!(
        payload
            .columns
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Revenue", "Doubled"]
    );
    for (index, expected) in [["100", "200"], ["300", "600"]].iter().enumerate() {
        assert_eq!(
            payload.rows[index]
                .cells
                .iter()
                .map(|c| c.exact.as_deref().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn an_expanded_wildcard_reference_spans_its_own_text() {
    let fixture = ViewFixture::new();
    fixture.write_comparison(None);
    fixture.write_spread("median(books::metrics.revenue[\"2025\"])");
    let payload = fixture.payload("summary").unwrap();

    let formula = payload.rows[0].cells[0].formula.as_ref().unwrap();
    assert_eq!(
        formula
            .references
            .iter()
            .map(|r| &formula.text[r.start..r.start + r.length])
            .collect::<Vec<_>>(),
        vec![
            "alpha::metrics.revenue[\"2025\"]",
            "beta::metrics.revenue[\"2025\"]"
        ]
    );
}
