use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;

use indexmap::IndexMap;
use quick_xml::Writer as XmlWriter;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};
use regex::Regex;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::book::{Book, ViewData};
use crate::catalog::CatalogLoader;
use crate::engine::{Engine, ResolvedCell};
use crate::error::Result;
use crate::excel_formula::{ExcelAddress, ExcelFormula};
use crate::excel_numfmt::excel_number_format;
use crate::files::{BookFiles, DiskFiles};
use crate::formatter::format_exact;
use crate::model::CellCoordinate;
use crate::payload_builder::{PayloadBuilder, zero_display};
use crate::payloads::SourcePayload;
use crate::view::View;

pub const CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

const SHEET_NAME_LIMIT: usize = 31;
const NOTE_LINE_LENGTH: usize = 40;
const FIRST_CUSTOM_FORMAT: u32 = 164;

const EMPHASIS_NONE: u8 = 0;
const EMPHASIS_BOLD: u8 = 1;
const EMPHASIS_ITALIC: u8 = 2;
const EMPHASIS_TITLE: u8 = 4;

const RULES_NONE: u8 = 0;
const RULES_TOP: u8 = 1;
const RULES_BOTTOM: u8 = 2;
const RULES_DOUBLE_BOTTOM: u8 = 4;
const RULES_LEFT: u8 = 8;
const RULES_RIGHT: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Ink {
    #[default]
    Default,
    Muted,
    Hardcode,
    Formula,
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
struct Look {
    number_format: Option<String>,
    indent: i32,
    right: bool,
    emphasis: u8,
    rules: u8,
    ink: Ink,
}

impl Look {
    fn with(&self, role: &Look) -> Self {
        Self {
            number_format: self.number_format.clone(),
            indent: self.indent,
            right: self.right,
            emphasis: self.emphasis | role.emphasis,
            rules: self.rules | role.rules,
            ink: if self.ink == Ink::Default {
                role.ink
            } else {
                self.ink
            },
        }
    }
}

#[derive(Clone, Debug)]
struct ExportCell {
    text: Option<String>,
    number: Option<f64>,
    style: u32,
    width: usize,
    formula: Option<String>,
    comment: Option<String>,
}

struct ExportSheet {
    name: String,
    rows: Vec<Vec<Option<ExportCell>>>,
    frozen_rows: usize,
}

struct PendingFormula {
    sheet_idx: usize,
    row: usize,
    column: usize,
    cell: ResolvedCell,
    negated: bool,
    look: Look,
}

pub fn write_xlsx(
    root: &Path,
    output: &mut impl Write,
    source: Option<Arc<dyn BookFiles>>,
) -> Result<()> {
    let bytes = export_xlsx_bytes(root, source)?;
    output.write_all(&bytes)?;
    Ok(())
}

pub fn export_xlsx_bytes(root: &Path, source: Option<Arc<dyn BookFiles>>) -> Result<Vec<u8>> {
    let source = source.unwrap_or_else(|| Arc::new(DiskFiles));
    let book = Book::load(root, source)?;
    export_xlsx_book(&book)
}

pub fn export_xlsx_book(book: &Book) -> Result<Vec<u8>> {
    let entries = CatalogLoader::load(book, 1)?.views;
    let views: Vec<&ViewData> = entries.iter().map(|entry| &book.views[&entry.id]).collect();
    let mut builder = Builder::new(book, views);
    let mut sheets = Vec::with_capacity(entries.len() + 1);
    for (sheet_idx, entry) in entries.iter().enumerate() {
        let view = as_view(book, &book.views[&entry.id]);
        sheets.push(builder.layout(&view, &entry.title, sheet_idx)?);
    }
    if let Some(supporting) = builder.supporting(sheets.len())? {
        sheets.push(supporting);
    }
    builder.write_formulas(&mut sheets)?;

    write_package(&sheets, &builder.styles)
}

/// A unique name Excel accepts: at most 31 characters, none of `[]:*?/\`, no outer apostrophes, and
/// never the reserved `History`. `used` stores lowercased names for case-insensitive uniqueness.
pub fn sheet_name(title: &str, used: &mut HashSet<String>) -> String {
    let bad_chars = Regex::new(r"[\[\]:*?/\\]").unwrap();
    let whitespace = Regex::new(r"\s+").unwrap();
    let step1 = bad_chars.replace_all(title, " ");
    let step2 = whitespace.replace_all(&step1, " ");
    let mut name = step2.trim().trim_matches('\'').trim().to_string();
    if name.is_empty() {
        name = "Sheet".to_string();
    }
    let mut candidate = truncate(&name, SHEET_NAME_LIMIT);
    let mut copy = 2usize;
    while used.contains(&candidate.to_lowercase()) || candidate.eq_ignore_ascii_case("History") {
        let suffix = format!(" ({copy})");
        candidate = format!(
            "{}{suffix}",
            truncate(&name, SHEET_NAME_LIMIT - suffix.len())
        );
        copy += 1;
    }
    used.insert(candidate.to_lowercase());
    candidate
}

fn truncate(name: &str, length: usize) -> String {
    let count = name.chars().count();
    if count <= length {
        name.to_string()
    } else {
        let cut: String = name.chars().take(length).collect();
        cut.trim_end().trim_end_matches('\'').to_string()
    }
}

fn as_view<'a>(book: &'a Book, data: &ViewData) -> View<'a> {
    View {
        book,
        id: data.id.clone(),
        scope: data.scope.clone(),
        checks: data.checks.clone(),
        presentation: data.presentation.clone(),
        formatter: data.formatter.clone(),
    }
}

fn text_cell(text: Option<&str>, width: usize, style: u32, comment: Option<String>) -> ExportCell {
    ExportCell {
        text: text.map(str::to_string),
        number: None,
        style,
        width,
        formula: None,
        comment,
    }
}

fn role(style: &str, column: bool) -> Look {
    match style {
        "subtotal" => Look {
            emphasis: EMPHASIS_BOLD,
            rules: if column { RULES_LEFT } else { RULES_TOP },
            ..Default::default()
        },
        "total" => Look {
            emphasis: EMPHASIS_BOLD,
            rules: if column {
                RULES_LEFT | RULES_RIGHT
            } else {
                RULES_TOP | RULES_DOUBLE_BOTTOM
            },
            ..Default::default()
        },
        "supplemental" => Look {
            emphasis: EMPHASIS_ITALIC,
            ink: Ink::Muted,
            ..Default::default()
        },
        _ => Look::default(),
    }
}

fn source_text(source: Option<&SourcePayload>) -> Option<String> {
    let source = source?;
    let mut lines: Vec<String> = source
        .details
        .iter()
        .map(|(k, v)| format!("{k}: {}", v.as_deref().unwrap_or("")))
        .collect();
    if !source.url.is_empty() {
        lines.push(source.url.clone());
    }
    if let Some(note) = &source.note {
        lines.push(note.clone());
    }
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

fn comment_text(source: Option<&str>, note: Option<&str>) -> Option<String> {
    let mut sections = Vec::new();
    if let Some(s) = source {
        sections.push(format!("Source\n{s}"));
    }
    if let Some(n) = note {
        sections.push(format!("Note\n{n}"));
    }
    if sections.is_empty() {
        None
    } else {
        Some(sections.join("\n\n"))
    }
}

struct Builder<'a> {
    book: &'a Book,
    views: Vec<&'a ViewData>,
    names: HashSet<String>,
    addresses: HashMap<CellCoordinate, Vec<ExcelAddress>>,
    formulas: Vec<PendingFormula>,
    styles: StyleTable,
}

impl<'a> Builder<'a> {
    fn new(book: &'a Book, views: Vec<&'a ViewData>) -> Self {
        Self {
            book,
            views,
            names: HashSet::new(),
            addresses: HashMap::new(),
            formulas: Vec::new(),
            styles: StyleTable::new(),
        }
    }

    fn layout(&mut self, view: &View<'_>, title: &str, sheet_idx: usize) -> Result<ExportSheet> {
        let mut engine = Engine::new(view);
        let payload = PayloadBuilder::build(view, &mut engine, 1)?;
        let title_style = self.styles.index(&Look {
            emphasis: EMPHASIS_TITLE,
            ..Default::default()
        });
        let name = sheet_name(title, &mut self.names);
        let mut rows = vec![vec![Some(text_cell(
            Some(&payload.title),
            0,
            title_style,
            None,
        ))]];

        if !payload.subtitle.is_empty() {
            let muted = self.styles.index(&Look {
                ink: Ink::Muted,
                ..Default::default()
            });
            rows.push(vec![Some(text_cell(
                Some(&payload.subtitle),
                0,
                muted,
                None,
            ))]);
        }
        rows.push(Vec::new());

        let column_roles: Vec<Look> = payload
            .columns
            .iter()
            .map(|c| role(&c.style, true))
            .collect();
        let header_labels: Vec<(String, Look, Option<String>)> = payload
            .columns
            .iter()
            .enumerate()
            .map(|(idx, col)| {
                (
                    col.label.clone(),
                    column_roles[idx].clone(),
                    comment_text(
                        source_text(col.source.as_ref()).as_deref(),
                        col.note.as_deref(),
                    ),
                )
            })
            .collect();
        rows.push(self.header(None, &header_labels));
        let frozen_rows = rows.len();

        for row in &payload.rows {
            if row.kind == "spacer" {
                rows.push(Vec::new());
                continue;
            }
            let row_role = if row.kind == "header" {
                Look {
                    emphasis: EMPHASIS_BOLD,
                    ink: Ink::Muted,
                    ..Default::default()
                }
            } else {
                role(&row.style, false)
            };
            let row_source = source_text(row.source.as_ref());
            let label_style = self.styles.index(&Look {
                indent: row.indent,
                ..row_role.clone()
            });
            let mut cells = vec![Some(text_cell(
                Some(&row.label),
                row.label.chars().count() + 2 * (row.indent.max(0) as usize),
                label_style,
                comment_text(row_source.as_deref(), row.note.as_deref()),
            ))];

            let row_idx = rows.len();
            for (index, cell) in row.cells.iter().enumerate() {
                let resolved =
                    engine.cell_at_coord(&CellCoordinate::new(&cell.line, &cell.column))?;
                let cell_source = source_text(cell.source.as_ref());
                let col_source = source_text(payload.columns[index].source.as_ref());
                let shared = cell_source == row_source || cell_source == col_source;
                let placed = self.place(
                    &name,
                    sheet_idx,
                    row_idx,
                    cells.len(),
                    view,
                    &resolved,
                    cell.contra,
                    row_role.with(&column_roles[index]),
                    comment_text(
                        if shared { None } else { cell_source.as_deref() },
                        resolved.note.as_deref(),
                    ),
                )?;
                cells.push(Some(placed));
            }
            rows.push(cells);
        }

        Ok(ExportSheet {
            name,
            rows,
            frozen_rows,
        })
    }

    fn supporting(&mut self, sheet_idx: usize) -> Result<Option<ExportSheet>> {
        if self.views.is_empty() || self.formulas.is_empty() {
            return Ok(None);
        }
        let first_view = as_view(self.book, self.views[0]);
        let mut engine = Engine::new(&first_view);
        let mut seen: HashSet<CellCoordinate> = self.addresses.keys().cloned().collect();
        let mut needed: Vec<(CellCoordinate, Option<ResolvedCell>)> = Vec::new();
        let mut pending: VecDeque<CellCoordinate> = VecDeque::new();
        for f in &self.formulas {
            let expr = f.cell.expression.as_ref().unwrap();
            let scope = f.cell.scope.as_deref().unwrap();
            for coord in ExcelFormula::reads(self.book, expr, &f.cell.column, scope, &f.cell.line)?
            {
                pending.push_back(coord);
            }
        }

        while let Some(coord) = pending.pop_front() {
            if !seen.insert(coord.clone()) {
                continue;
            }
            let cell = safe_resolve(&mut engine, &coord)?;
            if let Some(c) = &cell
                && c.value.is_some()
                && let Some(expr) = &c.expression
            {
                let scope = c.scope.as_deref().unwrap();
                for read in ExcelFormula::reads(self.book, expr, &c.column, scope, &c.line)? {
                    pending.push_back(read);
                }
            }
            needed.push((coord, cell));
        }

        if needed.is_empty() {
            return Ok(None);
        }

        let name = sheet_name("Supporting", &mut self.names);
        let mut rows = vec![
            vec![Some(text_cell(Some("Supporting"), 0, 0, None))],
            vec![Some(text_cell(
                Some("Lines the views read but do not show"),
                0,
                0,
                None,
            ))],
        ];

        let mut blocks: IndexMap<String, Vec<(CellCoordinate, Option<ResolvedCell>)>> =
            IndexMap::new();
        for item in needed {
            let scope = self.book.scope_of(&item.0.line).unwrap_or("").to_string();
            blocks.entry(scope).or_default().push(item);
        }

        for (scope, block_items) in blocks {
            let periods = self.book.periods_for(&scope);
            let mut columns: Vec<String> = Vec::new();
            let mut col_seen = HashSet::new();
            for (coord, _) in &block_items {
                if col_seen.insert(coord.column.clone()) {
                    columns.push(coord.column.clone());
                }
            }
            columns.sort_by_key(|col| periods.iter().position(|p| p == col).unwrap_or(usize::MAX));

            let preferred_data = self
                .views
                .iter()
                .find(|v| v.scope == scope)
                .copied()
                .unwrap_or(self.views[0]);
            let preferred_view = as_view(self.book, preferred_data);

            rows.push(Vec::new());
            let col_labels: Vec<(String, Look, Option<String>)> = columns
                .iter()
                .map(|c| (self.column_title(c), Look::default(), None))
                .collect();
            let block_title = self.block_title(&scope);
            rows.push(self.header(Some(&block_title), &col_labels));

            let mut line_groups: IndexMap<String, Vec<(CellCoordinate, Option<ResolvedCell>)>> =
                IndexMap::new();
            for item in block_items {
                line_groups
                    .entry(item.0.line.clone())
                    .or_default()
                    .push(item);
            }

            for (line_name, line_items) in line_groups {
                let label = preferred_view.label_of(&line_name);
                let row_idx = rows.len();
                let mut cells = vec![Some(text_cell(
                    Some(&label),
                    label.chars().count(),
                    0,
                    None,
                ))];
                cells.resize(1 + columns.len(), None);
                for (coord, cell_opt) in line_items {
                    let col_idx = columns.iter().position(|c| c == &coord.column).unwrap() + 1;
                    if let Some(cell) = cell_opt {
                        let fmt_data = self.formatting(preferred_data, cell.units.as_deref());
                        let fmt_view = as_view(self.book, fmt_data);
                        let placed = self.place(
                            &name,
                            sheet_idx,
                            row_idx,
                            col_idx,
                            &fmt_view,
                            &cell,
                            false,
                            Look::default(),
                            None,
                        )?;
                        cells[col_idx] = Some(placed);
                    }
                }
                rows.push(cells);
            }
        }

        Ok(Some(ExportSheet {
            name,
            rows,
            frozen_rows: 0,
        }))
    }

    fn write_formulas(&mut self, sheets: &mut [ExportSheet]) -> Result<()> {
        let writer = ExcelFormula::new(self.book, &self.addresses);
        for pending in &self.formulas {
            let sheet_name = sheets[pending.sheet_idx].name.clone();
            let expr = pending.cell.expression.as_ref().unwrap();
            let scope = pending.cell.scope.as_deref().unwrap();
            let text = writer.write(
                expr,
                &pending.cell.column,
                scope,
                &pending.cell.line,
                &sheet_name,
                pending.negated,
            )?;
            let cell = sheets[pending.sheet_idx].rows[pending.row][pending.column]
                .as_mut()
                .expect("pending formula targets a placed cell");
            cell.formula = Some(text.text);
            let ink = ink_of(pending.look.ink, text.linked);
            cell.style = self.styles.index(&Look {
                ink,
                ..pending.look.clone()
            });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        sheet_name: &str,
        sheet_idx: usize,
        row: usize,
        column: usize,
        view: &View<'_>,
        cell: &ResolvedCell,
        contra: bool,
        role: Look,
        comment: Option<String>,
    ) -> Result<ExportCell> {
        let coordinate = CellCoordinate::new(&cell.line, &cell.column);
        self.addresses
            .entry(coordinate)
            .or_default()
            .push(ExcelAddress {
                sheet: sheet_name.to_string(),
                row,
                column,
                negated: contra,
            });

        if let Some(text) = &cell.text {
            let style = self.styles.index(&Look {
                ink: Ink::Hardcode,
                right: true,
                ..role
            });
            return Ok(text_cell(Some(text), text.chars().count(), style, comment));
        }

        let Some(value) = cell.value else {
            let unresolved = view.formatter.unresolved();
            let style = self.styles.index(&role);
            return Ok(text_cell(
                if unresolved.is_empty() {
                    None
                } else {
                    Some(unresolved)
                },
                unresolved.chars().count(),
                style,
                comment,
            ));
        };

        let spec = view.formatter.spec(cell.units.as_deref())?;
        let format = excel_number_format(spec, zero_display(view, cell))?;
        let look = Look {
            number_format: Some(format),
            ink: if cell.expression.is_none() {
                Ink::Hardcode
            } else {
                role.ink
            },
            ..role
        };
        let style = self.styles.index(&look);
        if cell.expression.is_some() {
            self.formulas.push(PendingFormula {
                sheet_idx,
                row,
                column,
                cell: cell.clone(),
                negated: contra,
                look,
            });
        }
        // Negating a zero would write -0, which Excel shows in the negative section.
        let shown_value = if contra && value != 0.0 {
            -value
        } else {
            value
        };
        let width = PayloadBuilder::display(view, cell, contra)?.chars().count();
        Ok(ExportCell {
            text: None,
            number: Some(shown_value),
            style,
            width,
            formula: None,
            comment,
        })
    }

    fn header(
        &mut self,
        title: Option<&str>,
        labels: &[(String, Look, Option<String>)],
    ) -> Vec<Option<ExportCell>> {
        let look = Look {
            emphasis: EMPHASIS_BOLD,
            rules: RULES_BOTTOM,
            ..Default::default()
        };
        let title_style = self.styles.index(&look);
        let mut header = vec![Some(text_cell(
            title,
            title.map(|t| t.chars().count()).unwrap_or(0),
            title_style,
            None,
        ))];
        // Text aligns left by default, so column labels would sit away from the figures below them.
        for (label, col_role, comment) in labels {
            let style = self.styles.index(&Look {
                right: true,
                ..look.with(col_role)
            });
            header.push(Some(text_cell(
                Some(label),
                label.chars().count(),
                style,
                comment.clone(),
            )));
        }
        header
    }

    fn block_title(&self, scope: &str) -> String {
        if let Some(id) = self.book.view_ids_by_scope.get(scope) {
            let title = &self.book.presentations[id].title;
            if !title.is_empty() {
                return title.clone();
            }
        }
        if !scope.is_empty() {
            scope.to_string()
        } else {
            self.book.structure.definition.file.name.clone()
        }
    }

    fn column_title(&self, column: &str) -> String {
        if let Some(formula) = self.book.column_formulas.get(column)
            && !formula.label.is_empty()
        {
            return formula.label.clone();
        }
        column.to_string()
    }

    fn formatting(&self, preferred: &'a ViewData, units: Option<&str>) -> &'a ViewData {
        if preferred.formatter.defines(units) {
            return preferred;
        }
        self.views
            .iter()
            .copied()
            .find(|v| v.formatter.defines(units))
            .unwrap_or(preferred)
    }
}

fn ink_of(role: Ink, linked: bool) -> Ink {
    if linked {
        Ink::Link
    } else if role == Ink::Muted {
        Ink::Muted
    } else {
        Ink::Formula
    }
}

fn safe_resolve(
    engine: &mut Engine<'_, '_>,
    coord: &CellCoordinate,
) -> Result<Option<ResolvedCell>> {
    match engine.cell_at_coord(coord) {
        Ok(cell) => Ok(Some(cell)),
        Err(
            crate::error::Error::InvalidData(_)
            | crate::error::Error::CircularRef(_)
            | crate::error::Error::Format(_),
        ) => Ok(None),
        Err(other) => Err(other),
    }
}

struct StyleTable {
    number_formats: IndexMap<String, u32>,
    fonts: Vec<(u8, Ink)>,
    borders: Vec<u8>,
    cell_formats: Vec<(u32, i32, bool, usize, usize)>,
}

impl StyleTable {
    fn new() -> Self {
        Self {
            number_formats: IndexMap::new(),
            fonts: vec![(EMPHASIS_NONE, Ink::Default)],
            borders: vec![RULES_NONE],
            cell_formats: vec![(0, 0, false, 0, 0)],
        }
    }

    fn index(&mut self, look: &Look) -> u32 {
        let format_id = match &look.number_format {
            None => 0,
            Some(fmt) => {
                if let Some(&existing) = self.number_formats.get(fmt) {
                    existing
                } else {
                    let id = FIRST_CUSTOM_FORMAT + (self.number_formats.len() as u32);
                    self.number_formats.insert(fmt.clone(), id);
                    id
                }
            }
        };
        let font_idx = register(&mut self.fonts, (look.emphasis, look.ink));
        let border_idx = register(&mut self.borders, look.rules);
        register(
            &mut self.cell_formats,
            (format_id, look.indent, look.right, font_idx, border_idx),
        ) as u32
    }
}

fn register<T: PartialEq>(table: &mut Vec<T>, entry: T) -> usize {
    if let Some(pos) = table.iter().position(|e| e == &entry) {
        pos
    } else {
        table.push(entry);
        table.len() - 1
    }
}

const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL_DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_REL_PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

fn write_package(sheets: &[ExportSheet], styles: &StyleTable) -> Result<Vec<u8>> {
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut sheet_has_comments = Vec::with_capacity(sheets.len());
    let mut shape_blocks = 0usize;

    for (idx, sheet) in sheets.iter().enumerate() {
        let sheet_num = idx + 1;
        let notes = collect_notes(sheet);
        let has_notes = !notes.is_empty();
        sheet_has_comments.push(has_notes);

        let ws_xml = render_worksheet(sheet, has_notes)?;
        zip.start_file(format!("xl/worksheets/sheet{sheet_num}.xml"), options)
            .map_err(zip_err)?;
        zip.write_all(&ws_xml)?;

        if has_notes {
            let comments_xml = render_comments(sheet, &notes)?;
            zip.start_file(format!("xl/comments{sheet_num}.xml"), options)
                .map_err(zip_err)?;
            zip.write_all(&comments_xml)?;

            let vml_bytes = render_vml(&notes, &mut shape_blocks);
            zip.start_file(format!("xl/drawings/vmlDrawing{sheet_num}.vml"), options)
                .map_err(zip_err)?;
            zip.write_all(&vml_bytes)?;

            let sheet_rels = render_sheet_rels(sheet_num)?;
            zip.start_file(
                format!("xl/worksheets/_rels/sheet{sheet_num}.xml.rels"),
                options,
            )
            .map_err(zip_err)?;
            zip.write_all(&sheet_rels)?;
        }
    }

    zip.start_file("xl/styles.xml", options).map_err(zip_err)?;
    zip.write_all(&render_styles(styles)?)?;

    zip.start_file("xl/workbook.xml", options)
        .map_err(zip_err)?;
    zip.write_all(&render_workbook(sheets)?)?;

    zip.start_file("xl/_rels/workbook.xml.rels", options)
        .map_err(zip_err)?;
    zip.write_all(&render_workbook_rels(sheets.len())?)?;

    zip.start_file("_rels/.rels", options).map_err(zip_err)?;
    zip.write_all(&render_root_rels()?)?;

    zip.start_file("[Content_Types].xml", options)
        .map_err(zip_err)?;
    zip.write_all(&render_content_types(&sheet_has_comments)?)?;

    let finished = zip.finish().map_err(zip_err)?;
    Ok(finished.into_inner())
}

fn zip_err(err: zip::result::ZipError) -> crate::error::Error {
    crate::error::Error::Io(std::io::Error::other(err.to_string()))
}

fn xml_err(err: std::io::Error) -> crate::error::Error {
    crate::error::Error::Io(err)
}

fn new_xml_writer() -> XmlWriter<Cursor<Vec<u8>>> {
    XmlWriter::new(Cursor::new(Vec::new()))
}

fn write_decl(w: &mut XmlWriter<Cursor<Vec<u8>>>) -> Result<()> {
    w.write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))
        .map_err(xml_err)
}

fn finish_xml(w: XmlWriter<Cursor<Vec<u8>>>) -> Vec<u8> {
    w.into_inner().into_inner()
}

fn render_content_types(sheet_has_comments: &[bool]) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("Types");
    root.push_attribute(("xmlns", NS_CONTENT_TYPES));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    for (ext, ct) in [
        (
            "xml",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml",
        ),
        (
            "vml",
            "application/vnd.openxmlformats-officedocument.vmlDrawing",
        ),
        (
            "rels",
            "application/vnd.openxmlformats-package.relationships+xml",
        ),
    ] {
        let mut d = BytesStart::new("Default");
        d.push_attribute(("Extension", ext));
        d.push_attribute(("ContentType", ct));
        w.write_event(Event::Empty(d)).map_err(xml_err)?;
    }

    let mut styles_ov = BytesStart::new("Override");
    styles_ov.push_attribute(("PartName", "/xl/styles.xml"));
    styles_ov.push_attribute((
        "ContentType",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
    ));
    w.write_event(Event::Empty(styles_ov)).map_err(xml_err)?;

    for (idx, &has_comments) in sheet_has_comments.iter().enumerate() {
        let n = idx + 1;
        let mut ws_ov = BytesStart::new("Override");
        ws_ov.push_attribute(("PartName", format!("/xl/worksheets/sheet{n}.xml").as_str()));
        ws_ov.push_attribute((
            "ContentType",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
        ));
        w.write_event(Event::Empty(ws_ov)).map_err(xml_err)?;

        if has_comments {
            let mut cm_ov = BytesStart::new("Override");
            cm_ov.push_attribute(("PartName", format!("/xl/comments{n}.xml").as_str()));
            cm_ov.push_attribute((
                "ContentType",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml",
            ));
            w.write_event(Event::Empty(cm_ov)).map_err(xml_err)?;
        }
    }

    w.write_event(Event::End(BytesEnd::new("Types")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn render_root_rels() -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("Relationships");
    root.push_attribute(("xmlns", NS_REL_PKG));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    let mut rel = BytesStart::new("Relationship");
    rel.push_attribute((
        "Type",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    ));
    rel.push_attribute(("Target", "/xl/workbook.xml"));
    rel.push_attribute(("Id", "rId1"));
    w.write_event(Event::Empty(rel)).map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("Relationships")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn render_workbook(sheets: &[ExportSheet]) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("workbook");
    root.push_attribute(("xmlns", NS_MAIN));
    root.push_attribute(("xmlns:r", NS_REL_DOC));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    w.write_event(Event::Start(BytesStart::new("sheets")))
        .map_err(xml_err)?;
    for (idx, sheet) in sheets.iter().enumerate() {
        let sheet_id = (idx + 1).to_string();
        let rel_id = format!("rId{}", idx + 2);
        let mut s = BytesStart::new("sheet");
        s.push_attribute(("name", sheet.name.as_str()));
        s.push_attribute(("sheetId", sheet_id.as_str()));
        s.push_attribute(("r:id", rel_id.as_str()));
        w.write_event(Event::Empty(s)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("sheets")))
        .map_err(xml_err)?;

    let mut calc = BytesStart::new("calcPr");
    calc.push_attribute(("fullCalcOnLoad", "1"));
    w.write_event(Event::Empty(calc)).map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("workbook")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn render_workbook_rels(sheet_count: usize) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("Relationships");
    root.push_attribute(("xmlns", NS_REL_PKG));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    let mut styles_rel = BytesStart::new("Relationship");
    styles_rel.push_attribute((
        "Type",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
    ));
    styles_rel.push_attribute(("Target", "/xl/styles.xml"));
    styles_rel.push_attribute(("Id", "rId1"));
    w.write_event(Event::Empty(styles_rel)).map_err(xml_err)?;

    for idx in 0..sheet_count {
        let n = idx + 1;
        let rid = format!("rId{}", idx + 2);
        let target = format!("/xl/worksheets/sheet{n}.xml");
        let mut ws_rel = BytesStart::new("Relationship");
        ws_rel.push_attribute((
            "Type",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
        ));
        ws_rel.push_attribute(("Target", target.as_str()));
        ws_rel.push_attribute(("Id", rid.as_str()));
        w.write_event(Event::Empty(ws_rel)).map_err(xml_err)?;
    }

    w.write_event(Event::End(BytesEnd::new("Relationships")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn render_sheet_rels(sheet_num: usize) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("Relationships");
    root.push_attribute(("xmlns", NS_REL_PKG));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    let comments_target = format!("/xl/comments{sheet_num}.xml");
    let mut c_rel = BytesStart::new("Relationship");
    c_rel.push_attribute((
        "Type",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
    ));
    c_rel.push_attribute(("Target", comments_target.as_str()));
    c_rel.push_attribute(("Id", "rId1"));
    w.write_event(Event::Empty(c_rel)).map_err(xml_err)?;

    let vml_target = format!("/xl/drawings/vmlDrawing{sheet_num}.vml");
    let mut v_rel = BytesStart::new("Relationship");
    v_rel.push_attribute((
        "Type",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing",
    ));
    v_rel.push_attribute(("Target", vml_target.as_str()));
    v_rel.push_attribute(("Id", "rId2"));
    w.write_event(Event::Empty(v_rel)).map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("Relationships")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn render_styles(styles: &StyleTable) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("styleSheet");
    root.push_attribute(("xmlns", NS_MAIN));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    if !styles.number_formats.is_empty() {
        let mut nf_el = BytesStart::new("numFmts");
        let count_s = styles.number_formats.len().to_string();
        nf_el.push_attribute(("count", count_s.as_str()));
        w.write_event(Event::Start(nf_el)).map_err(xml_err)?;
        for (code, id) in &styles.number_formats {
            let mut item = BytesStart::new("numFmt");
            let id_s = id.to_string();
            item.push_attribute(("numFmtId", id_s.as_str()));
            item.push_attribute(("formatCode", code.as_str()));
            w.write_event(Event::Empty(item)).map_err(xml_err)?;
        }
        w.write_event(Event::End(BytesEnd::new("numFmts")))
            .map_err(xml_err)?;
    }

    let mut fonts_el = BytesStart::new("fonts");
    let fonts_count = styles.fonts.len().to_string();
    fonts_el.push_attribute(("count", fonts_count.as_str()));
    w.write_event(Event::Start(fonts_el)).map_err(xml_err)?;
    for &(emphasis, ink) in &styles.fonts {
        w.write_event(Event::Start(BytesStart::new("font")))
            .map_err(xml_err)?;
        if (emphasis & EMPHASIS_BOLD) != 0 || (emphasis & EMPHASIS_TITLE) != 0 {
            w.write_event(Event::Empty(BytesStart::new("b")))
                .map_err(xml_err)?;
        }
        if (emphasis & EMPHASIS_ITALIC) != 0 {
            w.write_event(Event::Empty(BytesStart::new("i")))
                .map_err(xml_err)?;
        }
        let mut sz = BytesStart::new("sz");
        sz.push_attribute((
            "val",
            if (emphasis & EMPHASIS_TITLE) != 0 {
                "14"
            } else {
                "11"
            },
        ));
        w.write_event(Event::Empty(sz)).map_err(xml_err)?;

        let color = match ink {
            Ink::Muted => Some("FF616161"),
            Ink::Hardcode => Some("FF0000FF"),
            Ink::Formula => Some("FF000000"),
            Ink::Link => Some("FF006600"),
            Ink::Default => None,
        };
        if let Some(rgb) = color {
            let mut c = BytesStart::new("color");
            c.push_attribute(("rgb", rgb));
            w.write_event(Event::Empty(c)).map_err(xml_err)?;
        }

        let mut name = BytesStart::new("name");
        name.push_attribute(("val", "Arial"));
        w.write_event(Event::Empty(name)).map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("font")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fonts")))
        .map_err(xml_err)?;

    let mut fills_el = BytesStart::new("fills");
    fills_el.push_attribute(("count", "2"));
    w.write_event(Event::Start(fills_el)).map_err(xml_err)?;
    for pattern in ["none", "gray125"] {
        w.write_event(Event::Start(BytesStart::new("fill")))
            .map_err(xml_err)?;
        let mut pf = BytesStart::new("patternFill");
        pf.push_attribute(("patternType", pattern));
        w.write_event(Event::Empty(pf)).map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("fill")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("fills")))
        .map_err(xml_err)?;

    let mut borders_el = BytesStart::new("borders");
    let borders_count = styles.borders.len().to_string();
    borders_el.push_attribute(("count", borders_count.as_str()));
    w.write_event(Event::Start(borders_el)).map_err(xml_err)?;
    for &rules in &styles.borders {
        w.write_event(Event::Start(BytesStart::new("border")))
            .map_err(xml_err)?;
        let bottom = if (rules & RULES_DOUBLE_BOTTOM) != 0 {
            Some("double")
        } else if (rules & RULES_BOTTOM) != 0 {
            Some("thin")
        } else {
            None
        };
        write_border_side(
            &mut w,
            "left",
            if (rules & RULES_LEFT) != 0 {
                Some("thin")
            } else {
                None
            },
        )?;
        write_border_side(
            &mut w,
            "right",
            if (rules & RULES_RIGHT) != 0 {
                Some("thin")
            } else {
                None
            },
        )?;
        write_border_side(
            &mut w,
            "top",
            if (rules & RULES_TOP) != 0 {
                Some("thin")
            } else {
                None
            },
        )?;
        write_border_side(&mut w, "bottom", bottom)?;
        w.write_event(Event::Empty(BytesStart::new("diagonal")))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("border")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("borders")))
        .map_err(xml_err)?;

    let mut csxfs = BytesStart::new("cellStyleXfs");
    csxfs.push_attribute(("count", "1"));
    w.write_event(Event::Start(csxfs)).map_err(xml_err)?;
    let mut base_xf = BytesStart::new("xf");
    base_xf.push_attribute(("numFmtId", "0"));
    base_xf.push_attribute(("fontId", "0"));
    base_xf.push_attribute(("fillId", "0"));
    base_xf.push_attribute(("borderId", "0"));
    w.write_event(Event::Empty(base_xf)).map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("cellStyleXfs")))
        .map_err(xml_err)?;

    let mut cxfs = BytesStart::new("cellXfs");
    let cxfs_count = styles.cell_formats.len().to_string();
    cxfs.push_attribute(("count", cxfs_count.as_str()));
    w.write_event(Event::Start(cxfs)).map_err(xml_err)?;
    for &(num_fmt, indent, right, font_id, border_id) in &styles.cell_formats {
        let mut xf = BytesStart::new("xf");
        let nf_s = num_fmt.to_string();
        let f_s = font_id.to_string();
        let b_s = border_id.to_string();
        xf.push_attribute(("numFmtId", nf_s.as_str()));
        xf.push_attribute(("fontId", f_s.as_str()));
        xf.push_attribute(("fillId", "0"));
        xf.push_attribute(("borderId", b_s.as_str()));
        xf.push_attribute(("xfId", "0"));
        xf.push_attribute(("applyNumberFormat", if num_fmt != 0 { "1" } else { "0" }));
        xf.push_attribute(("applyFont", if font_id != 0 { "1" } else { "0" }));
        xf.push_attribute(("applyBorder", if border_id != 0 { "1" } else { "0" }));

        if indent > 0 || right {
            xf.push_attribute(("applyAlignment", "1"));
            w.write_event(Event::Start(xf)).map_err(xml_err)?;
            let mut align = BytesStart::new("alignment");
            let ind_s = indent.to_string();
            if right {
                align.push_attribute(("horizontal", "right"));
            }
            if indent > 0 {
                align.push_attribute(("indent", ind_s.as_str()));
            }
            w.write_event(Event::Empty(align)).map_err(xml_err)?;
            w.write_event(Event::End(BytesEnd::new("xf")))
                .map_err(xml_err)?;
        } else {
            w.write_event(Event::Empty(xf)).map_err(xml_err)?;
        }
    }
    w.write_event(Event::End(BytesEnd::new("cellXfs")))
        .map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("styleSheet")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn write_border_side(
    w: &mut XmlWriter<Cursor<Vec<u8>>>,
    tag: &str,
    style: Option<&str>,
) -> Result<()> {
    match style {
        None => w
            .write_event(Event::Empty(BytesStart::new(tag)))
            .map_err(xml_err),
        Some(s) => {
            let mut side = BytesStart::new(tag);
            side.push_attribute(("style", s));
            w.write_event(Event::Start(side)).map_err(xml_err)?;
            let mut color = BytesStart::new("color");
            color.push_attribute(("auto", "1"));
            w.write_event(Event::Empty(color)).map_err(xml_err)?;
            w.write_event(Event::End(BytesEnd::new(tag)))
                .map_err(xml_err)
        }
    }
}

fn render_worksheet(sheet: &ExportSheet, has_notes: bool) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("worksheet");
    root.push_attribute(("xmlns", NS_MAIN));
    root.push_attribute(("xmlns:r", NS_REL_DOC));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    // SheetViews
    w.write_event(Event::Start(BytesStart::new("sheetViews")))
        .map_err(xml_err)?;
    let mut sv = BytesStart::new("sheetView");
    sv.push_attribute(("showGridLines", "0"));
    sv.push_attribute(("workbookViewId", "0"));
    w.write_event(Event::Start(sv)).map_err(xml_err)?;

    let active_pane = if sheet.frozen_rows > 0 {
        "bottomRight"
    } else {
        "topRight"
    };
    let top_left = ExcelAddress {
        sheet: sheet.name.clone(),
        row: sheet.frozen_rows,
        column: 1,
        negated: false,
    }
    .cell();
    let mut pane = BytesStart::new("pane");
    pane.push_attribute(("xSplit", "1"));
    let y_split_s = sheet.frozen_rows.to_string();
    if sheet.frozen_rows > 0 {
        pane.push_attribute(("ySplit", y_split_s.as_str()));
    }
    pane.push_attribute(("topLeftCell", top_left.as_str()));
    pane.push_attribute(("activePane", active_pane));
    pane.push_attribute(("state", "frozen"));
    w.write_event(Event::Empty(pane)).map_err(xml_err)?;

    let mut selection = BytesStart::new("selection");
    selection.push_attribute(("pane", active_pane));
    selection.push_attribute(("activeCell", top_left.as_str()));
    selection.push_attribute(("sqref", top_left.as_str()));
    w.write_event(Event::Empty(selection)).map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("sheetView")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("sheetViews")))
        .map_err(xml_err)?;

    // Columns
    let col_count = sheet.rows.iter().map(Vec::len).max().unwrap_or(0);
    w.write_event(Event::Start(BytesStart::new("cols")))
        .map_err(xml_err)?;
    for col_idx in 0..col_count {
        let widest = sheet
            .rows
            .iter()
            .filter_map(|row| row.get(col_idx).and_then(|c| c.as_ref()).map(|c| c.width))
            .max()
            .unwrap_or(0);
        let width = (widest + 2).clamp(10, 60);
        let idx_s = (col_idx + 1).to_string();
        let w_s = width.to_string();
        let mut col = BytesStart::new("col");
        col.push_attribute(("min", idx_s.as_str()));
        col.push_attribute(("max", idx_s.as_str()));
        col.push_attribute(("width", w_s.as_str()));
        col.push_attribute(("customWidth", "1"));
        w.write_event(Event::Empty(col)).map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("cols")))
        .map_err(xml_err)?;

    // SheetData
    w.write_event(Event::Start(BytesStart::new("sheetData")))
        .map_err(xml_err)?;
    for (row_idx, row) in sheet.rows.iter().enumerate() {
        let row_num = (row_idx + 1).to_string();
        let mut r_el = BytesStart::new("row");
        r_el.push_attribute(("r", row_num.as_str()));
        if row.iter().all(Option::is_none) {
            w.write_event(Event::Empty(r_el)).map_err(xml_err)?;
            continue;
        }
        w.write_event(Event::Start(r_el)).map_err(xml_err)?;
        for (col_idx, cell_opt) in row.iter().enumerate() {
            let Some(cell) = cell_opt else {
                continue;
            };
            let cell_ref = ExcelAddress {
                sheet: sheet.name.clone(),
                row: row_idx,
                column: col_idx,
                negated: false,
            }
            .cell();
            let mut c_el = BytesStart::new("c");
            c_el.push_attribute(("r", cell_ref.as_str()));
            let style_s = cell.style.to_string();
            if cell.style != 0 {
                c_el.push_attribute(("s", style_s.as_str()));
            }
            if cell.text.is_none() && cell.number.is_none() {
                w.write_event(Event::Empty(c_el)).map_err(xml_err)?;
                continue;
            }
            if let Some(num) = cell.number {
                w.write_event(Event::Start(c_el)).map_err(xml_err)?;
                if let Some(formula) = &cell.formula {
                    w.write_event(Event::Start(BytesStart::new("f")))
                        .map_err(xml_err)?;
                    w.write_event(Event::Text(BytesText::new(formula)))
                        .map_err(xml_err)?;
                    w.write_event(Event::End(BytesEnd::new("f")))
                        .map_err(xml_err)?;
                }
                w.write_event(Event::Start(BytesStart::new("v")))
                    .map_err(xml_err)?;
                w.write_event(Event::Text(BytesText::new(&format_exact(num))))
                    .map_err(xml_err)?;
                w.write_event(Event::End(BytesEnd::new("v")))
                    .map_err(xml_err)?;
                w.write_event(Event::End(BytesEnd::new("c")))
                    .map_err(xml_err)?;
            } else {
                let text = cell.text.as_deref().unwrap();
                c_el.push_attribute(("t", "inlineStr"));
                w.write_event(Event::Start(c_el)).map_err(xml_err)?;
                w.write_event(Event::Start(BytesStart::new("is")))
                    .map_err(xml_err)?;
                let mut t_el = BytesStart::new("t");
                t_el.push_attribute(("xml:space", "preserve"));
                w.write_event(Event::Start(t_el)).map_err(xml_err)?;
                w.write_event(Event::Text(BytesText::new(text)))
                    .map_err(xml_err)?;
                w.write_event(Event::End(BytesEnd::new("t")))
                    .map_err(xml_err)?;
                w.write_event(Event::End(BytesEnd::new("is")))
                    .map_err(xml_err)?;
                w.write_event(Event::End(BytesEnd::new("c")))
                    .map_err(xml_err)?;
            }
        }
        w.write_event(Event::End(BytesEnd::new("row")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("sheetData")))
        .map_err(xml_err)?;

    if has_notes {
        let mut legacy = BytesStart::new("legacyDrawing");
        legacy.push_attribute(("r:id", "rId2"));
        w.write_event(Event::Empty(legacy)).map_err(xml_err)?;
    }

    w.write_event(Event::End(BytesEnd::new("worksheet")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn collect_notes(sheet: &ExportSheet) -> Vec<(usize, usize, String)> {
    let mut notes = Vec::new();
    for (row_idx, row) in sheet.rows.iter().enumerate() {
        for (col_idx, cell_opt) in row.iter().enumerate() {
            if let Some(cell) = cell_opt
                && let Some(comment) = &cell.comment
            {
                notes.push((row_idx, col_idx, comment.clone()));
            }
        }
    }
    notes
}

fn render_comments(sheet: &ExportSheet, notes: &[(usize, usize, String)]) -> Result<Vec<u8>> {
    let mut w = new_xml_writer();
    write_decl(&mut w)?;
    let mut root = BytesStart::new("comments");
    root.push_attribute(("xmlns", NS_MAIN));
    w.write_event(Event::Start(root)).map_err(xml_err)?;

    w.write_event(Event::Start(BytesStart::new("authors")))
        .map_err(xml_err)?;
    w.write_event(Event::Start(BytesStart::new("author")))
        .map_err(xml_err)?;
    w.write_event(Event::Text(BytesText::new("Libreta")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("author")))
        .map_err(xml_err)?;
    w.write_event(Event::End(BytesEnd::new("authors")))
        .map_err(xml_err)?;

    w.write_event(Event::Start(BytesStart::new("commentList")))
        .map_err(xml_err)?;
    for (row, column, text) in notes {
        let cell_ref = ExcelAddress {
            sheet: sheet.name.clone(),
            row: *row,
            column: *column,
            negated: false,
        }
        .cell();
        let mut cm = BytesStart::new("comment");
        cm.push_attribute(("ref", cell_ref.as_str()));
        cm.push_attribute(("authorId", "0"));
        w.write_event(Event::Start(cm)).map_err(xml_err)?;
        w.write_event(Event::Start(BytesStart::new("text")))
            .map_err(xml_err)?;
        w.write_event(Event::Start(BytesStart::new("r")))
            .map_err(xml_err)?;
        w.write_event(Event::Start(BytesStart::new("rPr")))
            .map_err(xml_err)?;
        let mut sz = BytesStart::new("sz");
        sz.push_attribute(("val", "9"));
        w.write_event(Event::Empty(sz)).map_err(xml_err)?;
        let mut rf = BytesStart::new("rFont");
        rf.push_attribute(("val", "Tahoma"));
        w.write_event(Event::Empty(rf)).map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("rPr")))
            .map_err(xml_err)?;

        let mut t_el = BytesStart::new("t");
        t_el.push_attribute(("xml:space", "preserve"));
        w.write_event(Event::Start(t_el)).map_err(xml_err)?;
        w.write_event(Event::Text(BytesText::new(text)))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("t")))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("r")))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("text")))
            .map_err(xml_err)?;
        w.write_event(Event::End(BytesEnd::new("comment")))
            .map_err(xml_err)?;
    }
    w.write_event(Event::End(BytesEnd::new("commentList")))
        .map_err(xml_err)?;

    w.write_event(Event::End(BytesEnd::new("comments")))
        .map_err(xml_err)?;
    Ok(finish_xml(w))
}

fn render_vml(notes: &[(usize, usize, String)], shape_blocks: &mut usize) -> Vec<u8> {
    let blocks = notes.len() / 1024 + 1;
    let first_shape = (*shape_blocks + 1) * 1024 + 1;
    let idmap_data: String = ((*shape_blocks + 1)..=(*shape_blocks + blocks))
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let mut vml = String::new();
    vml.push_str(
        "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" ",
    );
    vml.push_str("xmlns:x=\"urn:schemas-microsoft-com:office:excel\">");
    vml.push_str("<o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"");
    vml.push_str(&idmap_data);
    vml.push_str("\"/></o:shapelayout>");
    vml.push_str("<v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\" ");
    vml.push_str("path=\"m,l,21600r21600,l21600,xe\"><v:stroke joinstyle=\"miter\"/>");
    vml.push_str("<v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/></v:shapetype>");

    for (index, (row, column, text)) in notes.iter().enumerate() {
        let lines: usize = text
            .split('\n')
            .map(|line| {
                let len = line.chars().count();
                len.div_ceil(NOTE_LINE_LENGTH).max(1)
            })
            .sum();
        vml.push_str(&format!(
            "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t202\" ",
            first_shape + index
        ));
        vml.push_str("style=\"position:absolute;visibility:hidden\" fillcolor=\"#ffffe1\" o:insetmode=\"auto\">");
        vml.push_str(
            "<v:fill color2=\"#ffffe1\"/><v:shadow on=\"t\" color=\"black\" obscured=\"t\"/>",
        );
        vml.push_str(
            "<v:path o:connecttype=\"none\"/><v:textbox style=\"mso-direction-alt:auto\"/>",
        );
        vml.push_str("<x:ClientData ObjectType=\"Note\"><x:MoveWithCells/><x:SizeWithCells/>");
        vml.push_str(&format!(
            "<x:Anchor>{}, 15, {}, 10, {}, 15, {}, 4</x:Anchor>",
            column + 1,
            row,
            column + 4,
            row + lines + 1
        ));
        vml.push_str(&format!(
            "<x:AutoFill>False</x:AutoFill><x:Row>{row}</x:Row><x:Column>{column}</x:Column></x:ClientData>"
        ));
        vml.push_str("</v:shape>");
    }
    vml.push_str("</xml>");
    *shape_blocks += blocks;
    vml.into_bytes()
}
