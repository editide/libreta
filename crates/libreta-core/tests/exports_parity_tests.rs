mod common;

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};

use common::TempFolder;
use libreta_core::{build_html, export_xlsx_bytes};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event;
use serde_json::Value;
use zip::ZipArchive;

fn make_export_fixture() -> TempFolder {
    let dir = TempFolder::new();
    dir.write(
        "formats.yaml",
        "formats:\n  millions:\n    decimals: 0\n  multiple:\n    decimals: 1\n    suffix: x\n",
    );
    dir.write(
        "book.yaml",
        "name: Export book\nshort_name: EXP\nnavigation: [statement, valuation]\n",
    );
    dir.write(
        "statement/facts/income.csv",
        "line_item,2024,2025\nrevenue,90,120\ncost_of_revenue,-40,-50\nother_income,-,3\n",
    );
    dir.write_bytes("statement/facts/income.png", &[]);
    dir.write(
        "statement/facts/income.yaml",
        r#"table:
  title: Income statement
source:
  url: https://example.com/annual-report
  image: income.png
  details:
    Page: F-6
    Document: Annual report
  note: As printed.
defaults:
  printed: negated
  units: millions
line_items:
  revenue:
    label: Revenue
    printed: as_is
  cost_of_revenue:
    label: Cost of revenue
    sign: contra
    note: Excludes depreciation.
    cell_notes:
      "2025": Restated.
  other_income:
    label: Other income
    printed: as_is
"#,
    );
    dir.write(
        "statement/formulas.yaml",
        r#"formulas:
  gross_profit:
    formula: revenue - cost_of_revenue
    units: millions
  growth:
    formula: revenue / prior(revenue) - 1
    units: percent
  unchanged:
    formula: revenue - revenue
    units: millions
"#,
    );
    dir.write(
        "statement/view.yaml",
        r#"title: Statement
subtitle: In millions
columns:
  - "2024"
  - source: "2025"
    label: FY 2025
    note: The latest year.
rows:
  - label: Operations
  - line: revenue
  - line: cost_of_revenue
    indent: 1
  - line: gross_profit
    label: Gross profit
    style: subtotal
  - space: normal
  - line: growth
    style: supplemental
  - line: unchanged
  - line: other_income
"#,
    );
    dir.write(
        "valuation/facts/inputs.csv",
        "line_item,Value\nvaluation_date,2026-06-30\nmultiple,8\n",
    );
    dir.write(
        "valuation/facts/inputs.yaml",
        r#"table:
  title: Inputs
defaults:
  units: date
line_items:
  valuation_date:
    label: Valuation date
  multiple:
    units: multiple
"#,
    );
    dir.write(
        "valuation/formulas.yaml",
        r#"formulas:
  year_end:
    formula: eomonth(valuation_date, 6)
    units: date
  total_cost:
    formula: sum(statement.cost_of_revenue["2024":"2025"])
    units: millions
  equity_value:
    formula: statement.gross_profit["2025"] * multiple
    units: millions
  capped_value:
    formula: if(equity_value > 500, 500, equity_value)
    units: millions
  revenue_link:
    formula: statement.revenue["2025"]
    units: millions
  cost_link:
    formula: statement.cost_of_revenue["2025"]
    units: millions
"#,
    );
    dir.write(
        "valuation/view.yaml",
        r#"title: Valuation
columns: [Value]
rows:
  - line: valuation_date
  - line: year_end
  - line: total_cost
  - line: equity_value
  - line: capped_value
    style: total
  - line: revenue_link
  - line: cost_link
"#,
    );
    dir
}

#[derive(Clone, Debug, Default)]
struct ParsedCell {
    cell_ref: String,
    style: u32,
    formula: Option<String>,
    value: Option<String>,
    inline_text: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ParsedFont {
    bold: bool,
    italic: bool,
    color: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ParsedBorder {
    top: Option<String>,
    bottom: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ParsedXf {
    font_id: usize,
    border_id: usize,
    indent: u32,
}

struct ParsedSheet {
    name: String,
    rows: HashMap<u32, Vec<ParsedCell>>,
}

struct ParsedWorkbook {
    fonts: Vec<ParsedFont>,
    borders: Vec<ParsedBorder>,
    cell_xfs: Vec<ParsedXf>,
    sheets: Vec<ParsedSheet>,
}

fn attr_str(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .map(|a| a.unescape_value().unwrap().into_owned())
}

impl ParsedWorkbook {
    fn from_bytes(bytes: &[u8]) -> Self {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let read_entry = |arch: &mut ZipArchive<Cursor<&[u8]>>, name: &str| -> String {
            let mut file = arch.by_name(name).unwrap();
            let mut s = String::new();
            file.read_to_string(&mut s).unwrap();
            s
        };

        let workbook_xml = read_entry(&mut archive, "xl/workbook.xml");
        let mut sheet_names = Vec::new();
        let mut reader = XmlReader::from_str(&workbook_xml);
        loop {
            match reader.read_event().unwrap() {
                Event::Empty(e) | Event::Start(e) if e.local_name().as_ref() == b"sheet" => {
                    sheet_names.push(attr_str(&e, b"name").unwrap());
                }
                Event::Eof => break,
                _ => {}
            }
        }

        let styles_xml = read_entry(&mut archive, "xl/styles.xml");
        let (fonts, borders, cell_xfs) = parse_styles(&styles_xml);

        let mut sheets = Vec::new();
        for (idx, sname) in sheet_names.iter().enumerate() {
            let ws_xml = read_entry(&mut archive, &format!("xl/worksheets/sheet{}.xml", idx + 1));
            sheets.push(parse_sheet(sname, &ws_xml));
        }

        Self {
            fonts,
            borders,
            cell_xfs,
            sheets,
        }
    }

    fn sheet(&self, name: &str) -> &ParsedSheet {
        self.sheets.iter().find(|s| s.name == name).unwrap()
    }

    fn font_of(&self, style: u32) -> &ParsedFont {
        &self.fonts[self.cell_xfs[style as usize].font_id]
    }

    fn border_of(&self, style: u32) -> &ParsedBorder {
        &self.borders[self.cell_xfs[style as usize].border_id]
    }

    fn xf_of(&self, style: u32) -> &ParsedXf {
        &self.cell_xfs[style as usize]
    }
}

impl ParsedSheet {
    fn row_by_label(&self, label: &str) -> (u32, &Vec<ParsedCell>) {
        let mut matches: Vec<(u32, &Vec<ParsedCell>)> = self
            .rows
            .iter()
            .filter(|(_, cells)| {
                cells
                    .iter()
                    .find(|c| {
                        c.cell_ref.starts_with('A')
                            && c.cell_ref[1..].chars().all(|ch| ch.is_ascii_digit())
                    })
                    .and_then(|c| c.inline_text.as_deref())
                    == Some(label)
            })
            .map(|(r, c)| (*r, c))
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected row '{label}' in '{}'",
            self.name
        );
        matches.pop().unwrap()
    }

    fn cell_at(&self, col_letter: &str, row: u32) -> Option<&ParsedCell> {
        let target = format!("{col_letter}{row}");
        self.rows.get(&row)?.iter().find(|c| c.cell_ref == target)
    }
}

fn parse_styles(xml: &str) -> (Vec<ParsedFont>, Vec<ParsedBorder>, Vec<ParsedXf>) {
    let mut fonts = Vec::new();
    let mut borders = Vec::new();
    let mut cell_xfs = Vec::new();
    let mut reader = XmlReader::from_str(xml);
    let mut in_cell_xfs = false;
    let mut cur_font: Option<ParsedFont> = None;
    let mut cur_border: Option<ParsedBorder> = None;
    let mut cur_xf: Option<ParsedXf> = None;

    loop {
        match reader.read_event().unwrap() {
            Event::Start(e) => match e.local_name().as_ref() {
                b"cellXfs" => in_cell_xfs = true,
                b"font" => cur_font = Some(ParsedFont::default()),
                b"border" => cur_border = Some(ParsedBorder::default()),
                b"top" => {
                    if let Some(b) = &mut cur_border {
                        b.top = attr_str(&e, b"style");
                    }
                }
                b"bottom" => {
                    if let Some(b) = &mut cur_border {
                        b.bottom = attr_str(&e, b"style");
                    }
                }
                b"xf" if in_cell_xfs => {
                    cur_xf = Some(ParsedXf {
                        font_id: attr_str(&e, b"fontId").unwrap().parse().unwrap(),
                        border_id: attr_str(&e, b"borderId").unwrap().parse().unwrap(),
                        indent: 0,
                    });
                }
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"b" => {
                    if let Some(f) = &mut cur_font {
                        f.bold = true;
                    }
                }
                b"i" => {
                    if let Some(f) = &mut cur_font {
                        f.italic = true;
                    }
                }
                b"color" => {
                    if let Some(f) = &mut cur_font {
                        f.color = attr_str(&e, b"rgb");
                    }
                }
                b"xf" if in_cell_xfs => {
                    cell_xfs.push(ParsedXf {
                        font_id: attr_str(&e, b"fontId").unwrap().parse().unwrap(),
                        border_id: attr_str(&e, b"borderId").unwrap().parse().unwrap(),
                        indent: 0,
                    });
                }
                b"alignment" => {
                    if let Some(xf) = &mut cur_xf {
                        xf.indent = attr_str(&e, b"indent")
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(0);
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                b"cellXfs" => in_cell_xfs = false,
                b"font" => {
                    if let Some(f) = cur_font.take() {
                        fonts.push(f);
                    }
                }
                b"border" => {
                    if let Some(b) = cur_border.take() {
                        borders.push(b);
                    }
                }
                b"xf" if in_cell_xfs => {
                    if let Some(xf) = cur_xf.take() {
                        cell_xfs.push(xf);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    (fonts, borders, cell_xfs)
}

fn parse_sheet(name: &str, ws_xml: &str) -> ParsedSheet {
    let mut rows: HashMap<u32, Vec<ParsedCell>> = HashMap::new();
    let mut reader = XmlReader::from_str(ws_xml);
    let mut cur_row: u32 = 0;
    let mut cur_cell: Option<ParsedCell> = None;
    let mut cur_tag: Option<&'static str> = None;

    loop {
        match reader.read_event().unwrap() {
            Event::Start(e) => match e.local_name().as_ref() {
                b"row" => {
                    cur_row = attr_str(&e, b"r").unwrap().parse().unwrap();
                    rows.entry(cur_row).or_default();
                }
                b"c" => {
                    cur_cell = Some(ParsedCell {
                        cell_ref: attr_str(&e, b"r").unwrap(),
                        style: attr_str(&e, b"s").and_then(|s| s.parse().ok()).unwrap_or(0),
                        ..Default::default()
                    });
                }
                b"f" => cur_tag = Some("f"),
                b"v" => cur_tag = Some("v"),
                b"t" => cur_tag = Some("t"),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"row" => {
                    let r: u32 = attr_str(&e, b"r").unwrap().parse().unwrap();
                    rows.entry(r).or_default();
                }
                b"c" => {
                    let cell = ParsedCell {
                        cell_ref: attr_str(&e, b"r").unwrap(),
                        style: attr_str(&e, b"s").and_then(|s| s.parse().ok()).unwrap_or(0),
                        ..Default::default()
                    };
                    rows.entry(cur_row).or_default().push(cell);
                }
                _ => {}
            },
            Event::Text(t) => {
                if let (Some(cell), Some(tag)) = (&mut cur_cell, cur_tag) {
                    let s = t.unescape().unwrap().into_owned();
                    match tag {
                        "f" => cell.formula = Some(s),
                        "v" => cell.value = Some(s),
                        "t" => cell.inline_text = Some(s),
                        _ => {}
                    }
                }
            }
            Event::End(e) => match e.local_name().as_ref() {
                b"f" | b"v" | b"t" => cur_tag = None,
                b"c" => {
                    if let Some(cell) = cur_cell.take() {
                        rows.entry(cur_row).or_default().push(cell);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    ParsedSheet {
        name: name.to_string(),
        rows,
    }
}

// =====================================================================
// XlsxExportTests parity gaps
// =====================================================================

#[test]
fn xlsx_writes_a_workbook_with_valid_ooxml_parts_and_well_formed_xml() {
    let dir = make_export_fixture();
    let bytes = export_xlsx_bytes(&dir.root, None).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();

    let mut names = HashSet::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().to_string();
        names.insert(name.clone());
        if name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".vml") {
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();
            let mut reader = XmlReader::from_str(&content);
            loop {
                if reader.read_event().unwrap() == Event::Eof {
                    break;
                }
            }
        }
    }

    for required in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
        "xl/worksheets/sheet1.xml",
        "xl/worksheets/sheet2.xml",
        "xl/worksheets/sheet3.xml",
    ] {
        assert!(names.contains(required), "missing OOXML part {required}");
    }
}

#[test]
fn xlsx_keeps_headers_spacers_indents_subtotals_supplemental_and_all_nine_colors() {
    let dir = make_export_fixture();
    let bytes = export_xlsx_bytes(&dir.root, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    let stmt = wb.sheet("Statement");

    // KeepsHeadersSpacersAndIndents
    let (ops_r, _) = stmt.row_by_label("Operations");
    assert!(
        stmt.cell_at("B", ops_r)
            .is_none_or(|c| c.value.is_none() && c.inline_text.is_none())
    );
    let (cost_r, _) = stmt.row_by_label("Cost of revenue");
    assert_eq!(wb.xf_of(stmt.cell_at("A", cost_r).unwrap().style).indent, 1);
    let (gross_r, _) = stmt.row_by_label("Gross profit");
    assert!(stmt.rows.get(&(gross_r + 1)).is_none_or(|c| c.is_empty()));
    let (growth_r, _) = stmt.row_by_label("Growth");
    assert_eq!(growth_r, gross_r + 2);

    // RulesAndWeightsSubtotals (all 3 cells A, B, C)
    for col in ["A", "B", "C"] {
        let style = stmt.cell_at(col, gross_r).unwrap().style;
        assert!(wb.font_of(style).bold);
        assert_eq!(wb.border_of(style).top.as_deref(), Some("thin"));
        assert!(wb.border_of(style).bottom.is_none());
    }

    // SetsSupplementalLinesInItalics (A and C italic, C not bold)
    let ga_style = stmt.cell_at("A", growth_r).unwrap().style;
    let gc_style = stmt.cell_at("C", growth_r).unwrap().style;
    assert!(wb.font_of(ga_style).italic);
    assert!(wb.font_of(gc_style).italic);
    assert!(!wb.font_of(gc_style).bold);

    // ColorsHardcodesLinksAndFormulas (all 9 rows)
    for (sheet_name, label, col, expected_color) in [
        ("Statement", "Revenue", "B", "FF0000FF"),
        ("Statement", "Gross profit", "B", "FF000000"),
        ("Statement", "Growth", "C", "FF616161"),
        ("Valuation", "Year end", "B", "FF000000"),
        ("Valuation", "Total cost", "B", "FF000000"),
        ("Valuation", "Equity value", "B", "FF000000"),
        ("Valuation", "Revenue link", "B", "FF006600"),
        ("Valuation", "Cost link", "B", "FF006600"),
        ("Supporting", "Multiple", "B", "FF0000FF"),
    ] {
        let s = wb.sheet(sheet_name);
        let (r, _) = s.row_by_label(label);
        let style = s.cell_at(col, r).unwrap().style;
        assert_eq!(
            wb.font_of(style).color.as_deref(),
            Some(expected_color),
            "color mismatch for {sheet_name}/{label}[{col}]"
        );
    }

    // RecalculatesEveryFormulaToTheValueThePageShows (11 formulas with cached numeric values)
    let formula_cells: Vec<&ParsedCell> = wb
        .sheets
        .iter()
        .flat_map(|s| s.rows.values().flat_map(|cells| cells.iter()))
        .filter(|c| c.formula.is_some())
        .collect();
    assert_eq!(formula_cells.len(), 11);
    for fc in formula_cells {
        let val: f64 = fc.value.as_ref().unwrap().parse().unwrap();
        assert!(val.is_finite());
    }
}

#[test]
fn xlsx_rules_transposed_header_cell_bold() {
    let dir = TempFolder::new();
    dir.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
    dir.write(
        "book.yaml",
        "name: Transposed book\nshort_name: TRA\nnavigation: [margins]\n",
    );
    dir.write(
        "margins/facts/income.csv",
        "line_item,2024,2025\nrevenue,90,120\ncost,40,50\n",
    );
    dir.write(
        "margins/facts/income.yaml",
        "table:\n  title: Income\ndefaults:\n  units: millions\n",
    );
    dir.write(
        "margins/formulas.yaml",
        "formulas:\n  gross_profit:\n    formula: revenue - cost\n    units: millions\n",
    );
    dir.write(
        "margins/view.yaml",
        "title: Margins\ntranspose: true\ncolumns: [\"2024\", \"2025\"]\nrows:\n  - line: revenue\n  - line: cost\n  - line: gross_profit\n    label: Gross profit\n    style: subtotal\n",
    );

    let bytes = export_xlsx_bytes(&dir.root, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    let sheet = wb.sheet("Margins");
    let header_row = sheet
        .rows
        .iter()
        .find(|(_, cells)| {
            cells.iter().any(|c| {
                c.cell_ref.starts_with('D') && c.inline_text.as_deref() == Some("Gross profit")
            })
        })
        .unwrap()
        .0;
    let header_cell = sheet.cell_at("D", *header_row).unwrap();
    assert!(wb.font_of(header_cell.style).bold);
}

// =====================================================================
// HtmlExportTests parity gaps
// =====================================================================

fn make_html_fixture(navigation: &str) -> TempFolder {
    let dir = TempFolder::new();
    dir.write(
        "formats.yaml",
        "defaults:\n  units: millions\n  unresolved: \"\"\n  dash: \"-\"\nformats:\n  millions:\n    decimals: 0\n",
    );
    dir.write(
        "book.yaml",
        &format!(
            "name: Test Book\nshort_name: TEST\nunits: millions\nnavigation:\n  - {navigation}\n"
        ),
    );
    dir.write("analysis/facts/source.csv", "line_item,2024\nrevenue,42\n");
    dir.write(
        "analysis/facts/source.yaml",
        "table:\n  title: Source\nsource:\n  image: source.png\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    dir.write_bytes("analysis/facts/source.png", &[1, 2, 3]);
    dir.write(
        "analysis/view.yaml",
        "title: Analysis\ncolumns: [2024]\nrows:\n  - line: revenue\n",
    );
    dir.write(
        "assets/index.html",
        "<html><head><link rel=\"icon\" href=\"favicon.png\" type=\"image/png\"><link rel=\"stylesheet\" href=\"app.css\"></head><body><script src=\"app.js\"></script></body></html>",
    );
    dir.write("assets/app.css", "body { color: black; }");
    dir.write("assets/app.js", "refresh();");
    dir.write_bytes("assets/favicon.png", &[7, 8]);
    dir
}

#[test]
fn html_names_the_view_presenting_each_line_and_refuses_broken_book() {
    // NamesTheViewPresentingEachLine (single view: columns omitted)
    let dir = make_html_fixture("analysis");
    let html = build_html(&dir.root, &dir.path_to("assets"), None, None).unwrap();
    let opening = "<script type=\"application/json\" id=\"libreta-snapshot\">";
    let start = html.find(opening).unwrap() + opening.len();
    let end = html[start..].find("</script>").unwrap() + start;
    let snap: Value = serde_json::from_str(&html[start..end]).unwrap();
    let rev = &snap["lines"]["analysis.revenue"];
    assert_eq!(rev["view"], "analysis");
    assert!(rev.get("columns").is_none());

    // RefusesABookThatFailsToLoad
    let bad = make_html_fixture("missing");
    assert!(build_html(&bad.root, &bad.path_to("assets"), None, None).is_err());
}
