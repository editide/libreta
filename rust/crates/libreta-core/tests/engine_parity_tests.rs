mod common;

use std::collections::HashMap;

use common::{TempFolder, ViewFixture};
use libreta_core::{Book, Engine, PayloadBuilder, SourceRegionPayload, View};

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

    fn load_view(&self) -> (Book, String) {
        (
            Book::load_disk(&self.folder.root).unwrap(),
            "analysis".to_string(),
        )
    }
}

struct ConditionalPayloadFixture {
    folder: TempFolder,
}

impl ConditionalPayloadFixture {
    fn new(select_broken: bool) -> Self {
        let folder = TempFolder::new();
        folder.write(
            "book.yaml",
            "name: Test\nshort_name: Test\nunits: millions\nnavigation: []\n",
        );
        folder.write(
            "formats.yaml",
            "defaults:\n  unresolved: \"—\"\nformats:\n  millions:\n    decimals: 2\n",
        );
        folder.write("v/facts/inputs.csv", "line_item,2024,2025\nseed,1,2\n");
        folder.write(
            "v/facts/inputs.yaml",
            "table:\n  title: Inputs\ndefaults:\n  units: millions\nline_items:\n  seed:\n    label: Seed\n",
        );
        folder.write(
            "v/formulas.yaml",
            if select_broken {
                "formulas:\n  result:\n    formula: if(1, broken, 7)\n  broken:\n    formula: sum(result[\"missing\":\"2025\"])\n"
            } else {
                "formulas:\n  selected_true:\n    formula: if(1, 7, broken)\n  selected_false:\n    formula: if(0, broken, 8)\n  switched:\n    formula: if(seed < 2, left, right)\n  overridden:\n    formula: left\n  left:\n    formula: seed + 10\n  right:\n    formula: seed + 20\n  broken:\n    formula: sum(selected_true[\"missing\":\"2025\"])\ncell_overrides:\n  overridden:\n    2025:\n      formula: if(1, right, broken)\n"
            },
        );
        folder.write(
            "v/view.yaml",
            if select_broken {
                "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: result\n"
            } else {
                "title: Review\ncolumns: [2024, 2025]\nrows:\n  - line: selected_true\n  - line: selected_false\n  - line: switched\n  - line: overridden\n"
            },
        );
        Self { folder }
    }
}

#[test]
fn trial_substitutions_replace_facts_and_formulas_without_changing_the_base_engine() {
    let fixture = BookFixture::new(false);
    let book = Book::load_disk(&fixture.folder.root).unwrap();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();

    let mut base = Engine::new(&view);
    let mut fact_subs = HashMap::new();
    fact_subs.insert(("analysis.revenue".to_string(), "2023".to_string()), 7.0);
    let mut fact_trial = Engine::with_substitutions(&view, fact_subs);

    let mut formula_subs = HashMap::new();
    formula_subs.insert(("analysis.doubled".to_string(), "2023".to_string()), 11.0);
    let mut formula_trial = Engine::with_substitutions(&view, formula_subs);

    assert_eq!(fact_trial.value("doubled", "2023").unwrap(), Some(14.0));
    let replaced = formula_trial.cell("doubled", "2023").unwrap();
    assert_eq!(replaced.value, Some(11.0));
    assert_eq!(replaced.kind, "trial");
    assert_eq!(base.value("doubled", "2023").unwrap(), Some(200.0));
}

#[test]
fn one_input_sensitivity_propagates_across_views() {
    let fixture = BookFixture::new(false);
    fixture.folder.write(
        "sensitivities.yaml",
        "sensitivities:\n  linked:\n    output:\n      line: analysis.taxed\n      column: 2023\n    inputs:\n      - line: model_assumptions.revenue_growth\n        column: 2023\n        values: [0.2, 0.3]\n",
    );
    fixture
        .folder
        .append("analysis/summary/view.yaml", "\nsensitivities: [linked]");
    let book = Book::load_disk(&fixture.folder.root).unwrap();
    let view = View::load(&book, &fixture.folder.path_to("analysis/summary")).unwrap();
    let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();
    let sens = &payload.sensitivities[0];
    assert_eq!(sens.cells.len(), 1);
    assert_eq!(
        sens.cells[0]
            .iter()
            .map(|c| c.exact.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("20"), Some("30")]
    );
    assert_eq!(sens.inputs[0].line, "model_assumptions.revenue_growth");
    assert_eq!(
        sens.inputs[0].source_view.as_deref(),
        Some(view.id.as_str())
    );
}

#[test]
fn sensitivity_rejects_unknown_columns_even_when_the_formula_is_constant() {
    let fixture = BookFixture::new(false);
    fixture.folder.write(
        "sensitivities.yaml",
        "sensitivities:\n  typo:\n    output:\n      line: model_assumptions.revenue_growth\n      column: Typo\n    inputs:\n      - line: analysis.revenue\n        column: 2023\n        values: [1]\n",
    );
    fixture
        .folder
        .append("analysis/view.yaml", "\nsensitivities: [typo]");
    let book = Book::load_disk(&fixture.folder.root).unwrap();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let err = PayloadBuilder::build(&view, &mut Engine::new(&view), 1)
        .unwrap_err()
        .message();
    assert!(err.contains("unknown output column 'Typo'"), "got: {err}");
}

#[test]
fn sensitivity_keeps_other_trials_when_one_trial_throws() {
    let fixture = BookFixture::new(false);
    fixture.folder.write(
        "sensitivities.yaml",
        "sensitivities:\n  guarded:\n    output:\n      line: analysis.doubled\n      column: 2023\n    inputs:\n      - line: analysis.revenue\n        column: 2023\n        values: [5, 15]\n    valid: if(analysis.revenue[\"2023\"] < 10, 1, analysis.broken[\"2023\"])\n",
    );
    fixture
        .folder
        .append("analysis/view.yaml", "\nsensitivities: [guarded]");
    let book = Book::load_disk(&fixture.folder.root).unwrap();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let sens = &PayloadBuilder::build(&view, &mut Engine::new(&view), 1)
        .unwrap()
        .sensitivities[0];
    assert_eq!(sens.cells[0][0].exact.as_deref(), Some("10"));
    assert!(!sens.cells[0][1].valid);
    assert!(
        sens.cells[0][1]
            .unavailable_reason
            .as_deref()
            .unwrap()
            .contains("could not be calculated")
    );
}

#[test]
fn sensitivity_rejects_canonical_duplicate_inputs_and_keeps_zero_outputs() {
    let fixture = BookFixture::new(false);
    fixture.folder.write(
        "analysis/sensitivities.yaml",
        "sensitivities:\n  duplicate:\n    output:\n      line: analysis.doubled\n      column: 2023\n    inputs:\n      - line: analysis.revenue\n        column: 2023\n        values: [0]\n      - line: revenue\n        column: 2023\n        values: [0]\n",
    );
    fixture
        .folder
        .append("analysis/view.yaml", "\nsensitivities: [duplicate]");
    let dup_book = Book::load_disk(&fixture.folder.root).unwrap();
    let dup_view = View::load(&dup_book, &fixture.folder.path_to("analysis")).unwrap();
    let err = PayloadBuilder::build(&dup_view, &mut Engine::new(&dup_view), 1)
        .unwrap_err()
        .message();
    assert!(err.contains("repeats an input coordinate"), "got: {err}");

    fixture.folder.write(
        "analysis/sensitivities.yaml",
        "sensitivities:\n  zero:\n    output:\n      line: analysis.doubled\n      column: 2023\n    inputs:\n      - line: analysis.revenue\n        column: 2023\n        values: [0]\n",
    );
    let view_yaml = std::fs::read_to_string(fixture.folder.path_to("analysis/view.yaml")).unwrap();
    fixture.folder.write(
        "analysis/view.yaml",
        &view_yaml.replace("sensitivities: [duplicate]", "sensitivities: [zero]"),
    );
    let zero_book = Book::load_disk(&fixture.folder.root).unwrap();
    let zero_view = View::load(&zero_book, &fixture.folder.path_to("analysis")).unwrap();
    let zero = &PayloadBuilder::build(&zero_view, &mut Engine::new(&zero_view), 1)
        .unwrap()
        .sensitivities[0]
        .cells[0][0];
    assert!(zero.valid);
    assert_eq!(zero.exact.as_deref(), Some("0"));
    assert!(zero.unavailable_reason.is_none());
}

#[test]
fn column_formula_cell_keeps_its_line_units_and_resolves_explicit_coordinates() {
    let fixture = BookFixture::new(false);
    let (book, _) = fixture.load_view();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let mut engine = Engine::new(&view);

    assert_eq!(
        engine
            .cell("linked_growth", "latest")
            .unwrap()
            .units
            .as_deref(),
        Some("percent")
    );
    assert_eq!(
        engine
            .cell("linked_growth", "cagr")
            .unwrap()
            .units
            .as_deref(),
        Some("percent")
    );
    assert_eq!(
        engine.cell("doubled", "latest").unwrap().units.as_deref(),
        Some("millions")
    );
    assert_eq!(engine.cell("spread", "2023").unwrap().value, Some(21.0));
}

#[test]
fn payload_preserves_provenance_notes_and_dependents_in_full() {
    let fixture = BookFixture::new(false);
    let (book, _) = fixture.load_view();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();

    // Provenance
    assert_eq!(
        payload
            .columns
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["2023", "2025", "CAGR", "Pointer"]
    );
    let rev = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".revenue"))
        .unwrap();
    let src = rev.cells[0].source.as_ref().unwrap();
    assert_eq!(src.image, "analysis/facts/source.png");
    assert_eq!(
        src.region,
        Some(SourceRegionPayload {
            x: 10,
            y: 20,
            width: 30,
            height: 40
        })
    );
    assert_eq!(src.details["Page"].as_deref(), Some("F-6"));
    assert_eq!(rev.cells[2].kind, "formula");
    assert_eq!(rev.cells[2].units, "percent");
    assert!(rev.cells[2].source.is_none());
    assert!(rev.cells[2].calculation.is_some());
    let seeded = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".seeded"))
        .unwrap();
    assert_eq!(seeded.cells[0].kind, "fact");
    assert!(seeded.cells[0].formula.is_none());
    assert!(seeded.cells[0].calculation.is_none());

    // Notes
    assert_eq!(
        payload.columns[2].note.as_deref(),
        Some("Calculated column rationale.")
    );
    let doubled = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".doubled"))
        .unwrap();
    assert_eq!(doubled.note.as_deref(), Some("Formula rationale."));
    assert_eq!(doubled.cells[0].note.as_deref(), Some("Formula rationale."));
    assert_eq!(
        doubled.cells[1].note.as_deref(),
        Some("Formula cell rationale.\n\nFormula rationale.")
    );
    let spread = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".spread"))
        .unwrap();
    assert_eq!(spread.cells[2].note.as_deref(), Some("Override rationale."));

    // Dependents (all 6 assertions)
    let deps = &rev.cells[0].dependents;
    assert!(deps.iter().any(|d| d.line == "analysis.doubled"
        && d.column == "2023"
        && d.value == "200"
        && d.source_view.is_none()
        && !d.hidden));
    assert!(
        deps.iter()
            .any(|d| d.line == "analysis.spread" && d.column == "2025")
    );
    assert!(deps.iter().any(|d| d.line == "analysis.revenue"
        && d.column == "analysis.cagr"
        && d.column_label == "CAGR"
        && d.kind == "formula"));
    assert!(deps.iter().any(|d| d.line == "analysis.summary.tripled"
        && d.source_view.as_deref() == Some("analysis/summary")));
    assert!(
        deps.iter()
            .any(|d| d.line == "analysis.positive_revenue" && d.hidden)
    );
    let taxed = payload
        .rows
        .iter()
        .find(|r| r.name == "analysis.taxed")
        .unwrap();
    assert!(taxed.cells[2].dependents.is_empty());
}

#[test]
fn payload_identifies_rows_and_cells_linked_across_views_and_scopes() {
    let fixture = BookFixture::new(false);
    let (book, _) = fixture.load_view();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();

    // PayloadIdentifiesRowsPresentedFromAnotherView
    let linked_row = payload
        .rows
        .iter()
        .find(|r| r.name == "model_assumptions.revenue_growth")
        .unwrap();
    assert_eq!(linked_row.source_view.as_deref(), Some("model-assumptions"));
    assert!(
        payload
            .rows
            .iter()
            .find(|r| r.name == "analysis.revenue")
            .unwrap()
            .source_view
            .is_none()
    );
    let linked_formula = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".linked_growth"))
        .unwrap();
    assert_eq!(
        linked_formula.formula.as_ref().unwrap().references[0]
            .source_view
            .as_deref(),
        Some("model-assumptions")
    );
    assert_eq!(
        linked_formula.cells[0].calculation.as_ref().unwrap().tokens[0]
            .source_view
            .as_deref(),
        Some("model-assumptions")
    );

    // PayloadMarksCellsThatOnlyReferenceAnotherViewAsLinked
    assert_eq!(
        linked_formula.cells[0].source_view.as_deref(),
        Some("model-assumptions")
    );
    let scoped_self_alias = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".stub_base"))
        .unwrap();
    assert!(scoped_self_alias.cells[3].source_view.is_none());
    assert!(scoped_self_alias.cells[3].linked);
    assert!(
        payload
            .rows
            .iter()
            .find(|r| r.name.ends_with(".doubled"))
            .unwrap()
            .cells[0]
            .source_view
            .is_none()
    );
    assert!(
        payload
            .rows
            .iter()
            .find(|r| r.name.ends_with(".taxed"))
            .unwrap()
            .cells[0]
            .source_view
            .is_none()
    );
    assert!(
        payload
            .rows
            .iter()
            .find(|r| r.name == "analysis.revenue")
            .unwrap()
            .cells[0]
            .source_view
            .is_none()
    );

    // PayloadPreservesOverrideReferencesAndExpandsHiddenFormulaInputs
    let overridden = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".override_link"))
        .unwrap();
    let tok = &overridden.cells[0].calculation.as_ref().unwrap().tokens[0];
    assert_eq!(
        tok.dependency.as_deref(),
        Some("model_assumptions.revenue_growth")
    );
    assert_eq!(tok.source_view.as_deref(), Some("model-assumptions"));
    let taxed = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".taxed"))
        .unwrap();
    let inter = taxed.cells[0]
        .calculation
        .as_ref()
        .unwrap()
        .tokens
        .iter()
        .find(|t| t.dependency.is_some())
        .unwrap();
    assert!(
        inter
            .dependency
            .as_deref()
            .unwrap()
            .ends_with(".positive_revenue")
    );
    let exp_id = inter.expansion_id.as_ref().unwrap();
    assert!(
        payload.calculations[exp_id]
            .tokens
            .iter()
            .find(|t| t.dependency.is_some())
            .unwrap()
            .dependency
            .as_deref()
            .unwrap()
            .ends_with(".revenue")
    );
    let ref_pos = taxed.cells[0]
        .formula
        .as_ref()
        .unwrap()
        .references
        .iter()
        .find(|r| r.line.ends_with(".positive_revenue"))
        .unwrap();
    assert_eq!(
        payload.formulas[ref_pos.formula_id.as_ref().unwrap()].text,
        "max(revenue, 0)"
    );

    // PayloadTreatsLinesInheritedFromAnEnclosingScopeAsLocal & PayloadLinksFormulaInputsDrawnFromAnEnclosingView
    let summary_view = View::load(&book, &fixture.folder.path_to("analysis/summary")).unwrap();
    let summary = PayloadBuilder::build(&summary_view, &mut Engine::new(&summary_view), 1).unwrap();
    assert!(
        summary
            .rows
            .iter()
            .find(|r| r.name == "analysis.revenue")
            .unwrap()
            .source_view
            .is_none()
    );
    assert!(
        summary
            .rows
            .iter()
            .find(|r| r.name.ends_with(".doubled"))
            .unwrap()
            .source_view
            .is_none()
    );
    assert_eq!(
        summary
            .rows
            .iter()
            .find(|r| r.name == "model_assumptions.revenue_growth")
            .unwrap()
            .source_view
            .as_deref(),
        Some("model-assumptions")
    );
    let tripled = summary
        .rows
        .iter()
        .find(|r| r.name.ends_with(".tripled"))
        .unwrap();
    assert!(tripled.source_view.is_none());
    assert_eq!(
        tripled.formula.as_ref().unwrap().references[0]
            .source_view
            .as_deref(),
        Some("analysis")
    );
    assert_eq!(
        tripled.cells[0].calculation.as_ref().unwrap().tokens[0]
            .source_view
            .as_deref(),
        Some("analysis")
    );
    let s_doubled = summary
        .rows
        .iter()
        .find(|r| r.name.ends_with(".doubled"))
        .unwrap();
    assert!(
        s_doubled.formula.as_ref().unwrap().references[0]
            .source_view
            .is_none()
    );
    assert_eq!(
        s_doubled.formula.as_ref().unwrap().references[0].label,
        "Revenue"
    );
    assert!(
        s_doubled.cells[0].calculation.as_ref().unwrap().tokens[0]
            .source_view
            .is_none()
    );
}

#[test]
fn payload_cross_scope_aliases_sources_and_navigation_order_linking() {
    // PayloadMarksCrossScopeAliasesAsLinkedWithoutASourceView
    let f1 = ViewFixture::new();
    f1.write(
        "book.yaml",
        "name: Bridge book\nshort_name: BRIDGE\nnavigation: [inputs]\n",
    );
    f1.write(
        "inputs/interim/facts/figures.csv",
        "line_item,H1 2025\nrevenue,323369\n",
    );
    f1.write(
        "inputs/interim/facts/figures.yaml",
        "table:\n  title: Interim figures\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f1.write(
        "inputs/formulas.yaml",
        "formulas:\n  revenue:\n    formula: 0\ncolumn_formulas:\n  reported_H1_2025:\n    formula: inputs.interim.self[\"H1 2025\"]\n",
    );
    f1.write(
        "inputs/view.yaml",
        "title: Inputs\ncolumns: [reported_H1_2025]\nrows:\n  - line: revenue\n",
    );
    let alias = &f1.payload("inputs").unwrap().rows[0].cells[0];
    assert!(alias.linked);
    assert!(alias.source_view.is_none());

    // PayloadCarriesTheSourceBehindALinkedFact
    let f2 = ViewFixture::new();
    f2.write(
        "book.yaml",
        "name: Link book\nshort_name: LINK\nnavigation: [inputs, spread]\n",
    );
    f2.write(
        "inputs/facts/figures.csv",
        "line_item,2025\nrevenue,323369\n",
    );
    f2.write(
        "inputs/facts/figures.yaml",
        "table:\n  title: Reported figures\nsource:\n  url: https://example.com/filing\n  image: figures.png\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f2.write_bytes("inputs/facts/figures.png", &[1, 2, 3]);
    f2.write(
        "inputs/view.yaml",
        "title: Inputs\ncolumns: [\"2025\"]\nrows:\n  - line: revenue\n",
    );
    f2.write(
        "spread/formulas.yaml",
        "formulas:\n  revenue:\n    formula: inputs.revenue[\"2025\"]\n",
    );
    f2.write(
        "spread/view.yaml",
        "title: Spread\ncolumns: [\"2025\"]\nrows:\n  - line: revenue\n",
    );
    let alias2 = &f2.payload("spread").unwrap().rows[0].cells[0];
    assert!(alias2.linked);
    assert_eq!(alias2.source.as_ref().unwrap().table, "Reported figures");
    assert_eq!(
        alias2.source.as_ref().unwrap().url,
        "https://example.com/filing"
    );

    // PayloadLinksSharedAncestorFactsToTheViewPresentingTheirCoordinate
    let f3 = ViewFixture::new();
    f3.write(
        "book.yaml",
        "name: Shared inputs\nshort_name: SHARED\nnavigation:\n  - spread\n  - inputs/financials\n  - inputs/capitalization\n",
    );
    f3.write(
        "inputs/facts/financials.csv",
        "line_item,FY2025\nrevenue,100\n",
    );
    f3.write(
        "inputs/facts/financials.yaml",
        "table:\n  title: Financials\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f3.write(
        "inputs/facts/capitalization.csv",
        "line_item,Sep. 15 2026\nclosing_share_price,248.42\n",
    );
    f3.write(
        "inputs/facts/capitalization.yaml",
        "table:\n  title: Capitalization\nline_items:\n  closing_share_price:\n    label: Closing share price\n",
    );
    f3.write(
        "inputs/financials/view.yaml",
        "title: Financials\ncolumns: [FY2025]\nrows:\n  - line: revenue\n",
    );
    f3.write(
        "inputs/capitalization/view.yaml",
        "title: Capitalization\ncolumns: [Sep. 15 2026]\nrows:\n  - line: closing_share_price\n",
    );
    f3.write(
        "spread/formulas.yaml",
        "formulas:\n  revenue:\n    formula: inputs.revenue[\"FY2025\"]\n  closing_share_price:\n    formula: inputs.closing_share_price[\"Sep. 15 2026\"]\n",
    );
    f3.write("spread/view.yaml", "title: Spread\ncolumns: [Spread]\nrows:\n  - line: revenue\n  - line: closing_share_price\n");
    let p3 = f3.payload("spread").unwrap();
    assert_eq!(
        p3.rows[0].formula.as_ref().unwrap().references[0]
            .source_view
            .as_deref(),
        Some("inputs/financials")
    );
    let csp_ref = &p3.rows[1].formula.as_ref().unwrap().references[0];
    assert_eq!(
        csp_ref.source_view.as_deref(),
        Some("inputs/capitalization")
    );
    assert!(csp_ref.linked);
    assert_eq!(
        p3.rows[1].cells[0].calculation.as_ref().unwrap().tokens[0]
            .source_view
            .as_deref(),
        Some("inputs/capitalization")
    );

    // PayloadUsesNavigationOrderWhenSeveralViewsPresentTheSameCoordinate
    let f4 = ViewFixture::new();
    f4.write("book.yaml", "name: Shared inputs\nshort_name: SHARED\nnavigation: [spread, inputs/primary, inputs/secondary]\n");
    f4.write("inputs/facts/figures.csv", "line_item,2026\nrevenue,100\n");
    f4.write("inputs/facts/figures.yaml", "table:\n  title: Figures\n");
    for id in ["primary", "secondary"] {
        f4.write(
            &format!("inputs/{id}/view.yaml"),
            "title: Inputs\ncolumns: [2026]\nrows:\n  - line: revenue\n",
        );
    }
    f4.write(
        "spread/formulas.yaml",
        "formulas:\n  revenue:\n    formula: inputs.revenue[\"2026\"]\n",
    );
    f4.write(
        "spread/view.yaml",
        "title: Spread\ncolumns: [Spread]\nrows:\n  - line: revenue\n",
    );
    assert_eq!(
        f4.payload("spread").unwrap().rows[0]
            .formula
            .as_ref()
            .unwrap()
            .references[0]
            .source_view
            .as_deref(),
        Some("inputs/primary")
    );

    // PayloadLinksToAViewThatActuallyPresentsTheReferencedCoordinate
    let f5 = ViewFixture::new();
    f5.write(
        "book.yaml",
        "name: Shared inputs\nshort_name: SHARED\nnavigation: [spread, inputs, inputs/detail]\n",
    );
    f5.write(
        "inputs/facts/figures.csv",
        "line_item,2026\nrevenue,100\nexpense,40\n",
    );
    f5.write("inputs/facts/figures.yaml", "table:\n  title: Figures\n");
    f5.write(
        "inputs/view.yaml",
        "title: Inputs\ncolumns: [2026]\nrows:\n  - line: expense\n",
    );
    f5.write(
        "inputs/detail/view.yaml",
        "title: Detail\ncolumns: [2026]\nrows:\n  - line: revenue\n",
    );
    f5.write(
        "spread/formulas.yaml",
        "formulas:\n  result:\n    formula: inputs.revenue[\"2026\"]\n",
    );
    f5.write(
        "spread/view.yaml",
        "title: Spread\ncolumns: [Spread]\nrows:\n  - line: result\n",
    );
    let res5 = &f5.payload("spread").unwrap().rows[0];
    let ref5 = &res5.formula.as_ref().unwrap().references[0];
    assert_eq!(ref5.source_view.as_deref(), Some("inputs/detail"));
    assert_eq!(res5.cells[0].source_view.as_deref(), Some("inputs/detail"));
    assert_eq!(
        res5.cells[0].calculation.as_ref().unwrap().tokens[0]
            .source_view
            .as_deref(),
        Some("inputs/detail")
    );
    assert_eq!(
        f5.payload("inputs/detail").unwrap().rows[0].cells[0].line,
        ref5.line
    );

    // PayloadKeepsCrossScopeReferencesLinkedWithoutAPresentingView
    let f6 = ViewFixture::new();
    f6.write(
        "book.yaml",
        "name: Hidden inputs\nshort_name: HIDDEN\nnavigation: [spread]\n",
    );
    f6.write("inputs/facts/figures.csv", "line_item,2026\nrevenue,100\n");
    f6.write("inputs/facts/figures.yaml", "table:\n  title: Figures\n");
    f6.write(
        "spread/formulas.yaml",
        "formulas:\n  revenue:\n    formula: inputs.revenue[\"2026\"]\n",
    );
    f6.write(
        "spread/view.yaml",
        "title: Spread\ncolumns: [Spread]\nrows:\n  - line: revenue\n",
    );
    let p6 = f6.payload("spread").unwrap();
    let ref6 = &p6.rows[0].formula.as_ref().unwrap().references[0];
    assert!(ref6.source_view.is_none());
    assert!(ref6.linked);
}

#[test]
fn payload_conditional_short_circuit_and_invalid_branch_rejection() {
    let fixture = BookFixture::new(false);
    let (book, _) = fixture.load_view();
    let view = View::load(&book, &fixture.folder.path_to("analysis")).unwrap();
    let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();

    let cond = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".conditional_cycle"))
        .unwrap();
    assert_eq!(cond.cells[0].exact.as_deref(), Some("7"));
    let calc = cond.cells[0].calculation.as_ref().unwrap();
    assert!(!calc.tokens.iter().any(|t| {
        t.dependency
            .as_deref()
            .is_some_and(|d| d.ends_with(".broken"))
    }));
    assert!(calc.tokens.iter().any(|t| t.text == "not evaluated"));

    let inv_range = payload
        .rows
        .iter()
        .find(|r| r.name.ends_with(".conditional_invalid_range"))
        .unwrap();
    assert_eq!(inv_range.cells[0].exact.as_deref(), Some("7"));
    assert!(inv_range.cells[0].calculation.is_some());

    // PayloadReportsAnInvalidDependencyWhenItsConditionalBranchIsSelected
    let broken_fix = ConditionalPayloadFixture::new(true);
    let b2 = Book::load_disk(&broken_fix.folder.root).unwrap();
    let v2 = View::load(&b2, &broken_fix.folder.path_to("v")).unwrap();
    let err = PayloadBuilder::build(&v2, &mut Engine::new(&v2), 1)
        .unwrap_err()
        .message();
    assert!(err.contains("unknown column"), "got: {err}");
}

#[test]
fn checks_periods_skip_empty_references_and_notes() {
    // ChecksWithoutAViewUsePeriodsFromDescendantViews
    let fixture = BookFixture::new(false);
    fixture.folder.write(
        "orphan/checks.yaml",
        "checks:\n  constant:\n    formula: 1\n    expect: 1\n  change:\n    formula: 1 - prior(1)\n    expect: 0\n",
    );
    fixture.folder.write(
        "orphan/detail/view.yaml",
        "title: Detail\ncolumns: [2024, 2025]\nrows: []\n",
    );
    let b1 = Book::load_disk(&fixture.folder.root).unwrap();
    let v1 = View::load(&b1, &fixture.folder.path_to("analysis")).unwrap();
    let orphan_checks: Vec<_> = b1
        .checks
        .iter()
        .filter(|c| c.scope == "orphan")
        .cloned()
        .collect();
    let results = Engine::new(&v1).run_checks(Some(&orphan_checks)).unwrap();
    assert_eq!(
        results
            .iter()
            .filter(|r| r.name == "constant")
            .map(|r| r.period.as_str())
            .collect::<Vec<_>>(),
        vec!["2024", "2025"]
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| r.name == "change")
            .map(|r| r.period.as_str())
            .collect::<Vec<_>>(),
        vec!["2025"]
    );
    assert!(results.iter().all(|r| r.passed));

    // ChecksSkipPeriodsWhereNoneOfTheirFactsAreEntered
    let f2 = BookFixture::new(false);
    f2.folder.write(
        "tie/facts/balances.csv",
        "line_item,2023,2024,2025\ncurrent,40,,\nnon_current,60,,\ntotal,100,,\nlate,,,5\noffscreen,,,\n",
    );
    f2.folder.write(
        "tie/facts/balances.yaml",
        "table:\n  title: Balances\nline_items:\n  current:\n    label: Current\n  non_current:\n    label: Non-current\n  total:\n    label: Total\n  late:\n    label: Late\n  offscreen:\n    label: Offscreen\n",
    );
    f2.folder.write(
        "tie/formulas.yaml",
        "formulas:\n  components:\n    formula: current + non_current\n",
    );
    f2.folder.write(
        "tie/checks.yaml",
        "checks:\n  total:\n    formula: components - total\n  partial:\n    formula: total - late\n  never:\n    formula: offscreen\n",
    );
    f2.folder.write(
        "tie/view.yaml",
        "title: Tie\ncolumns: [2023, 2025]\nrows:\n  - line: total\n",
    );
    let b2 = Book::load_disk(&f2.folder.root).unwrap();
    let v2 = View::load(&b2, &f2.folder.path_to("tie")).unwrap();
    let cp2 = PayloadBuilder::build_checks(&v2, &mut Engine::new(&v2), None).unwrap();
    let total = cp2.iter().find(|c| c.name == "total").unwrap();
    assert_eq!(total.periods, vec!["2023"]);
    assert!(total.passed);
    let partial = cp2.iter().find(|c| c.name == "partial").unwrap();
    assert_eq!(partial.periods, vec!["2023", "2025"]);
    assert!(!partial.passed);
    let never = cp2.iter().find(|c| c.name == "never").unwrap();
    assert!(never.periods.is_empty());
    assert!(!never.passed);

    // CheckPayloadsCarryResolvedFormulaReferences
    let f3 = BookFixture::new(false);
    f3.folder.write(
        "summary/checks.yaml",
        "checks:\n  revenue_match:\n    formula: analysis.revenue - 100\n",
    );
    f3.folder.write(
        "summary/view.yaml",
        "title: Summary\ncolumns: [2024]\nrows:\n  - line: analysis.revenue\n",
    );
    let b3 = Book::load_disk(&f3.folder.root).unwrap();
    let v3 = View::load(&b3, &f3.folder.path_to("summary")).unwrap();
    let p3 = PayloadBuilder::build(&v3, &mut Engine::new(&v3), 1).unwrap();
    let expr = p3.checks[0].expression.as_ref().unwrap();
    assert_eq!(expr.text, "analysis.revenue - 100");
    assert_eq!(expr.references[0].line, "analysis.revenue");
    assert_eq!(expr.references[0].label, "Revenue");
    assert_eq!(expr.references[0].start, 0);
    assert_eq!(expr.references[0].length, "analysis.revenue".len());

    // CheckNotesReachTheirPayload
    let f4 = BookFixture::new(false);
    f4.folder.write(
        "analysis/checks.yaml",
        "checks:\n  rounded:\n    formula: revenue - 100\n    tolerance: 25\n    note: Disclosed only to the nearest 50.\n",
    );
    let b4 = Book::load_disk(&f4.folder.root).unwrap();
    let v4 = View::load(&b4, &f4.folder.path_to("analysis")).unwrap();
    let cp4 = PayloadBuilder::build_checks(&v4, &mut Engine::new(&v4), None).unwrap();
    assert_eq!(
        cp4[0].note.as_deref(),
        Some("Disclosed only to the nearest 50.")
    );
}

#[test]
fn missing_zero_sourced_facts_column_formulas_and_zero_formatting() {
    // MissingZeroFactsResolveEmptyPeriodsToZeroButNotCalculatedColumns
    let f1 = BookFixture::new(false);
    f1.folder.write(
        "charges/facts/statement.csv",
        "line_item,FY,H1 prior,H1 current\nrevenue,100,40,60\n",
    );
    f1.folder.write(
        "charges/facts/statement.yaml",
        "table:\n  title: Statement\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f1.folder
        .write("charges/facts/charges.csv", "line_item,FY\nfine,7\n");
    f1.folder.write(
        "charges/facts/charges.yaml",
        "table:\n  title: Charges\nline_items:\n  fine:\n    label: Fine\n    missing: zero\n    note: Recognized only in the second half of the fiscal year.\n",
    );
    f1.folder.write(
        "charges/formulas.yaml",
        "column_formulas:\n  LTM:\n    formula: self[\"FY\"] - self[\"H1 prior\"] + self[\"H1 current\"]\n    applies_to: facts\n",
    );
    f1.folder.write(
        "charges/view.yaml",
        "title: Charges\ncolumns: [FY, H1 prior, H1 current, LTM]\nrows:\n  - line: revenue\n  - line: fine\n",
    );
    let b1 = Book::load_disk(&f1.folder.root).unwrap();
    let v1 = View::load(&b1, &f1.folder.path_to("charges")).unwrap();
    let mut e1 = Engine::new(&v1);
    let stub = e1.cell("fine", "H1 prior").unwrap();
    let bridged = e1.cell("fine", "LTM").unwrap();
    assert_eq!(stub.value, Some(0.0));
    assert_eq!(stub.kind, "fact");
    assert!(stub.fact_cell.is_none());
    assert_eq!(bridged.value, Some(7.0));
    assert_eq!(bridged.kind, "formula");

    // SourcedFactsWinOverAColumnFormulaNamedLikeTheirHeader
    let f2 = BookFixture::new(false);
    f2.folder
        .write("analysis/facts/annual.csv", "line_item,Annual\nfee,120\n");
    f2.folder.write(
        "analysis/facts/annual.yaml",
        "table:\n  title: Annual\nline_items:\n  fee: {}\n",
    );
    f2.folder.write(
        "analysis/facts/monthly.csv",
        "line_item,Monthly\nsubscription,10\n",
    );
    f2.folder.write(
        "analysis/facts/monthly.yaml",
        "table:\n  title: Monthly\nline_items:\n  subscription: {}\n",
    );
    f2.folder.write(
        "analysis/formulas.yaml",
        "column_formulas:\n  Annual:\n    formula: self[\"Monthly\"] * 12\n    applies_to: facts\n  Monthly:\n    formula: self[\"Annual\"] / 12\n    applies_to: facts\n",
    );
    f2.folder.write("analysis/view.yaml", "title: Recurring\ncolumns: [Monthly, Annual]\nrows:\n  - line: fee\n  - line: subscription\n");
    let b2 = Book::load_disk(&f2.folder.root).unwrap();
    let v2 = View::load(&b2, &f2.folder.path_to("analysis")).unwrap();
    let mut e2 = Engine::new(&v2);
    assert_eq!(e2.cell("fee", "Annual").unwrap().value, Some(120.0));
    assert_eq!(e2.cell("fee", "Annual").unwrap().kind, "fact");
    assert_eq!(e2.cell("fee", "Monthly").unwrap().value, Some(10.0));
    assert_eq!(e2.cell("fee", "Monthly").unwrap().kind, "formula");
    assert_eq!(
        e2.cell("subscription", "Annual").unwrap().value,
        Some(120.0)
    );

    // MissingZeroCellsDisplayAsTheDash & TableDefaultsSetMissingForEveryLineItem
    let f3 = BookFixture::new(false);
    f3.folder.write(
        "analysis/facts/charges.csv",
        "line_item,2023,2024\nfine,,7\nfee,3,\n",
    );
    f3.folder.write(
        "analysis/facts/charges.yaml",
        "table:\n  title: Charges\ndefaults:\n  missing: zero\nline_items:\n  fine:\n    label: Fine\n  fee:\n    label: Fee\n    missing: blank\n",
    );
    f3.folder.write(
        "analysis/view.yaml",
        "title: Charges\ncolumns: [2023, 2024]\nrows:\n  - line: fine\n",
    );
    let b3 = Book::load_disk(&f3.folder.root).unwrap();
    let v3 = View::load(&b3, &f3.folder.path_to("analysis")).unwrap();
    let mut e3 = Engine::new(&v3);
    assert_eq!(e3.cell("fine", "2023").unwrap().value, Some(0.0));
    assert_eq!(e3.cell("fee", "2024").unwrap().value, None);
    let p3 = PayloadBuilder::build(&v3, &mut Engine::new(&v3), 1).unwrap();
    let fine = p3.rows.iter().find(|r| r.name.ends_with(".fine")).unwrap();
    assert_eq!(fine.cells[0].display, "-");
    assert_eq!(fine.cells[0].exact.as_deref(), Some("0"));
    assert_eq!(fine.cells[1].display, "7");

    // MissingSettingRejectsUnknownValues
    let f4 = BookFixture::new(false);
    f4.folder
        .write("analysis/facts/charges.csv", "line_item,2023\nfine,7\n");
    f4.folder.write(
        "analysis/facts/charges.yaml",
        "table:\n  title: Charges\nline_items:\n  fine:\n    label: Fine\n    missing: nil\n",
    );
    let err4 = Book::load_disk(&f4.folder.root).err().unwrap().message();
    assert!(err4.contains("line_items.fine.missing"), "got: {err4}");

    // FactOnlyColumnFormulasLetCalculatedLinesEvaluateTheirOwnFormula
    let f5 = BookFixture::new(false);
    f5.folder.write(
        "bridge/facts/statement.csv",
        "line_item,FY,H1 prior,H1 current\nrevenue,100,40,60\nprofit,10,2,12\n",
    );
    f5.folder.write(
        "bridge/facts/statement.yaml",
        "table:\n  title: Statement\nline_items:\n  revenue:\n    label: Revenue\n  profit:\n    label: Profit\n",
    );
    f5.folder.write(
        "bridge/formulas.yaml",
        "column_formulas:\n  LTM:\n    formula: self[\"FY\"] - self[\"H1 prior\"] + self[\"H1 current\"]\n    applies_to: facts\n  change:\n    formula: self[\"H1 current\"] - self[\"H1 prior\"]\nformulas:\n  margin:\n    formula: profit / revenue\n    units: percent\n",
    );
    f5.folder.write(
        "bridge/view.yaml",
        "title: Bridge\ncolumns: [FY, H1 prior, H1 current, LTM, change]\nrows:\n  - line: revenue\n  - line: margin\n",
    );
    let b5 = Book::load_disk(&f5.folder.root).unwrap();
    let v5 = View::load(&b5, &f5.folder.path_to("bridge")).unwrap();
    let mut e5 = Engine::new(&v5);
    assert_eq!(e5.cell("revenue", "LTM").unwrap().value, Some(120.0));
    assert!((e5.cell("margin", "LTM").unwrap().value.unwrap() - 20.0 / 120.0).abs() < 1e-12);
    assert!((e5.cell("margin", "change").unwrap().value.unwrap() - (0.2 - 0.05)).abs() < 1e-12);

    // AnotherFolderReadingALineTakesTheColumnFormulaWhereTheLineLives
    let f6 = BookFixture::new(false);
    f6.folder.write(
        "results/facts/statement.csv",
        "line_item,FY,H1 prior,H1 current\nrevenue,100,40,60\n",
    );
    f6.folder.write(
        "results/facts/statement.yaml",
        "table:\n  title: Statement\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f6.folder.write(
        "results/formulas.yaml",
        "column_formulas:\n  LTM:\n    formula: self[\"FY\"] - self[\"H1 prior\"] + self[\"H1 current\"]\n    applies_to: facts\n",
    );
    f6.folder.write(
        "results/view.yaml",
        "title: Results\ncolumns: [FY, H1 prior, H1 current, LTM]\nrows:\n  - line: revenue\n",
    );
    f6.folder.write(
        "backlog/formulas.yaml",
        "formulas:\n  earned:\n    formula: results.revenue\n",
    );
    f6.folder.write(
        "backlog/view.yaml",
        "title: Backlog\ncolumns: [FY, LTM]\nrows:\n  - line: earned\n",
    );
    let b6 = Book::load_disk(&f6.folder.root).unwrap();
    let v6 = View::load(&b6, &f6.folder.path_to("backlog")).unwrap();
    let mut e6 = Engine::new(&v6);
    assert_eq!(e6.cell("earned", "FY").unwrap().value, Some(100.0));
    assert_eq!(e6.cell("earned", "LTM").unwrap().value, Some(120.0));

    // ZeroSettingSpellsCalculatedZerosButNotFacts & ZeroSettingSpellsHardcodedZeroOverrides
    let f7 = BookFixture::new(false);
    f7.folder.write(
        "formats.yaml",
        "defaults:\n  units: millions\n  zero: \"-\"\nformats:\n  millions:\n    decimals: 0\n  percent:\n    scale: 100\n    decimals: 1\n    suffix: \"%\"\n",
    );
    f7.folder.write(
        "analysis/facts/inputs.csv",
        "line_item,2023,2025\nrevenue,0,121\n",
    );
    let formulas_text =
        std::fs::read_to_string(f7.folder.path_to("analysis/formulas.yaml")).unwrap();
    f7.folder.write(
        "analysis/formulas.yaml",
        &formulas_text.replace("value: 1", "value: 0"),
    );
    let b7 = Book::load_disk(&f7.folder.root).unwrap();
    let v7 = View::load(&b7, &f7.folder.path_to("analysis")).unwrap();
    let p7 = PayloadBuilder::build(&v7, &mut Engine::new(&v7), 1).unwrap();
    let rev7 = p7
        .rows
        .iter()
        .find(|r| r.name.ends_with(".revenue"))
        .unwrap();
    let dbl7 = p7
        .rows
        .iter()
        .find(|r| r.name.ends_with(".doubled"))
        .unwrap();
    let seed7 = p7
        .rows
        .iter()
        .find(|r| r.name.ends_with(".seeded"))
        .unwrap();
    assert_eq!(rev7.cells[0].display, "0");
    assert_eq!(dbl7.cells[0].display, "-");
    assert_eq!(dbl7.cells[0].exact.as_deref(), Some("0"));
    assert_eq!(dbl7.cells[1].display, "(242)");
    assert_eq!(seed7.cells[0].display, "-");
    assert_eq!(seed7.cells[0].exact.as_deref(), Some("0"));

    // AFolderWithNoPeriodsOfItsOwnOrInheritedHoldsOneValueColumn
    let f8 = TempFolder::new();
    f8.write(
        "book.yaml",
        "name: Groups\nshort_name: G\nnavigation: [derived/revenue]\n",
    );
    f8.write(
        "derived/formulas.yaml",
        "formulas:\n  shared:\n    formula: 6 * 7\n",
    );
    f8.write(
        "derived/revenue/formulas.yaml",
        "formulas:\n  doubled:\n    formula: shared * 2\n",
    );
    f8.write(
        "derived/revenue/view.yaml",
        "title: Revenue\nrows:\n  - line: shared\n  - line: doubled\n",
    );
    let b8 = Book::load_disk(&f8.root).unwrap();
    let v8 = View::load(&b8, &f8.path_to("derived/revenue")).unwrap();
    let mut e8 = Engine::new(&v8);
    assert_eq!(b8.periods_for("derived"), vec!["Value"]);
    assert_eq!(
        e8.cell("derived.shared", "Value").unwrap().value,
        Some(42.0)
    );
    assert_eq!(e8.cell("doubled", "Value").unwrap().value, Some(84.0));
}
