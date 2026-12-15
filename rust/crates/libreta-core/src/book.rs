use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use rayon::prelude::*;

use crate::csv;
use crate::error::{Error, Result};
use crate::expr::{self, Expr};
use crate::files::{BookFiles, DiskFiles, full_path, full_path_from, relative_path};
use crate::formatter::Formatter;
use crate::model::{
    CellCoordinate, CellOverride, Check, ColumnFormula, Fact, FactCell, Formula, Sensitivity,
};
use crate::schema::{
    self, BookFile, FactTableFile, NavigationItem, SourceRegion, ViewFile,
    decode_checks_file, decode_fact_table, decode_formulas_file, decode_sensitivities_file,
    decode_view_file,
};
use crate::structure::{
    BookDefinition, BookStructure, INCLUSION_WILDCARD, is_within, path_to_slash,
};
use crate::table::ResolvedTable;
use crate::view::View;

#[derive(Clone)]
pub struct ViewData {
    pub id: String,
    pub scope: String,
    pub checks: Vec<Check>,
    pub presentation: ViewFile,
    pub formatter: Arc<Formatter>,
}

type PresentedReadersMap = IndexMap<CellCoordinate, Vec<CellCoordinate>>;

pub struct Book {
    pub root: PathBuf,
    pub structure: BookStructure,
    pub source: Arc<dyn BookFiles>,
    pub facts: IndexMap<String, Fact>,
    pub formulas: IndexMap<String, Formula>,
    pub column_formulas: IndexMap<String, ColumnFormula>,
    pub cell_overrides: IndexMap<(String, String), CellOverride>,
    pub checks: Vec<Check>,
    pub sensitivities: IndexMap<String, Sensitivity>,
    pub view_ids_by_scope: IndexMap<String, String>,
    pub view_folders_by_id: IndexMap<String, PathBuf>,
    pub presentations: IndexMap<String, ViewFile>,
    pub views: IndexMap<String, ViewData>,
    pub folders_by_scope: IndexMap<String, PathBuf>,
    periods_by_scope: IndexMap<String, Vec<String>>,
    view_ids_by_coordinate: IndexMap<CellCoordinate, Vec<String>>,
    view_ids_by_line: IndexMap<String, Vec<String>>,
    formatters_by_folder: Mutex<HashMap<PathBuf, Arc<Formatter>>>,
    formatters_by_files: Mutex<HashMap<String, Arc<Formatter>>>,
    presented_readers: Mutex<HashMap<usize, Arc<PresentedReadersMap>>>,
}

impl Book {
    pub fn load_disk(root: &Path) -> Result<Self> {
        Self::load(root, Arc::new(DiskFiles))
    }

    pub fn load(root: &Path, source: Arc<dyn BookFiles>) -> Result<Self> {
        let structure = BookStructure::load(root, source.as_ref())?;
        let mut book = Self {
            root: structure.root.clone(),
            structure,
            source: source.clone(),
            facts: IndexMap::new(),
            formulas: IndexMap::new(),
            column_formulas: IndexMap::new(),
            cell_overrides: IndexMap::new(),
            checks: Vec::new(),
            sensitivities: IndexMap::new(),
            view_ids_by_scope: IndexMap::new(),
            view_folders_by_id: IndexMap::new(),
            presentations: IndexMap::new(),
            views: IndexMap::new(),
            folders_by_scope: IndexMap::new(),
            periods_by_scope: IndexMap::new(),
            view_ids_by_coordinate: IndexMap::new(),
            view_ids_by_line: IndexMap::new(),
            formatters_by_folder: Mutex::new(HashMap::new()),
            formatters_by_files: Mutex::new(HashMap::new()),
            presented_readers: Mutex::new(HashMap::new()),
        };

        struct TableJob<'a> {
            definition: &'a BookDefinition,
            csv_path: PathBuf,
            scope_folder: PathBuf,
        }

        let mut tables = Vec::new();
        for def in &book.structure.definitions {
            for (csv_path, scope_folder) in
                book.structure
                    .files_below(def, "*.csv", "facts", source.as_ref())?
            {
                tables.push(TableJob {
                    definition: def,
                    csv_path,
                    scope_folder,
                });
            }
        }

        let reads: Vec<Result<(FactTableFile, String)>> = tables
            .par_iter()
            .map(|table| read_fact_table(&table.csv_path, source.as_ref()))
            .collect();

        // Collect definitions clone-free by iterating indices alongside reads.
        let mut table_meta = Vec::with_capacity(tables.len());
        for (idx, table) in tables.into_iter().enumerate() {
            let scope = BookStructure::scope(table.definition, &table.scope_folder);
            let book_file = table.definition.file.clone();
            table_meta.push((table.csv_path, table.scope_folder, scope, book_file, idx));
        }

        for (csv_path, scope_folder, scope, book_file, idx) in table_meta {
            let (metadata, csv_text) = match &reads[idx] {
                Ok(pair) => (pair.0.clone(), pair.1.clone()),
                Err(e) => return Err(clone_error(e)),
            };
            book.folders_by_scope
                .entry(scope.clone())
                .or_insert(scope_folder);
            let metadata_path = csv_path.with_extension("yaml");
            book.load_fact_table(
                &csv_path,
                &metadata_path,
                metadata,
                &csv_text,
                &scope,
                &book_file,
            )?;
        }

        let mut formula_files = Vec::new();
        let scoped_formula_paths = book.scoped_files("formulas.yaml");
        for (def_idx, path, scope) in scoped_formula_paths {
            let path_str = path.to_string_lossy().into_owned();
            let formulas: schema::FormulasFile =
                schema::load_yaml(&path_str, source.as_ref(), decode_formulas_file)?;
            let def = &book.structure.definitions[def_idx];

            for (key, entry) in &formulas.formulas {
                let (expression, text) = expand(&entry.formula, def)?;
                let name = qualify(&scope, key);
                let units =
                    value_or_default(&[entry.units.as_deref(), Some(def.file.units.as_str())]);
                let cell_notes = entry
                    .cell_notes
                    .iter()
                    .map(|(k, v)| (k.clone(), v.trim().to_string()))
                    .collect();
                add_unique(
                    &mut book.formulas,
                    name.clone(),
                    Formula {
                        name,
                        label: entry.label.clone(),
                        scope: scope.clone(),
                        expression,
                        text,
                        units,
                        note: entry.note.as_ref().map(|n| n.trim().to_string()),
                        flat: entry.flat,
                        cell_notes,
                    },
                )?;
            }

            for (key, entry) in &formulas.column_formulas {
                let name = qualify(&scope, key);
                let (expression, text) = expand(&entry.formula, def)?;
                let facts_only = match entry.applies_to.as_deref() {
                    None | Some("all") => false,
                    Some("facts") => true,
                    Some(other) => {
                        return Err(Error::InvalidData(format!(
                            "Column formula '{name}' has unknown applies_to '{other}'; use 'all' or 'facts'"
                        )));
                    }
                };
                add_unique(
                    &mut book.column_formulas,
                    name.clone(),
                    ColumnFormula {
                        name,
                        key: key.clone(),
                        label: entry.label.clone(),
                        scope: scope.clone(),
                        expression,
                        text,
                        units: entry.units.clone(),
                        note: entry.note.as_ref().map(|n| n.trim().to_string()),
                        facts_only,
                    },
                )?;
            }

            formula_files.push((scope, formulas));
        }

        book.key_fact_cells_by_column();

        for (scope, formulas) in formula_files {
            for (line_key, columns_map) in formulas.cell_overrides {
                let line = book.resolve(&line_key, &scope).ok_or_else(|| {
                    Error::InvalidData(format!(
                        "Cell override references unknown line '{line_key}'"
                    ))
                })?;
                for (col_key, def) in columns_map {
                    let column = book.resolve_column_or_period(&col_key, &scope);
                    if let Some(fact) = book.facts.get(&line)
                        && fact.cells.contains_key(&column)
                    {
                        return Err(Error::InvalidData(format!(
                            "Cell override cannot replace sourced fact '{line}[{col_key}]'"
                        )));
                    }
                    let definitions = usize::from(def.blank)
                        + usize::from(def.formula.is_some())
                        + usize::from(def.value.is_some());
                    if definitions > 1 {
                        return Err(Error::InvalidData(format!(
                            "Cell override '{line_key}[{col_key}]' must use only one of value, formula, or blank"
                        )));
                    }
                    let expanded = match &def.formula {
                        None => None,
                        Some(f) => Some(expand(f, book.definition_for_scope(&scope))?),
                    };
                    if definitions == 0 && def.units.is_none() {
                        return Err(Error::InvalidData(format!(
                            "Cell override '{line_key}[{col_key}]' is empty"
                        )));
                    }
                    let (expression, text) = match expanded {
                        Some((e, t)) => (Some(e), Some(t)),
                        None => (None, None),
                    };
                    let cell_override = CellOverride {
                        line: line.clone(),
                        column: column.clone(),
                        scope: scope.clone(),
                        value: def.value,
                        expression,
                        text,
                        units: def.units,
                        blank: def.blank,
                        note: def.note.map(|n| n.trim().to_string()),
                    };
                    let key = (line.clone(), column);
                    if book.cell_overrides.contains_key(&key) {
                        return Err(Error::InvalidData(format!(
                            "Duplicate cell override '{line_key}[{col_key}]'"
                        )));
                    }
                    book.cell_overrides.insert(key, cell_override);
                }
            }
        }

        let scoped_view_paths = book.scoped_files("view.yaml");
        for (def_idx, path, scope) in scoped_view_paths {
            let folder = path.parent().unwrap().to_path_buf();
            let (_, id) = BookStructure::view_id(&book.structure.definitions[def_idx], &folder);
            book.view_ids_by_scope.insert(scope.clone(), id.clone());
            book.view_folders_by_id.insert(id.clone(), folder);
            let path_str = path.to_string_lossy().into_owned();
            let presentation: ViewFile =
                schema::load_yaml(&path_str, source.as_ref(), decode_view_file)?;
            let new_periods: Vec<String> = presentation
                .columns
                .iter()
                .filter_map(|c| c.source.as_deref())
                .filter(|c| book.resolve_column(c, &scope).is_none())
                .map(str::to_string)
                .collect();
            book.presentations.insert(id, presentation);
            book.add_periods(&scope, &new_periods);
        }

        let scoped_check_paths = book.scoped_files("checks.yaml");
        for (def_idx, path, scope) in scoped_check_paths {
            let path_str = path.to_string_lossy().into_owned();
            let checks: schema::ChecksFile =
                schema::load_yaml(&path_str, source.as_ref(), decode_checks_file)?;
            let def = &book.structure.definitions[def_idx];
            for (name, entry) in checks.checks {
                let (expression, text) = expand(&entry.formula, def)?;
                book.checks.push(Check {
                    name,
                    scope: scope.clone(),
                    expression,
                    text,
                    expect: entry.expect,
                    tolerance: entry.tolerance,
                    note: entry.note.map(|n| n.trim().to_string()),
                });
            }
        }

        let scoped_sensitivity_paths = book.scoped_files("sensitivities.yaml");
        for (def_idx, path, scope) in scoped_sensitivity_paths {
            let path_str = path.to_string_lossy().into_owned();
            let file: schema::SensitivitiesFile =
                schema::load_yaml(&path_str, source.as_ref(), decode_sensitivities_file)?;
            let def = &book.structure.definitions[def_idx];
            for (key, sdef) in file.sensitivities {
                if sdef.inputs.is_empty() || sdef.inputs.len() > 2 {
                    return Err(Error::InvalidData(format!(
                        "Sensitivity '{key}' must define one or two inputs"
                    )));
                }
                if sdef.inputs.iter().any(|i| i.values.is_empty()) {
                    return Err(Error::InvalidData(format!(
                        "Sensitivity '{key}' inputs must contain trial values"
                    )));
                }
                if sdef
                    .inputs
                    .iter()
                    .flat_map(|i| i.values.iter())
                    .any(|v| !v.is_finite())
                {
                    return Err(Error::InvalidData(format!(
                        "Sensitivity '{key}' trial values must be finite"
                    )));
                }
                if sdef
                    .inputs
                    .iter()
                    .any(|i| i.line.is_empty() || i.column.is_empty())
                    || sdef.output.line.is_empty()
                    || sdef.output.column.is_empty()
                {
                    return Err(Error::InvalidData(format!(
                        "Sensitivity '{key}' coordinates require line and column"
                    )));
                }
                let name = qualify(&scope, &key);
                let title = if sdef.title.is_empty() {
                    key.clone()
                } else {
                    sdef.title.clone()
                };
                let valid = match &sdef.valid {
                    None => None,
                    Some(v) => Some(expand(v, def)?.0),
                };
                add_unique(
                    &mut book.sensitivities,
                    name.clone(),
                    Sensitivity {
                        name,
                        title,
                        scope: scope.clone(),
                        output: sdef.output,
                        inputs: sdef.inputs,
                        valid,
                    },
                )?;
            }
        }

        book.index_presentations()?;
        Ok(book)
    }

    pub fn view(&self, id: &str) -> Option<View<'_>> {
        self.views.get(id).map(|data| View {
            book: self,
            id: data.id.clone(),
            scope: data.scope.clone(),
            checks: data.checks.clone(),
            presentation: data.presentation.clone(),
            formatter: data.formatter.clone(),
        })
    }

    pub fn presented_coordinates(&self) -> impl Iterator<Item = &CellCoordinate> {
        self.view_ids_by_coordinate.keys()
    }

    pub fn presented_readers<F>(
        &self,
        formatter: &Arc<Formatter>,
        build: F,
    ) -> Arc<IndexMap<CellCoordinate, Vec<CellCoordinate>>>
    where
        F: FnOnce() -> IndexMap<CellCoordinate, Vec<CellCoordinate>>,
    {
        let key = Arc::as_ptr(formatter) as usize;
        if let Some(existing) = self.presented_readers.lock().unwrap().get(&key).cloned() {
            return existing;
        }
        let built = Arc::new(build());
        let mut guard = self.presented_readers.lock().unwrap();
        guard.entry(key).or_insert_with(|| built).clone()
    }

    pub fn formatter_for(&self, folder: &Path) -> Result<Arc<Formatter>> {
        let full = full_path(folder)?;
        if let Some(existing) = self
            .formatters_by_folder
            .lock()
            .unwrap()
            .get(&full)
            .cloned()
        {
            return Ok(existing);
        }

        let paths = Formatter::locate_all(&full, &self.root, self.source.as_ref())?;
        let cache_key = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");

        let formatter = {
            let existing = self
                .formatters_by_files
                .lock()
                .unwrap()
                .get(&cache_key)
                .cloned();
            match existing {
                Some(f) => f,
                None => {
                    let loaded = Arc::new(Formatter::new(Formatter::load_paths(
                        &paths,
                        self.source.as_ref(),
                    )?));
                    let mut guard = self.formatters_by_files.lock().unwrap();
                    guard.entry(cache_key).or_insert_with(|| loaded).clone()
                }
            }
        };

        let mut guard = self.formatters_by_folder.lock().unwrap();
        Ok(guard.entry(full).or_insert_with(|| formatter).clone())
    }

    fn scoped_files(&mut self, file_name: &str) -> Vec<(usize, PathBuf, String)> {
        let mut out = Vec::new();
        for (def_idx, def) in self.structure.definitions.iter().enumerate() {
            for path in self.structure.files(def, file_name, self.source.as_ref()) {
                let folder = path.parent().unwrap().to_path_buf();
                let scope = BookStructure::scope(def, &folder);
                self.folders_by_scope.entry(scope.clone()).or_insert(folder);
                out.push((def_idx, path, scope));
            }
        }
        out
    }

    fn key_fact_cells_by_column(&mut self) {
        let fact_names: Vec<String> = self.facts.keys().cloned().collect();
        for name in fact_names {
            let scope = self.facts[&name].scope.clone();
            let periods: Vec<String> = self.facts[&name].cells.keys().cloned().collect();
            for period in periods {
                let column = self.resolve_column_or_period(&period, &scope);
                if column != period {
                    let fact = self.facts.get_mut(&name).unwrap();
                    if let Some(cell) = fact.cells.shift_remove(&period) {
                        fact.cells.insert(column, cell);
                    }
                }
            }
        }
    }

    pub fn presenting_view(
        &self,
        line: &str,
        column: Option<&str>,
        current_view: &str,
        preferred_view: Option<&str>,
    ) -> Option<String> {
        let candidates = match column {
            None => self.view_ids_by_line.get(line),
            Some(col) => self
                .view_ids_by_coordinate
                .get(&CellCoordinate::new(line, col)),
        };
        if let Some(pref) = preferred_view
            && pref != current_view
            && candidates.is_some_and(|c| c.iter().any(|x| x == pref))
        {
            return Some(pref.to_string());
        }
        candidates.and_then(|c| c.iter().find(|x| x.as_str() != current_view).cloned())
    }

    pub fn presenting_view_including_current(
        &self,
        line: &str,
        column: &str,
        current_view: &str,
    ) -> Option<String> {
        let candidates = self
            .view_ids_by_coordinate
            .get(&CellCoordinate::new(line, column))?;
        if candidates.iter().any(|c| c == current_view) {
            Some(current_view.to_string())
        } else {
            candidates.first().cloned()
        }
    }

    pub fn resolve_self(
        &self,
        name: &str,
        scope: &str,
        current_line: Option<&str>,
    ) -> Option<String> {
        let normalized = BookStructure::normalize(name);
        if normalized == "self" {
            return current_line.map(str::to_string);
        }
        if !normalized.ends_with(".self") {
            return self.resolve(name, scope);
        }
        let current = current_line?;
        let dot_pos = current.rfind('.').map(|p| p as isize).unwrap_or(-1);
        let ns_pos = current.rfind("::").map(|p| (p + 1) as isize).unwrap_or(-1);
        let sep = dot_pos.max(ns_pos);
        let line = &current[(sep + 1) as usize..];
        let prefix = &normalized[..normalized.len() - ".self".len()];

        let owner = self.definition_for_scope(scope);
        let local = local_scope(owner, scope);
        for candidate_scope in enclosing_scopes(&local) {
            let candidate = BookStructure::qualify(
                &owner.namespace,
                &qualify(&qualify(&candidate_scope, prefix), line),
            );
            if self.contains(&candidate) {
                return Some(candidate);
            }
        }
        let absolute = BookStructure::qualify(&owner.namespace, &qualify(prefix, line));
        if self.contains(&absolute) {
            Some(absolute)
        } else {
            None
        }
    }

    pub fn resolve(&self, name: &str, scope: &str) -> Option<String> {
        self.lookup(name, scope, |k| self.contains(k))
    }

    pub fn resolve_column(&self, name: &str, scope: &str) -> Option<String> {
        self.lookup(name, scope, |k| self.column_formulas.contains_key(k))
    }

    pub fn resolve_sensitivity(&self, name: &str, scope: &str) -> Option<String> {
        self.lookup(name, scope, |k| self.sensitivities.contains_key(k))
    }

    fn lookup<F>(&self, name: &str, scope: &str, exists: F) -> Option<String>
    where
        F: Fn(&str) -> bool,
    {
        let normalized = BookStructure::normalize(name);
        let owner = self.definition_for_scope(scope);
        if !normalized.contains('.') && !normalized.contains("::") {
            let local = local_scope(owner, scope);
            for candidate_scope in enclosing_scopes(&local) {
                let candidate = BookStructure::qualify(
                    &owner.namespace,
                    &qualify(&candidate_scope, &normalized),
                );
                if exists(&candidate) {
                    return Some(candidate);
                }
            }
        }
        let qualified = BookStructure::qualify(&owner.namespace, &normalized);
        if exists(&qualified) {
            Some(qualified)
        } else {
            None
        }
    }

    pub fn resolve_book<'a>(&'a self, reference: &str, scope: &str) -> Option<&'a BookDefinition> {
        let start = self.definition_for_scope(scope);
        let mut owner = start;
        for segment in reference.split("::").filter(|s| !s.is_empty()) {
            let normalized = BookStructure::normalize(segment);
            let child = owner
                .children
                .iter()
                .find(|c| BookStructure::normalize(&c.id) == normalized)?;
            owner = child;
        }
        if std::ptr::eq(owner, start) {
            None
        } else {
            Some(owner)
        }
    }

    fn contains_scope(&self, scope: &str) -> bool {
        let prefix = format!("{scope}.");
        self.folders_by_scope
            .keys()
            .any(|known| known == scope || known.starts_with(&prefix))
    }

    pub fn resolve_scope(&self, name: &str, scope: &str) -> Option<String> {
        let normalized = BookStructure::normalize(name);
        let owner = self.definition_for_scope(scope);
        let local = local_scope(owner, scope);
        for candidate_scope in enclosing_scopes(&local) {
            let candidate =
                BookStructure::qualify(&owner.namespace, &qualify(&candidate_scope, &normalized));
            if self.contains_scope(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    pub fn resolve_column_or_period(&self, name: &str, scope: &str) -> String {
        self.resolve_column(name, scope)
            .unwrap_or_else(|| name.to_string())
    }

    pub fn scope_of(&self, line: &str) -> Option<&str> {
        if let Some(formula) = self.formulas.get(line) {
            Some(&formula.scope)
        } else if let Some(fact) = self.facts.get(line) {
            Some(&fact.scope)
        } else {
            None
        }
    }

    pub fn coordinate(
        &self,
        name: &str,
        written_column: Option<&str>,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
    ) -> Option<CellCoordinate> {
        let resolved_name = self.resolve_self(name, scope, current_line)?;
        let resolved_col = self
            .reference_column(written_column, Some(column), scope, &resolved_name)
            .unwrap_or_default();
        Some(CellCoordinate::new(resolved_name, resolved_col))
    }

    pub fn resolve_coordinate_column(&self, name: &str, scope: &str, line: &str) -> Option<String> {
        let line_scope = self.scope_of(line).unwrap_or(scope);
        if let Some(calculated) = self.resolve_column(name, line_scope) {
            return Some(calculated);
        }
        if self.periods_for(line_scope).iter().any(|p| p == name) {
            Some(name.to_string())
        } else {
            None
        }
    }

    pub fn coordinate_column(&self, name: &str, scope: &str, line: &str) -> String {
        self.resolve_coordinate_column(name, scope, line)
            .unwrap_or_else(|| self.resolve_column_or_period(name, scope))
    }

    pub fn reference_column(
        &self,
        written: Option<&str>,
        column: Option<&str>,
        scope: &str,
        line: &str,
    ) -> Option<String> {
        if let Some(w) = written {
            return Some(self.coordinate_column(w, scope, line));
        }
        let col = column?;
        if self.column_formulas.contains_key(col) {
            return Some(col.to_string());
        }
        Some(
            self.resolve_coordinate_column(col, scope, line)
                .unwrap_or_else(|| col.to_string()),
        )
    }

    pub fn columns_in_range(&self, line: &str, start: &str, end: &str) -> Result<Vec<String>> {
        let scope = self.scope_of(line).unwrap_or("");
        let periods = self.periods_for(scope);
        let start_idx = periods.iter().position(|p| p == start);
        let end_idx = periods.iter().position(|p| p == end);
        match (start_idx, end_idx) {
            (Some(s), Some(e)) => {
                if s > e {
                    Err(Error::InvalidData(format!(
                        "Range '{line}[\"{start}\":\"{end}\"]' runs backward"
                    )))
                } else {
                    Ok(periods[s..=e].to_vec())
                }
            }
            _ => Err(Error::InvalidData(format!(
                "Range '{line}[\"{start}\":\"{end}\"]' references an unknown column"
            ))),
        }
    }

    pub fn scope_for_folder(&self, folder: &Path) -> Result<String> {
        let full_folder = full_path(folder)?;
        let def = self
            .structure
            .definitions
            .iter()
            .filter(|cand| is_within(&cand.root, &full_folder))
            .max_by_key(|cand| cand.root.as_os_str().len())
            .ok_or_else(|| {
                Error::InvalidData(format!(
                    "'{}' is not inside the loaded book",
                    folder.display()
                ))
            })?;
        Ok(BookStructure::scope(def, &full_folder))
    }

    pub fn periods_for(&self, scope: &str) -> Vec<String> {
        let periods = self.declared_periods(scope);
        if periods.is_empty() {
            vec!["Value".to_string()]
        } else {
            periods
        }
    }

    fn declared_periods(&self, scope: &str) -> Vec<String> {
        let owner = self.definition_for_scope(scope);
        let local = local_scope(owner, scope);
        for candidate in enclosing_scopes(&local) {
            let key = BookStructure::qualify(&owner.namespace, &candidate);
            if let Some(periods) = self.periods_by_scope.get(&key) {
                return periods.clone();
            }
        }
        self.periods_by_scope
            .get(&owner.namespace)
            .cloned()
            .unwrap_or_default()
    }

    pub fn check_periods(&self, scope: &str) -> Vec<String> {
        let periods = self.declared_periods(scope);
        if !periods.is_empty() {
            return periods;
        }
        let owner = self.definition_for_scope(scope);
        let local = local_scope(owner, scope);
        let prefix = format!("{local}.");
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (entry_key, entry_periods) in &self.periods_by_scope {
            if !std::ptr::eq(self.definition_for_scope(entry_key), owner) {
                continue;
            }
            let entry_local = local_scope(owner, entry_key);
            if local.is_empty() || entry_local == local || entry_local.starts_with(&prefix) {
                for p in entry_periods {
                    if seen.insert(p.clone()) {
                        out.push(p.clone());
                    }
                }
            }
        }
        out
    }

    pub fn prior_period(&self, scope: &str, period: &str) -> Option<String> {
        let periods = self.check_periods(scope);
        let idx = periods.iter().position(|p| p == period)?;
        if idx == 0 {
            None
        } else {
            Some(periods[idx - 1].clone())
        }
    }

    fn add_periods(&mut self, scope: &str, periods: &[String]) {
        let scope_periods = self.periods_by_scope.entry(scope.to_string()).or_default();
        for p in periods {
            if !scope_periods.contains(p) {
                scope_periods.push(p.clone());
            }
        }
    }

    fn index_presentations(&mut self) -> Result<()> {
        let mut ordered = navigation_view_ids(&self.structure.definition);
        let mut remaining: Vec<String> = self.view_folders_by_id.keys().cloned().collect();
        remaining.sort();
        ordered.extend(remaining);

        let mut indexed = HashSet::new();
        for id in ordered {
            if !indexed.insert(id.clone()) {
                continue;
            }
            let Some(folder) = self.view_folders_by_id.get(&id).cloned() else {
                continue;
            };
            let (view_data, coords) = {
                let view = View::load(self, &folder)?;
                let table = ResolvedTable::build(&view)?;
                let coords: Vec<CellCoordinate> = table.coordinates().collect();
                let data = ViewData {
                    id: view.id,
                    scope: view.scope,
                    checks: view.checks,
                    presentation: view.presentation,
                    formatter: view.formatter,
                };
                (data, coords)
            };
            let mut coords_seen = HashSet::new();
            for coord in coords {
                if coords_seen.insert(coord.clone()) {
                    add_presentation(&mut self.view_ids_by_coordinate, coord.clone(), &id);
                    add_presentation(&mut self.view_ids_by_line, coord.line, &id);
                }
            }
            self.views.insert(id, view_data);
        }
        Ok(())
    }

    fn load_fact_table(
        &mut self,
        csv_path: &Path,
        metadata_path: &Path,
        metadata: FactTableFile,
        csv_text: &str,
        scope: &str,
        book_file: &BookFile,
    ) -> Result<()> {
        let csv_path_str = csv_path.to_string_lossy().into_owned();
        let metadata_path_str = metadata_path.to_string_lossy().into_owned();

        let lines: Vec<&str> = csv_text.lines().collect();
        if lines.is_empty() {
            return Err(Error::InvalidData(format!("'{csv_path_str}' is empty")));
        }

        let header = csv::try_split(lines[0]).ok_or_else(|| {
            Error::InvalidData(format!("'{csv_path_str}:1' has a malformed quoted cell"))
        })?;
        if header.len() < 2 || header[0].trim() != "line_item" {
            return Err(Error::InvalidData(format!(
                "'{csv_path_str}:1' must begin with line_item and at least one period"
            )));
        }

        let periods: Vec<String> = header[1..].iter().map(|c| c.trim().to_string()).collect();
        if periods.iter().any(|p| p.is_empty()) {
            return Err(Error::InvalidData(format!(
                "'{csv_path_str}:1' contains an empty period"
            )));
        }
        {
            let mut seen = HashSet::new();
            for p in &periods {
                if !seen.insert(p) {
                    return Err(Error::InvalidData(format!(
                        "'{csv_path_str}:1' contains duplicate period '{p}'"
                    )));
                }
            }
        }

        let table_info = metadata.table.unwrap_or_default();
        let source_info = metadata.source.unwrap_or_default();
        let defaults = metadata.defaults.unwrap_or_default();
        let line_items = metadata.line_items.unwrap_or_default();

        validate_convention(
            &metadata_path_str,
            "defaults.printed",
            &defaults.printed,
            &["as_is", "negated"],
        )?;
        validate_convention(
            &metadata_path_str,
            "defaults.sign",
            &defaults.sign,
            &["additive", "contra"],
        )?;
        validate_convention(
            &metadata_path_str,
            "defaults.missing",
            &defaults.missing,
            &["blank", "zero"],
        )?;

        for (line_name, item_opt) in &line_items {
            if let Some(item) = item_opt {
                if let Some(p) = &item.printed {
                    validate_convention(
                        &metadata_path_str,
                        &format!("line_items.{line_name}.printed"),
                        p,
                        &["as_is", "negated"],
                    )?;
                }
                if let Some(s) = &item.sign {
                    validate_convention(
                        &metadata_path_str,
                        &format!("line_items.{line_name}.sign"),
                        s,
                        &["additive", "contra"],
                    )?;
                }
                if let Some(m) = &item.missing {
                    validate_convention(
                        &metadata_path_str,
                        &format!("line_items.{line_name}.missing"),
                        m,
                        &["blank", "zero"],
                    )?;
                }
            }
        }

        self.add_periods(scope, &periods);
        let source_image = self.resolve_source_image(metadata_path, &source_info.image)?;
        let mut loaded_lines = HashSet::new();
        let formatter = self.formatter_for(csv_path.parent().unwrap())?;

        for (offset, raw_line) in lines[1..].iter().enumerate() {
            let line_num = offset + 2;
            if raw_line.trim().is_empty() {
                continue;
            }
            let cells = csv::try_split(raw_line).ok_or_else(|| {
                Error::InvalidData(format!(
                    "'{csv_path_str}:{line_num}' has a malformed quoted cell"
                ))
            })?;
            if cells.len() != header.len() {
                return Err(Error::InvalidData(format!(
                    "'{csv_path_str}:{line_num}' has {} cells in its header but found {}",
                    header.len(),
                    cells.len()
                )));
            }
            let local_name = cells[0].trim();
            if local_name.is_empty() {
                return Err(Error::InvalidData(format!(
                    "'{csv_path_str}:{line_num}' has an empty line item"
                )));
            }
            if !loaded_lines.insert(local_name.to_string()) {
                return Err(Error::InvalidData(format!(
                    "'{csv_path_str}:{line_num}' contains duplicate line '{local_name}'"
                )));
            }

            let line_item = line_items.get(local_name).and_then(|o| o.as_ref());
            let printed = line_item
                .and_then(|l| l.printed.as_deref())
                .unwrap_or(&defaults.printed);
            let sign = line_item
                .and_then(|l| l.sign.as_deref())
                .unwrap_or(&defaults.sign);
            let negated = printed == "negated";
            let name = qualify(scope, local_name);

            let empty_regions: IndexMap<String, Option<SourceRegion>> = IndexMap::new();
            let source_regions = line_item
                .and_then(|l| l.image_regions.as_ref())
                .unwrap_or(&empty_regions);
            for (period, region_opt) in source_regions {
                let path = format!("line_items.{local_name}.image_regions.{period}");
                if !periods.contains(period) {
                    return Err(Error::InvalidData(format!(
                        "'{metadata_path_str}' {path} names unknown period '{period}'"
                    )));
                }
                if source_image.is_empty() {
                    return Err(Error::InvalidData(format!(
                        "'{metadata_path_str}' {path} requires source.image"
                    )));
                }
                if let Some(region) = region_opt
                    && (region.x < 0 || region.y < 0 || region.width <= 0 || region.height <= 0)
                {
                    return Err(Error::InvalidData(format!(
                        "'{metadata_path_str}' {path} must have non-negative x and y and positive width and height"
                    )));
                }
            }

            let empty_notes: IndexMap<String, Option<String>> = IndexMap::new();
            let cell_notes = line_item
                .and_then(|l| l.cell_notes.as_ref())
                .unwrap_or(&empty_notes);
            for period in cell_notes.keys() {
                if !periods.contains(period) {
                    return Err(Error::InvalidData(format!(
                        "'{metadata_path_str}' line_items.{local_name}.cell_notes names unknown period '{period}'"
                    )));
                }
            }

            let units = value_or_default(&[
                line_item.and_then(|l| l.units.as_deref()),
                Some(defaults.units.as_str()),
                Some(book_file.units.as_str()),
            ]);
            let notes = match line_item.and_then(|l| l.note.as_deref()) {
                Some(n) if !n.trim().is_empty() => vec![n.trim().to_string()],
                _ => Vec::new(),
            };
            let is_text = formatter.is_text(units.as_deref()) == Some(true);
            let mut fact = Fact {
                name: name.clone(),
                scope: scope.to_string(),
                label: line_item.map(|l| l.label.clone()).unwrap_or_default(),
                units,
                contra: sign == "contra",
                missing_zero: line_item
                    .and_then(|l| l.missing.as_deref())
                    .unwrap_or(&defaults.missing)
                    == "zero",
                date: false,
                text: is_text,
                notes,
                cells: IndexMap::new(),
            };

            let misfit = if !fact.text {
                None
            } else if fact.contra {
                Some("sign: contra")
            } else if negated {
                Some("printed: negated")
            } else if fact.missing_zero {
                Some("missing: zero")
            } else {
                None
            };
            if let Some(m) = misfit {
                return Err(Error::InvalidData(format!(
                    "'{metadata_path_str}' gives text line {local_name} {m}"
                )));
            }

            let mut numbers = false;
            for (index, period) in periods.iter().enumerate() {
                let cell = cells[index + 1].trim();
                if cell.is_empty() {
                    continue;
                }
                let make_cell =
                    |printed: &str, value: f64, printed_dash: bool, text: bool| FactCell {
                        value,
                        printed: printed.to_string(),
                        text: if text {
                            Some(printed.to_string())
                        } else {
                            None
                        },
                        printed_dash,
                        note: cell_notes
                            .get(period)
                            .and_then(|o| o.as_deref())
                            .map(|s| s.trim().to_string()),
                        line_note: fact.notes.first().cloned(),
                        table_title: table_info.title.clone(),
                        source: source_info.clone(),
                        source_image: source_image.clone(),
                        source_region: source_regions.get(period).and_then(|o| *o),
                        source_path: csv_path_str.clone(),
                        source_line: local_name.to_string(),
                    };

                if fact.text {
                    fact.cells
                        .insert(period.clone(), make_cell(cell, 0.0, false, true));
                    continue;
                }
                if is_dash(cell) {
                    numbers = true;
                    fact.cells
                        .insert(period.clone(), make_cell(cell, 0.0, true, false));
                    continue;
                }
                if let Some(value) = try_parse_number(cell) {
                    numbers = true;
                    let final_val = if negated { -value } else { value };
                    fact.cells
                        .insert(period.clone(), make_cell(cell, final_val, false, false));
                    continue;
                }
                let Some(serial) = Formatter::try_parse_date(cell) else {
                    return Err(Error::InvalidData(format!(
                        "'{csv_path_str}:{line_num}' has invalid value '{cell}' for {local_name}[{period}]"
                    )));
                };
                fact.date = true;
                fact.cells
                    .insert(period.clone(), make_cell(cell, serial, false, false));
            }

            if numbers && fact.date {
                return Err(Error::InvalidData(format!(
                    "'{csv_path_str}:{line_num}' mixes dates and numbers in {local_name}"
                )));
            }

            self.merge_fact(&csv_path_str, fact)?;
        }

        Ok(())
    }

    fn merge_fact(&mut self, csv_path: &str, incoming: Fact) -> Result<()> {
        let Some(existing) = self.facts.get_mut(&incoming.name) else {
            self.facts.insert(incoming.name.clone(), incoming);
            return Ok(());
        };

        require_matching(
            existing,
            &incoming,
            csv_path,
            "Units",
            &existing.units,
            &incoming.units,
        )?;
        require_matching(
            existing,
            &incoming,
            csv_path,
            "Contra",
            &existing.contra,
            &incoming.contra,
        )?;
        require_matching(
            existing,
            &incoming,
            csv_path,
            "Date",
            &existing.date,
            &incoming.date,
        )?;
        require_matching(
            existing,
            &incoming,
            csv_path,
            "Text",
            &existing.text,
            &incoming.text,
        )?;
        require_matching(
            existing,
            &incoming,
            csv_path,
            "MissingZero",
            &existing.missing_zero,
            &incoming.missing_zero,
        )?;

        for (period, cell) in incoming.cells {
            if let Some(prev) = existing.cells.get(&period) {
                return Err(Error::InvalidData(format!(
                    "Duplicate fact '{}[{period}]' in '{}' and '{csv_path}'",
                    incoming.name, prev.source_path
                )));
            }
            existing.cells.insert(period, cell);
        }
        for note in incoming.notes {
            if !existing.notes.contains(&note) {
                existing.notes.push(note);
            }
        }
        Ok(())
    }

    fn resolve_source_image(&self, metadata_path: &Path, image: &str) -> Result<String> {
        if image.is_empty() {
            return Ok(String::new());
        }
        let metadata_path_str = metadata_path.to_string_lossy();
        let path = full_path_from(Path::new(image), metadata_path.parent().unwrap());
        if !is_within(&self.root, &path) {
            return Err(Error::InvalidData(format!(
                "'{metadata_path_str}' source.image must stay inside the book"
            )));
        }
        if image_content_type(&path).is_none() {
            return Err(Error::InvalidData(format!(
                "'{metadata_path_str}' source.image must be a PNG, JPEG, or WebP image"
            )));
        }
        if !self.source.file_exists(&path) {
            return Err(Error::InvalidData(format!(
                "'{metadata_path_str}' source.image does not exist: {image}"
            )));
        }
        Ok(path_to_slash(&relative_path(&self.root, &path)))
    }

    pub fn contains(&self, name: &str) -> bool {
        self.facts.contains_key(name) || self.formulas.contains_key(name)
    }

    pub fn definition_for_scope(&self, scope: &str) -> &BookDefinition {
        self.structure
            .definitions
            .iter()
            .filter(|def| {
                def.namespace.is_empty()
                    || scope == def.namespace
                    || scope.starts_with(&format!("{}::", def.namespace))
            })
            .max_by_key(|def| def.namespace.len())
            .expect("root definition matches every scope")
    }
}

pub fn image_content_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

fn read_fact_table(csv_path: &Path, source: &dyn BookFiles) -> Result<(FactTableFile, String)> {
    let metadata_path = csv_path.with_extension("yaml");
    let metadata_str = metadata_path.to_string_lossy().into_owned();
    let yaml_text = source.read_all_text(&metadata_path)?;
    let metadata = schema::parse_yaml(&yaml_text, &metadata_str, decode_fact_table)?;
    let csv_text = source.read_all_text(csv_path)?;
    Ok((metadata, csv_text))
}

fn clone_error(err: &Error) -> Error {
    match err {
        Error::InvalidData(s) => Error::InvalidData(s.clone()),
        Error::CircularRef(s) => Error::CircularRef(s.clone()),
        Error::Format(s) => Error::Format(s.clone()),
        Error::FileNotFound(s) => Error::FileNotFound(s.clone()),
        Error::Argument(s) => Error::Argument(s.clone()),
        Error::Io(e) => Error::Io(std::io::Error::new(e.kind(), e.to_string())),
    }
}

fn validate_convention(path: &str, property: &str, value: &str, allowed: &[&str]) -> Result<()> {
    if !allowed.contains(&value) {
        return Err(Error::InvalidData(format!(
            "'{path}' has invalid {property} value '{value}'; expected {}",
            allowed.join(" or ")
        )));
    }
    Ok(())
}

fn is_dash(cell: &str) -> bool {
    matches!(cell, "—" | "–" | "-")
}

fn try_parse_number(cell: &str) -> Option<f64> {
    let v: f64 = cell.trim().parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

fn require_matching<T: PartialEq>(
    existing: &Fact,
    incoming: &Fact,
    csv_path: &str,
    property: &str,
    existing_val: &T,
    incoming_val: &T,
) -> Result<()> {
    if existing_val != incoming_val {
        let existing_path = existing
            .cells
            .values()
            .next()
            .map(|c| c.source_path.as_str())
            .unwrap_or(&existing.name);
        return Err(Error::InvalidData(format!(
            "Fact line '{}' has conflicting {property} in '{existing_path}' and '{csv_path}'",
            incoming.name
        )));
    }
    Ok(())
}

fn value_or_default(values: &[Option<&str>]) -> Option<String> {
    values
        .iter()
        .flatten()
        .find(|v| !v.trim().is_empty())
        .map(|v| (*v).to_string())
}

fn qualify(scope: &str, name: &str) -> String {
    let normalized = BookStructure::normalize(name);
    if scope.is_empty() {
        normalized
    } else {
        format!("{scope}.{normalized}")
    }
}

fn local_scope(definition: &BookDefinition, scope: &str) -> String {
    if definition.namespace.is_empty() {
        scope.to_string()
    } else if scope == definition.namespace {
        String::new()
    } else {
        scope[definition.namespace.len() + 2..].to_string()
    }
}

fn enclosing_scopes(scope: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = scope;
    loop {
        out.push(cur.to_string());
        match cur.rfind('.') {
            Some(sep) => cur = &cur[..sep],
            None => return out,
        }
    }
}

fn navigation_view_ids(definition: &BookDefinition) -> Vec<String> {
    let mut out = Vec::new();
    collect_nav_view_ids(definition, &definition.file.navigation, &mut out);
    out
}

fn collect_nav_view_ids(
    definition: &BookDefinition,
    navigation: &[NavigationItem],
    out: &mut Vec<String>,
) {
    for item in navigation {
        if !item.book.is_empty() {
            if let Some(child) = definition.children.iter().find(|c| c.id == item.book) {
                collect_nav_view_ids(child, &child.file.navigation, out);
            }
            continue;
        }
        if !item.heading.is_empty() {
            collect_nav_view_ids(definition, &item.children, out);
            continue;
        }
        let id = if definition.view_prefix.is_empty() {
            item.view.clone()
        } else {
            format!("{}/{}", definition.view_prefix, item.view)
        };
        out.push(id);
        collect_nav_view_ids(definition, &item.children, out);
    }
}

fn add_presentation<K: Eq + std::hash::Hash>(
    index: &mut IndexMap<K, Vec<String>>,
    key: K,
    view: &str,
) {
    let views = index.entry(key).or_default();
    if !views.iter().any(|v| v == view) {
        views.push(view.to_string());
    }
}

fn add_unique<T>(map: &mut IndexMap<String, T>, name: String, value: T) -> Result<()> {
    if map.contains_key(&name) {
        return Err(Error::InvalidData(format!("Duplicate line '{name}'")));
    }
    map.insert(name, value);
    Ok(())
}

fn expand(formula: &str, definition: &BookDefinition) -> Result<(Expr, String)> {
    let text = formula.trim().to_string();
    let expression = expr::parse(&text)?;
    let mut wildcards = Vec::new();
    collect_wildcards(&expression, &mut wildcards)?;
    if wildcards.is_empty() {
        return Ok((expression, text));
    }
    if definition.children.is_empty() {
        return Err(Error::InvalidData(format!(
            "'{}' names every included book of a book that includes none",
            wildcards[0].name
        )));
    }
    wildcards.sort_by_key(|w| w.byte_start);
    let prefix_len = INCLUSION_WILDCARD.len() + 2;
    let mut expanded = String::new();
    let mut end = 0usize;
    for w in wildcards {
        expanded.push_str(&text[end..w.byte_start]);
        let written = &text[w.byte_start + prefix_len..w.byte_end];
        for (idx, child) in definition.children.iter().enumerate() {
            if idx > 0 {
                expanded.push_str(", ");
            }
            expanded.push_str(&child.id);
            expanded.push_str("::");
            expanded.push_str(written);
        }
        end = w.byte_end;
    }
    expanded.push_str(&text[end..]);
    let re_parsed = expr::parse(&expanded)?;
    Ok((re_parsed, expanded))
}

struct WildcardHit {
    name: String,
    byte_start: usize,
    byte_end: usize,
}

fn collect_wildcards(expr: &Expr, wildcards: &mut Vec<WildcardHit>) -> Result<()> {
    if let Some(hit) = wildcard_of(expr) {
        return Err(Error::InvalidData(format!(
            "'{}' names every included book, which only sum, min, max, average, or median can take as an argument",
            hit.name
        )));
    }
    let is_aggregate = matches!(
        expr,
        Expr::Function { name, .. } if matches!(name.as_str(), "sum" | "min" | "max" | "average" | "median")
    );
    for child in expr.children() {
        if is_aggregate && let Some(hit) = wildcard_of(child) {
            wildcards.push(hit);
            continue;
        }
        collect_wildcards(child, wildcards)?;
    }
    Ok(())
}

fn wildcard_of(expr: &Expr) -> Option<WildcardHit> {
    let (name, byte_start, byte_end) = match expr {
        Expr::Ref {
            name,
            byte_start,
            byte_end,
            ..
        } => (name, *byte_start, *byte_end),
        Expr::Range {
            name,
            byte_start,
            byte_end,
            ..
        } => (name, *byte_start, *byte_end),
        _ => return None,
    };
    let prefix = format!("{INCLUSION_WILDCARD}::");
    if BookStructure::normalize(name).starts_with(&prefix) {
        Some(WildcardHit {
            name: name.clone(),
            byte_start,
            byte_end,
        })
    } else {
        None
    }
}

pub struct BookDiscovery;

impl BookDiscovery {
    const MAXIMUM_DEPTH: usize = 3;

    pub fn find(start: &Path) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        Self::descend(start, 0, &mut roots);
        roots.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
        roots
    }

    fn descend(folder: &Path, depth: usize, roots: &mut Vec<PathBuf>) {
        if folder.join("book.yaml").is_file() {
            roots.push(folder.to_path_buf());
            return;
        }
        if depth == Self::MAXIMUM_DEPTH {
            return;
        }
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with('.') || name_str == "bin" || name_str == "obj" {
                continue;
            }
            Self::descend(&entry.path(), depth + 1, roots);
        }
    }
}

pub struct CellLink;

impl CellLink {
    pub fn query(root: &Path, name: &str, column: &str) -> Result<String> {
        let book = Book::load_disk(root)?;
        Ok(Self::resolve(&book, name, column)?.query())
    }

    pub fn resolve(
        book: &Book,
        name: &str,
        column: &str,
    ) -> Result<crate::payloads::RequestedCell> {
        let line = book
            .resolve(name, "")
            .ok_or_else(|| Error::Argument(format!("Unknown line '{name}'.")))?;
        let col = book.coordinate_column(column, "", &line);
        let view = book
            .presenting_view(&line, Some(&col), "", None)
            .or_else(|| book.presenting_view(&line, None, "", None))
            .unwrap_or_else(|| format!("{}{line}", crate::view::LINE_PREFIX));
        Ok(crate::payloads::RequestedCell {
            view,
            line,
            column: col,
        })
    }
}

pub fn unboxed_facts(book: &Book) -> Vec<crate::payloads::UnboxedFact> {
    let mut items: Vec<(crate::payloads::UnboxedFact, isize)> = Vec::new();
    for fact in book.facts.values() {
        let periods = book.periods_for(&fact.scope);
        for (period, cell) in &fact.cells {
            if !cell.source_image.is_empty() && cell.source_region.is_none() {
                let table = path_to_slash(&relative_path(
                    &book.root,
                    &Path::new(&cell.source_path).with_extension("yaml"),
                ));
                let order = periods
                    .iter()
                    .position(|p| p == period)
                    .map(|i| i as isize)
                    .unwrap_or(-1);
                items.push((
                    crate::payloads::UnboxedFact {
                        table,
                        line: cell.source_line.clone(),
                        period: period.clone(),
                    },
                    order,
                ));
            }
        }
    }
    items.sort_by(|a, b| {
        a.0.table
            .cmp(&b.0.table)
            .then_with(|| a.0.line.cmp(&b.0.line))
            .then_with(|| a.1.cmp(&b.1))
    });
    items.into_iter().map(|(f, _)| f).collect()
}

pub fn summarize_unboxed(unboxed: &[crate::payloads::UnboxedFact]) -> String {
    const SHOWN: usize = 5;
    let facts: Vec<String> = unboxed
        .iter()
        .map(|f| format!("{}[{}]", f.line, f.period))
        .collect();
    let listed = facts
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if facts.len() > SHOWN {
        format!("{listed} (+{} more)", facts.len() - SHOWN)
    } else {
        listed
    }
}
