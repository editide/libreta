mod common;

use common::ViewFixture;
use indexmap::IndexSet;
use libreta_core::{Book, Engine, PayloadBuilder, ResolvedTable, View, ViewTablePayloadBuilder};

#[test]
fn transpose_exchanges_axes_without_moving_cell_coordinates() {
    let f = ViewFixture::new();
    f.write_statement();
    let upright = f.payload("statement").unwrap();
    f.append("statement/view.yaml", "transpose: true\n");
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
        upright
            .columns
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["2024", "2025"]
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
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Revenue", "Cost of revenue", "Gross profit"]
    );
    assert!(transposed.rows.iter().all(|r| r.kind == "column"));
    assert_eq!(
        transposed
            .columns
            .iter()
            .map(|c| c.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["fact", "fact", "formula"]
    );
    for line in 0..3 {
        for column in 0..2 {
            let flat = &upright.rows[line].cells[column];
            let turned = &transposed.rows[column].cells[line];
            assert_eq!(turned.line, flat.line);
            assert_eq!(turned.column, flat.column);
            assert_eq!(turned.display, flat.display);
            assert_eq!(turned.contra, flat.contra);
        }
    }
}

#[test]
fn transpose_leaves_prior_and_range_evaluation_order_alone() {
    let f = ViewFixture::new();
    f.write_statement();
    f.append(
        "statement/formulas.yaml",
        "  growth:\n    formula: revenue - prior(revenue)\n  two_year:\n    formula: sum(revenue[\"2024\":\"2025\"])\n",
    );
    f.write(
        "statement/view.yaml",
        "title: Statement\ntranspose: true\ncolumns: [2024, 2025]\nrows:\n  - line: growth\n  - line: two_year\n",
    );
    let payload = f.payload("statement").unwrap();
    assert!(payload.rows[0].cells[0].unresolved);
    assert_eq!(payload.rows[1].cells[0].exact.as_deref(), Some("30"));
    assert_eq!(payload.rows[0].cells[1].exact.as_deref(), Some("210"));
    assert_eq!(payload.rows[1].cells[1].exact.as_deref(), Some("210"));
}

#[test]
fn view_column_note_follows_the_column_when_the_table_is_transposed() {
    let f = ViewFixture::new();
    f.write_statement();
    f.write(
        "statement/view.yaml",
        "title: Statement\ncolumns:\n  - source: \"2024\"\n    note: The first comparative period.\n  - \"2025\"\nrows:\n  - line: revenue\n",
    );
    let upright = f.payload("statement").unwrap();
    f.append("statement/view.yaml", "transpose: true");
    let transposed = f.payload("statement").unwrap();

    assert_eq!(
        upright.columns[0].note.as_deref(),
        Some("The first comparative period.")
    );
    assert_eq!(
        transposed.rows[0].note.as_deref(),
        Some("The first comparative period.")
    );
}

#[test]
fn comparison_summarizes_its_books_with_a_folder_carrying_the_same_lines() {
    let f = ViewFixture::new();
    f.write_comparison(None);
    f.write(
        "comps/median/metrics/formulas.yaml",
        "formulas:\n  revenue:\n    formula: median(alpha::metrics.revenue[\"2025\"], beta::metrics.revenue[\"2025\"])\n  doubled:\n    formula: median(alpha::metrics.doubled[\"double\"], beta::metrics.doubled[\"double\"])\n",
    );
    f.write(
        "comps/view.yaml",
        "title: Comparison\nrows:\n  - book: alpha\n    label: Alpha\n  - book: beta\n  - space: compact\n  - scope: median\n    style: total\ncolumns:\n  - line: metrics.revenue\n    column: \"2025\"\n    label: Revenue\n  - line: metrics.doubled\n    column: double\n    label: Doubled\n",
    );
    let payload = f.payload("comps").unwrap();
    assert_eq!(
        payload
            .rows
            .iter()
            .map(|r| r.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["book", "book", "spacer", "scope"]
    );
    assert_eq!(payload.rows[3].label, "Median");
    assert_eq!(
        payload.rows[3].cells[0].line,
        "comps.median.metrics.revenue"
    );
    assert_eq!(payload.rows[3].cells[0].exact.as_deref(), Some("200"));
    assert_eq!(payload.rows[3].cells[1].exact.as_deref(), Some("400"));
}

#[test]
fn labels_prefer_view_overrides_then_definitions_then_humanized_identifiers() {
    let f = ViewFixture::new();
    f.write(
        "book.yaml",
        "name: Labels\nshort_name: Labels\nnavigation: [metrics]\n",
    );
    f.write(
        "metrics/facts/income.csv",
        "line_item,2025\ngross_sales,100\nnet_sales,90\n",
    );
    f.write(
        "metrics/facts/income.yaml",
        "table:\n  title: Income\ndefaults:\n  units: millions\nline_items:\n  net_sales:\n    label: Source net sales\n",
    );
    f.write(
        "metrics/formulas.yaml",
        "formulas:\n  operating_income:\n    label: Operating profit\n    formula: net_sales\n  free_cash_flow:\n    formula: operating_income\n  ebitda:\n    formula: operating_income\ncolumn_formulas:\n  last_twelve_months:\n    formula: self[\"2025\"]\n  enterprise_value_to_revenue:\n    label: EV / Revenue\n    formula: self[\"2025\"]\n",
    );
    f.write(
        "metrics/view.yaml",
        "title: Metrics\ncolumns: [2025, last_twelve_months, enterprise_value_to_revenue]\nrows:\n  - line: gross_sales\n  - line: net_sales\n  - line: operating_income\n  - line: free_cash_flow\n  - line: ebitda\n  - line: operating_income\n    label: View operating income\n",
    );

    let payload = f.payload("metrics").unwrap();
    assert_eq!(
        payload
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Gross sales",
            "Source net sales",
            "Operating profit",
            "Free cash flow",
            "Ebitda",
            "View operating income",
        ]
    );
    assert_eq!(
        payload
            .columns
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["2025", "Last twelve months", "EV / Revenue"]
    );
}

#[test]
fn qualified_lines_use_the_label_owned_by_their_definition() {
    let f = ViewFixture::new();
    f.write(
        "book.yaml",
        "name: Labels\nshort_name: Labels\nnavigation: [summary]\n",
    );
    f.write(
        "metrics/facts/income.csv",
        "line_item,2025\ngross_sales,100\n",
    );
    f.write(
        "metrics/facts/income.yaml",
        "table:\n  title: Income\ndefaults:\n  units: millions\n",
    );
    f.write(
        "metrics/formulas.yaml",
        "formulas:\n  free_cash_flow:\n    label: Cash generation\n    formula: gross_sales\n  operating_income:\n    formula: gross_sales\n",
    );
    f.write(
        "formulas.yaml",
        "formulas:\n  root_total:\n    formula: metrics.gross_sales\n",
    );
    f.write(
        "summary/view.yaml",
        "title: Summary\ncolumns: [2025]\nrows:\n  - line: metrics.gross_sales\n  - line: metrics.free_cash_flow\n  - line: metrics.operating_income\n  - line: root_total\n",
    );

    let payload = f.payload("summary").unwrap();
    assert_eq!(
        payload
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Gross sales",
            "Cash generation",
            "Operating income",
            "Root total"
        ]
    );
}

#[test]
fn transposed_comparison_keeps_every_cell_coordinate() {
    let f = ViewFixture::new();
    f.write_comparison(None);
    let upright = f.payload("comps").unwrap();
    f.append("comps/view.yaml", "transpose: true\n");
    let transposed = f.payload("comps").unwrap();

    assert_eq!(
        transposed
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Revenue", "Doubled"]
    );
    assert_eq!(
        transposed
            .columns
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Alpha", "BETA"]
    );
    assert!(transposed.columns.iter().all(|c| c.kind == "book"));
    for book in 0..2 {
        for metric in 0..2 {
            assert_eq!(
                transposed.rows[metric].cells[book].line,
                upright.rows[book].cells[metric].line
            );
            assert_eq!(
                transposed.rows[metric].cells[book].column,
                upright.rows[book].cells[metric].column
            );
            assert_eq!(
                transposed.rows[metric].cells[book].exact,
                upright.rows[book].cells[metric].exact
            );
        }
    }
}

#[test]
fn comparison_shows_one_line_at_two_source_columns_and_leaves_missing_unresolved() {
    let f1 = ViewFixture::new();
    f1.write_comparison(Some(
        "columns:\n  - line: metrics.revenue\n    column: \"2024\"\n    label: Prior revenue\n  - line: metrics.revenue\n    column: \"2025\"\n    label: Revenue\n",
    ));
    let p1 = f1.payload("comps").unwrap();
    assert_eq!(p1.rows[0].cells[0].column, "2024");
    assert_eq!(p1.rows[0].cells[1].column, "2025");
    assert_eq!(p1.rows[0].cells[0].exact.as_deref(), Some("90"));
    assert_eq!(p1.rows[0].cells[1].exact.as_deref(), Some("100"));
    assert!(
        p1.rows[0]
            .cells
            .iter()
            .all(|c| c.line == "alpha::metrics.revenue")
    );

    let f2 = ViewFixture::new();
    f2.write_comparison(Some(
        "columns:\n  - line: metrics.headcount\n    column: \"2025\"\n    label: Headcount\n",
    ));
    f2.write(
        "children/alpha/metrics/formulas.yaml",
        "formulas:\n  headcount:\n    formula: revenue / 2\n",
    );
    let p2 = f2.payload("comps").unwrap();
    assert_eq!(p2.rows[0].cells[0].exact.as_deref(), Some("50"));
    assert!(p2.rows[1].cells[0].unresolved);
    assert_eq!(p2.rows[1].cells[0].kind, "missing");
    assert_eq!(p2.rows[1].cells[0].line, "beta::metrics.headcount");
}

#[test]
fn contra_sign_skips_other_units_negates_non_zero_display_exact_and_follows_axis() {
    let f1 = ViewFixture::new();
    f1.write_statement();
    f1.write(
        "formats.yaml",
        "formats:\n  millions:\n    decimals: 0\n  percent:\n    scale: 100\n    decimals: 1\n",
    );
    f1.write(
        "statement/formulas.yaml",
        "column_formulas:\n  growth:\n    formula: self[\"2025\"] / self[\"2024\"] - 1\n    units: percent\n  change:\n    formula: self[\"2025\"] - self[\"2024\"]\n",
    );
    f1.write(
        "statement/view.yaml",
        "title: Statement\ncolumns: [2025, growth, change]\nrows:\n  - line: cost_of_revenue\n",
    );
    let cells = &f1.payload("statement").unwrap().rows[0].cells;
    assert_eq!(cells[0].display, "(50)");
    assert_eq!(cells[0].exact.as_deref(), Some("50"));
    assert_eq!(cells[0].display_exact.as_deref(), Some("-50"));
    assert!(!cells[1].contra);
    assert_eq!(cells[1].display, "25.0");
    assert!(cells[1].display_exact.is_none());
    assert!(cells[2].contra);
    assert_eq!(cells[2].display, "(10)");
    assert_eq!(cells[2].exact.as_deref(), Some("10"));
    assert_eq!(cells[2].display_exact.as_deref(), Some("-10"));

    // DisplayExactNegatesNonZeroContraValuesOnly
    let f2 = ViewFixture::new();
    f2.write(
        "book.yaml",
        "name: Test\nshort_name: TEST\nnavigation: [statement]\n",
    );
    f2.write(
        "statement/facts/numbers.csv",
        "line_item,2024,2025,2026\nexpense,50,-20,0\nrevenue,100,100,100\n",
    );
    f2.write(
        "statement/facts/numbers.yaml",
        "table:\n  title: Numbers\ndefaults:\n  units: millions\nline_items:\n  expense:\n    label: Expense\n    sign: contra\n  revenue:\n    label: Revenue\n",
    );
    f2.write("statement/view.yaml", "title: Statement\ncolumns: [2024, 2025, 2026]\nrows:\n  - line: expense\n  - line: revenue\n");
    let p2 = f2.payload("statement").unwrap();
    let exp = &p2.rows[0].cells;
    let rev = &p2.rows[1].cells;
    assert_eq!(exp[0].exact.as_deref(), Some("50"));
    assert_eq!(exp[0].display_exact.as_deref(), Some("-50"));
    assert_eq!(exp[1].exact.as_deref(), Some("-20"));
    assert_eq!(exp[1].display_exact.as_deref(), Some("20"));
    assert_eq!(exp[2].exact.as_deref(), Some("0"));
    assert!(exp[2].display_exact.is_none());
    assert_eq!(rev[0].exact.as_deref(), Some("100"));
    assert!(rev[0].display_exact.is_none());

    // SignOverrideFollowsItsLineWhenTheAxisMoves
    let f3 = ViewFixture::new();
    f3.write_statement();
    f3.write(
        "statement/view.yaml",
        "title: Statement\ntranspose: true\ncolumns: [2025]\nrows:\n  - line: revenue\n    sign: contra\n  - line: cost_of_revenue\n    sign: additive\n",
    );
    let p3 = f3.payload("statement").unwrap();
    assert_eq!(p3.columns[0].label, "Revenue");
    assert!(p3.rows[0].cells[0].contra);
    assert_eq!(p3.rows[0].cells[0].display, "(120)");
    assert!(!p3.rows[0].cells[1].contra);
    assert_eq!(p3.rows[0].cells[1].display, "50");
}

#[test]
fn rejects_axis_combinations_it_cannot_interpret() {
    for (view, expected) in [
        (
            "title: T\ntranspose: true\ncolumns: [2025]\nrows:\n  - line: revenue\n  - space: compact",
            "spacer",
        ),
        (
            "title: T\ncolumns: [2025]\nrows:\n  - book: missing",
            "unknown included book",
        ),
        (
            "title: T\ncolumns: [2025]\nrows:\n  - book: alpha\n  - line: revenue",
            "every row must name a book",
        ),
        (
            "title: T\ncolumns:\n  - line: metrics.revenue\nrows:\n  - book: alpha",
            "must name a column",
        ),
        (
            "title: T\ncolumns:\n  - line: metrics.revenue\n    column: \"2025\"\nrows:\n  - line: revenue",
            "only a view whose rows name books",
        ),
    ] {
        let f = ViewFixture::new();
        f.write_comparison(None);
        f.write("comps/view.yaml", view);
        let err = f
            .payload("comps")
            .unwrap_err()
            .message()
            .to_ascii_lowercase();
        assert!(err.contains(expected), "expected '{expected}', got '{err}'");
    }
}

#[test]
fn transposed_column_details_and_comparison_cell_formula_and_orientation() {
    // ALineDrawnDownAColumnCarriesWhatItsRowWouldHave
    let f1 = ViewFixture::new();
    f1.write_statement();
    let upright = f1.payload("statement").unwrap();
    f1.append("statement/view.yaml", "transpose: true\n");
    let transposed = f1.payload("statement").unwrap();
    assert_eq!(
        transposed.columns[2].formula.as_ref().unwrap().text,
        upright.rows[2].formula.as_ref().unwrap().text
    );
    assert_eq!(
        transposed.columns[2]
            .formula
            .as_ref()
            .unwrap()
            .references
            .iter()
            .map(|r| r.line.as_str())
            .collect::<Vec<_>>(),
        upright.rows[2]
            .formula
            .as_ref()
            .unwrap()
            .references
            .iter()
            .map(|r| r.line.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        transposed.columns[1].source.as_ref().unwrap().table,
        upright.rows[1].source.as_ref().unwrap().table
    );

    // AComparisonMetricNamesNoSingleFormulaBecauseEachBookHasItsOwn + ValueAddressingIgnoresDisplayOrientation + ViewOutputFollowsTheDisplayedOrientation
    let f2 = ViewFixture::new();
    f2.write_comparison(None);
    let comps = f2.payload("comps").unwrap();
    assert_eq!(comps.columns[1].kind, "metric");
    assert!(comps.columns[1].formula.is_none());
    assert_eq!(
        comps.rows[0].cells[1].formula.as_ref().unwrap().text,
        "self[\"2025\"]"
    );

    f2.append("comps/view.yaml", "transpose: true\n");
    let book = Book::load_disk(&f2.folder.root).unwrap();
    let view = View::load(&book, &f2.path_to("comps")).unwrap();
    let table = ResolvedTable::build(&view).unwrap();

    let line = view.resolve("beta::metrics.revenue").unwrap();
    let column = book.coordinate_column("2025", &view.scope, &line);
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
    let cell = PayloadBuilder::build_cell(&view, &mut Engine::new(&view), &table, r, c).unwrap();
    assert_eq!(cell.exact.as_deref(), Some("300"));

    let t_payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();
    let vt = ViewTablePayloadBuilder::build("comps", &t_payload);
    assert_eq!(
        vt.columns
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Alpha", "BETA"]
    );
    assert_eq!(
        vt.rows[0].display.as_ref().unwrap(),
        &vec!["100".to_string(), "300".to_string()]
    );

    // ChecksValidateEveryCoordinateAComparisonDisplays
    let f3 = ViewFixture::new();
    f3.write_comparison(Some(
        "columns:\n  - line: metrics.nowhere\n    column: \"2025\"\n    label: Nowhere\n",
    ));
    let b3 = Book::load_disk(&f3.folder.root).unwrap();
    let v3 = View::load(&b3, &f3.path_to("comps")).unwrap();
    let t3 = ResolvedTable::build(&v3).unwrap();
    let mut missing = IndexSet::new();
    for coord in t3.coordinates() {
        if !v3.facts().contains_key(&coord.line) && !v3.formulas().contains_key(&coord.line) {
            missing.insert(coord.line);
        }
    }
    let missing_vec: Vec<String> = missing.into_iter().collect();
    assert_eq!(
        missing_vec,
        vec!["alpha::metrics.nowhere", "beta::metrics.nowhere"]
    );
}
