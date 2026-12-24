use std::io;

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::ser::{CharEscape, Formatter as SerdeFormatter};

use crate::formatter::format_exact;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalculationTokenPayload {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependency: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expansion: Option<Box<CalculationPayload>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expansion_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalculationPayload {
    pub tokens: Vec<CalculationTokenPayload>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormulaReferencePayload {
    pub start: usize,
    pub length: usize,
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    pub label: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    pub linked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormulaPayload {
    pub text: String,
    pub references: Vec<FormulaReferencePayload>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitPayload {
    pub scale: f64,
    pub prefix: String,
    pub suffix: String,
    pub separator: String,
    pub decimal: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRegionPayload {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcePayload {
    pub table: String,
    pub url: String,
    pub image: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<SourceRegionPayload>,
    pub details: IndexMap<String, Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellPayload {
    pub line: String,
    pub column: String,
    pub display: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<String>,
    pub unresolved: bool,
    pub kind: String,
    pub linked: bool,
    pub units: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<FormulaPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calculation: Option<CalculationPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourcePayload>,
    pub contra: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub text: bool,
    pub rounded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_exact: Option<String>,
    pub dependents: Vec<DependentPayload>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DependentPayload {
    pub line: String,
    pub column: String,
    pub label: String,
    pub column_label: String,
    pub value: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnPayload {
    pub label: String,
    pub kind: String,
    pub name: String,
    pub style: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<FormulaPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourcePayload>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowPayload {
    pub name: String,
    pub label: String,
    pub style: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    pub indent: i32,
    pub units: String,
    pub cells: Vec<CellPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<FormulaPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourcePayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckPayload {
    pub name: String,
    pub formula: String,
    pub periods: Vec<String>,
    pub deltas: Vec<String>,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<FormulaPayload>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitivityInputPayload {
    pub label: String,
    pub line: String,
    pub column: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_view: Option<String>,
    pub units: String,
    pub values: Vec<f64>,
    pub displays: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitivityCellPayload {
    pub display: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<String>,
    pub valid: bool,
    pub inputs: Vec<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensitivityPayload {
    pub name: String,
    pub title: String,
    pub output_label: String,
    pub output_line: String,
    pub output_column: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_source_view: Option<String>,
    pub output_units: String,
    pub inputs: Vec<SensitivityInputPayload>,
    pub cells: Vec<Vec<SensitivityCellPayload>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewPayload {
    pub title: String,
    pub subtitle: String,
    pub columns: Vec<ColumnPayload>,
    pub period_columns: Vec<String>,
    pub rows: Vec<RowPayload>,
    pub checks: Vec<CheckPayload>,
    pub sensitivities: Vec<SensitivityPayload>,
    pub calculations: IndexMap<String, CalculationPayload>,
    pub formulas: IndexMap<String, FormulaPayload>,
    pub units: IndexMap<String, UnitPayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub version: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewTableColumnPayload {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewTableCellPayload {
    pub line: String,
    pub column: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewTableRowPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<Vec<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<Vec<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contra: Option<Vec<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cells: Option<Vec<ViewTableCellPayload>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewTablePayload {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub columns: Vec<ViewTableColumnPayload>,
    pub rows: Vec<ViewTableRowPayload>,
    pub checks: Vec<CheckPayload>,
    pub sensitivities: Vec<SensitivityPayload>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueCellPayload {
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calculation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<ValueCellPayload>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValueSourcePayload {
    pub table: String,
    pub url: String,
    pub image: String,
    pub details: IndexMap<String, Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValuePayload {
    pub view: String,
    pub line: String,
    pub column: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_label: Option<String>,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub display: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contra: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calculation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<ValueCellPayload>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ValueSourcePayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dependents: Option<Vec<ValueCellPayload>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinePayload {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contra: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<Vec<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<Vec<bool>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogHeading {
    pub name: String,
    pub depth: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewCatalogEntry {
    pub id: String,
    pub title: String,
    pub headings: Vec<CatalogHeading>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewCatalog {
    pub name: String,
    pub short_name: String,
    pub views: Vec<ViewCatalogEntry>,
    pub version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnboxedFact {
    pub table: String,
    pub line: String,
    pub period: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckedViewPayload {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub checks: Vec<CheckPayload>,
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReportPayload {
    pub ok: bool,
    pub passed: usize,
    pub failed: usize,
    pub errors: usize,
    pub missing_lines: usize,
    pub views: Vec<CheckedViewPayload>,
    pub repeated: Vec<String>,
    pub unboxed: Vec<UnboxedFact>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestedCell {
    pub view: String,
    pub line: String,
    pub column: String,
}

impl RequestedCell {
    pub fn query(&self) -> String {
        format!(
            "/?view={}&line={}&column={}",
            url_encode(&self.view),
            url_encode(&self.line),
            url_encode(&self.column)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellAnswer {
    pub query: String,
    pub pages: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellPage {
    pub url: String,
    pub pages: usize,
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{byte:02X}"));
            }
        }
    }
    out
}

/// Formatter matching `System.Text.Json`'s `JavaScriptEncoder.UnsafeRelaxedJsonEscaping` (`TerminalOptions`).
pub struct TerminalJsonFormatter;

impl SerdeFormatter for TerminalJsonFormatter {
    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        writer.write_all(format_exact(value).as_bytes())
    }

    fn write_char_escape<W>(&mut self, writer: &mut W, char_escape: CharEscape) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        match char_escape {
            CharEscape::Quote => writer.write_all(b"\\\""),
            CharEscape::ReverseSolidus => writer.write_all(b"\\\\"),
            CharEscape::Solidus => writer.write_all(b"/"),
            CharEscape::Backspace => writer.write_all(b"\\b"),
            CharEscape::FormFeed => writer.write_all(b"\\f"),
            CharEscape::LineFeed => writer.write_all(b"\\n"),
            CharEscape::CarriageReturn => writer.write_all(b"\\r"),
            CharEscape::Tab => writer.write_all(b"\\t"),
            CharEscape::AsciiControl(b) => write!(writer, "\\u{b:04X}"),
        }
    }
}

/// Formatter matching `System.Text.Json`'s `JavaScriptEncoder.Default` (`Options` for HTTP & HTML).
pub struct HtmlSafeJsonFormatter;

impl SerdeFormatter for HtmlSafeJsonFormatter {
    fn write_f64<W>(&mut self, writer: &mut W, value: f64) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        writer.write_all(format_exact(value).as_bytes())
    }

    fn write_char_escape<W>(&mut self, writer: &mut W, char_escape: CharEscape) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        match char_escape {
            CharEscape::Quote => writer.write_all(b"\\u0022"),
            CharEscape::ReverseSolidus => writer.write_all(b"\\\\"),
            CharEscape::Solidus => writer.write_all(b"/"),
            CharEscape::Backspace => writer.write_all(b"\\b"),
            CharEscape::FormFeed => writer.write_all(b"\\f"),
            CharEscape::LineFeed => writer.write_all(b"\\n"),
            CharEscape::CarriageReturn => writer.write_all(b"\\r"),
            CharEscape::Tab => writer.write_all(b"\\t"),
            CharEscape::AsciiControl(b) => write!(writer, "\\u{b:04X}"),
        }
    }

    fn write_string_fragment<W>(&mut self, writer: &mut W, fragment: &str) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        let mut last = 0usize;
        for (idx, ch) in fragment.char_indices() {
            let escape: Option<String> = match ch {
                '<' => Some("\\u003C".to_string()),
                '>' => Some("\\u003E".to_string()),
                '&' => Some("\\u0026".to_string()),
                '+' => Some("\\u002B".to_string()),
                '\'' => Some("\\u0027".to_string()),
                c if (c as u32) < 0x20 && !matches!(c, '\x08' | '\x0C' | '\n' | '\r' | '\t') => {
                    Some(format!("\\u{:04X}", c as u32))
                }
                c if (c as u32) > 0x7E => {
                    let code = c as u32;
                    if code <= 0xFFFF {
                        Some(format!("\\u{code:04X}"))
                    } else {
                        let adj = code - 0x10000;
                        let hi = 0xD800 + (adj >> 10);
                        let lo = 0xDC00 + (adj & 0x3FF);
                        Some(format!("\\u{hi:04X}\\u{lo:04X}"))
                    }
                }
                _ => None,
            };
            if let Some(esc) = escape {
                if idx > last {
                    writer.write_all(&fragment.as_bytes()[last..idx])?;
                }
                writer.write_all(esc.as_bytes())?;
                last = idx + ch.len_utf8();
            }
        }
        if last < fragment.len() {
            writer.write_all(&fragment.as_bytes()[last..])?;
        }
        Ok(())
    }
}

pub fn to_json_terminal<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, TerminalJsonFormatter);
    value.serialize(&mut ser)?;
    Ok(String::from_utf8(buf).expect("valid UTF-8"))
}

pub fn to_json_html_safe<T: Serialize + ?Sized>(value: &T) -> serde_json::Result<String> {
    let mut buf = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, HtmlSafeJsonFormatter);
    value.serialize(&mut ser)?;
    Ok(String::from_utf8(buf).expect("valid UTF-8"))
}
