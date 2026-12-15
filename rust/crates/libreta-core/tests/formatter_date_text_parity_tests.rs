mod common;

use std::io::Cursor;

use common::TempFolder;
use libreta_core::{
    Book, Engine, Formatter, PayloadBuilder, View, excel_number_format, export_xlsx_bytes,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event;
use zip::ZipArchive;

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

// =====================================================================
// DateTests parity
// =====================================================================

#[test]
fn requires_date_units_exactly_where_a_line_holds_dates() {
    for (formula, units, msg) in [
        (
            "period_end + 1",
            "",
            "holds a date but its units 'millions' have no date format",
        ),
        (
            "revenue",
            "units: date",
            "holds a number but its units 'date' format a date",
        ),
    ] {
        let unit_line = if units.is_empty() {
            String::new()
        } else {
            format!("\n  {units}")
        };
        let f = date_fixture(&format!("mislabeled:\n  formula: {formula}{unit_line}"));
        let book = Book::load_disk(&f.root).unwrap();
        let view = View::load(&book, &f.path_to("dates")).unwrap();
        let mut engine = Engine::new(&view);
        let err = engine.cell("mislabeled", "2025").unwrap_err().message();
        assert!(err.contains(msg), "expected '{msg}', got '{err}'");
    }
}

// =====================================================================
// FormatterTests parity
// =====================================================================

#[test]
fn layers_formats_files_over_the_built_in_defaults_and_excel_formats_custom_separators() {
    let f1 = TempFolder::new();
    f1.write(
        "book/formats.yaml",
        "formats:\n  millions:\n    decimals: 1\n",
    );
    let v1 = f1.path_to("book/view");
    std::fs::create_dir_all(&v1).unwrap();
    let fmt1 = Formatter::new(Formatter::load_disk(&v1, &f1.path_to("book")).unwrap());
    assert_eq!(fmt1.format(Some("millions"), 1234.44).unwrap(), "1,234.4");
    assert_eq!(fmt1.format(Some("percent"), 0.125).unwrap(), "12.5%");

    let f2 = TempFolder::new();
    f2.write(
        "book/formats.yaml",
        "defaults:\n  separator: \".\"\n  decimal: \",\"\nformats:\n  euros:\n    decimals: 2\n    suffix: \" €\"\n  year:\n    decimals: 0\n    separator: false\n",
    );
    let v2 = f2.path_to("book/view");
    std::fs::create_dir_all(&v2).unwrap();
    let fmt2 = Formatter::new(Formatter::load_disk(&v2, &f2.path_to("book")).unwrap());
    assert_eq!(
        excel_number_format(fmt2.spec(Some("euros")).unwrap(), None).unwrap(),
        "#,##0.00\" €\";(#,##0.00\" €\")"
    );
    assert_eq!(
        excel_number_format(fmt2.spec(Some("year")).unwrap(), None).unwrap(),
        "0;(0)"
    );
}

// =====================================================================
// TextTests parity
// =====================================================================

#[test]
fn text_validation_error_cases() {
    // RejectsAnUnterminatedQuote
    let f1 = text_fixture("");
    f1.write(
        "ratings/facts/ratings.csv",
        "line_item,2024,2025\nmoodys,\"Smith, Jones,Ba2\n",
    );
    let err1 = Book::load_disk(&f1.root).err().unwrap().message();
    assert!(
        err1.contains("ratings.csv:2' has a malformed quoted cell"),
        "got: {err1}"
    );

    // KeepsANumberInTextUnitsAsPrinted
    let f2 = text_fixture("");
    f2.write(
        "ratings/facts/ratings.csv",
        "line_item,2024,2025\nmoodys,Ba3,2.50\n",
    );
    let b2 = Book::load_disk(&f2.root).unwrap();
    let v2 = View::load(&b2, &f2.path_to("ratings")).unwrap();
    assert_eq!(
        Engine::new(&v2)
            .cell("moodys", "2025")
            .unwrap()
            .text
            .as_deref(),
        Some("2.50")
    );

    // RejectsTextInANumericLine
    let f3 = text_fixture("");
    f3.write(
        "ratings/facts/ratings.yaml",
        "table:\n  title: Ratings\ndefaults:\n  units: millions\n",
    );
    let err3 = Book::load_disk(&f3.root).err().unwrap().message();
    assert!(
        err3.contains("ratings.csv:2' has invalid value 'Ba3' for moodys[2024]"),
        "got: {err3}"
    );

    // RejectsANumberInTextUnits
    let f4 = text_fixture("labelled:\n  formula: revenue\n  units: text");
    let b4 = Book::load_disk(&f4.root).unwrap();
    let v4 = View::load(&b4, &f4.path_to("ratings")).unwrap();
    let err4 = Engine::new(&v4)
        .cell("labelled", "2025")
        .unwrap_err()
        .message();
    assert!(
        err4.contains("'ratings.labelled[2025]' holds a number but its units 'text' format text"),
        "got: {err4}"
    );

    // RejectsACheckReadingText
    let f5 = text_fixture("");
    f5.write(
        "ratings/checks.yaml",
        "checks:\n  rated:\n    formula: moodys\n",
    );
    let b5 = Book::load_disk(&f5.root).unwrap();
    let v5 = View::load(&b5, &f5.path_to("ratings")).unwrap();
    let err5 = Engine::new(&v5).run_checks(None).unwrap_err().message();
    assert!(
        err5.contains("holds text, which a formula cannot read"),
        "got: {err5}"
    );
}

#[test]
fn lists_a_text_line_with_its_text_and_exports_as_text() {
    let f = text_fixture("");
    let book = Book::load_disk(&f.root).unwrap();
    let line = book.resolve("ratings.moodys", "").unwrap();
    let scope = book.scope_of(&line).unwrap();
    let view = View::for_check_scope(&book, &f.path_to(scope)).unwrap();
    let mut engine = Engine::new(&view);
    let periods = book.periods_for(scope);
    let rendered: Vec<String> = periods
        .iter()
        .map(|p| {
            let cell = engine.cell_at(&line, p).unwrap();
            let disp = PayloadBuilder::display(&view, &cell, false).unwrap();
            format!("{p} {disp}")
        })
        .collect();
    assert_eq!(
        format!("{line}  {}", rendered.join(", ")),
        "ratings.moodys  2024 Ba3, 2025 Ba2"
    );

    // ExportsATextLineAsText
    let bytes = export_xlsx_bytes(&f.root, None).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut ws_xml = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_name("xl/worksheets/sheet1.xml").unwrap(),
        &mut ws_xml,
    )
    .unwrap();
    let mut reader = XmlReader::from_str(&ws_xml);
    let mut cur_type: Option<String> = None;
    let mut in_t = false;
    let mut ba2_types = Vec::new();
    loop {
        match reader.read_event().unwrap() {
            Event::Start(e) => match e.local_name().as_ref() {
                b"c" => {
                    cur_type = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"t")
                        .map(|a| a.unescape_value().unwrap().into_owned());
                }
                b"t" => in_t = true,
                _ => {}
            },
            Event::Text(t) if in_t => {
                if t.unescape().unwrap() == "Ba2" {
                    ba2_types.push(cur_type.clone());
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_t = false,
                b"c" => cur_type = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    assert_eq!(ba2_types, vec![Some("inlineStr".to_string())]);
}
