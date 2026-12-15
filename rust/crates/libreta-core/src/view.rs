use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use crate::book::Book;
use crate::engine::Engine;
use crate::error::{Error, Result};
use crate::files::full_path;
use crate::formatter::Formatter;
use crate::model::{Check, ColumnFormula, Fact, Formula};
use crate::schema::{ViewColumn, ViewFile, ViewRow};
use indexmap::IndexMap;

pub const LINE_PREFIX: &str = "line:";

pub struct View<'a> {
    pub book: &'a Book,
    pub id: String,
    pub scope: String,
    pub checks: Vec<Check>,
    pub presentation: ViewFile,
    pub formatter: Arc<Formatter>,
}

impl<'a> View<'a> {
    pub fn load(book: &'a Book, folder: &Path) -> Result<Self> {
        let scope = book.scope_for_folder(folder)?;
        let mut check_scope: Option<String> = Some(scope.clone());
        while let Some(cs) = &check_scope {
            if cs.is_empty() || book.checks.iter().any(|c| c.scope == *cs) {
                break;
            }
            let next = match cs.rfind('.') {
                Some(sep) => cs[..sep].to_string(),
                None => String::new(),
            };
            if book.view_ids_by_scope.contains_key(&next) {
                check_scope = None;
            } else {
                check_scope = Some(next);
            }
        }

        let target = full_path(folder)?;
        let id = book
            .view_folders_by_id
            .iter()
            .find(|(_, v)| full_path(v).ok().as_ref() == Some(&target))
            .map(|(k, _)| k.clone())
            .ok_or_else(|| {
                Error::InvalidData(format!("No view found at '{}'", folder.display()))
            })?;

        let checks = match &check_scope {
            Some(cs) => book
                .checks
                .iter()
                .filter(|c| c.scope == *cs)
                .cloned()
                .collect(),
            None => Vec::new(),
        };

        Ok(Self {
            book,
            id: id.clone(),
            scope,
            checks,
            presentation: book.presentations[&id].clone(),
            formatter: book.formatter_for(folder)?,
        })
    }

    pub fn for_line(book: &'a Book, line: &str) -> Result<Self> {
        let scope = book
            .scope_of(line)
            .ok_or_else(|| Error::InvalidData(format!("Unknown line '{line}'")))?
            .to_string();
        let folder = book
            .folders_by_scope
            .get(&scope)
            .map(Path::new)
            .unwrap_or(&book.root);

        let presentation = ViewFile {
            columns: book
                .periods_for(&scope)
                .into_iter()
                .map(|p| ViewColumn {
                    source: Some(p),
                    ..Default::default()
                })
                .collect(),
            rows: vec![ViewRow {
                line: Some(line.to_string()),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut view = Self {
            book,
            id: format!("{LINE_PREFIX}{line}"),
            scope: scope.clone(),
            checks: Vec::new(),
            presentation,
            formatter: book.formatter_for(folder)?,
        };
        view.presentation.title = view.label_of(line);
        view.presentation.subtitle =
            "No table shows this line, so it stands here with the lines it reads.".to_string();

        if let Some(formula) = book.formulas.get(line) {
            let engine = Engine::new(&view);
            let refs = engine.references(&formula.expression, None, &scope, Some(line));
            let mut seen = HashSet::new();
            let mut inputs = Vec::new();
            for r in refs {
                if r.line != line && seen.insert(r.line.clone()) {
                    inputs.push(r.line);
                }
            }
            if !inputs.is_empty() {
                view.presentation.rows.push(ViewRow {
                    label: Some("Reads".to_string()),
                    ..Default::default()
                });
                for input in inputs {
                    view.presentation.rows.push(ViewRow {
                        line: Some(input),
                        ..Default::default()
                    });
                }
            }
        }

        Ok(view)
    }

    pub fn for_check_scope(book: &'a Book, folder: &Path) -> Result<Self> {
        let scope = book.scope_for_folder(folder)?;
        let checks = book
            .checks
            .iter()
            .filter(|c| c.scope == scope)
            .cloned()
            .collect();
        Ok(Self {
            book,
            id: String::new(),
            scope,
            checks,
            presentation: ViewFile::default(),
            formatter: book.formatter_for(folder)?,
        })
    }

    pub fn periods(&self) -> Vec<String> {
        self.book.periods_for(&self.scope)
    }

    pub fn facts(&self) -> &IndexMap<String, Fact> {
        &self.book.facts
    }

    pub fn formulas(&self) -> &IndexMap<String, Formula> {
        &self.book.formulas
    }

    pub fn column_formulas(&self) -> &IndexMap<String, ColumnFormula> {
        &self.book.column_formulas
    }

    pub fn resolve(&self, name: &str) -> Option<String> {
        self.book.resolve(name, &self.scope)
    }

    pub fn resolve_column(&self, name: &str) -> String {
        self.book.resolve_column_or_period(name, &self.scope)
    }

    pub fn label_of(&self, name: &str) -> String {
        if let Some(fact) = self.book.facts.get(name)
            && !fact.label.trim().is_empty()
        {
            return fact.label.clone();
        }
        if let Some(formula) = self.book.formulas.get(name)
            && !formula.label.trim().is_empty()
        {
            return formula.label.clone();
        }
        humanize(name)
    }

    pub fn column_label(&self, name: &str) -> String {
        let resolved = self.resolve_column(name);
        let Some(cf) = self.book.column_formulas.get(&resolved) else {
            return name.to_string();
        };
        if cf.label.trim().is_empty() {
            humanize(&resolved)
        } else {
            cf.label.clone()
        }
    }
}

pub fn humanize(name: &str) -> String {
    let book_sep = name.rfind("::").map(|p| (p + 1) as isize).unwrap_or(-1);
    let dot_sep = name.rfind('.').map(|p| p as isize).unwrap_or(-1);
    let sep = dot_sep.max(book_sep);
    let local = name[(sep + 1) as usize..].replace('_', " ");
    let mut chars = local.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out = first.to_uppercase().to_string();
            out.push_str(chars.as_str());
            out
        }
    }
}
