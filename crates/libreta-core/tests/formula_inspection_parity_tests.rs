mod common;

use common::ViewFixture;
use libreta_core::{
    Book, Engine, FormulaPayload, PayloadBuilder, ResolvedTable, UnitPayload, ValuePayloadBuilder,
    View, to_json_terminal,
};
use serde_json::Value;

fn written(formula: &FormulaPayload, index: usize) -> &str {
    let r = &formula.references[index];
    &formula.text[r.start..r.start + r.length]
}

fn resolve_value_json(f: &ViewFixture, view_id: &str, line_req: &str, col_req: &str) -> Value {
    let book = Book::load_disk(&f.folder.root).unwrap();
    let view = View::load(&book, &f.path_to(view_id)).unwrap();
    let table = ResolvedTable::build(&view).unwrap();
    let line = view.resolve(line_req).unwrap();
    let column = book.coordinate_column(col_req, &view.scope, &line);
    let mut pos = None;
    for r in 0..table.rows().len() {
        for c in 0..table.columns().len() {
            if let Some(coord) = table.coordinate(r, c)
                && coord.line == line
                && coord.column == column
            {
                pos = Some((r, c));
            }
        }
    }
    let (r, c) = pos.unwrap();
    let mut engine = Engine::new(&view);
    let cell = PayloadBuilder::build_cell(&view, &mut engine, &table, r, c).unwrap();
    let vp = ValuePayloadBuilder::build(&view, &mut engine, view_id, &cell);
    let json_str = to_json_terminal(&vp).unwrap();
    serde_json::from_str(&json_str).unwrap()
}

#[test]
fn payload_carries_each_units_scale_and_symbols() {
    let f = ViewFixture::new();
    f.write_statement();
    f.append(
        "formats.yaml",
        "  basis_points:\n    scale: 10000\n    prefix: \"~\"\n    suffix: \" bp\"\n",
    );
    f.append("formats.yaml", "    separator: '.'\n    decimal: ','\n");

    let payload = f.payload("statement").unwrap();
    assert_eq!(
        payload.units["basis_points"],
        UnitPayload {
            scale: 10000.0,
            prefix: "~".to_string(),
            suffix: " bp".to_string(),
            separator: ".".to_string(),
            decimal: ",".to_string(),
        }
    );
    assert_eq!(
        payload.units["percent"],
        UnitPayload {
            scale: 100.0,
            prefix: "".to_string(),
            suffix: "%".to_string(),
            separator: ",".to_string(),
            decimal: ".".to_string(),
        }
    );
    assert_eq!(
        payload.units[""],
        UnitPayload {
            scale: 1.0,
            prefix: "".to_string(),
            suffix: "".to_string(),
            separator: ",".to_string(),
            decimal: ".".to_string(),
        }
    );
    assert!(!payload.units.contains_key("date"));
}

#[test]
fn written_references_transpose_prior_and_whole_line_formulas() {
    // EachWrittenReferenceKeepsItsOwnColumn & TransposingLeavesWrittenReferencesAtTheSameCoordinates
    let f1 = ViewFixture::new();
    f1.write_statement();
    f1.append(
        "statement/formulas.yaml",
        "  growth:\n    formula: revenue[\"2025\"] - revenue[\"2024\"]\n",
    );
    f1.append("statement/view.yaml", "  - line: growth\n");
    let upright = f1.payload("statement").unwrap();
    let f_up = upright.rows[3].cells[1].formula.as_ref().unwrap();
    assert_eq!(f_up.references.len(), 2);
    assert_eq!(
        f_up.references
            .iter()
            .map(|r| r.column.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("2025"), Some("2024")]
    );
    assert!(
        f_up.references
            .iter()
            .all(|r| r.line == "statement.revenue")
    );
    assert_eq!(written(f_up, 0), "revenue[\"2025\"]");
    assert_eq!(written(f_up, 1), "revenue[\"2024\"]");

    f1.append("statement/view.yaml", "transpose: true\n");
    let transposed = f1.payload("statement").unwrap();
    assert_eq!(
        transposed.rows[1].cells[3]
            .formula
            .as_ref()
            .unwrap()
            .references,
        f_up.references
    );

    // PriorReadsThePrecedingColumnOfItsOwnReference
    let f2 = ViewFixture::new();
    f2.write_statement();
    f2.append(
        "statement/formulas.yaml",
        "  growth:\n    formula: revenue - prior(revenue)\n",
    );
    f2.append("statement/view.yaml", "  - line: growth\n");
    let p2 = f2.payload("statement").unwrap();
    assert_eq!(
        p2.rows[3].cells[1]
            .formula
            .as_ref()
            .unwrap()
            .references
            .iter()
            .map(|r| r.column.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("2025"), Some("2024")]
    );

    // AWholeLineFormulaLinksToLinesWhereNoColumnIsWritten
    let f3 = ViewFixture::new();
    f3.write_statement();
    f3.append(
        "statement/formulas.yaml",
        "  growth:\n    formula: revenue[\"2025\"] - cost_of_revenue\n",
    );
    f3.append("statement/view.yaml", "  - line: growth\n");
    let p3 = f3.payload("statement").unwrap();
    let fp3 = p3.rows[3].formula.as_ref().unwrap();
    assert_eq!(
        fp3.references
            .iter()
            .map(|r| r.column.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("2025"), None]
    );
    assert_eq!(
        fp3.references
            .iter()
            .map(|r| r.line.as_str())
            .collect::<Vec<_>>(),
        vec!["statement.revenue", "statement.cost_of_revenue"]
    );
}

#[test]
fn date_reads_as_date_in_cell_and_calculations() {
    let f = ViewFixture::new();
    f.write_statement();
    f.append(
        "formats.yaml",
        "  date:\n    date: MMM d, yyyy\n  integer:\n    decimals: 0\n",
    );
    f.write(
        "statement/facts/dates.csv",
        "line_item,2024,2025\nperiod_end,2024-12-31,2025-12-31\n",
    );
    f.write(
        "statement/facts/dates.yaml",
        "table:\n  title: Dates\ndefaults:\n  units: date\n",
    );
    f.append(
        "statement/formulas.yaml",
        "  days_in_period:\n    formula: period_end - prior(period_end)\n    units: integer\n",
    );
    f.append(
        "statement/view.yaml",
        "  - line: period_end\n  - line: days_in_period\n",
    );

    let payload = f.payload("statement").unwrap();
    let period_end = &payload.rows[3].cells[1];
    assert_eq!(period_end.display, "Dec 31, 2025");
    assert_eq!(period_end.exact.as_deref(), Some("2025-12-31"));
    let days = &payload.rows[4].cells[1];
    assert_eq!(days.display, "365");
    assert_eq!(
        days.calculation
            .as_ref()
            .unwrap()
            .tokens
            .iter()
            .map(|t| t.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Dec 31, 2025", " − ", "Dec 31, 2024"]
    );
}

#[test]
fn wildcard_rejections_qualified_references_and_inspection_expansions() {
    // RejectsAWildcardBookReferenceOutsideAnAggregate (both Theory cases)
    for formula in [
        "books::metrics.revenue[\"2025\"] * 2",
        "sum(books::metrics.revenue[\"2025\"] * 2)",
    ] {
        let f = ViewFixture::new();
        f.write_comparison(None);
        f.write_spread(formula);
        let err = f.payload("summary").unwrap_err().message();
        assert!(
            err.contains("only sum, min, max, average, or median"),
            "got: {err}"
        );
    }

    // QualifiedReferencesKeepTheBookTheyName
    let f1 = ViewFixture::new();
    f1.write_comparison(None);
    f1.write_spread("alpha::metrics.revenue - beta::metrics.revenue");
    let p1 = f1.payload("summary").unwrap();
    let fp1 = p1.rows[0].cells[0].formula.as_ref().unwrap();
    assert_eq!(
        fp1.references
            .iter()
            .map(|r| r.line.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha::metrics.revenue", "beta::metrics.revenue"]
    );
    assert_eq!(written(fp1, 0), "alpha::metrics.revenue");
    assert_eq!(written(fp1, 1), "beta::metrics.revenue");
    assert_eq!(
        fp1.references
            .iter()
            .map(|r| r.source_view.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("alpha/metrics"), Some("beta/metrics")]
    );

    // ADependencyTheTableOmitsAtThatColumnStaysInspectable
    let f2 = ViewFixture::new();
    f2.write_comparison(Some(
        "columns:\n  - line: metrics.doubled\n    column: double\n    label: Doubled\n",
    ));
    let p2 = f2.payload("comps").unwrap();
    let cell2 = &p2.rows[0].cells[0];
    assert_eq!(cell2.exact.as_deref(), Some("200"));
    let tok2 = cell2
        .calculation
        .as_ref()
        .unwrap()
        .tokens
        .iter()
        .find(|t| t.dependency.as_deref() == Some("alpha::metrics.doubled"))
        .unwrap();
    assert_eq!(tok2.column.as_deref(), Some("2025"));
    let exp_id = tok2.expansion_id.as_ref().unwrap();
    assert!(p2.calculations.contains_key(exp_id));
    assert_eq!(
        cell2.formula.as_ref().unwrap().references[0]
            .formula_id
            .as_ref(),
        Some(exp_id)
    );

    // ADependencyDisplayedAtItsOwnCoordinateIsSelectedRatherThanExpanded
    let f3 = ViewFixture::new();
    f3.write_comparison(Some(
        "columns:\n  - line: metrics.revenue\n    column: \"2025\"\n    label: Revenue\n  - line: metrics.doubled\n    column: \"2025\"\n    label: Doubled\n",
    ));
    let p3 = f3.payload("comps").unwrap();
    let cell3 = &p3.rows[0].cells[1];
    let tok3 = cell3
        .calculation
        .as_ref()
        .unwrap()
        .tokens
        .iter()
        .find(|t| t.dependency.as_deref() == Some("alpha::metrics.revenue"))
        .unwrap();
    assert!(tok3.expansion_id.is_none());
    assert!(tok3.expansion.is_none());
    assert!(
        cell3.formula.as_ref().unwrap().references[0]
            .formula_id
            .is_none()
    );

    // ACalculationValueCarriesTheLabelOfItsLine
    let f4 = ViewFixture::new();
    f4.write_statement();
    let p4 = f4.payload("statement").unwrap();
    let tok4 = p4.rows[2].cells[1]
        .calculation
        .as_ref()
        .unwrap()
        .tokens
        .iter()
        .find(|t| t.dependency.is_some())
        .unwrap();
    assert_eq!(tok4.label.as_deref(), Some("Revenue"));
}

#[test]
fn short_column_names_ranges_and_value_input_formulas() {
    // AShortColumnNameResolvesInTheBookOfTheSelectedLine & TwoBooksAnswerTheSameShortColumnNameWithTheirOwnCalculation
    let f1 = ViewFixture::new();
    f1.write_comparison(None);
    let v_short = resolve_value_json(&f1, "comps", "alpha::metrics.doubled", "double");
    let v_canon = resolve_value_json(
        &f1,
        "comps",
        "alpha::metrics.doubled",
        "alpha::metrics.double",
    );
    assert_eq!(v_short["value"], "200");
    assert_eq!(v_canon["value"], "200");
    let v_beta = resolve_value_json(&f1, "comps", "beta::metrics.doubled", "double");
    assert_eq!(v_beta["value"], "600");

    // ARangeCarriesTheCalculationOfEveryCellItSweepsUp
    let f2 = ViewFixture::new();
    f2.write_statement();
    f2.append(
        "statement/formulas.yaml",
        "  two_year:\n    formula: sum(gross_profit[\"2024\":\"2025\"])\n",
    );
    f2.write(
        "statement/view.yaml",
        "title: Statement\ncolumns: [2025]\nrows:\n  - line: two_year\n",
    );
    let p2 = f2.payload("statement").unwrap();
    let members: Vec<_> = p2.rows[0].cells[0]
        .calculation
        .as_ref()
        .unwrap()
        .tokens
        .iter()
        .filter(|t| t.dependency.as_deref() == Some("statement.gross_profit"))
        .collect();
    assert_eq!(
        members
            .iter()
            .map(|m| m.column.as_deref())
            .collect::<Vec<_>>(),
        vec![Some("2024"), Some("2025")]
    );
    assert!(members.iter().all(|m| m.expansion_id.is_some()));
    for m in members {
        let exp = &p2.calculations[m.expansion_id.as_ref().unwrap()];
        assert!(
            exp.tokens
                .iter()
                .any(|t| t.dependency.as_deref() == Some("statement.revenue"))
        );
    }

    // AValueAnsweredOnItsOwnCarriesTheFormulasItsReferencesName
    let f3 = ViewFixture::new();
    f3.write_comparison(Some(
        "columns:\n  - line: metrics.doubled\n    column: double\n    label: Doubled\n",
    ));
    let v3 = resolve_value_json(&f3, "comps", "alpha::metrics.doubled", "double");
    assert_eq!(v3["inputs"][0]["formula"], "revenue * 2");
}
