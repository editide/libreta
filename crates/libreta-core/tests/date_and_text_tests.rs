mod common;

use common::TempFolder;
use libreta_core::{Book, Engine, Formatter, PayloadBuilder, View};

fn indent(text: &str) -> String {
    text.split('\n')
        .map(|l| format!("  {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn date_fixture(formulas: &str) -> TempFolder {
    let f = TempFolder::new();
    f.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nunits: millions\nnavigation: []\n",
    );
    f.write(
        "formats.yaml",
        "formats:\n  millions:\n    decimals: 0\n  date:\n    date: yyyy-MM-dd\n",
    );
    f.write(
        "dates/facts/periods.csv",
        "line_item,2025,2026\nperiod_end,2025-12-31,2026-12-31\n",
    );
    f.write(
        "dates/facts/periods.yaml",
        "table:\n  title: Periods\ndefaults:\n  units: date\n",
    );
    f.write(
        "dates/facts/inputs.csv",
        "line_item,2025,2026\nrevenue,100,120\n",
    );
    f.write(
        "dates/facts/inputs.yaml",
        "table:\n  title: Inputs\ndefaults:\n  units: millions\n",
    );
    f.write(
        "dates/formulas.yaml",
        &if formulas.is_empty() {
            "formulas: {}".to_string()
        } else {
            format!("formulas:\n{}", indent(formulas))
        },
    );
    f.write(
        "dates/view.yaml",
        "title: Dates\nrows:\n  - line: period_end\n",
    );
    f
}

#[test]
fn date_arithmetic_and_eomonth() {
    let f = date_fixture(
        "a_month_later:\n  formula: period_end + 31\n  units: date\ndays_elapsed:\n  formula: period_end - prior(period_end)\nlatest:\n  formula: max(period_end[\"2025\"], period_end[\"2026\"])\n  units: date",
    );
    let book = Book::load_disk(&f.root).unwrap();
    let view = View::load(&book, &f.path_to("dates")).unwrap();
    let mut engine = Engine::new(&view);

    let later = engine.cell("a_month_later", "2025").unwrap();
    let elapsed = engine.cell("days_elapsed", "2026").unwrap();
    let latest = engine.cell("latest", "2025").unwrap();
    assert_eq!(later.value, Some(46053.0));
    assert_eq!(later.date, Some(true));
    assert_eq!(elapsed.value, Some(365.0));
    assert_eq!(elapsed.date, Some(false));
    assert_eq!(latest.value, Some(46387.0));

    let eo_cases = [
        ("2025", 12.0, "2026-12-31"),
        ("2025", 2.0, "2026-02-28"),
        ("2026", -10.0, "2026-02-28"),
        ("2025", 0.0, "2025-12-31"),
        ("2025", 1.9, "2026-01-31"),
    ];
    for (period, months, expected) in eo_cases {
        let f2 = date_fixture(&format!(
            "month_end:\n  formula: eomonth(period_end[\"{period}\"], {months})\n  units: date"
        ));
        let b2 = Book::load_disk(&f2.root).unwrap();
        let v2 = View::load(&b2, &f2.path_to("dates")).unwrap();
        let mut e2 = Engine::new(&v2);
        let cell = e2.cell("month_end", "2025").unwrap();
        let serial = Formatter::try_parse_date(expected).unwrap();
        assert_eq!(cell.value, Some(serial));
        assert_eq!(cell.date, Some(true));
    }
}

#[test]
fn date_rejects_misused_arithmetic_and_units() {
    let bad = [
        ("period_end * 2", "multiplies a date"),
        ("eomonth(revenue, 12)", "takes the eomonth of a number"),
        ("eomonth(period_end, period_end)", "moves eomonth by a date"),
        ("period_end / 2", "divides a date"),
        ("period_end ^ 2", "raises a date"),
        ("-period_end", "negates a date"),
        ("period_end + period_end", "adds two dates"),
        ("revenue - period_end", "subtracts a date from a number"),
        ("period_end > revenue", "compares a date with a number"),
        ("max(period_end, revenue)", "mixes dates and numbers"),
        ("sum(period_end[\"2025\":\"2026\"])", "sum of dates"),
        (
            "if(period_end > revenue, 1, 0)",
            "compares a date with a number",
        ),
    ];
    for (formula, msg) in bad {
        let f = date_fixture(&format!("misused:\n  formula: {formula}"));
        let b = Book::load_disk(&f.root).unwrap();
        let v = View::load(&b, &f.path_to("dates")).unwrap();
        let mut e = Engine::new(&v);
        let err = e.cell("misused", "2025").unwrap_err().message();
        assert!(err.contains("dates.misused[2025]"), "got: {err}");
        assert!(err.contains(msg), "got: {err}");
    }

    let f_undated = date_fixture("");
    f_undated.write(
        "dates/facts/undated.csv",
        "line_item,2025,2026\nclosing,2025-12-31,2026-12-31\n",
    );
    f_undated.write(
        "dates/facts/undated.yaml",
        "table:\n  title: Undated\ndefaults:\n  units: millions\n",
    );
    let b = Book::load_disk(&f_undated.root).unwrap();
    let v = View::load(&b, &f_undated.path_to("dates")).unwrap();
    let mut e = Engine::new(&v);
    let err = e.cell("closing", "2025").unwrap_err().message();
    assert!(err.contains(
        "'dates.closing[2025]' holds a date but its units 'millions' have no date format"
    ));

    let f_mix = date_fixture("");
    f_mix.write(
        "dates/facts/periods.csv",
        "line_item,2025,2026\nperiod_end,2025-12-31,46387\n",
    );
    let err_mix = Book::load_disk(&f_mix.root).err().unwrap().message();
    assert!(err_mix.contains("mixes dates and numbers"));

    let f_chk = date_fixture("");
    f_chk.write(
        "dates/checks.yaml",
        "checks:\n  doubled_date:\n    formula: period_end * 2\n",
    );
    let b_chk = Book::load_disk(&f_chk.root).unwrap();
    let v_chk = View::load(&b_chk, &f_chk.path_to("dates")).unwrap();
    let mut e_chk = Engine::new(&v_chk);
    let err_chk = e_chk.run_checks(None).unwrap_err().message();
    assert!(err_chk.contains("check 'doubled_date'"));
    assert!(err_chk.contains("multiplies a date"));
}

fn text_fixture(formulas: &str) -> TempFolder {
    let f = TempFolder::new();
    f.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nunits: millions\nnavigation: [ratings]\n",
    );
    f.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
    f.write(
        "ratings/facts/ratings.csv",
        "line_item,2024,2025\nmoodys,Ba3,Ba2\n",
    );
    f.write(
        "ratings/facts/ratings.yaml",
        "table:\n  title: Ratings\ndefaults:\n  units: text\n",
    );
    f.write(
        "ratings/facts/inputs.csv",
        "line_item,2024,2025\nrevenue,100,120\n",
    );
    f.write(
        "ratings/facts/inputs.yaml",
        "table:\n  title: Inputs\ndefaults:\n  units: millions\n",
    );
    f.write(
        "ratings/formulas.yaml",
        &if formulas.is_empty() {
            "formulas: {}".to_string()
        } else {
            format!("formulas:\n{}", indent(formulas))
        },
    );
    f.write(
        "ratings/view.yaml",
        "title: Ratings\ncolumns: [2024, 2025]\nrows:\n  - line: moodys\n  - line: revenue\n",
    );
    f
}

#[test]
fn text_facts_and_validation() {
    let f = text_fixture("");
    let book = Book::load_disk(&f.root).unwrap();
    let view = View::load(&book, &f.path_to("ratings")).unwrap();
    let mut engine = Engine::new(&view);
    let cell = engine.cell("moodys", "2025").unwrap();
    assert_eq!(cell.text.as_deref(), Some("Ba2"));
    assert_eq!(cell.value, None);

    let mut e2 = Engine::new(&view);
    let payload = PayloadBuilder::build(&view, &mut e2, 1).unwrap();
    let c = &payload.rows[0].cells[1];
    assert_eq!(c.display, "Ba2");
    assert_eq!(c.exact.as_deref(), Some("Ba2"));
    assert!(c.text);
    assert!(!c.unresolved);

    // Quoted comma and printed dash in text cell
    let f2 = text_fixture("");
    f2.write(
        "ratings/facts/ratings.csv",
        "line_item,2024,2025\nmoodys,\"Smith, Jones\",Ba2\nfitch,—,BB\n",
    );
    let b2 = Book::load_disk(&f2.root).unwrap();
    let v2 = View::load(&b2, &f2.path_to("ratings")).unwrap();
    let mut e3 = Engine::new(&v2);
    assert_eq!(
        e3.cell("moodys", "2024").unwrap().text.as_deref(),
        Some("Smith, Jones")
    );
    assert_eq!(e3.cell("fitch", "2024").unwrap().text.as_deref(), Some("—"));

    // Rejects formula reading text
    for formula in [
        "moodys",
        "revenue + moodys",
        "sum(moodys[\"2024\":\"2025\"])",
    ] {
        let f3 = text_fixture(&format!("misused:\n  formula: {formula}"));
        let b3 = Book::load_disk(&f3.root).unwrap();
        let v3 = View::load(&b3, &f3.path_to("ratings")).unwrap();
        let mut e4 = Engine::new(&v3);
        let err = e4.cell("misused", "2025").unwrap_err().message();
        assert!(err.contains("'ratings.moodys' holds text, which a formula cannot read"));
    }

    // Rejects numeric conventions on text line
    for (line_item, expected) in [
        ("    sign: contra\n", "gives text line moodys sign: contra"),
        (
            "    printed: negated\n",
            "gives text line moodys printed: negated",
        ),
        (
            "    missing: zero\n",
            "gives text line moodys missing: zero",
        ),
    ] {
        let f4 = text_fixture("");
        f4.write(
            "ratings/facts/ratings.yaml",
            &format!("table:\n  title: Ratings\ndefaults:\n  units: text\nline_items:\n  moodys:\n{line_item}"),
        );
        let err = Book::load_disk(&f4.root).err().unwrap().message();
        assert!(err.contains(expected), "got: {err}");
    }

    // Leaves calculated column off text line
    let f5 = text_fixture("");
    f5.write(
        "ratings/formulas.yaml",
        "formulas: {}\ncolumn_formulas:\n  total:\n    formula: self[\"2024\"] + self[\"2025\"]\n    applies_to: facts\n",
    );
    let b5 = Book::load_disk(&f5.root).unwrap();
    let v5 = View::load(&b5, &f5.path_to("ratings")).unwrap();
    let mut e5 = Engine::new(&v5);
    let rating = e5.cell("moodys", "total").unwrap();
    assert_eq!(rating.kind, "missing");
    assert_eq!(rating.value, None);
    assert_eq!(e5.cell("revenue", "total").unwrap().value, Some(220.0));
}
