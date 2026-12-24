mod common;

use std::fs;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use common::{TempFolder, ViewFixture};
use indexmap::IndexMap;
use libreta_core::schema::{
    Defaults, FactTableFile, LineItem, SourceInfo, SourceRegion, TableInfo, parse_fact_table_opt,
};
use libreta_core::{
    Book, CatalogHeading, CatalogLoader, Engine, Error, Formatter, GitFiles, PayloadBuilder, View,
    ViewCatalog, export_xlsx_bytes,
};
use zip::ZipArchive;

fn assert_invalid_data(error: Error, expected: &str) {
    assert!(
        matches!(error, Error::InvalidData(_)),
        "expected invalid data, got {error:?}"
    );
    let message = error.message();
    assert!(
        message.contains(expected),
        "expected '{expected}', got '{message}'"
    );
}

fn book_with(files: &[(&str, &str)]) -> TempFolder {
    let folder = TempFolder::new();
    folder.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nnavigation: []\n",
    );
    folder.write("facts/facts.csv", "line_item,2025\nrevenue,1");
    folder.write(
        "facts/facts.yaml",
        "table:\n  title: Facts\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    for (path, content) in files {
        folder.write(path, content);
    }
    folder
}

#[test]
fn broken_books_fail_as_invalid_data() {
    let revenue = "line_items:\n  revenue:\n    label: Revenue\n";
    let title = "table:\n  title: Facts\n";
    let bad_region = format!(
        "{title}source:\n  image: evidence.png\n{revenue}    image_regions:\n      2025: {{ x: 10, y: 20, width: 0, height: 40 }}\n"
    );
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "book.yaml",
            "name: Test\nnavigation: []\n".into(),
            "short_name",
        ),
        (
            "facts/facts.yaml",
            format!("{title}{revenue}mystery: value\n"),
            "mystery",
        ),
        (
            "facts/facts.yaml",
            format!("{title}{revenue}    label_note: Printed\n"),
            "label_note",
        ),
        (
            "facts/facts.yaml",
            format!("{title}  id: operations\n{revenue}"),
            "'id'",
        ),
        (
            "facts/facts.yaml",
            format!("{title}  periods: [2024, 2025]\n{revenue}"),
            "'periods'",
        ),
        (
            "facts/facts.yaml",
            format!("{title}  period_type: fiscal_year\n{revenue}"),
            "'period_type'",
        ),
        (
            "facts/facts.yaml",
            format!("{title}defaults:\n  printed: backwards\n{revenue}"),
            "backwards",
        ),
        (
            "facts/facts.yaml",
            format!("{title}defaults:\n  sign: negative\n{revenue}"),
            "negative",
        ),
        (
            "facts/facts.yaml",
            bad_region,
            "line_items.revenue.image_regions.2025",
        ),
        (
            "facts/facts.yaml",
            format!("{title}source:\n  image: ../../evidence.png\n{revenue}"),
            "inside the book",
        ),
        (
            "facts/facts.csv",
            "line_item,2025,2025\nrevenue,1,2".into(),
            "facts.csv:1' contains duplicate period '2025'",
        ),
        (
            "facts/facts.csv",
            "line_item,2024,2025\nrevenue,1".into(),
            "found 2",
        ),
        (
            "facts/facts.csv",
            "line_item,2025\nrevenue,1,2".into(),
            "found 3",
        ),
        (
            "facts/facts.csv",
            "line_item,2025\nrevenue,nope".into(),
            "revenue[2025]",
        ),
        (
            "facts/facts.csv",
            "line_item,2025\nrevenue,\"1".into(),
            "facts.csv:2' has a malformed quoted cell",
        ),
        (
            "facts/facts.csv",
            "line_item,2025,2026\nrevenue,2025-12-31,46387".into(),
            "mixes dates and numbers",
        ),
        (
            "facts/facts.yaml",
            format!("{title}defaults:\n  units: text\n{revenue}    sign: contra\n"),
            "gives text line revenue sign: contra",
        ),
        (
            "facts/facts.yaml",
            format!("{title}defaults:\n  units: text\n{revenue}    printed: negated\n"),
            "gives text line revenue printed: negated",
        ),
        (
            "facts/facts.yaml",
            format!("{title}defaults:\n  units: text\n{revenue}    missing: zero\n"),
            "gives text line revenue missing: zero",
        ),
    ];
    for (path, content, expected) in cases {
        let folder = book_with(&[(path, &content), ("facts/evidence.png", "png")]);
        assert_invalid_data(Book::load_disk(&folder.root).err().unwrap(), expected);
    }

    let mut broken_tables = book_with(&[]);
    for index in 0..40 {
        broken_tables.write(
            &format!("facts/table-{index:02}.csv"),
            &format!("line_item,2025\nline_{index},1"),
        );
        broken_tables.write(&format!("facts/table-{index:02}.yaml"), "line_items: {}\n");
    }
    broken_tables.write("facts/table-10.csv", "line_item,2025\nbroken");
    broken_tables.write("facts/table-30.yaml", "line_items: [\n");
    assert_invalid_data(
        Book::load_disk(&broken_tables.root).err().unwrap(),
        "table-10.csv",
    );

    broken_tables = book_with(&[
        ("facts/restatement.csv", "line_item,2025\nrevenue,301"),
        ("facts/restatement.yaml", "defaults:\n  units: millions\n"),
    ]);
    assert_invalid_data(
        Book::load_disk(&broken_tables.root).err().unwrap(),
        "revenue[2025]",
    );

    broken_tables = book_with(&[
        ("facts/interim.csv", "line_item,H1 2026\nrevenue,140"),
        ("facts/interim.yaml", "defaults:\n  units: percent\n"),
    ]);
    assert_invalid_data(Book::load_disk(&broken_tables.root).err().unwrap(), "Units");
}

#[test]
fn invalid_inclusions_fail_as_invalid_data() {
    for (declaration, expected) in [
        ("  - id: missing\n    path: children/missing", "book.yaml"),
        (
            "  - id: same-name\n    path: children/alpha\n  - id: same_name\n    path: children/beta",
            "inclusion id",
        ),
        ("  - id: parent\n    path: .", "ecursive inclusion"),
        ("  - id: outside\n    path: ../outside", "must stay inside"),
        ("  - id: books\n    path: children/alpha", "reserved"),
    ] {
        let book =
            format!("name: Parent\nshort_name: Parent\nnavigation: []\nbooks:\n{declaration}\n");
        let folder = book_with(&[
            ("book.yaml", &book),
            (
                "children/alpha/book.yaml",
                "name: Alpha\nshort_name: Alpha\nnavigation: []\n",
            ),
            (
                "children/beta/book.yaml",
                "name: Beta\nshort_name: Beta\nnavigation: []\n",
            ),
        ]);
        assert_invalid_data(Book::load_disk(&folder.root).err().unwrap(), expected);
    }
}

#[test]
fn combined_fact_tables_present_one_row() {
    let folder = book_with(&[
        ("facts/interim.csv", "line_item,H1 2026\nrevenue,140"),
        ("facts/interim.yaml", "defaults:\n  units: millions\n"),
        (
            "view.yaml",
            "title: Financials\ncolumns: [H1 2026, 2025]\nrows:\n  - line: revenue\n",
        ),
        ("formats.yaml", "formats:\n  millions:\n    decimals: 0\n"),
    ]);
    let book = Book::load_disk(&folder.root).unwrap();
    let view = View::load(&book, &folder.root).unwrap();
    let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();

    assert_eq!(payload.rows.len(), 1);
    assert_eq!(payload.rows[0].cells.len(), 2);
}

fn git(folder: &TempFolder, arguments: &[&str]) {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(&folder.root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_book_at_a_revision_keeps_its_root_and_displays_committed_values() {
    let repository = TempFolder::new();
    git(&repository, &["init", "--quiet"]);
    repository.write(
        "books/acme/book.yaml",
        "name: Acme\nshort_name: Acme\nnavigation: []\n",
    );
    repository.write("books/acme/facts/facts.csv", "line_item,2025\nrevenue,100");
    repository.write(
        "books/acme/facts/facts.yaml",
        "table:\n  title: Facts\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    git(&repository, &["add", "--all"]);
    git(
        &repository,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--quiet",
            "-m",
            "book",
        ],
    );
    repository.write("books/acme/facts/facts.csv", "line_item,2025\nrevenue,200");

    let root: PathBuf = repository.path_to("books/acme");
    let book = Book::load(&root, Arc::new(GitFiles::open(&root, "HEAD").unwrap())).unwrap();
    assert_eq!(book.root, root);
    assert_eq!(book.facts["revenue"].cells["2025"].value, 100.0);

    let view = View::for_line(&book, "revenue").unwrap();
    let cell = Engine::new(&view).cell("revenue", "2025").unwrap();
    assert_eq!(PayloadBuilder::display(&view, &cell, false).unwrap(), "100");

    assert_invalid_data(GitFiles::open(&root, "nowhere").err().unwrap(), "nowhere");
}

fn write_view(fixture: &ViewFixture, folder: &str) {
    fixture.write(
        &format!("{folder}/formulas.yaml"),
        "formulas:\n  one:\n    formula: \"1\"\n",
    );
    fixture.write(
        &format!("{folder}/view.yaml"),
        &format!("title: {folder}\ncolumns: [2025]\nrows:\n  - line: one\n"),
    );
}

fn catalog(navigation: &str, views: &[&str]) -> ViewCatalog {
    let fixture = ViewFixture::new();
    fixture.write(
        "book.yaml",
        &format!("name: Headings\nshort_name: HEAD\nnavigation:\n{navigation}"),
    );
    for view in views {
        write_view(&fixture, view);
    }
    CatalogLoader::load(&Book::load_disk(&fixture.folder.root).unwrap(), 1).unwrap()
}

fn heading(name: &str, depth: i32) -> CatalogHeading {
    CatalogHeading {
        name: name.to_string(),
        depth,
    }
}

#[test]
fn catalog_views_carry_the_names_and_depths_of_their_headings() {
    let grouped = catalog(
        "  - heading: Statements\n    children:\n      - operations\n      - heading: Detail\n        children:\n          - balance\n  - parent:\n      - heading: Breakdown\n        children:\n          - parent/child\n",
        &["operations", "balance", "parent", "parent/child"],
    );
    assert_eq!(grouped.views[0].headings, [heading("Statements", 0)]);
    assert_eq!(
        grouped.views[1].headings,
        [heading("Statements", 0), heading("Detail", 0)]
    );
    assert!(grouped.views[2].headings.is_empty());
    assert_eq!(grouped.views[2].book, None);
    assert_eq!(grouped.views[3].headings, [heading("Breakdown", 1)]);

    let named_alike = catalog(
        "  - heading: operations\n    children: [operations]\n  - heading:\n      - heading/detail\n",
        &["operations", "heading", "heading/detail"],
    );
    assert_eq!(named_alike.views[0].headings, [heading("operations", 0)]);
}

#[test]
fn a_shared_line_is_one_reference_to_the_first_view_in_navigation_order() {
    let fixture = ViewFixture::new();
    fixture.write(
        "book.yaml",
        "name: Shared inputs\nshort_name: SHARED\nnavigation:\n  - spread\n  - heading: Inputs\n    children:\n      - inputs/secondary\n      - inputs/primary\n",
    );
    fixture.write("inputs/facts/figures.csv", "line_item,2026\nrevenue,100\n");
    fixture.write("inputs/facts/figures.yaml", "table:\n  title: Figures\n");
    for id in ["primary", "secondary"] {
        fixture.write(
            &format!("inputs/{id}/view.yaml"),
            "title: Inputs\ncolumns: [2026]\nrows:\n  - line: revenue\n",
        );
    }
    fixture.write(
        "spread/formulas.yaml",
        "formulas:\n  revenue:\n    formula: inputs.revenue[\"2026\"]\n",
    );
    fixture.write(
        "spread/view.yaml",
        "title: Spread\ncolumns: [Spread]\nrows:\n  - line: revenue\n",
    );

    let payload = fixture.payload("spread").unwrap();
    assert_eq!(payload.rows.len(), 1);
    let references = &payload.rows[0].formula.as_ref().unwrap().references;
    assert_eq!(references.len(), 1);
    assert_eq!(
        references[0].source_view.as_deref(),
        Some("inputs/secondary")
    );
}

fn read_table(yaml: &str) -> FactTableFile {
    parse_fact_table_opt(yaml, "facts.yaml")
        .unwrap_or_else(|error| panic!("{error} for:\n{yaml}"))
        .unwrap()
}

fn titled(title: &str) -> FactTableFile {
    FactTableFile {
        table: Some(TableInfo {
            title: title.to_string(),
        }),
        ..Default::default()
    }
}

fn with_lines(lines: Vec<(&str, Option<LineItem>)>) -> FactTableFile {
    FactTableFile {
        line_items: Some(
            lines
                .into_iter()
                .map(|(name, line)| (name.to_string(), line))
                .collect(),
        ),
        ..Default::default()
    }
}

fn labelled(label: &str) -> Option<LineItem> {
    Some(LineItem {
        label: label.to_string(),
        ..Default::default()
    })
}

fn with_region(region: Option<SourceRegion>) -> FactTableFile {
    with_lines(vec![(
        "a",
        Some(LineItem {
            image_regions: Some(IndexMap::from([("2024".to_string(), region)])),
            ..Default::default()
        }),
    )])
}

fn with_details(details: Option<IndexMap<String, Option<String>>>) -> FactTableFile {
    FactTableFile {
        source: Some(SourceInfo {
            details,
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn reads_every_property_of_a_plain_fact_table() {
    let yaml = r#"table:
  title: Net bookings
source:
  url: https://example.com/10-q.htm
  image: 2021-12-31.png
  note: "Quoted: with a colon"
  details:
    Document: sec-10-q.html
    Page: 12
defaults:
  units: millions
  printed: negated
  sign: contra
  missing: zero
line_items:
  net_bookings:
    label: Net Bookings
    units: ~
    note: |
      Two lines,
      kept apart.
    cell_notes:
      FY2021 Q3: 'It''s restated'
    image_regions:
      FY2021 Q3:
        x: 319
        y: 0
        width: 40
        height: -15
      '2024': {x: 1, y: 2, width: 3, height: 4}
  2024:
    label: 12
    printed: Null
    sign: null
    missing:"#;
    let expected = FactTableFile {
        table: Some(TableInfo {
            title: "Net bookings".into(),
        }),
        source: Some(SourceInfo {
            url: "https://example.com/10-q.htm".into(),
            image: "2021-12-31.png".into(),
            note: "Quoted: with a colon".into(),
            details: Some(IndexMap::from([
                ("Document".to_string(), Some("sec-10-q.html".to_string())),
                ("Page".to_string(), Some("12".to_string())),
            ])),
        }),
        defaults: Some(Defaults {
            units: "millions".into(),
            printed: "negated".into(),
            sign: "contra".into(),
            missing: "zero".into(),
        }),
        line_items: Some(IndexMap::from([
            (
                "net_bookings".to_string(),
                Some(LineItem {
                    label: "Net Bookings".into(),
                    note: Some("Two lines,\nkept apart.\n".into()),
                    cell_notes: Some(IndexMap::from([(
                        "FY2021 Q3".to_string(),
                        Some("It's restated".to_string()),
                    )])),
                    image_regions: Some(IndexMap::from([
                        (
                            "FY2021 Q3".to_string(),
                            Some(SourceRegion {
                                x: 319,
                                y: 0,
                                width: 40,
                                height: -15,
                            }),
                        ),
                        (
                            "2024".to_string(),
                            Some(SourceRegion {
                                x: 1,
                                y: 2,
                                width: 3,
                                height: 4,
                            }),
                        ),
                    ])),
                    ..Default::default()
                }),
            ),
            ("2024".to_string(), labelled("12")),
        ])),
    };
    assert_eq!(read_table(yaml), expected);
}

#[test]
fn reads_unusual_fact_tables_with_defaults_for_what_they_omit() {
    let no_table = FactTableFile {
        table: None,
        ..Default::default()
    };
    let cases = [
        ("table:\n", no_table.clone()),
        ("table: ~\n", no_table),
        ("table:\n  title: x\n...\n", titled("x")),
        ("%YAML 1.2\n---\ntable:\n  title: x\n", titled("x")),
        (
            "line_items: ~\n",
            FactTableFile {
                line_items: None,
                ..Default::default()
            },
        ),
        ("line_items:\n  a:\n", with_lines(vec![("a", None)])),
        (
            "line_items:\n  a:\n    label: x\n    label: y\n",
            with_lines(vec![("a", labelled("y"))]),
        ),
        (
            "line_items:\n  a: {label: x}\n  b: {label: z}\n  a: {label: y}\n",
            with_lines(vec![("a", labelled("y")), ("b", labelled("z"))]),
        ),
        (
            "line_items:\n  a:\n    label: \"~\"\n    note: ''\n    units: nUll\n",
            with_lines(vec![(
                "a",
                Some(LineItem {
                    label: "~".into(),
                    note: Some(String::new()),
                    units: Some("nUll".into()),
                    ..Default::default()
                }),
            )]),
        ),
        (
            "line_items:\n  a:\n    label: >\n      ~\n",
            with_lines(vec![("a", labelled("~\n"))]),
        ),
        (
            "line_items:\n  a:\n    label: !!str 12\n",
            with_lines(vec![("a", labelled("12"))]),
        ),
        (
            "line_items:\n  a: &x {label: q}\n  b: *x\n",
            with_lines(vec![("a", labelled("q")), ("b", labelled("q"))]),
        ),
        ("source:\n  details: ~\n", with_details(None)),
        (
            "source:\n  details:\n    a: 1\n    b: ~\n    c:\n",
            with_details(Some(IndexMap::from([
                ("a".to_string(), Some("1".to_string())),
                ("b".to_string(), None),
                ("c".to_string(), None),
            ]))),
        ),
        (
            "line_items:\n  a:\n    image_regions:\n      '2024':\n",
            with_region(None),
        ),
        (
            "line_items:\n  a:\n    image_regions: ~\n",
            with_lines(vec![(
                "a",
                Some(LineItem {
                    image_regions: None,
                    ..Default::default()
                }),
            )]),
        ),
        (
            "line_items:\n  a:\n    image_regions:\n      '2024': {x: 0x10, y: +5, width: 1_000, height: 012}\n",
            with_region(Some(SourceRegion {
                x: 16,
                y: 5,
                width: 1000,
                height: 10,
            })),
        ),
        (
            "line_items:\n  a:\n    image_regions:\n      '2024': {x: '5', y: ' 6', width: \"7\", height: -0}\n",
            with_region(Some(SourceRegion {
                x: 5,
                y: 6,
                width: 7,
                height: 0,
            })),
        ),
    ];
    for (yaml, expected) in cases {
        assert_eq!(read_table(yaml), expected, "for:\n{yaml}");
    }
}

#[test]
fn unreadable_fact_tables_name_the_file_and_the_unknown_property() {
    for (yaml, expected) in [
        (
            "line_items:\n  a:\n    bogus: 1\n",
            "Property 'bogus' not found on type",
        ),
        (
            "Line_items: {}\n",
            "Property 'Line_items' not found on type",
        ),
        (
            "<<: {table: {title: x}}\n",
            "Property '<<' not found on type",
        ),
        (
            "line_items:\n  a:\n    image_regions:\n      '2024': {x: 1, y: 1, width: 1, height: 1, depth: 1}\n",
            "Property 'depth' not found on type",
        ),
        ("table: x\n", ""),
        ("table:\n  title: x\n---\ntable:\n  title: y\n", ""),
        ("line_items:\n  a:\n    label: \"unterminated\n", ""),
    ] {
        let folder = book_with(&[("facts/facts.yaml", yaml)]);
        let error = Book::load_disk(&folder.root).err().unwrap();
        let path = folder.path_to("facts/facts.yaml");
        assert!(
            error
                .message()
                .starts_with(&format!("Invalid YAML in '{}': ", path.display())),
            "got: {error}"
        );
        assert_invalid_data(error, expected);
    }
}

fn dates_and_text(formulas: &str) -> TempFolder {
    let folder = TempFolder::new();
    for (path, content) in [
        (
            "book.yaml",
            "name: Test\nshort_name: Test\nunits: millions\nnavigation: [lines]\n",
        ),
        (
            "formats.yaml",
            "formats:\n  millions:\n    decimals: 0\n  date:\n    date: yyyy-MM-dd\n",
        ),
        (
            "lines/facts/periods.csv",
            "line_item,2025,2026\nperiod_end,2025-12-31,2026-12-31\n",
        ),
        ("lines/facts/periods.yaml", "defaults:\n  units: date\n"),
        (
            "lines/facts/ratings.csv",
            "line_item,2025,2026\nmoodys,Ba3,Ba2\n",
        ),
        ("lines/facts/ratings.yaml", "defaults:\n  units: text\n"),
        (
            "lines/facts/inputs.csv",
            "line_item,2025,2026\nrevenue,100,120\n",
        ),
        ("lines/facts/inputs.yaml", "defaults:\n  units: millions\n"),
        (
            "lines/view.yaml",
            "title: Ratings\ncolumns: [2025, 2026]\nrows:\n  - line: moodys\n  - line: revenue\n",
        ),
    ] {
        folder.write(path, content);
    }
    folder.write("lines/formulas.yaml", &format!("formulas:\n{formulas}"));
    folder
}

#[test]
fn misused_dates_and_text_fail_as_invalid_data() {
    for (formula, units, expected) in [
        ("period_end * 2", "", "multiplies a date"),
        ("eomonth(revenue, 12)", "", "takes the eomonth of a number"),
        (
            "eomonth(period_end, period_end)",
            "",
            "moves eomonth by a date",
        ),
        ("period_end / 2", "", "divides a date"),
        ("period_end ^ 2", "", "raises a date"),
        ("-period_end", "", "negates a date"),
        ("period_end + period_end", "", "adds two dates"),
        ("revenue - period_end", "", "subtracts a date from a number"),
        ("period_end > revenue", "", "compares a date with a number"),
        ("max(period_end, revenue)", "", "mixes dates and numbers"),
        ("sum(period_end[\"2025\":\"2026\"])", "", "sum of dates"),
        ("period_end + 1", "", "have no date format"),
        ("revenue", "date", "format a date"),
        ("revenue", "text", "format text"),
        ("moodys", "", "holds text, which a formula cannot read"),
        (
            "revenue + moodys",
            "",
            "holds text, which a formula cannot read",
        ),
        (
            "sum(moodys[\"2025\":\"2026\"])",
            "",
            "holds text, which a formula cannot read",
        ),
    ] {
        let units = if units.is_empty() {
            String::new()
        } else {
            format!("    units: {units}\n")
        };
        let folder = dates_and_text(&format!("  misused:\n    formula: {formula}\n{units}"));
        let book = Book::load_disk(&folder.root).unwrap();
        let view = View::load(&book, &folder.path_to("lines")).unwrap();
        assert_invalid_data(
            Engine::new(&view).cell("misused", "2025").unwrap_err(),
            expected,
        );
    }

    let undated = dates_and_text("  one:\n    formula: \"1\"\n");
    undated.write(
        "lines/facts/undated.csv",
        "line_item,2025\nclosing,2025-12-31\n",
    );
    undated.write("lines/facts/undated.yaml", "defaults:\n  units: millions\n");
    let book = Book::load_disk(&undated.root).unwrap();
    let view = View::load(&book, &undated.path_to("lines")).unwrap();
    assert_invalid_data(
        Engine::new(&view).cell("closing", "2025").unwrap_err(),
        "'lines.closing[2025]' holds a date but its units 'millions' have no date format",
    );

    for (formula, expected) in [
        ("period_end * 2", "multiplies a date"),
        ("moodys", "holds text, which a formula cannot read"),
    ] {
        let folder = dates_and_text("  one:\n    formula: \"1\"\n");
        folder.write(
            "lines/checks.yaml",
            &format!("checks:\n  misused:\n    formula: {formula}\n"),
        );
        let book = Book::load_disk(&folder.root).unwrap();
        let view = View::load(&book, &folder.path_to("lines")).unwrap();
        assert_invalid_data(Engine::new(&view).run_checks(None).unwrap_err(), expected);
    }
}

#[test]
fn an_exported_text_line_is_on_the_sheet_named_for_its_view() {
    let folder = dates_and_text("  one:\n    formula: \"1\"\n");
    let bytes = export_xlsx_bytes(&folder.root, None).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut read = |path: &str| {
        let mut xml = String::new();
        archive
            .by_name(path)
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        xml
    };

    assert!(read("xl/workbook.xml").contains("name=\"Ratings\""));
    assert_eq!(read("xl/worksheets/sheet1.xml").matches(">Ba2<").count(), 1);
}

#[test]
fn formatting_in_undefined_units_is_a_format_error() {
    let folder = TempFolder::new();
    let view = folder.path_to("book/view");
    fs::create_dir_all(&view).unwrap();
    let formatter = Formatter::new(Formatter::load_disk(&view, &folder.path_to("book")).unwrap());

    assert!(matches!(
        formatter.format(Some("millions"), 1.0),
        Err(Error::Format(_))
    ));
}
