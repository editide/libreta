mod common;

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::Path;

use base64::Engine as Base64Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{Datelike, Days, Months, NaiveDate};
use common::TempFolder;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use libreta_core::schema::FormatSpec;
use libreta_core::{
    Error, PictureCache, SourceRegionImages, SourceRegionWriter, build_html, excel_number_format,
    export_xlsx_bytes,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::{BytesStart, Event};
use serde_json::Value;
use zip::ZipArchive;

const SPREADSHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

#[derive(Debug, Default)]
struct Node {
    name: String,
    attributes: HashMap<String, String>,
    children: Vec<Node>,
    text: String,
}

impl Node {
    fn parse(xml: &str) -> Self {
        let mut reader = XmlReader::from_str(xml);
        let mut open = vec![Node::default()];
        loop {
            match reader.read_event().unwrap() {
                Event::Start(e) => open.push(Self::from_start(&e)),
                Event::Empty(e) => open.last_mut().unwrap().children.push(Self::from_start(&e)),
                Event::End(_) => {
                    let node = open.pop().unwrap();
                    open.last_mut().unwrap().children.push(node);
                }
                Event::Text(t) => open
                    .last_mut()
                    .unwrap()
                    .text
                    .push_str(&t.unescape().unwrap()),
                Event::Eof => break,
                _ => {}
            }
        }
        assert_eq!(open.len(), 1, "unclosed element");
        open.pop().unwrap().children.pop().unwrap()
    }

    fn from_start(e: &BytesStart<'_>) -> Self {
        Self {
            name: String::from_utf8(e.name().as_ref().to_vec()).unwrap(),
            attributes: e
                .attributes()
                .map(|a| a.unwrap())
                .map(|a| {
                    let key = String::from_utf8(a.key.as_ref().to_vec()).unwrap();
                    (key, a.unescape_value().unwrap().into_owned())
                })
                .collect(),
            ..Default::default()
        }
    }

    fn attr(&self, name: &str) -> &str {
        self.attributes
            .get(name)
            .unwrap_or_else(|| panic!("<{}> has no {name}", self.name))
    }

    fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }

    fn descendants<'a>(&'a self, name: &str, found: &mut Vec<&'a Node>) {
        for child in &self.children {
            if child.name == name {
                found.push(child);
            }
            child.descendants(name, found);
        }
    }

    fn all(&self, name: &str) -> Vec<&Node> {
        let mut found = Vec::new();
        self.descendants(name, &mut found);
        found
    }
}

struct Cell {
    text: Option<String>,
    value: Option<f64>,
    formula: Option<String>,
}

struct Workbook {
    parts: HashMap<String, String>,
    sheets: HashMap<String, HashMap<String, Cell>>,
    sheet_parts: HashMap<String, String>,
}

impl Workbook {
    fn export(root: &Path) -> Self {
        let bytes = export_xlsx_bytes(root, None).unwrap();
        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut parts = HashMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let mut content = String::new();
            entry.read_to_string(&mut content).unwrap();
            assert!(
                parts
                    .insert(format!("/{}", entry.name()), content)
                    .is_none()
            );
        }

        let targets = relationships(&parts, "/xl/workbook.xml");
        let mut sheets = HashMap::new();
        let mut sheet_parts = HashMap::new();
        for sheet in Node::parse(&parts["/xl/workbook.xml"]).all("sheet") {
            let part = targets[sheet.attr("r:id")].clone();
            let cells = Node::parse(&parts[&part])
                .all("c")
                .into_iter()
                .map(|c| {
                    let cell = Cell {
                        text: c.child("is").map(|is| is.child("t").unwrap().text.clone()),
                        value: c.child("v").map(|v| v.text.parse().unwrap()),
                        formula: c.child("f").map(|f| f.text.clone()),
                    };
                    (c.attr("r").to_string(), cell)
                })
                .collect();
            sheets.insert(sheet.attr("name").to_string(), cells);
            sheet_parts.insert(sheet.attr("name").to_string(), part);
        }
        Self {
            parts,
            sheets,
            sheet_parts,
        }
    }

    fn cell(&self, sheet: &str, label: &str, column: &str) -> &Cell {
        let rows: Vec<&str> = self.sheets[sheet]
            .iter()
            .filter(|(address, cell)| {
                cell.text.as_deref() == Some(label) && split_address(address).0 == 1
            })
            .map(|(address, _)| &address[1..])
            .collect();
        assert_eq!(rows.len(), 1, "rows labeled '{label}' in '{sheet}'");
        &self.sheets[sheet][&format!("{column}{}", rows[0])]
    }

    fn comments(&self, sheet: &str) -> HashMap<String, String> {
        let part = relationships(&self.parts, &self.sheet_parts[sheet])
            .into_values()
            .find(|target| target.contains("comments"))
            .unwrap();
        Node::parse(&self.parts[&part])
            .all("comment")
            .into_iter()
            .map(|c| {
                let text = c.all("t").iter().map(|t| t.text.as_str()).collect();
                (c.attr("ref").to_string(), text)
            })
            .collect()
    }

    fn evaluate(&self, sheet: &str, formula: &str) -> f64 {
        let mut evaluator = Evaluator {
            workbook: self,
            sheet,
            rest: formula,
        };
        let value = evaluator.comparison();
        assert_eq!(evaluator.rest, "", "unread text in {formula}");
        value
    }
}

fn relationships(parts: &HashMap<String, String>, part: &str) -> HashMap<String, String> {
    let (folder, file) = part.rsplit_once('/').unwrap();
    let Some(xml) = parts.get(&format!("{folder}/_rels/{file}.rels")) else {
        return HashMap::new();
    };
    Node::parse(xml)
        .all("Relationship")
        .into_iter()
        .map(|r| {
            let target = r.attr("Target");
            let target = if target.starts_with('/') {
                target.to_string()
            } else {
                format!("{folder}/{target}")
            };
            (r.attr("Id").to_string(), target)
        })
        .collect()
}

fn split_address(address: &str) -> (u32, u32) {
    let digits = address.find(|c: char| c.is_ascii_digit()).unwrap();
    let column = address[..digits]
        .bytes()
        .fold(0, |n, b| n * 26 + u32::from(b - b'A') + 1);
    (column, address[digits..].parse().unwrap())
}

/// Evaluates a formula as Excel does, reading its inputs as the workbook holds them.
/// Unary minus binds tighter than `^`, so `-B4^2` is `(-B4)^2`.
struct Evaluator<'a> {
    workbook: &'a Workbook,
    sheet: &'a str,
    rest: &'a str,
}

impl<'a> Evaluator<'a> {
    fn take(&mut self, token: &str) -> bool {
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let end = self.rest.find(|c| !accept(c)).unwrap_or(self.rest.len());
        let (taken, rest) = self.rest.split_at(end);
        self.rest = rest;
        taken
    }

    fn comparison(&mut self) -> f64 {
        let left = self.sum();
        if self.take(">") {
            return f64::from(left > self.sum());
        }
        left
    }

    fn sum(&mut self) -> f64 {
        let mut value = self.product();
        loop {
            if self.take("+") {
                value += self.product();
            } else if self.take("-") {
                value -= self.product();
            } else {
                return value;
            }
        }
    }

    fn product(&mut self) -> f64 {
        let mut value = self.power();
        loop {
            if self.take("*") {
                value *= self.power();
            } else if self.take("/") {
                value /= self.power();
            } else {
                return value;
            }
        }
    }

    fn power(&mut self) -> f64 {
        let mut value = self.unary();
        while self.take("^") {
            value = value.powf(self.unary());
        }
        value
    }

    fn unary(&mut self) -> f64 {
        if self.take("-") {
            return -self.unary();
        }
        if self.take("(") {
            let value = self.comparison();
            assert!(self.take(")"));
            return value;
        }
        if self.rest.starts_with(|c: char| c.is_ascii_digit()) {
            return self
                .take_while(|c| c.is_ascii_digit() || c == '.')
                .parse()
                .unwrap();
        }
        if self.take("'") {
            let sheet = self.take_while(|c| c != '\'');
            assert!(self.take("'!"));
            let start = self.take_while(|c| c.is_ascii_alphanumeric());
            return self.read(sheet, start).iter().sum();
        }
        let name = self.take_while(|c| c.is_ascii_alphanumeric());
        if self.take("(") {
            return self.call(name);
        }
        self.read(self.sheet, name).iter().sum()
    }

    fn call(&mut self, name: &str) -> f64 {
        let mut arguments = vec![self.comparison()];
        while self.take(",") {
            arguments.push(self.comparison());
        }
        assert!(self.take(")"));
        match name {
            "SUM" => arguments.iter().sum(),
            "MAX" => arguments.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            "IF" => arguments[if arguments[0] != 0.0 { 1 } else { 2 }],
            "EOMONTH" => end_of_month(arguments[0], arguments[1]),
            _ => panic!("unknown function {name}"),
        }
    }

    /// The cells of `start`, or of the range it opens; only SUM is written over a range, so callers add them up.
    fn read(&mut self, sheet: &str, start: &str) -> Vec<f64> {
        let end = if self.take(":") {
            self.take_while(|c| c.is_ascii_alphanumeric())
        } else {
            start
        };
        let (left, top) = split_address(start);
        let (right, bottom) = split_address(end);
        let values: Vec<f64> = self.workbook.sheets[sheet]
            .iter()
            .filter(|(address, _)| {
                let (column, row) = split_address(address);
                (left..=right).contains(&column) && (top..=bottom).contains(&row)
            })
            .map(|(address, cell)| {
                cell.value
                    .unwrap_or_else(|| panic!("{sheet}!{address} holds no number"))
            })
            .collect();
        assert!(!values.is_empty(), "{sheet}!{start}:{end} is empty");
        values
    }
}

fn end_of_month(serial: f64, months: f64) -> f64 {
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).unwrap();
    let date = epoch + Days::new(serial as u64) + Months::new(months as u32 + 1);
    let last = date.with_day(1).unwrap().pred_opt().unwrap();
    (last - epoch).num_days() as f64
}

fn export_fixture() -> TempFolder {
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

fn formula_fixture(formula: &str, contra: bool) -> TempFolder {
    let dir = TempFolder::new();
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
    let sign = if contra { "contra" } else { "additive" };
    dir.write(
        "model/view.yaml",
        &format!(
            "title: Model\ncolumns: [\"2025\"]\nrows:\n  - line: a\n  - line: b\n  - line: result\n    sign: {sign}\n"
        ),
    );
    dir
}

/// Checks that an element holds only the children its schema type allows, in the order it sequences them.
fn assert_sequence(node: &Node) {
    let allowed: &[&str] = match node.name.as_str() {
        "workbook" => &[
            "workbookPr",
            "bookViews",
            "sheets",
            "definedNames",
            "calcPr",
        ],
        "styleSheet" => &[
            "numFmts",
            "fonts",
            "fills",
            "borders",
            "cellStyleXfs",
            "cellXfs",
            "cellStyles",
        ],
        "border" => &["left", "right", "top", "bottom", "diagonal"],
        "worksheet" => &[
            "sheetPr",
            "dimension",
            "sheetViews",
            "sheetFormatPr",
            "cols",
            "sheetData",
            "legacyDrawing",
        ],
        "sheetView" => &["pane", "selection"],
        "c" => &["f", "v", "is"],
        "comments" => &["authors", "commentList"],
        "comment" => &["text"],
        "r" => &["rPr", "t"],
        "xf" => &["alignment"],
        _ => {
            node.children.iter().for_each(assert_sequence);
            return;
        }
    };
    let positions: Vec<usize> = node
        .children
        .iter()
        .map(|c| {
            allowed
                .iter()
                .position(|a| *a == c.name)
                .unwrap_or_else(|| panic!("<{}> in <{}>", c.name, node.name))
        })
        .collect();
    assert!(
        positions.is_sorted(),
        "<{}> children out of order",
        node.name
    );
    node.children.iter().for_each(assert_sequence);
}

#[test]
fn xlsx_parts_follow_the_schema_and_refer_only_to_what_exists() {
    let dir = export_fixture();
    let workbook = Workbook::export(&dir.root);
    let parts = &workbook.parts;

    let types = Node::parse(&parts["/[Content_Types].xml"]);
    let overrides: HashMap<&str, &str> = types
        .all("Override")
        .into_iter()
        .map(|o| (o.attr("PartName"), o.attr("ContentType")))
        .collect();
    let defaults: HashMap<&str, &str> = types
        .all("Default")
        .into_iter()
        .map(|d| (d.attr("Extension"), d.attr("ContentType")))
        .collect();
    assert!(overrides.keys().all(|part| parts.contains_key(*part)));
    let content_type = |part: &str| {
        overrides
            .get(part)
            .or_else(|| defaults.get(part.rsplit_once('.').unwrap().1))
            .copied()
    };
    assert_eq!(
        content_type("/xl/workbook.xml"),
        Some(format!("{SPREADSHEET}.sheet.main+xml").as_str())
    );
    assert_eq!(
        content_type("/xl/styles.xml"),
        Some(format!("{SPREADSHEET}.styles+xml").as_str())
    );

    let styles = Node::parse(&parts["/xl/styles.xml"]);
    assert_sequence(&styles);
    for table in &styles.children {
        assert_eq!(
            table.attr("count"),
            table.children.len().to_string(),
            "<{}>",
            table.name
        );
    }
    let size = |table: &str| styles.child(table).unwrap().children.len();
    let custom_formats: HashSet<&str> = styles
        .all("numFmt")
        .iter()
        .map(|f| f.attr("numFmtId"))
        .collect();
    assert_eq!(custom_formats.len(), size("numFmts"));
    for xf in &styles.child("cellXfs").unwrap().children {
        for (index, table) in [
            ("fontId", "fonts"),
            ("fillId", "fills"),
            ("borderId", "borders"),
            ("xfId", "cellStyleXfs"),
        ] {
            assert!(
                xf.attr(index).parse::<usize>().unwrap() < size(table),
                "{index}"
            );
        }
        assert!(xf.attr("numFmtId") == "0" || custom_formats.contains(xf.attr("numFmtId")));
    }

    let workbook_xml = Node::parse(&parts["/xl/workbook.xml"]);
    assert_sequence(&workbook_xml);
    let sheet_ids: HashSet<&str> = workbook_xml
        .all("sheet")
        .iter()
        .map(|s| s.attr("sheetId"))
        .collect();
    assert_eq!(sheet_ids.len(), workbook.sheet_parts.len());

    for part in workbook.sheet_parts.values() {
        assert_eq!(
            content_type(part),
            Some(format!("{SPREADSHEET}.worksheet+xml").as_str())
        );
        let sheet = Node::parse(&parts[part]);
        assert_sequence(&sheet);
        let mut previous_row = 0;
        for row in sheet.all("row") {
            let number: u32 = row.attr("r").parse().unwrap();
            assert!(number > previous_row);
            previous_row = number;
            let mut previous_column = 0;
            for cell in &row.children {
                let (column, cell_row) = split_address(cell.attr("r"));
                assert_eq!(cell_row, number);
                assert!(column > previous_column);
                previous_column = column;
                let style = cell.attributes.get("s").map_or(0, |s| s.parse().unwrap());
                assert!(style < size("cellXfs"));
            }
        }

        let targets = relationships(parts, part);
        assert!(targets.values().all(|target| parts.contains_key(target)));
        for drawing in sheet.all("legacyDrawing") {
            assert!(targets.contains_key(drawing.attr("r:id")));
        }
        for comments in targets
            .values()
            .filter(|target| target.contains("comments"))
        {
            assert_eq!(
                content_type(comments),
                Some(format!("{SPREADSHEET}.comments+xml").as_str())
            );
            assert_sequence(&Node::parse(&parts[comments]));
        }
    }
}

#[test]
fn xlsx_recalculates_every_formula_to_the_value_the_page_shows() {
    let dir = export_fixture();
    let workbook = Workbook::export(&dir.root);

    let mut count = 0;
    for (sheet, cells) in &workbook.sheets {
        for (address, cell) in cells {
            if let Some(formula) = &cell.formula {
                count += 1;
                let shown = cell.value.unwrap();
                let recalculated = workbook.evaluate(sheet, formula);
                assert!(
                    (shown - recalculated).abs() < 1e-9,
                    "{sheet}!{address} {formula}: {shown} vs {recalculated}"
                );
            }
        }
    }
    assert_eq!(count, 11);
}

#[test]
fn xlsx_recalculates_formulas_in_the_page_sign() {
    for (formula, contra, expected, shown) in [
        ("a - b", false, "B4+B5", 1.0),
        ("a + b", false, "B4-B5", 5.0),
        ("a - b", true, "-B4-B5", -1.0),
        ("b - a", true, "B5+B4", 1.0),
        ("a - (a - b)", false, "B4-(B4+B5)", 2.0),
        ("a / (b + 1)", false, "B4/(1-B5)", 1.0),
        ("a + b / 2", false, "B4-B5/2", 4.0),
        ("a * b", false, "-B4*B5", 6.0),
        ("a * b", true, "B4*B5", -6.0),
        ("-a ^ 2", false, "-(B4^2)", -9.0),
        ("b ^ 2", false, "(-B5)^2", 4.0),
        ("a > b", false, "IF(B4>-B5,1,0)", 1.0),
        ("if(a > b, a, b)", false, "IF(B4>-B5,B4,-B5)", 3.0),
        ("max(a, b) / 2", false, "MAX(B4,-B5)/2", 1.5),
    ] {
        let dir = formula_fixture(formula, contra);
        let workbook = Workbook::export(&dir.root);
        let result = workbook.cell("Model", "Result", "B");
        assert_eq!(
            result.formula.as_deref(),
            Some(expected),
            "{formula}, contra: {contra}"
        );
        assert_eq!(result.value, Some(shown), "{formula}, contra: {contra}");
        let recalculated = workbook.evaluate("Model", expected);
        assert!(
            (recalculated - shown).abs() < 1e-12,
            "{expected}: {recalculated}"
        );
    }
}

#[test]
fn xlsx_leaves_an_unresolved_cell_empty_beside_the_calculated_one() {
    let dir = export_fixture();
    let workbook = Workbook::export(&dir.root);
    let unresolved = workbook.cell("Statement", "Growth", "B");
    assert!(
        unresolved.value.is_none() && unresolved.text.is_none() && unresolved.formula.is_none()
    );
    let growth = workbook.cell("Statement", "Growth", "C").value.unwrap();
    assert!((growth - (120.0 / 90.0 - 1.0)).abs() < 1e-12);
}

#[test]
fn xlsx_notes_only_the_column_that_has_a_note() {
    let dir = export_fixture();
    let workbook = Workbook::export(&dir.root);
    assert_eq!(
        workbook.sheets["Statement"]["B4"].text.as_deref(),
        Some("2024")
    );
    let comments = workbook.comments("Statement");
    assert!(!comments.contains_key("B4"));
    assert_eq!(comments["C4"], "Note\nThe latest year.");
}

#[test]
fn numfmt_refusals_are_invalid_data() {
    let scaled = FormatSpec {
        scale: 2.0,
        ..Default::default()
    };
    match excel_number_format(&scaled, None) {
        Err(Error::InvalidData(message)) => assert!(message.contains("scale"), "{message}"),
        other => panic!("expected InvalidData, got {other:?}"),
    }

    let timed = FormatSpec {
        date: Some("yyyy-MM-dd HH:mm".to_string()),
        ..Default::default()
    };
    assert!(matches!(
        excel_number_format(&timed, None),
        Err(Error::InvalidData(_))
    ));
}

fn html_fixture(navigation: &str) -> TempFolder {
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
    dir.write("analysis/facts/source.csv", "line_item,2024\nrevenue,1\n");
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

fn png(image: &DynamicImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn snapshot_text(html: &str) -> &str {
    let opening = "<script type=\"application/json\" id=\"libreta-snapshot\">";
    let rest = &html[html.find(opening).unwrap() + opening.len()..];
    &rest[..rest.find("</script>").unwrap()]
}

fn embedded_webp(html: &str) -> Vec<u8> {
    let snapshot: Value = serde_json::from_str(snapshot_text(html)).unwrap();
    let uri = snapshot["images"]["analysis/facts/source.png"]
        .as_str()
        .unwrap();
    BASE64
        .decode(uri.strip_prefix("data:image/webp;base64,").unwrap())
        .unwrap()
}

fn decode_webp(html: &str) -> DynamicImage {
    image::load_from_memory_with_format(&embedded_webp(html), ImageFormat::WebP).unwrap()
}

fn assert_every_region_scaled(html: &str) {
    let snapshot = snapshot_text(html);
    let regions = snapshot.matches("\"region\":").count();
    let scaled = snapshot
        .matches(r#""region":{"x":700,"y":100,"width":140,"height":20}"#)
        .count();
    assert!(regions > 0);
    assert_eq!(scaled, regions);
}

#[test]
fn html_scales_every_region_of_a_wide_image_encoded_afresh_or_cached() {
    let dir = html_fixture("analysis");
    let white = RgbaImage::from_pixel(2800, 1000, Rgba([255, 255, 255, 255]));
    dir.write_bytes("analysis/facts/source.png", &png(&white.into()));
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
    let cache = TempFolder::new();
    let build = || {
        let pictures = PictureCache::new(cache.path_to("pictures"), None);
        build_html(&dir.root, &dir.path_to("assets"), Some(&pictures), None).unwrap()
    };

    let first = build();
    let decoded = decode_webp(&first);
    assert_eq!((decoded.width(), decoded.height()), (1400, 500));
    assert_every_region_scaled(&first);

    let again = build();
    assert_eq!(embedded_webp(&again), embedded_webp(&first));
    assert_every_region_scaled(&again);
}

#[test]
fn html_embeds_a_photograph_that_decodes_at_its_own_size() {
    let dir = html_fixture("analysis");
    let mut seed: u32 = 7;
    let photograph = RgbImage::from_fn(400, 300, |x, y| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let grain = ((seed >> 16) % 25) as i32 - 12;
        let channel = |value: u32| (value as i32 + grain).clamp(0, 255) as u8;
        Rgb([channel(x * 255 / 400), channel(y * 255 / 300), channel(160)])
    });
    let original = png(&photograph.into());
    dir.write_bytes("analysis/facts/source.png", &original);
    let cache = TempFolder::new();
    let pictures = PictureCache::new(cache.path_to("pictures"), None);

    let html = build_html(&dir.root, &dir.path_to("assets"), Some(&pictures), None).unwrap();

    assert!(embedded_webp(&html).len() < original.len() / 4);
    let decoded = decode_webp(&html);
    assert_eq!((decoded.width(), decoded.height()), (400, 300));
}

#[test]
fn html_refuses_a_book_that_fails_to_load_as_invalid_data() {
    let dir = html_fixture("missing");
    let result = build_html(&dir.root, &dir.path_to("assets"), None, None);
    assert!(
        matches!(result, Err(Error::InvalidData(_))),
        "{:?}",
        result.err()
    );
}

#[test]
fn regions_of_a_file_that_is_not_a_fact_table_are_invalid_data() {
    let dir = TempFolder::new();
    dir.write("book.yaml", "name: Test\nshort_name: Test\nnavigation: []");
    dir.write("facts/facts.csv", "line_item,2024\nrevenue,1.5\n");
    dir.write(
        "facts/facts.yaml",
        "line_items:\n  revenue:\n    label: Revenue\n",
    );
    dir.write("regions.json", r#"{ "regions": {} }"#);
    let path = |relative: &str| dir.path_to(relative).to_string_lossy().into_owned();

    match SourceRegionWriter::write(&dir.root, &path("book.yaml"), &path("regions.json")) {
        Err(Error::InvalidData(message)) => {
            assert!(message.contains("not a fact table"), "{message}")
        }
        Err(other) => panic!("expected InvalidData, got {other:?}"),
        Ok(_) => panic!("wrote regions into book.yaml"),
    }
    match SourceRegionImages::write(&dir.root, "book.yaml", &dir.path_to("regions")) {
        Err(Error::InvalidData(message)) => {
            assert!(
                message.contains("'book.yaml' is not a fact table"),
                "{message}"
            )
        }
        other => panic!("expected InvalidData, got {other:?}"),
    }
}
