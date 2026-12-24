use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as Base64Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use image::codecs::png::PngEncoder;
use image::{
    ColorType, DynamicImage, ImageDecoder, ImageEncoder, ImageReader, Rgb, RgbImage, Rgba,
    RgbaImage,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event;
use serde_json::Value;
use zip::ZipArchive;

use libreta_core::schema::FormatSpec;
use libreta_core::{
    Book, PictureCache, build_html, excel_number_format, export_xlsx_bytes, resolve_assets_dir,
    sheet_name,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "libreta-exports-test-{prefix}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path_to(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }

    fn write(&self, rel: &str, content: &str) {
        let target = self.path_to(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(target, content).unwrap();
    }

    fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let target = self.path_to(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(target, bytes).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

// =====================================================================
// ExcelNumberFormat tests
// =====================================================================

#[test]
fn numfmt_separated_digits_parenthesized_negatives() {
    let spec = FormatSpec {
        decimals: 0,
        ..Default::default()
    };
    assert_eq!(excel_number_format(&spec, None).unwrap(), "#,##0;(#,##0)");
}

#[test]
fn numfmt_lets_excel_scale_percent() {
    let spec = FormatSpec {
        scale: 100.0,
        decimals: 1,
        suffix: "%".to_string(),
        ..Default::default()
    };
    assert_eq!(
        excel_number_format(&spec, None).unwrap(),
        "#,##0.0%;(#,##0.0%)"
    );
}

#[test]
fn numfmt_quotes_percent_sign_that_does_not_scale() {
    let spec = FormatSpec {
        decimals: 1,
        suffix: "%".to_string(),
        ..Default::default()
    };
    assert_eq!(
        excel_number_format(&spec, None).unwrap(),
        "#,##0.0\"%\";(#,##0.0\"%\")"
    );
}

#[test]
fn numfmt_quotes_prefixes_suffixes_and_minus_before_prefix() {
    let spec = FormatSpec {
        decimals: 2,
        separator: String::new(),
        prefix: "$".to_string(),
        suffix: "x".to_string(),
        negative: "minus".to_string(),
        ..Default::default()
    };
    assert_eq!(
        excel_number_format(&spec, None).unwrap(),
        "\"$\"0.00\"x\";-\"$\"0.00\"x\""
    );
}

#[test]
fn numfmt_shows_zero_as_given_text() {
    let spec = FormatSpec {
        decimals: 0,
        ..Default::default()
    };
    assert_eq!(
        excel_number_format(&spec, Some("-")).unwrap(),
        "#,##0;(#,##0);\"-\""
    );
}

#[test]
fn numfmt_scales_by_thousands_with_trailing_commas() {
    let s1 = FormatSpec {
        scale: 0.001,
        decimals: 0,
        ..Default::default()
    };
    assert_eq!(excel_number_format(&s1, None).unwrap(), "#,##0,;(#,##0,)");

    let s2 = FormatSpec {
        scale: 0.000001,
        decimals: 0,
        ..Default::default()
    };
    assert_eq!(excel_number_format(&s2, None).unwrap(), "#,##0,,;(#,##0,,)");
}

#[test]
fn numfmt_refuses_scale_excel_cannot_show() {
    let spec = FormatSpec {
        scale: 2.0,
        ..Default::default()
    };
    let err = excel_number_format(&spec, None).unwrap_err();
    assert!(err.to_string().contains("scale"));
}

#[test]
fn numfmt_translates_date_patterns() {
    for (pattern, expected) in [
        ("MMM d, yyyy", "mmm d, yyyy"),
        ("yyyy-MM-dd", "yyyy-mm-dd"),
        ("dddd d MMMM yy", "dddd d mmmm yy"),
        ("'FY'yyyy", "\"FY\"yyyy"),
    ] {
        let spec = FormatSpec {
            date: Some(pattern.to_string()),
            ..Default::default()
        };
        assert_eq!(excel_number_format(&spec, Some("-")).unwrap(), expected);
    }
}

#[test]
fn numfmt_refuses_time_in_date_pattern() {
    let spec = FormatSpec {
        date: Some("yyyy-MM-dd HH:mm".to_string()),
        ..Default::default()
    };
    assert!(excel_number_format(&spec, None).is_err());
}

// =====================================================================
// PictureCache tests
// =====================================================================

#[test]
fn picture_cache_reads_back_without_encoding_again() {
    let dir = TempDir::new("cache1");
    let cache = PictureCache::new(dir.path_to("pictures"), None);
    let mut encodings = 0;
    let first = cache.get(&[1, 2, 3], "webp", || {
        encodings += 1;
        Some(vec![9, 8])
    });
    assert_eq!(first, Some(vec![9, 8]));

    let again = PictureCache::new(dir.path_to("pictures"), None).get(&[1, 2, 3], "webp", || {
        encodings += 1;
        Some(vec![7])
    });
    assert_eq!(again, Some(vec![9, 8]));
    assert_eq!(encodings, 1);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let permissions = fs::metadata(dir.path_to("pictures")).unwrap().permissions();
        assert_eq!(permissions.mode() & 0o777, 0o700);
    }
}

#[test]
fn picture_cache_remembers_none_encoding() {
    let dir = TempDir::new("cache2");
    let cache = PictureCache::new(dir.path_to("pictures"), None);
    let mut encodings = 0;
    assert_eq!(
        cache.get(&[1, 2, 3], "webp", || {
            encodings += 1;
            None
        }),
        None
    );
    assert_eq!(
        cache.get(&[1, 2, 3], "webp", || {
            encodings += 1;
            Some(vec![7])
        }),
        None
    );
    assert_eq!(encodings, 1);
}

#[test]
fn picture_cache_changed_picture_or_encoding_reencodes() {
    let dir = TempDir::new("cache3");
    let cache = PictureCache::new(dir.path_to("pictures"), None);
    cache.get(&[1, 2, 3], "webp", || Some(vec![9]));

    assert_eq!(
        cache.get(&[1, 2, 4], "webp", || Some(vec![8])),
        Some(vec![8])
    );
    assert_eq!(
        cache.get(&[1, 2, 3], "webp width 700", || Some(vec![7])),
        Some(vec![7])
    );
}

#[test]
fn picture_cache_changed_build_reencodes() {
    let dir = TempDir::new("cache4");
    let b1 = [1u8; 16];
    let b2 = [2u8; 16];
    PictureCache::new(dir.path_to("pictures"), Some(b1)).get(&[1, 2, 3], "webp", || Some(vec![9]));
    let rebuilt =
        PictureCache::new(dir.path_to("pictures"), Some(b2))
            .get(&[1, 2, 3], "webp", || Some(vec![8]));
    assert_eq!(rebuilt, Some(vec![8]));
}

#[test]
fn picture_cache_deletes_entries_unused_for_a_month() {
    let dir = TempDir::new("cache5");
    dir.write_bytes("pictures/stale", &[1]);
    dir.write_bytes("pictures/recent", &[1]);
    let old_time = SystemTime::now() - Duration::from_secs(31 * 24 * 60 * 60);
    fs::OpenOptions::new()
        .write(true)
        .open(dir.path_to("pictures/stale"))
        .unwrap()
        .set_modified(old_time)
        .unwrap();

    PictureCache::new(dir.path_to("pictures"), None).get(&[1, 2, 3], "webp", || Some(vec![9]));
    assert!(!dir.path_to("pictures/stale").exists());
    assert!(dir.path_to("pictures/recent").exists());
}

// =====================================================================
// XlsxExport helpers & tests
// =====================================================================

#[derive(Clone, Debug, Default)]
struct ParsedCell {
    cell_ref: String,
    style: u32,
    data_type: Option<String>,
    formula: Option<String>,
    value: Option<String>,
    inline_text: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ParsedFont {
    bold: bool,
    italic: bool,
    size: Option<String>,
    color: Option<String>,
    name: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ParsedBorder {
    left: Option<String>,
    right: Option<String>,
    top: Option<String>,
    bottom: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ParsedXf {
    num_fmt_id: u32,
    font_id: usize,
    border_id: usize,
    horizontal: Option<String>,
    indent: u32,
}

struct ParsedWorkbook {
    sheet_names: Vec<String>,
    full_calc_on_load: bool,
    num_fmts: HashMap<u32, String>,
    fonts: Vec<ParsedFont>,
    borders: Vec<ParsedBorder>,
    cell_xfs: Vec<ParsedXf>,
    sheets: Vec<ParsedSheet>,
}

struct ParsedSheet {
    name: String,
    show_grid_lines: bool,
    split_col: Option<u32>,
    split_row: Option<u32>,
    rows: HashMap<u32, Vec<ParsedCell>>,
    comments: HashMap<String, String>,
}

impl ParsedWorkbook {
    fn from_bytes(bytes: &[u8]) -> Self {
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let read_entry = |arch: &mut ZipArchive<Cursor<&[u8]>>, name: &str| -> Option<String> {
            let mut file = arch.by_name(name).ok()?;
            let mut s = String::new();
            file.read_to_string(&mut s).unwrap();
            Some(s)
        };

        let workbook_xml = read_entry(&mut archive, "xl/workbook.xml").unwrap();
        let mut sheet_names = Vec::new();
        let mut full_calc_on_load = false;
        let mut reader = XmlReader::from_str(&workbook_xml);
        loop {
            match reader.read_event().unwrap() {
                Event::Empty(e) | Event::Start(e) => match e.local_name().as_ref() {
                    b"sheet" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"name" {
                                sheet_names.push(attr.unescape_value().unwrap().into_owned());
                            }
                        }
                    }
                    b"calcPr" => {
                        for attr in e.attributes().flatten() {
                            if attr.key.as_ref() == b"fullCalcOnLoad" {
                                full_calc_on_load = attr.unescape_value().unwrap() == "1";
                            }
                        }
                    }
                    _ => {}
                },
                Event::Eof => break,
                _ => {}
            }
        }

        let styles_xml = read_entry(&mut archive, "xl/styles.xml").unwrap();
        let (num_fmts, fonts, borders, cell_xfs) = parse_styles(&styles_xml);

        let mut sheets = Vec::new();
        for (idx, sname) in sheet_names.iter().enumerate() {
            let n = idx + 1;
            let ws_xml = read_entry(&mut archive, &format!("xl/worksheets/sheet{n}.xml")).unwrap();
            let comments_xml = read_entry(&mut archive, &format!("xl/comments{n}.xml"));
            sheets.push(parse_sheet(sname, &ws_xml, comments_xml.as_deref()));
        }

        Self {
            sheet_names,
            full_calc_on_load,
            num_fmts,
            fonts,
            borders,
            cell_xfs,
            sheets,
        }
    }

    fn sheet(&self, name: &str) -> &ParsedSheet {
        self.sheets.iter().find(|s| s.name == name).unwrap()
    }

    fn format_of(&self, style: u32) -> Option<&str> {
        let xf = &self.cell_xfs[style as usize];
        self.num_fmts.get(&xf.num_fmt_id).map(String::as_str)
    }

    fn font_of(&self, style: u32) -> &ParsedFont {
        let xf = &self.cell_xfs[style as usize];
        &self.fonts[xf.font_id]
    }

    fn border_of(&self, style: u32) -> &ParsedBorder {
        let xf = &self.cell_xfs[style as usize];
        &self.borders[xf.border_id]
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
            "expected single row labeled '{label}' in sheet '{}'",
            self.name
        );
        matches.pop().unwrap()
    }

    fn cell_at(&self, col_letter: &str, row: u32) -> Option<&ParsedCell> {
        let target = format!("{col_letter}{row}");
        self.rows.get(&row)?.iter().find(|c| c.cell_ref == target)
    }
}

fn parse_styles(
    xml: &str,
) -> (
    HashMap<u32, String>,
    Vec<ParsedFont>,
    Vec<ParsedBorder>,
    Vec<ParsedXf>,
) {
    let mut num_fmts = HashMap::new();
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
                b"left" | b"right" | b"top" | b"bottom" => {
                    if let Some(b) = &mut cur_border {
                        let style = attr_str(&e, b"style");
                        match e.local_name().as_ref() {
                            b"left" => b.left = style,
                            b"right" => b.right = style,
                            b"top" => b.top = style,
                            b"bottom" => b.bottom = style,
                            _ => {}
                        }
                    }
                }
                b"xf" if in_cell_xfs => {
                    cur_xf = Some(parse_xf_attrs(&e));
                }
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"numFmt" => {
                    let id: u32 = attr_str(&e, b"numFmtId").unwrap().parse().unwrap();
                    let code = attr_str(&e, b"formatCode").unwrap();
                    num_fmts.insert(id, code);
                }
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
                b"sz" => {
                    if let Some(f) = &mut cur_font {
                        f.size = attr_str(&e, b"val");
                    }
                }
                b"color" => {
                    if let Some(f) = &mut cur_font {
                        f.color = attr_str(&e, b"rgb");
                    }
                }
                b"name" => {
                    if let Some(f) = &mut cur_font {
                        f.name = attr_str(&e, b"val");
                    }
                }
                b"xf" if in_cell_xfs => {
                    cell_xfs.push(parse_xf_attrs(&e));
                }
                b"alignment" => {
                    if let Some(xf) = &mut cur_xf {
                        xf.horizontal = attr_str(&e, b"horizontal");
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

    (num_fmts, fonts, borders, cell_xfs)
}

fn parse_xf_attrs(e: &quick_xml::events::BytesStart<'_>) -> ParsedXf {
    ParsedXf {
        num_fmt_id: attr_str(e, b"numFmtId").unwrap().parse().unwrap(),
        font_id: attr_str(e, b"fontId").unwrap().parse().unwrap(),
        border_id: attr_str(e, b"borderId").unwrap().parse().unwrap(),
        horizontal: None,
        indent: 0,
    }
}

fn parse_sheet(name: &str, ws_xml: &str, comments_xml: Option<&str>) -> ParsedSheet {
    let mut show_grid_lines = true;
    let mut split_col = None;
    let mut split_row = None;
    let mut rows: HashMap<u32, Vec<ParsedCell>> = HashMap::new();

    let mut reader = XmlReader::from_str(ws_xml);
    let mut cur_row: u32 = 0;
    let mut cur_cell: Option<ParsedCell> = None;
    let mut cur_tag: Option<&'static str> = None;

    loop {
        match reader.read_event().unwrap() {
            Event::Start(e) => match e.local_name().as_ref() {
                b"sheetView" => {
                    if attr_str(&e, b"showGridLines").as_deref() == Some("0") {
                        show_grid_lines = false;
                    }
                }
                b"row" => {
                    cur_row = attr_str(&e, b"r").unwrap().parse().unwrap();
                    rows.entry(cur_row).or_default();
                }
                b"c" => {
                    cur_cell = Some(ParsedCell {
                        cell_ref: attr_str(&e, b"r").unwrap(),
                        style: attr_str(&e, b"s").and_then(|s| s.parse().ok()).unwrap_or(0),
                        data_type: attr_str(&e, b"t"),
                        ..Default::default()
                    });
                }
                b"f" => cur_tag = Some("f"),
                b"v" => cur_tag = Some("v"),
                b"t" => cur_tag = Some("t"),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"pane" => {
                    split_col = attr_str(&e, b"xSplit").and_then(|s| s.parse().ok());
                    split_row = attr_str(&e, b"ySplit").and_then(|s| s.parse().ok());
                }
                b"row" => {
                    let r: u32 = attr_str(&e, b"r").unwrap().parse().unwrap();
                    rows.entry(r).or_default();
                }
                b"c" => {
                    let cell = ParsedCell {
                        cell_ref: attr_str(&e, b"r").unwrap(),
                        style: attr_str(&e, b"s").and_then(|s| s.parse().ok()).unwrap_or(0),
                        data_type: attr_str(&e, b"t"),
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

    let mut comments = HashMap::new();
    if let Some(cxml) = comments_xml {
        let mut creader = XmlReader::from_str(cxml);
        let mut cur_ref: Option<String> = None;
        let mut in_t = false;
        loop {
            match creader.read_event().unwrap() {
                Event::Start(e) => match e.local_name().as_ref() {
                    b"comment" => cur_ref = attr_str(&e, b"ref"),
                    b"t" => in_t = true,
                    _ => {}
                },
                Event::Text(t) => {
                    if in_t && let Some(r) = &cur_ref {
                        comments.insert(r.clone(), t.unescape().unwrap().into_owned());
                    }
                }
                Event::End(e) => match e.local_name().as_ref() {
                    b"comment" => cur_ref = None,
                    b"t" => in_t = false,
                    _ => {}
                },
                Event::Eof => break,
                _ => {}
            }
        }
    }

    ParsedSheet {
        name: name.to_string(),
        show_grid_lines,
        split_col,
        split_row,
        rows,
        comments,
    }
}

fn attr_str(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .map(|a| a.unescape_value().unwrap().into_owned())
}

fn make_export_fixture() -> TempDir {
    let dir = TempDir::new("xlsx");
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

#[test]
fn xlsx_writes_sheets_in_navigation_order_plus_supporting() {
    let dir = make_export_fixture();
    let bytes = export_xlsx_bytes(&dir.path, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    assert_eq!(wb.sheet_names, vec!["Statement", "Valuation", "Supporting"]);
    assert!(wb.full_calc_on_load);
}

#[test]
fn xlsx_heads_sheet_aligns_headers_and_freezes_panes() {
    let dir = make_export_fixture();
    let bytes = export_xlsx_bytes(&dir.path, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    let stmt = wb.sheet("Statement");

    assert_eq!(
        stmt.cell_at("A", 1).unwrap().data_type.as_deref(),
        Some("inlineStr")
    );
    assert_eq!(
        stmt.cell_at("A", 1).unwrap().inline_text.as_deref(),
        Some("Statement")
    );
    assert_eq!(
        stmt.cell_at("A", 2).unwrap().inline_text.as_deref(),
        Some("In millions")
    );
    assert_eq!(
        stmt.cell_at("B", 4).unwrap().inline_text.as_deref(),
        Some("2024")
    );
    assert_eq!(
        stmt.cell_at("C", 4).unwrap().inline_text.as_deref(),
        Some("FY 2025")
    );

    assert_eq!(
        wb.xf_of(stmt.cell_at("B", 4).unwrap().style)
            .horizontal
            .as_deref(),
        Some("right")
    );
    assert_eq!(
        wb.xf_of(stmt.cell_at("C", 4).unwrap().style)
            .horizontal
            .as_deref(),
        Some("right")
    );
    assert!(wb.font_of(stmt.cell_at("B", 4).unwrap().style).bold);
    assert_eq!(
        wb.border_of(stmt.cell_at("B", 4).unwrap().style)
            .bottom
            .as_deref(),
        Some("thin")
    );

    assert_eq!(stmt.split_row, Some(4));
    assert_eq!(stmt.split_col, Some(1));
    assert!(wb.sheets.iter().all(|s| !s.show_grid_lines));
}

#[test]
fn xlsx_values_formulas_formats_styles_and_comments() {
    let dir = make_export_fixture();
    let bytes = export_xlsx_bytes(&dir.path, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    let stmt = wb.sheet("Statement");
    let val = wb.sheet("Valuation");
    let sup = wb.sheet("Supporting");

    let (rev_r, _) = stmt.row_by_label("Revenue");
    assert_eq!(
        stmt.cell_at("B", rev_r).unwrap().value.as_deref(),
        Some("90")
    );
    assert_eq!(
        stmt.cell_at("C", rev_r).unwrap().value.as_deref(),
        Some("120")
    );
    assert!(stmt.cell_at("B", rev_r).unwrap().formula.is_none());
    assert_eq!(
        wb.format_of(stmt.cell_at("B", rev_r).unwrap().style),
        Some("#,##0;(#,##0)")
    );
    assert_eq!(
        wb.font_of(stmt.cell_at("B", rev_r).unwrap().style)
            .color
            .as_deref(),
        Some("FF0000FF")
    );

    let (cost_r, _) = stmt.row_by_label("Cost of revenue");
    assert_eq!(
        stmt.cell_at("B", cost_r).unwrap().value.as_deref(),
        Some("-40")
    );
    assert_eq!(
        stmt.cell_at("C", cost_r).unwrap().value.as_deref(),
        Some("-50")
    );
    assert_eq!(wb.xf_of(stmt.cell_at("A", cost_r).unwrap().style).indent, 1);
    assert_eq!(
        stmt.comments.get(&format!("A{cost_r}")).map(String::as_str),
        Some(
            "Source\nPage: F-6\nDocument: Annual report\nhttps://example.com/annual-report\nAs printed.\n\nNote\nExcludes depreciation."
        )
    );
    assert!(!stmt.comments.contains_key(&format!("B{cost_r}")));
    assert_eq!(
        stmt.comments.get(&format!("C{cost_r}")).map(String::as_str),
        Some("Note\nRestated.")
    );
    assert_eq!(
        stmt.comments.get("C4").map(String::as_str),
        Some("Note\nThe latest year.")
    );

    let (gp_r, _) = stmt.row_by_label("Gross profit");
    assert_eq!(
        stmt.cell_at("B", gp_r).unwrap().value.as_deref(),
        Some("50")
    );
    assert_eq!(
        stmt.cell_at("C", gp_r).unwrap().value.as_deref(),
        Some("70")
    );
    assert_eq!(
        stmt.cell_at("B", gp_r).unwrap().formula.as_deref(),
        Some("B6+B7")
    );
    assert_eq!(
        wb.font_of(stmt.cell_at("B", gp_r).unwrap().style)
            .color
            .as_deref(),
        Some("FF000000")
    );
    assert!(wb.font_of(stmt.cell_at("B", gp_r).unwrap().style).bold);
    assert_eq!(
        wb.border_of(stmt.cell_at("B", gp_r).unwrap().style)
            .top
            .as_deref(),
        Some("thin")
    );
    assert!(
        wb.border_of(stmt.cell_at("B", gp_r).unwrap().style)
            .bottom
            .is_none()
    );

    let (growth_r, _) = stmt.row_by_label("Growth");
    assert!(stmt.cell_at("B", growth_r).unwrap().value.is_none());
    assert!(stmt.cell_at("B", growth_r).unwrap().inline_text.is_none());
    assert!(
        wb.font_of(stmt.cell_at("B", growth_r).unwrap().style)
            .italic
    );
    assert_eq!(
        stmt.cell_at("C", growth_r).unwrap().formula.as_deref(),
        Some("C6/B6-1")
    );
    assert_eq!(
        wb.format_of(stmt.cell_at("C", growth_r).unwrap().style),
        Some("#,##0.0%;(#,##0.0%);\"-\"")
    );
    assert_eq!(
        wb.font_of(stmt.cell_at("C", growth_r).unwrap().style)
            .color
            .as_deref(),
        Some("FF616161")
    );

    let (unchanged_r, _) = stmt.row_by_label("Unchanged");
    assert_eq!(
        stmt.cell_at("B", unchanged_r).unwrap().value.as_deref(),
        Some("0")
    );
    assert_eq!(
        wb.format_of(stmt.cell_at("B", unchanged_r).unwrap().style),
        Some("#,##0;(#,##0);\"-\"")
    );

    let (other_r, _) = stmt.row_by_label("Other income");
    assert_eq!(
        stmt.cell_at("B", other_r).unwrap().value.as_deref(),
        Some("0")
    );
    assert_eq!(
        wb.format_of(stmt.cell_at("B", other_r).unwrap().style),
        Some("#,##0;(#,##0);\"-\"")
    );

    // Valuation sheet
    let (vd_r, _) = val.row_by_label("Valuation date");
    assert_eq!(
        wb.format_of(val.cell_at("B", vd_r).unwrap().style),
        Some("mmm d, yyyy")
    );
    assert_eq!(
        val.cell_at("B", vd_r).unwrap().value.as_deref(),
        Some("46203")
    );

    let (ye_r, _) = val.row_by_label("Year end");
    assert_eq!(
        val.cell_at("B", ye_r).unwrap().formula.as_deref(),
        Some("EOMONTH(B4,6)")
    );

    let (tc_r, _) = val.row_by_label("Total cost");
    assert_eq!(
        val.cell_at("B", tc_r).unwrap().formula.as_deref(),
        Some("-SUM('Statement'!B7:C7)")
    );

    let (ev_r, _) = val.row_by_label("Equity value");
    let (mult_r, _) = sup.row_by_label("Multiple");
    assert_eq!(
        sup.cell_at("B", mult_r).unwrap().value.as_deref(),
        Some("8")
    );
    assert_eq!(
        wb.font_of(sup.cell_at("B", mult_r).unwrap().style)
            .color
            .as_deref(),
        Some("FF0000FF")
    );
    assert_eq!(
        val.cell_at("B", ev_r).unwrap().formula.as_deref(),
        Some(format!("'Statement'!C8*'Supporting'!B{mult_r}").as_str())
    );

    let (cap_r, _) = val.row_by_label("Capped value");
    assert_eq!(
        val.cell_at("B", cap_r).unwrap().formula.as_deref(),
        Some("IF(B7>500,500,B7)")
    );
    assert!(wb.font_of(val.cell_at("B", cap_r).unwrap().style).bold);
    assert_eq!(
        wb.border_of(val.cell_at("B", cap_r).unwrap().style)
            .top
            .as_deref(),
        Some("thin")
    );
    assert_eq!(
        wb.border_of(val.cell_at("B", cap_r).unwrap().style)
            .bottom
            .as_deref(),
        Some("double")
    );

    let (rl_r, _) = val.row_by_label("Revenue link");
    assert_eq!(
        val.cell_at("B", rl_r).unwrap().formula.as_deref(),
        Some("'Statement'!C6")
    );
    assert_eq!(
        wb.font_of(val.cell_at("B", rl_r).unwrap().style)
            .color
            .as_deref(),
        Some("FF006600")
    );

    let (cl_r, _) = val.row_by_label("Cost link");
    assert_eq!(
        val.cell_at("B", cl_r).unwrap().formula.as_deref(),
        Some("-'Statement'!C7")
    );
    assert_eq!(
        wb.font_of(val.cell_at("B", cl_r).unwrap().style)
            .color
            .as_deref(),
        Some("FF006600")
    );
}

#[test]
fn xlsx_rules_transposed_line_down_column() {
    let dir = TempDir::new("transposed");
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

    let bytes = export_xlsx_bytes(&dir.path, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    let sheet = wb.sheet("Margins");
    let (r2025, _) = sheet.row_by_label("2025");
    let cell = sheet.cell_at("D", r2025).unwrap();
    assert!(wb.font_of(cell.style).bold);
    assert_eq!(wb.border_of(cell.style).left.as_deref(), Some("thin"));
    assert!(wb.border_of(cell.style).top.is_none());
}

#[test]
fn xlsx_writes_formulas_in_page_sign() {
    for (formula, contra, expected, shown) in [
        ("a - b", false, "B4+B5", "1"),
        ("a + b", false, "B4-B5", "5"),
        ("a - b", true, "-B4-B5", "-1"),
        ("b - a", true, "B5+B4", "1"),
        ("a - (a - b)", false, "B4-(B4+B5)", "2"),
        ("a / (b + 1)", false, "B4/(1-B5)", "1"),
        ("a + b / 2", false, "B4-B5/2", "4"),
        ("a * b", false, "-B4*B5", "6"),
        ("a * b", true, "B4*B5", "-6"),
        ("-a ^ 2", false, "-(B4^2)", "-9"),
        ("b ^ 2", false, "(-B5)^2", "4"),
        ("a > b", false, "IF(B4>-B5,1,0)", "1"),
        ("if(a > b, a, b)", false, "IF(B4>-B5,B4,-B5)", "3"),
        ("max(a, b) / 2", false, "MAX(B4,-B5)/2", "1.5"),
    ] {
        let dir = TempDir::new("formula");
        dir.write("formats.yaml", "formats:\n  millions:\n    decimals: 1\n");
        dir.write(
            "book.yaml",
            "name: Formula book\nshort_name: FOR\nnavigation: [model]\n",
        );
        dir.write("model/facts/inputs.csv", "line_item,2025\na,3\nb,2\n");
        dir.write(
            "model/facts/inputs.yaml",
            "table:\n  title: Inputs\ndefaults:\n  units: millions\nline_items:\n  b:\n    sign: contra\n",
        );
        dir.write(
            "model/formulas.yaml",
            &format!("formulas:\n  result:\n    formula: {formula}\n    units: millions\n"),
        );
        dir.write(
            "model/view.yaml",
            &format!(
                "title: Model\ncolumns: [\"2025\"]\nrows:\n  - line: a\n  - line: b\n  - line: result\n    sign: {}\n",
                if contra { "contra" } else { "additive" }
            ),
        );
        let bytes = export_xlsx_bytes(&dir.path, None).unwrap();
        let wb = ParsedWorkbook::from_bytes(&bytes);
        let sheet = wb.sheet("Model");
        let (r, _) = sheet.row_by_label("Result");
        let cell = sheet.cell_at("B", r).unwrap();
        assert_eq!(
            cell.formula.as_deref(),
            Some(expected),
            "formula={formula}, contra={contra}"
        );
        assert_eq!(
            cell.value.as_deref(),
            Some(shown),
            "formula={formula}, contra={contra}"
        );
    }
}

#[test]
fn xlsx_sheet_name_sanitization_and_uniqueness() {
    let mut used = HashSet::new();
    for (title, expected) in [
        ("Cash flow: detail", "Cash flow detail"),
        ("A/B [draft]?", "A B draft"),
        ("'Quoted'", "Quoted"),
        ("   ", "Sheet"),
        ("History", "History (2)"),
        (
            "A title far longer than Excel allows a sheet",
            "A title far longer than Excel a",
        ),
    ] {
        let mut local_used = HashSet::new();
        assert_eq!(sheet_name(title, &mut local_used), expected);
    }

    assert_eq!(sheet_name("Segments", &mut used), "Segments");
    assert_eq!(sheet_name("segments", &mut used), "segments (2)");
}

#[test]
fn xlsx_handles_empty_views_book_without_panic() {
    let dir = TempDir::new("empty_views");
    dir.write(
        "book.yaml",
        "name: Empty\nshort_name: EMP\nnavigation: []\n",
    );
    let bytes = export_xlsx_bytes(&dir.path, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&bytes);
    assert!(wb.sheet_names.is_empty());
}

// =====================================================================
// HtmlExport tests
// =====================================================================

fn make_html_fixture(navigation: &str) -> TempDir {
    let dir = TempDir::new("html");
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
        r#"<html>
<head>
  <link rel="icon" href="favicon.png" type="image/png">
  <link rel="stylesheet" href="app.css">
</head>
<body>
  <script src="app.js"></script>
</body>
</html>"#,
    );
    dir.write("assets/app.css", "body { color: black; }");
    dir.write("assets/app.js", "refresh();");
    dir.write_bytes("assets/favicon.png", &[7, 8]);
    dir
}

fn snapshot_json(html: &str) -> Value {
    let opening = "<script type=\"application/json\" id=\"libreta-snapshot\">";
    let start = html.find(opening).unwrap() + opening.len();
    let end = html[start..].find("</script>").unwrap() + start;
    serde_json::from_str(&html[start..end]).unwrap()
}

fn embedded_image(html: &str, mime: &str) -> Vec<u8> {
    let snap = snapshot_json(html);
    let uri = snap["images"]["analysis/facts/source.png"]
        .as_str()
        .unwrap();
    let prefix = format!("data:{mime};base64,");
    assert!(
        uri.starts_with(&prefix),
        "expected {prefix}, got {}",
        &uri[..uri.len().min(40)]
    );
    BASE64.decode(&uri[prefix.len()..]).unwrap()
}

fn encode_png(img: &DynamicImage) -> Vec<u8> {
    let mut buf = Vec::new();
    let rgba = img.to_rgba8();
    PngEncoder::new(&mut buf)
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            ColorType::Rgba8.into(),
        )
        .unwrap();
    buf
}

fn flat_bitmap() -> DynamicImage {
    let mut img = RgbaImage::from_pixel(400, 300, Rgba([255, 255, 255, 255]));
    let mut seed: u32 = 7;
    let mut next_u32 = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for line in 0..20 {
        let mut x = 10u32;
        while x < 390 {
            let w = 1 + (next_u32() % 2);
            let h = 4 + (next_u32() % 5);
            let y0 = 10 + line * 14;
            for dy in 0..h {
                for dx in 0..w {
                    if x + dx < 400 && y0 + dy < 300 {
                        img.put_pixel(x + dx, y0 + dy, Rgba([0x22, 0x22, 0x22, 255]));
                    }
                }
            }
            x += 3 + (next_u32() % 6);
        }
    }
    DynamicImage::ImageRgba8(img)
}

fn photograph_bitmap() -> DynamicImage {
    let mut img = RgbImage::new(400, 300);
    let mut seed: u32 = 7;
    for y in 0..300u32 {
        for x in 0..400u32 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = ((seed >> 16) % 25) as i32 - 12;
            let r = ((x as i32 * 255 / 400) + grain).clamp(0, 255) as u8;
            let g = ((y as i32 * 255 / 300) + grain).clamp(0, 255) as u8;
            let b = (160 + grain).clamp(0, 255) as u8;
            img.put_pixel(x, y, Rgb([r, g, b]));
        }
    }
    DynamicImage::ImageRgb8(img)
}

#[test]
fn html_embeds_catalog_views_and_raw_source_images() {
    let dir = make_html_fixture("analysis");
    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    let snap = snapshot_json(&html);
    assert_eq!(snap["catalog"]["views"][0]["id"], "analysis");
    assert_eq!(snap["views"]["analysis"]["title"], "Analysis");
    assert_eq!(
        snap["images"]["analysis/facts/source.png"],
        "data:image/png;base64,AQID"
    );
}

#[test]
fn html_embeds_flat_image_as_lossless_webp() {
    let dir = make_html_fixture("analysis");
    let flat = flat_bitmap();
    let png = encode_png(&flat);
    dir.write_bytes("analysis/facts/source.png", &png);

    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    let embedded = embedded_image(&html, "image/webp");
    assert!(embedded.len() < png.len());

    let decoded = ImageReader::new(Cursor::new(&embedded))
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap()
        .to_rgba8();
    assert_eq!(decoded.as_raw(), flat.to_rgba8().as_raw());
}

#[test]
fn html_embeds_photograph_as_lossy_webp() {
    let dir = make_html_fixture("analysis");
    let photo = photograph_bitmap();
    let png = encode_png(&photo);
    dir.write_bytes("analysis/facts/source.png", &png);

    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    let embedded = embedded_image(&html, "image/webp");
    assert!(embedded.len() < png.len() / 4);

    let reader = ImageReader::new(Cursor::new(&embedded))
        .with_guessed_format()
        .unwrap();
    assert_eq!(reader.into_dimensions().unwrap(), (400, 300));
}

#[test]
fn html_scales_wide_image_and_regions_including_cached_reads() {
    let dir = make_html_fixture("analysis");
    let cache_dir = TempDir::new("html_cache");
    let wide = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
        2800,
        1000,
        Rgba([255, 255, 255, 255]),
    ));
    dir.write_bytes("analysis/facts/source.png", &encode_png(&wide));
    dir.write(
        "analysis/facts/source.yaml",
        r#"table:
  title: Source
source:
  image: source.png
line_items:
  revenue:
    label: Revenue
    image_regions:
      2024: { x: 1400, y: 200, width: 280, height: 40 }
"#,
    );

    let cache1 = PictureCache::new(cache_dir.path_to("pictures"), None);
    let first = build_html(&dir.path, &dir.path_to("assets"), Some(&cache1), None).unwrap();
    let embedded_first = embedded_image(&first, "image/webp");
    let dims = ImageReader::new(Cursor::new(&embedded_first))
        .with_guessed_format()
        .unwrap()
        .into_dimensions()
        .unwrap();
    assert_eq!(dims, (1400, 500));

    let cache2 = PictureCache::new(cache_dir.path_to("pictures"), None);
    let again = build_html(&dir.path, &dir.path_to("assets"), Some(&cache2), None).unwrap();
    assert_eq!(embedded_image(&again, "image/webp"), embedded_first);

    for html in [&first, &again] {
        let snap = snapshot_json(html);
        let region = &snap["views"]["analysis"]["rows"][0]["cells"][0]["source"]["region"];
        assert_eq!(region["x"], 700);
        assert_eq!(region["y"], 100);
        assert_eq!(region["width"], 140);
        assert_eq!(region["height"], 20);
    }
}

#[test]
fn html_inlines_assets_and_escapes_script_tags_in_snapshot() {
    let dir = make_html_fixture("analysis");
    dir.write(
        "analysis/view.yaml",
        "title: \"</script><b>Analysis</b>\"\ncolumns: [2024]\nrows:\n  - line: revenue\n",
    );

    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    assert!(!html.contains("href=\"app.css\""));
    assert!(!html.contains("src=\"app.js\""));
    assert!(!html.contains("href=\"favicon.png\""));
    assert!(html.contains("<style>body { color: black; }</style>"));
    assert!(html.contains("<script>refresh();</script>"));
    assert!(html.contains("href=\"data:image/png;base64,Bwg=\""));
    assert!(html.find("libreta-snapshot").unwrap() < html.find("refresh();").unwrap());

    let snap = snapshot_json(&html);
    assert_eq!(
        snap["views"]["analysis"]["title"],
        "</script><b>Analysis</b>"
    );
    assert!(!has_null_value(&snap));
}

fn has_null_value(val: &Value) -> bool {
    match val {
        Value::Null => true,
        Value::Array(arr) => arr.iter().any(has_null_value),
        Value::Object(map) => map.values().any(has_null_value),
        _ => false,
    }
}

#[test]
fn html_rejects_closing_script_tag_in_app_js() {
    let dir = make_html_fixture("analysis");
    dir.write("assets/app.js", "const x = '</SCRIPT>';");
    let err = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap_err();
    assert!(err.to_string().contains("</script"));
}

#[test]
fn html_presented_lines_and_unpresented_line_views() {
    let dir = make_html_fixture("analysis");
    dir.write(
        "analysis/facts/source-2025.csv",
        "line_item,2025\nrevenue,55\n",
    );
    dir.write(
        "analysis/facts/source-2025.yaml",
        "table:\n  title: Source 2025\n",
    );
    dir.write(
        "book.yaml",
        "name: Test Book\nshort_name: TEST\nunits: millions\nnavigation:\n  - analysis\n  - later\n",
    );
    dir.write(
        "later/view.yaml",
        "title: Later\ncolumns: [2025]\nrows:\n  - line: analysis.revenue\n",
    );
    dir.write(
        "analysis/formulas.yaml",
        "formulas:\n  doubled:\n    formula: revenue * 2\n",
    );

    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    let snap = snapshot_json(&html);
    let rev = &snap["lines"]["analysis.revenue"];
    assert_eq!(rev["view"], "analysis");
    assert_eq!(rev["columns"]["2025"], "later");
    assert!(rev["columns"].get("2024").is_none());

    assert_eq!(
        snap["lines"]["analysis.doubled"]["view"],
        "line:analysis.doubled"
    );
    let row_names: Vec<&str> = snap["views"]["line:analysis.doubled"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(row_names, vec!["analysis.doubled", "", "analysis.revenue"]);
}

#[test]
fn html_inlines_real_interface() {
    let dir = make_html_fixture("analysis");
    let assets = resolve_assets_dir();
    assert!(
        assets.join("index.html").is_file(),
        "assets: {}",
        assets.display()
    );

    let html = build_html(&dir.path, &assets, None, None).unwrap();
    assert!(!html.contains("src=\"app.js\""));
    assert!(!html.contains("href=\"app.css\""));
    assert!(html.contains("function refresh()"));
    assert!(!html.contains("url(\"fonts/"));
    assert!(html.contains("url(\"data:font/woff2;base64,"));
}

#[test]
fn html_keeps_original_for_non_topleft_exif_or_non_srgb_icc() {
    // Build a minimal JPEG with EXIF orientation 6 (Rotate 90 CW)
    let dir = make_html_fixture("analysis");
    let rgb = RgbImage::from_pixel(64, 64, Rgb([10, 20, 30]));
    let mut jpeg_bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg_bytes)
        .encode_image(&DynamicImage::ImageRgb8(rgb))
        .unwrap();
    // Insert APP1 EXIF Orientation=6 right after SOI (FF D8)
    let exif_payload: &[u8] = &[
        b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0,
        8, // TIFF big-endian header, IFD0 at offset 8
        0, 1, // 1 entry
        0x01, 0x12, // Tag 0x0112 (Orientation)
        0x00, 0x03, // Type SHORT
        0x00, 0x00, 0x00, 0x01, // Count 1
        0x00, 0x06, 0x00, 0x00, // Value 6 (Rotate 90 CW)
        0, 0, 0, 0, // Next IFD = 0
    ];
    let mut with_exif = Vec::new();
    with_exif.extend_from_slice(&jpeg_bytes[..2]);
    with_exif.extend_from_slice(&[0xFF, 0xE1]);
    with_exif.extend_from_slice(&((exif_payload.len() + 2) as u16).to_be_bytes());
    with_exif.extend_from_slice(exif_payload);
    with_exif.extend_from_slice(&jpeg_bytes[2..]);

    // Verify decoder sees non-NoTransforms orientation
    let dec = ImageReader::new(Cursor::new(&with_exif))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap();
    let mut dec = dec;
    assert_ne!(
        dec.orientation().unwrap(),
        image::metadata::Orientation::NoTransforms
    );

    dir.write_bytes("analysis/facts/source.jpg", &with_exif);
    dir.write(
        "analysis/facts/source.yaml",
        "table:\n  title: Source\nsource:\n  image: source.jpg\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    let snap = snapshot_json(&html);
    let uri = snap["images"]["analysis/facts/source.jpg"]
        .as_str()
        .unwrap();
    assert!(uri.starts_with("data:image/jpeg;base64,"));
}

#[test]
fn spacex_exports_smoke() {
    let spacex_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("books")
        .join("spacex");
    let book = Book::load_disk(&spacex_root).unwrap();
    let xlsx = export_xlsx_bytes(&spacex_root, None).unwrap();
    let wb = ParsedWorkbook::from_bytes(&xlsx);
    assert_eq!(
        wb.sheet_names.last().map(String::as_str),
        Some("Supporting")
    );
    assert_eq!(wb.sheet_names.len(), book.views.len() + 1);

    let assets = resolve_assets_dir();
    let cache_dir = TempDir::new("spacex_cache");
    let cache = PictureCache::new(cache_dir.path_to("pictures"), None);
    let html = build_html(&spacex_root, &assets, Some(&cache), None).unwrap();
    let snap = snapshot_json(&html);
    assert_eq!(snap["catalog"]["shortName"], "SPCX");
}

#[test]
fn html_keeps_original_for_non_srgb_icc_profile() {
    // Build a PNG with an iCCP chunk containing a Display P3-like ICC profile
    let dir = make_html_fixture("analysis");
    let rgba = RgbaImage::from_pixel(64, 64, Rgba([10, 20, 30, 255]));
    let base_png = encode_png(&DynamicImage::ImageRgba8(rgba));

    // Minimal valid ICC RGB profile with Display P3 rXYZ primary (0.515, 0.241, -0.001)
    let mut icc = vec![0u8; 132 + 3 * 12 + 3 * 20];
    let len = icc.len() as u32;
    icc[0..4].copy_from_slice(&len.to_be_bytes());
    icc[16..20].copy_from_slice(b"RGB ");
    icc[36..40].copy_from_slice(b"acsp");
    icc[128..132].copy_from_slice(&3u32.to_be_bytes());
    let write_xyz = |buf: &mut [u8], x: f64, y: f64, z: f64| {
        buf[0..4].copy_from_slice(b"XYZ ");
        buf[8..12].copy_from_slice(&((x * 65536.0) as i32).to_be_bytes());
        buf[12..16].copy_from_slice(&((y * 65536.0) as i32).to_be_bytes());
        buf[16..20].copy_from_slice(&((z * 65536.0) as i32).to_be_bytes());
    };
    let data_base = 132 + 36;
    for (i, (sig, xyz)) in [
        (b"rXYZ", [0.515, 0.241, -0.001]),
        (b"gXYZ", [0.292, 0.692, 0.042]),
        (b"bXYZ", [0.157, 0.067, 0.784]),
    ]
    .iter()
    .enumerate()
    {
        let e = 132 + i * 12;
        let d = data_base + i * 20;
        icc[e..e + 4].copy_from_slice(*sig);
        icc[e + 4..e + 8].copy_from_slice(&(d as u32).to_be_bytes());
        icc[e + 8..e + 12].copy_from_slice(&20u32.to_be_bytes());
        write_xyz(&mut icc[d..d + 20], xyz[0], xyz[1], xyz[2]);
    }

    // Compress ICC for PNG iCCP chunk and insert after IHDR (byte 33 in standard PNG)
    let compressed = miniz_compress(&icc);
    let mut iccp_data = Vec::new();
    iccp_data.extend_from_slice(b"Display P3\0\0");
    iccp_data.extend_from_slice(&compressed);
    let mut png_with_icc = Vec::new();
    png_with_icc.extend_from_slice(&base_png[..33]);
    png_with_icc.extend_from_slice(&(iccp_data.len() as u32).to_be_bytes());
    let mut crc_input = Vec::with_capacity(4 + iccp_data.len());
    crc_input.extend_from_slice(b"iCCP");
    crc_input.extend_from_slice(&iccp_data);
    png_with_icc.extend_from_slice(&crc_input);
    png_with_icc.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    png_with_icc.extend_from_slice(&base_png[33..]);

    let mut dec = ImageReader::new(Cursor::new(&png_with_icc))
        .with_guessed_format()
        .unwrap()
        .into_decoder()
        .unwrap();
    assert!(dec.icc_profile().unwrap().is_some());

    dir.write_bytes("analysis/facts/source.png", &png_with_icc);
    let html = build_html(&dir.path, &dir.path_to("assets"), None, None).unwrap();
    let snap = snapshot_json(&html);
    let uri = snap["images"]["analysis/facts/source.png"]
        .as_str()
        .unwrap();
    assert!(uri.starts_with("data:image/png;base64,"));
}

/// `LIBRETA_RECORD_FIXTURES=<libreta binary>` rewrites the fixtures from that binary's output.
#[test]
fn spacex_exports_match() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let spacex_root = repo_root.join("books/spacex");
    let fixtures = repo_root.join("tests/fixtures/exports");
    let xlsx_fixture = fixtures.join("spacex.xlsx");
    let snapshot_fixture = fixtures.join("spacex-snapshot.json.gz");
    let tmp = TempDir::new("spacex_match");

    if let Some(binary) = std::env::var_os("LIBRETA_RECORD_FIXTURES") {
        fs::create_dir_all(&fixtures).unwrap();
        let html = tmp.path_to("spacex.html");
        for target in [&xlsx_fixture, &html] {
            let status = std::process::Command::new(&binary)
                .arg(&spacex_root)
                .arg("--export")
                .arg(target)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let mut snapshot = snapshot_json(&fs::read_to_string(&html).unwrap());
        let object = snapshot.as_object_mut().unwrap();
        object.remove("exported");
        for uri in object["images"].as_object_mut().unwrap().values_mut() {
            *uri = Value::from(uri.as_str().unwrap().split(';').next().unwrap());
        }
        let mut encoder = GzEncoder::new(
            fs::File::create(&snapshot_fixture).unwrap(),
            Compression::best(),
        );
        serde_json::to_writer(&mut encoder, &snapshot).unwrap();
        encoder.finish().unwrap();
        return;
    }

    // Compare XLSX semantically across every sheet, cell, style, formula, and comment.
    let rust_xlsx = export_xlsx_bytes(&spacex_root, None).unwrap();
    let rust_wb = ParsedWorkbook::from_bytes(&rust_xlsx);
    let expected_wb = ParsedWorkbook::from_bytes(&fs::read(&xlsx_fixture).unwrap());

    assert_eq!(rust_wb.sheet_names, expected_wb.sheet_names);
    assert_eq!(rust_wb.full_calc_on_load, expected_wb.full_calc_on_load);

    for (r_sheet, e_sheet) in rust_wb.sheets.iter().zip(expected_wb.sheets.iter()) {
        assert_eq!(r_sheet.name, e_sheet.name);
        assert_eq!(r_sheet.show_grid_lines, e_sheet.show_grid_lines);
        assert_eq!(
            r_sheet.split_col, e_sheet.split_col,
            "sheet {}",
            r_sheet.name
        );
        assert_eq!(
            r_sheet.split_row, e_sheet.split_row,
            "sheet {}",
            r_sheet.name
        );
        assert_eq!(
            r_sheet.comments, e_sheet.comments,
            "comments in {}",
            r_sheet.name
        );

        let mut r_row_nums: Vec<u32> = r_sheet.rows.keys().copied().collect();
        let mut e_row_nums: Vec<u32> = e_sheet.rows.keys().copied().collect();
        r_row_nums.sort_unstable();
        e_row_nums.sort_unstable();
        assert_eq!(r_row_nums, e_row_nums, "row numbers in {}", r_sheet.name);

        for row_num in e_row_nums {
            let r_cells = &r_sheet.rows[&row_num];
            let e_cells = &e_sheet.rows[&row_num];
            assert_eq!(
                r_cells.len(),
                e_cells.len(),
                "cell count mismatch in {} row {row_num}",
                r_sheet.name
            );
            for (rc, oc) in r_cells.iter().zip(e_cells.iter()) {
                assert_eq!(rc.cell_ref, oc.cell_ref, "sheet {}", r_sheet.name);
                assert_eq!(
                    rc.data_type, oc.data_type,
                    "sheet {} {}",
                    r_sheet.name, rc.cell_ref
                );
                assert_eq!(
                    rc.inline_text, oc.inline_text,
                    "sheet {} {}",
                    r_sheet.name, rc.cell_ref
                );
                assert_eq!(
                    rc.formula, oc.formula,
                    "formula mismatch in {} {}",
                    r_sheet.name, rc.cell_ref
                );
                assert_eq!(
                    rc.value, oc.value,
                    "value mismatch in {} {}",
                    r_sheet.name, rc.cell_ref
                );

                assert_eq!(
                    rust_wb.format_of(rc.style),
                    expected_wb.format_of(oc.style),
                    "numfmt mismatch in {} {}",
                    r_sheet.name,
                    rc.cell_ref
                );
                let rf = rust_wb.font_of(rc.style);
                let of = expected_wb.font_of(oc.style);
                assert_eq!(
                    (rf.bold, rf.italic, &rf.size, &rf.color, &rf.name),
                    (of.bold, of.italic, &of.size, &of.color, &of.name),
                    "font mismatch in {} {}",
                    r_sheet.name,
                    rc.cell_ref
                );
                let rb = rust_wb.border_of(rc.style);
                let ob = expected_wb.border_of(oc.style);
                assert_eq!(
                    (&rb.left, &rb.right, &rb.top, &rb.bottom),
                    (&ob.left, &ob.right, &ob.top, &ob.bottom),
                    "border mismatch in {} {}",
                    r_sheet.name,
                    rc.cell_ref
                );
                let rx = rust_wb.xf_of(rc.style);
                let ox = expected_wb.xf_of(oc.style);
                assert_eq!(
                    (&rx.horizontal, rx.indent),
                    (&ox.horizontal, ox.indent),
                    "alignment mismatch in {} {}",
                    r_sheet.name,
                    rc.cell_ref
                );
            }
        }
    }

    // Encoded pictures differ between encoders, so only each one's type is compared.
    let assets = resolve_assets_dir();
    let cache = PictureCache::new(tmp.path_to("pictures"), None);
    let mut snapshot =
        snapshot_json(&build_html(&spacex_root, &assets, Some(&cache), None).unwrap());
    let object = snapshot.as_object_mut().unwrap();
    assert!(object.remove("exported").unwrap().is_string());
    for uri in object["images"].as_object_mut().unwrap().values_mut() {
        *uri = Value::from(uri.as_str().unwrap().split(';').next().unwrap());
    }
    let expected: Value =
        serde_json::from_reader(GzDecoder::new(fs::File::open(&snapshot_fixture).unwrap()))
            .unwrap();
    assert!(
        snapshot == expected,
        "the snapshot differs from {}",
        snapshot_fixture.display()
    );
}

fn miniz_compress(data: &[u8]) -> Vec<u8> {
    // Store-only zlib stream (valid RFC 1950 + uncompressed DEFLATE block for small buffers)
    let mut out = Vec::new();
    out.extend_from_slice(&[0x78, 0x01]);
    let len = data.len() as u16;
    out.push(0x01); // BFINAL=1, BTYPE=00 (stored)
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(data);
    // Adler-32
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in data {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    out.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
