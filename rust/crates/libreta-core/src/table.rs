use crate::error::{Error, Result};
use crate::model::CellCoordinate;
use crate::structure::BookStructure;
use crate::view::View;

#[derive(Clone, Debug, Default)]
pub struct TableEntry {
    pub kind: String,
    pub name: String,
    pub label: String,
    pub style: String,
    pub indent: i32,
    pub sign: Option<String>,
    pub note: Option<String>,
    pub column: Option<String>,
}

pub struct ResolvedTable {
    primary: Vec<TableEntry>,
    secondary: Vec<TableEntry>,
    coordinates: Vec<Vec<Option<CellCoordinate>>>,
    pub transposed: bool,
}

impl ResolvedTable {
    pub fn rows(&self) -> &[TableEntry] {
        if self.transposed {
            &self.secondary
        } else {
            &self.primary
        }
    }

    pub fn columns(&self) -> &[TableEntry] {
        if self.transposed {
            &self.primary
        } else {
            &self.secondary
        }
    }

    pub fn coordinate(&self, row: usize, column: usize) -> Option<&CellCoordinate> {
        if self.transposed {
            self.coordinates[column][row].as_ref()
        } else {
            self.coordinates[row][column].as_ref()
        }
    }

    pub fn line_entry(&self, row: usize, column: usize) -> &TableEntry {
        let row_entry = &self.rows()[row];
        if row_entry.kind == "line" {
            row_entry
        } else {
            &self.columns()[column]
        }
    }

    pub fn coordinates(&self) -> impl Iterator<Item = CellCoordinate> + '_ {
        self.coordinates
            .iter()
            .flat_map(|row| row.iter())
            .filter_map(|opt| opt.clone())
    }

    pub fn build(view: &View<'_>) -> Result<Self> {
        let presentation = &view.presentation;
        let comparison = presentation.rows.iter().any(|r| r.book.is_some());
        let primary = if comparison {
            books(view)?
        } else {
            lines(view)
        };
        let secondary = if comparison {
            metrics(view, &primary)?
        } else {
            source_columns(view)?
        };

        if presentation.transpose
            && primary
                .iter()
                .any(|e| e.kind == "header" || e.kind == "spacer")
        {
            return Err(Error::InvalidData(
                "A transposed view cannot use header or spacer rows: neither survives the move to a column."
                    .to_string(),
            ));
        }

        let mut coordinates = vec![vec![None; secondary.len()]; primary.len()];
        for (r_idx, row_entry) in primary.iter().enumerate() {
            for (c_idx, col_entry) in secondary.iter().enumerate() {
                coordinates[r_idx][c_idx] = if comparison {
                    if row_entry.kind == "spacer" {
                        None
                    } else {
                        Some(comparison_coordinate(view, row_entry, col_entry))
                    }
                } else if row_entry.kind == "line" {
                    Some(CellCoordinate::new(&row_entry.name, &col_entry.name))
                } else {
                    None
                };
            }
        }

        Ok(Self {
            primary,
            secondary,
            coordinates,
            transposed: presentation.transpose,
        })
    }
}

fn comparison_coordinate(view: &View<'_>, row: &TableEntry, metric: &TableEntry) -> CellCoordinate {
    let name = BookStructure::normalize(&metric.name);
    let line = if row.kind == "scope" {
        format!("{}.{name}", row.name)
    } else {
        view.book
            .resolve(&name, &row.name)
            .unwrap_or_else(|| BookStructure::qualify(&row.name, &name))
    };
    let column =
        view.book
            .coordinate_column(metric.column.as_deref().unwrap_or(""), &row.name, &line);
    CellCoordinate::new(line, column)
}

fn lines(view: &View<'_>) -> Vec<TableEntry> {
    let mut entries = Vec::new();
    for row in &view.presentation.rows {
        if let Some(space) = &row.space {
            entries.push(TableEntry {
                kind: "spacer".to_string(),
                style: space.clone(),
                ..Default::default()
            });
            continue;
        }
        let Some(row_line) = &row.line else {
            entries.push(TableEntry {
                kind: "header".to_string(),
                label: row.label.clone().unwrap_or_default(),
                ..Default::default()
            });
            continue;
        };
        let name = view.resolve(row_line).unwrap_or_else(|| row_line.clone());
        entries.push(TableEntry {
            kind: "line".to_string(),
            label: row.label.clone().unwrap_or_else(|| view.label_of(&name)),
            name,
            style: row.style.clone().unwrap_or_default(),
            indent: row.indent,
            sign: row.sign.clone(),
            ..Default::default()
        });
    }
    entries
}

fn source_columns(view: &View<'_>) -> Result<Vec<TableEntry>> {
    if let Some(metric) = view.presentation.columns.iter().find(|c| c.line.is_some()) {
        return Err(Error::InvalidData(format!(
            "Column '{}' names a line, which only a view whose rows name books can select.",
            metric.line.as_deref().unwrap_or("")
        )));
    }
    if view.presentation.columns.is_empty() {
        return Ok(view
            .periods()
            .into_iter()
            .map(|col| TableEntry {
                kind: "column".to_string(),
                name: view.resolve_column(&col),
                label: view.column_label(&col),
                ..Default::default()
            })
            .collect());
    }

    let mut entries = Vec::new();
    for col in &view.presentation.columns {
        let Some(source) = &col.source else {
            return Err(Error::InvalidData(
                "A statement column mapping must name its source column.".to_string(),
            ));
        };
        let name = view.resolve_column(source);
        let formula = view.column_formulas().get(&name);
        entries.push(TableEntry {
            kind: "column".to_string(),
            label: col
                .label
                .clone()
                .unwrap_or_else(|| view.column_label(source)),
            name,
            style: col.style.clone().unwrap_or_default(),
            note: col
                .note
                .as_deref()
                .map(|s| s.trim().to_string())
                .or_else(|| formula.and_then(|f| f.note.clone())),
            ..Default::default()
        });
    }
    Ok(entries)
}

fn books(view: &View<'_>) -> Result<Vec<TableEntry>> {
    let mut entries = Vec::new();
    for row in &view.presentation.rows {
        if let Some(space) = &row.space {
            entries.push(TableEntry {
                kind: "spacer".to_string(),
                style: space.clone(),
                ..Default::default()
            });
            continue;
        }
        if let Some(row_scope) = &row.scope {
            let scope = view
                .book
                .resolve_scope(row_scope, &view.scope)
                .ok_or_else(|| {
                    Error::InvalidData(format!("Row references an unknown folder: {row_scope}"))
                })?;
            entries.push(TableEntry {
                kind: "scope".to_string(),
                label: row.label.clone().unwrap_or_else(|| view.label_of(&scope)),
                name: scope,
                style: row.style.clone().unwrap_or_default(),
                indent: row.indent,
                ..Default::default()
            });
            continue;
        }
        let Some(row_book) = &row.book else {
            return Err(Error::InvalidData(
                "A view comparing books lists one book per row: every row must name a book or a folder summarizing them."
                    .to_string(),
            ));
        };
        let def = view
            .book
            .resolve_book(row_book, &view.scope)
            .ok_or_else(|| {
                Error::InvalidData(format!(
                    "Row references an unknown included book: {row_book}"
                ))
            })?;
        entries.push(TableEntry {
            kind: "book".to_string(),
            name: def.namespace.clone(),
            label: row
                .label
                .clone()
                .unwrap_or_else(|| def.file.short_name.clone()),
            style: row.style.clone().unwrap_or_default(),
            indent: row.indent,
            ..Default::default()
        });
    }
    Ok(entries)
}

fn metrics(view: &View<'_>, books: &[TableEntry]) -> Result<Vec<TableEntry>> {
    let mut entries = Vec::new();
    for col in &view.presentation.columns {
        let Some(col_line) = &col.line else {
            return Err(Error::InvalidData(format!(
                "Column '{}' must name a line: a view comparing books selects one metric per column.",
                col.source.as_deref().unwrap_or("")
            )));
        };
        let Some(col_column) = &col.column else {
            return Err(Error::InvalidData(format!(
                "Column '{col_line}' must name a column to read its line at; periods are never inferred."
            )));
        };
        let name = BookStructure::normalize(col_line);
        let label = col
            .label
            .clone()
            .unwrap_or_else(|| metric_label(view, books, &name));
        entries.push(TableEntry {
            kind: "line".to_string(),
            name,
            label,
            style: col.style.clone().unwrap_or_default(),
            sign: col.sign.clone(),
            note: col.note.as_deref().map(|s| s.trim().to_string()),
            column: Some(col_column.clone()),
            ..Default::default()
        });
    }
    Ok(entries)
}

fn metric_label(view: &View<'_>, books: &[TableEntry], name: &str) -> String {
    books
        .iter()
        .filter_map(|b| view.book.resolve(name, &b.name))
        .map(|line| view.label_of(&line))
        .next()
        .unwrap_or_else(|| name.to_string())
}
