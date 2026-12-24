use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;

use crate::error::{Error, Result};
use crate::expr::Expr;
use crate::formatter::Formatter;
use crate::model::{CellCoordinate, Check, ColumnFormula, FactCell};
use crate::structure::BookStructure;
use crate::view::View;

#[derive(Clone, Debug)]
pub struct ResolvedCell {
    pub line: String,
    pub column: String,
    pub value: Option<f64>,
    pub kind: String,
    pub units: Option<String>,
    pub expression: Option<Expr>,
    pub formula: Option<String>,
    pub scope: Option<String>,
    pub fact_cell: Option<FactCell>,
    pub note: Option<String>,
    pub omitted: bool,
    pub date: Option<bool>,
    pub text: Option<String>,
    pub from_line_formula: bool,
}

impl ResolvedCell {
    pub fn unresolved(&self) -> bool {
        self.value.is_none() && self.text.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveDependency {
    pub reference: String,
    pub line: Option<String>,
    pub column: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormulaReference {
    pub start: usize,
    pub length: usize,
    pub line: String,
    pub column: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CheckResult {
    pub name: String,
    pub period: String,
    pub delta: Option<f64>,
    pub passed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvaluationAvailability {
    Available,
    Absent,
    Unresolved,
}

pub struct Engine<'a, 'b> {
    view: &'a View<'b>,
    memo: HashMap<(String, String), ResolvedCell>,
    resolving: HashSet<(String, String)>,
    validated: HashSet<(String, String)>,
    substitutions: HashMap<(String, String), f64>,
}

impl<'a, 'b> Engine<'a, 'b> {
    pub fn new(view: &'a View<'b>) -> Self {
        Self::with_substitutions(view, HashMap::new())
    }

    pub fn with_substitutions(
        view: &'a View<'b>,
        substitutions: HashMap<(String, String), f64>,
    ) -> Self {
        Self {
            view,
            memo: HashMap::new(),
            resolving: HashSet::new(),
            validated: HashSet::new(),
            substitutions,
        }
    }

    pub fn has_substitutions(&self) -> bool {
        !self.substitutions.is_empty()
    }

    pub fn cell(&mut self, name: &str, column: &str) -> Result<ResolvedCell> {
        let line = self
            .view
            .book
            .resolve(name, &self.view.scope)
            .unwrap_or_else(|| name.to_string());
        let col = self
            .view
            .book
            .coordinate_column(column, &self.view.scope, &line);
        self.cell_at(&line, &col)
    }

    pub fn cell_at_coord(&mut self, coordinate: &CellCoordinate) -> Result<ResolvedCell> {
        self.cell_at(&coordinate.line, &coordinate.column)
    }

    pub fn cell_at(&mut self, line: &str, column: &str) -> Result<ResolvedCell> {
        let key = (line.to_string(), column.to_string());
        if let Some(cached) = self.memo.get(&key) {
            return Ok(cached.clone());
        }
        if !self.resolving.insert(key.clone()) {
            return Err(Error::CircularRef(format!(
                "Circular reference resolving '{line}[{column}]'"
            )));
        }

        let res: Result<ResolvedCell> = (|| {
            let result = self.resolve(line, column)?;
            self.require_units(&result)?;
            Ok(result)
        })();

        self.resolving.remove(&key);
        let result = res?;
        self.memo.insert(key, result.clone());
        Ok(result)
    }

    pub fn value(&mut self, name: &str, column: &str) -> Result<Option<f64>> {
        Ok(self.cell(name, column)?.value)
    }

    pub fn evaluate(
        &mut self,
        expr: &Expr,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
    ) -> Result<Option<f64>> {
        match expr {
            Expr::Number(n) => Ok(Some(*n)),
            Expr::Ref {
                name,
                column: written_col,
                ..
            } => {
                let Some(coord) = self.view.book.coordinate(
                    name,
                    written_col.as_deref(),
                    column,
                    scope,
                    current_line,
                ) else {
                    return Ok(None);
                };
                self.require_numeric(&coord.line)?;
                Ok(self.cell_at(&coord.line, &coord.column)?.value)
            }
            Expr::Range { .. } => Err(Error::InvalidData(
                "A range can only be used as a function argument".to_string(),
            )),
            Expr::Prior(inner) => {
                let Some(prior_period) = self.view.book.prior_period(scope, column) else {
                    return Ok(None);
                };
                self.evaluate(inner, &prior_period, scope, current_line)
            }
            Expr::Unary { operand, .. } => {
                let Some(val) = self.evaluate(operand, column, scope, current_line)? else {
                    return Ok(None);
                };
                Ok(finite(-val))
            }
            Expr::Binary { op, left, right } => {
                let lhs = self.evaluate(left, column, scope, current_line)?;
                let rhs = self.evaluate(right, column, scope, current_line)?;
                let (Some(l), Some(r)) = (lhs, rhs) else {
                    return Ok(None);
                };
                let res = match op {
                    '+' => Some(l + r),
                    '-' => Some(l - r),
                    '*' => Some(l * r),
                    '/' => {
                        if r == 0.0 {
                            None
                        } else {
                            Some(l / r)
                        }
                    }
                    '^' => Some(l.powf(r)),
                    _ => {
                        return Err(Error::InvalidData(format!("Unknown operator '{op}'")));
                    }
                };
                Ok(res.and_then(finite))
            }
            Expr::Comparison { op, left, right } => {
                let lhs = self.evaluate(left, column, scope, current_line)?;
                let rhs = self.evaluate(right, column, scope, current_line)?;
                let (Some(l), Some(r)) = (lhs, rhs) else {
                    return Ok(None);
                };
                let b = match op.as_str() {
                    "<" => l < r,
                    "<=" => l <= r,
                    ">" => l > r,
                    ">=" => l >= r,
                    "==" => l == r,
                    "!=" => l != r,
                    _ => return Err(Error::InvalidData(format!("Unknown comparison '{op}'"))),
                };
                Ok(Some(if b { 1.0 } else { 0.0 }))
            }
            Expr::Function { name, arguments } => {
                self.evaluate_function(name, arguments, column, scope, current_line)
            }
        }
    }

    pub fn references(
        &self,
        expression: &Expr,
        column: Option<&str>,
        scope: &str,
        current_line: Option<&str>,
    ) -> Vec<FormulaReference> {
        let mut refs = Vec::new();
        self.append_references(expression, column, scope, current_line, &mut refs);
        refs
    }

    pub fn active_dependencies(
        &mut self,
        expression: &Expr,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
    ) -> Result<Vec<ActiveDependency>> {
        let mut deps = Vec::new();
        self.append_active_dependencies(expression, column, scope, current_line, &mut deps)?;
        Ok(deps)
    }

    pub fn presented_readers(&mut self) -> Arc<IndexMap<CellCoordinate, Vec<CellCoordinate>>> {
        if !self.substitutions.is_empty() {
            let roots: Vec<CellCoordinate> =
                self.view.book.presented_coordinates().cloned().collect();
            Arc::new(self.dependents(&roots))
        } else {
            let roots: Vec<CellCoordinate> =
                self.view.book.presented_coordinates().cloned().collect();
            let formatter = self.view.formatter.clone();
            let mut temp = Engine::new(self.view);
            self.view
                .book
                .presented_readers(&formatter, || temp.dependents(&roots))
        }
    }

    pub fn dependents(
        &mut self,
        roots: &[CellCoordinate],
    ) -> IndexMap<CellCoordinate, Vec<CellCoordinate>> {
        let mut dependents: IndexMap<CellCoordinate, Vec<CellCoordinate>> = IndexMap::new();
        let mut visited: HashSet<CellCoordinate> = HashSet::new();
        let mut pending: Vec<CellCoordinate> = roots.iter().rev().cloned().collect();

        while let Some(coord) = pending.pop() {
            if !visited.insert(coord.clone()) {
                continue;
            }
            let deps = (|| -> Result<Vec<ActiveDependency>> {
                let cell = self.cell_at(&coord.line, &coord.column)?;
                let Some(expr) = &cell.expression else {
                    return Ok(Vec::new());
                };
                let scope = cell.scope.as_deref().unwrap_or(&self.view.scope);
                self.active_dependencies(expr, &coord.column, scope, Some(&coord.line))
            })();
            let Ok(deps) = deps else {
                continue;
            };
            for dep in deps {
                let Some(dep_line) = dep.line else {
                    continue;
                };
                let input = CellCoordinate::new(dep_line, dep.column);
                let readers = dependents.entry(input.clone()).or_default();
                if !readers.contains(&coord) {
                    readers.push(coord.clone());
                }
                pending.push(input);
            }
        }
        dependents
    }

    pub fn validate_cell(&mut self, coordinate: &CellCoordinate) -> Result<()> {
        let mut path = HashSet::new();
        if let Err(err) = self.validate_cell_inner(&coordinate.line, &coordinate.column, &mut path)
        {
            match err {
                Error::InvalidData(_) | Error::CircularRef(_) | Error::Format(_) => {
                    return Err(Error::InvalidData(format!(
                        "Invalid formula at '{}[{}]': {err}",
                        coordinate.line, coordinate.column
                    )));
                }
                other => return Err(other),
            }
        }
        let cell = self.cell_at(&coordinate.line, &coordinate.column)?;
        if !self.view.formatter.defines(cell.units.as_deref()) {
            let unit_name = cell
                .units
                .as_deref()
                .or_else(|| self.view.formatter.default_units())
                .unwrap_or("");
            return Err(Error::InvalidData(format!(
                "'{}[{}]' has units '{unit_name}' with no format. Add it to formats.yaml.",
                coordinate.line, coordinate.column
            )));
        }
        Ok(())
    }

    pub fn units(&self, name: &str) -> Option<String> {
        if let Some(formula) = self.view.formulas().get(name)
            && let Some(u) = &formula.units
        {
            return Some(u.clone());
        }
        self.view.facts().get(name).and_then(|f| f.units.clone())
    }

    pub fn run_checks(&mut self, requested_checks: Option<&[Check]>) -> Result<Vec<CheckResult>> {
        let checks: Vec<Check> = requested_checks.unwrap_or(&self.view.checks).to_vec();
        let mut results = Vec::new();
        for check in checks {
            let periods = self.view.book.check_periods(&check.scope);
            for period in periods {
                let actual = self.evaluate(&check.expression, &period, &check.scope, None)?;
                let Some(actual_val) = actual else {
                    let mut avail_path = HashSet::new();
                    let avail = self.availability(
                        &check.expression,
                        &period,
                        &check.scope,
                        None,
                        &mut avail_path,
                    )?;
                    let mut empty_path = HashSet::new();
                    if avail == EvaluationAvailability::Absent
                        || self.reads_only_empty_facts(
                            &check.expression,
                            &period,
                            &check.scope,
                            None,
                            &mut empty_path,
                        )?
                    {
                        continue;
                    }
                    results.push(CheckResult {
                        name: check.name.clone(),
                        period,
                        delta: None,
                        passed: false,
                    });
                    continue;
                };
                self.date_kind(
                    &check.expression,
                    &period,
                    &check.scope,
                    None,
                    &format!("check '{}' in {period}", check.name),
                )?;
                let delta = actual_val - check.expect;
                results.push(CheckResult {
                    name: check.name.clone(),
                    period,
                    delta: Some(delta),
                    passed: delta.abs() <= check.tolerance,
                });
            }
        }
        Ok(results)
    }

    fn reads_only_empty_facts(
        &mut self,
        expression: &Expr,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
        path: &mut HashSet<(String, String)>,
    ) -> Result<bool> {
        let mut reads_fact = false;
        let deps = self.active_dependencies(expression, column, scope, current_line)?;
        for dep in deps {
            let Some(dep_line) = dep.line else {
                return Ok(false);
            };
            let key = (dep_line.clone(), dep.column.clone());
            if !path.insert(key.clone()) {
                return Ok(false);
            }
            let res = (|| -> Result<bool> {
                match self.cell_at(&dep_line, &dep.column) {
                    Ok(cell) => {
                        if cell.value.is_some() {
                            return Ok(false);
                        }
                        if let Some(expr) = &cell.expression {
                            let child_scope = cell.scope.as_deref().unwrap_or(scope);
                            if !self.reads_only_empty_facts(
                                expr,
                                &dep.column,
                                child_scope,
                                Some(&dep_line),
                                path,
                            )? {
                                return Ok(false);
                            }
                            reads_fact = true;
                        } else if self.view.facts().contains_key(&dep_line) {
                            reads_fact = true;
                        } else {
                            return Ok(false);
                        }
                        Ok(true)
                    }
                    Err(Error::CircularRef(_)) => Ok(false),
                    Err(e) => Err(e),
                }
            })();
            path.remove(&key);
            if !res? {
                return Ok(false);
            }
        }
        Ok(reads_fact)
    }

    fn resolve(&mut self, line: &str, column: &str) -> Result<ResolvedCell> {
        let sub_key = (line.to_string(), column.to_string());
        if let Some(&substituted) = self.substitutions.get(&sub_key) {
            let units = if let Some(fact) = self.view.facts().get(line)
                && fact.cells.contains_key(column)
            {
                fact.units.clone()
            } else if let Some(over) = self.view.book.cell_overrides.get(&sub_key) {
                over.units
                    .clone()
                    .or_else(|| self.default_units(line, column))
            } else {
                self.default_units(line, column)
            };
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: Some(substituted),
                kind: "trial".to_string(),
                units,
                expression: None,
                formula: None,
                scope: None,
                fact_cell: None,
                note: None,
                omitted: false,
                date: None,
                text: None,
                from_line_formula: false,
            });
        }

        if let Some(fact) = self.view.facts().get(line)
            && let Some(fact_cell) = fact.cells.get(column)
        {
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: if fact.text {
                    None
                } else {
                    Some(fact_cell.value)
                },
                kind: "fact".to_string(),
                units: fact.units.clone(),
                expression: None,
                formula: None,
                scope: None,
                fact_cell: Some(fact_cell.clone()),
                note: fact_cell.note.clone(),
                omitted: false,
                date: Some(fact.date),
                text: fact_cell.text.clone(),
                from_line_formula: false,
            });
        }

        if let Some(cell_override) = self.view.book.cell_overrides.get(&sub_key).cloned() {
            if cell_override.blank {
                return Ok(ResolvedCell {
                    line: line.to_string(),
                    column: column.to_string(),
                    value: None,
                    kind: "blank".to_string(),
                    units: cell_override
                        .units
                        .or_else(|| self.default_units(line, column)),
                    expression: None,
                    formula: None,
                    scope: None,
                    fact_cell: None,
                    note: cell_override.note,
                    omitted: false,
                    date: None,
                    text: None,
                    from_line_formula: false,
                });
            }
            if let Some(val) = cell_override.value {
                return Ok(ResolvedCell {
                    line: line.to_string(),
                    column: column.to_string(),
                    value: Some(val),
                    kind: "fact".to_string(),
                    units: cell_override
                        .units
                        .or_else(|| self.default_units(line, column)),
                    expression: None,
                    formula: None,
                    scope: None,
                    fact_cell: None,
                    note: cell_override.note,
                    omitted: false,
                    date: Some(false),
                    text: None,
                    from_line_formula: false,
                });
            }
            if let Some(expr) = &cell_override.expression {
                let result = self.evaluate(expr, column, &cell_override.scope, Some(line))?;
                let date = match result {
                    None => None,
                    Some(_) => self.date_kind(
                        expr,
                        column,
                        &cell_override.scope,
                        Some(line),
                        &format!("'{line}[{column}]'"),
                    )?,
                };
                return Ok(ResolvedCell {
                    line: line.to_string(),
                    column: column.to_string(),
                    value: result,
                    kind: "formula".to_string(),
                    units: cell_override
                        .units
                        .or_else(|| self.default_units(line, column)),
                    expression: Some(expr.clone()),
                    formula: cell_override.text,
                    scope: Some(cell_override.scope),
                    fact_cell: None,
                    note: cell_override.note,
                    omitted: false,
                    date,
                    text: None,
                    from_line_formula: false,
                });
            }
            let mut inherited = self.resolve_default(line, column)?;
            if let Some(u) = cell_override.units {
                inherited.units = Some(u);
            }
            if let Some(n) = cell_override.note {
                inherited.note = Some(n);
            }
            return Ok(inherited);
        }

        self.resolve_default(line, column)
    }

    fn append_references(
        &self,
        expression: &Expr,
        column: Option<&str>,
        scope: &str,
        current_line: Option<&str>,
        references: &mut Vec<FormulaReference>,
    ) {
        match expression {
            Expr::Ref {
                name,
                column: written_col,
                start,
                length,
                ..
            } => {
                let Some(line) = self.view.book.resolve_self(name, scope, current_line) else {
                    return;
                };
                let resolved_col =
                    self.view
                        .book
                        .reference_column(written_col.as_deref(), column, scope, &line);
                references.push(FormulaReference {
                    start: *start,
                    length: *length,
                    line,
                    column: resolved_col,
                });
            }
            Expr::Range {
                name,
                start,
                length,
                ..
            } => {
                if let Some(range_line) = self.view.book.resolve_self(name, scope, current_line) {
                    references.push(FormulaReference {
                        start: *start,
                        length: *length,
                        line: range_line,
                        column: None,
                    });
                }
            }
            Expr::Prior(inner) => {
                let prior = column.and_then(|c| self.view.book.prior_period(scope, c));
                self.append_references(inner, prior.as_deref(), scope, current_line, references);
            }
            Expr::Unary { operand, .. } => {
                self.append_references(operand, column, scope, current_line, references);
            }
            Expr::Binary { left, right, .. } | Expr::Comparison { left, right, .. } => {
                self.append_references(left, column, scope, current_line, references);
                self.append_references(right, column, scope, current_line, references);
            }
            Expr::Function { arguments, .. } => {
                for arg in arguments {
                    self.append_references(arg, column, scope, current_line, references);
                }
            }
            Expr::Number(_) => {}
        }
    }

    fn append_active_dependencies(
        &mut self,
        expression: &Expr,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
        dependencies: &mut Vec<ActiveDependency>,
    ) -> Result<()> {
        match expression {
            Expr::Number(_) => {}
            Expr::Ref {
                name,
                column: written_col,
                ..
            } => {
                let coord = self.view.book.coordinate(
                    name,
                    written_col.as_deref(),
                    column,
                    scope,
                    current_line,
                );
                let (dep_line, dep_col) = match coord {
                    Some(c) => (Some(c.line), c.column),
                    None => (
                        None,
                        written_col.clone().unwrap_or_else(|| column.to_string()),
                    ),
                };
                dependencies.push(ActiveDependency {
                    reference: name.clone(),
                    line: dep_line,
                    column: dep_col,
                });
            }
            Expr::Range {
                name,
                start_column,
                end_column,
                ..
            } => {
                let Some(range_line) = self.view.book.resolve_self(name, scope, current_line)
                else {
                    dependencies.push(ActiveDependency {
                        reference: name.clone(),
                        line: None,
                        column: column.to_string(),
                    });
                    return Ok(());
                };
                for range_col in
                    self.view
                        .book
                        .columns_in_range(&range_line, start_column, end_column)?
                {
                    dependencies.push(ActiveDependency {
                        reference: name.clone(),
                        line: Some(range_line.clone()),
                        column: range_col,
                    });
                }
            }
            Expr::Prior(inner) => {
                if let Some(prior_col) = self.view.book.prior_period(scope, column) {
                    self.append_active_dependencies(
                        inner,
                        &prior_col,
                        scope,
                        current_line,
                        dependencies,
                    )?;
                }
            }
            Expr::Unary { operand, .. } => {
                self.append_active_dependencies(
                    operand,
                    column,
                    scope,
                    current_line,
                    dependencies,
                )?;
            }
            Expr::Binary { left, right, .. } | Expr::Comparison { left, right, .. } => {
                self.append_active_dependencies(left, column, scope, current_line, dependencies)?;
                self.append_active_dependencies(right, column, scope, current_line, dependencies)?;
            }
            Expr::Function { name, arguments } if name == "if" => {
                let cond = &arguments[0];
                self.append_active_dependencies(cond, column, scope, current_line, dependencies)?;
                if let Some(selected) = self.evaluate(cond, column, scope, current_line)? {
                    let branch = &arguments[if selected == 0.0 { 2 } else { 1 }];
                    self.append_active_dependencies(
                        branch,
                        column,
                        scope,
                        current_line,
                        dependencies,
                    )?;
                }
            }
            Expr::Function { arguments, .. } => {
                for arg in arguments {
                    self.append_active_dependencies(
                        arg,
                        column,
                        scope,
                        current_line,
                        dependencies,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn validate_cell_inner(
        &mut self,
        line: &str,
        column: &str,
        path: &mut HashSet<(String, String)>,
    ) -> Result<()> {
        let coord = (line.to_string(), column.to_string());
        if self.validated.contains(&coord) {
            return Ok(());
        }
        if !path.insert(coord.clone()) {
            return Err(Error::CircularRef(format!(
                "Circular reference resolving '{line}[{column}]'"
            )));
        }

        let res = (|| -> Result<()> {
            let cell = self.cell_at(line, column)?;
            let Some(expr) = &cell.expression else {
                return Ok(());
            };
            let scope = cell.scope.as_deref().unwrap_or(&self.view.scope);
            let deps = self.active_dependencies(expr, column, scope, Some(line))?;
            for dep in deps {
                let Some(dep_line) = dep.line else {
                    if !BookStructure::is_self(&dep.reference) {
                        return Err(Error::InvalidData(format!(
                            "Unknown reference '{}' resolving '{line}[{column}]'",
                            dep.reference
                        )));
                    }
                    continue;
                };
                self.validate_cell_inner(&dep_line, &dep.column, path)?;
            }
            self.validated.insert(coord.clone());
            Ok(())
        })();

        path.remove(&coord);
        res
    }

    fn resolve_default(&mut self, line: &str, column: &str) -> Result<ResolvedCell> {
        if !self.view.facts().contains_key(line) && !self.view.formulas().contains_key(line) {
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: None,
                kind: "missing".to_string(),
                units: self.units(line),
                expression: None,
                formula: None,
                scope: None,
                fact_cell: None,
                note: None,
                omitted: false,
                date: None,
                text: None,
                from_line_formula: false,
            });
        }

        let fact = self.view.facts().get(line).cloned();
        if let Some(ref f) = fact
            && f.text
        {
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: None,
                kind: "missing".to_string(),
                units: f.units.clone(),
                expression: None,
                formula: None,
                scope: None,
                fact_cell: None,
                note: None,
                omitted: false,
                date: None,
                text: None,
                from_line_formula: false,
            });
        }

        if let Some(ref f) = fact
            && f.missing_zero
            && !self.view.column_formulas().contains_key(column)
        {
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: Some(0.0),
                kind: "fact".to_string(),
                units: f.units.clone(),
                expression: None,
                formula: None,
                scope: None,
                fact_cell: None,
                note: None,
                omitted: true,
                date: Some(f.date),
                text: None,
                from_line_formula: false,
            });
        }

        if let Some(cf) = self.column_formula_for(line, column).cloned() {
            let result = self.evaluate(&cf.expression, column, &cf.scope, Some(line))?;
            let date = match result {
                None => None,
                Some(_) => self.date_kind(
                    &cf.expression,
                    column,
                    &cf.scope,
                    Some(line),
                    &format!("'{line}[{column}]'"),
                )?,
            };
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: result,
                kind: "formula".to_string(),
                units: cf.units.or_else(|| self.units(line)),
                expression: Some(cf.expression),
                formula: Some(cf.text),
                scope: Some(cf.scope),
                fact_cell: None,
                note: None,
                omitted: false,
                date,
                text: None,
                from_line_formula: false,
            });
        }

        if let Some(formula) = self.view.formulas().get(line).cloned() {
            let result = self.evaluate(&formula.expression, column, &formula.scope, Some(line))?;
            let date = match result {
                None => None,
                Some(_) => self.date_kind(
                    &formula.expression,
                    column,
                    &formula.scope,
                    Some(line),
                    &format!("'{line}[{column}]'"),
                )?,
            };
            return Ok(ResolvedCell {
                line: line.to_string(),
                column: column.to_string(),
                value: result,
                kind: "formula".to_string(),
                units: formula.units,
                expression: Some(formula.expression),
                formula: Some(formula.text),
                scope: Some(formula.scope),
                fact_cell: None,
                note: formula.cell_notes.get(column).cloned(),
                omitted: false,
                date,
                text: None,
                from_line_formula: true,
            });
        }

        Ok(ResolvedCell {
            line: line.to_string(),
            column: column.to_string(),
            value: None,
            kind: "missing".to_string(),
            units: self.units(line),
            expression: None,
            formula: None,
            scope: None,
            fact_cell: None,
            note: None,
            omitted: false,
            date: fact.map(|f| f.date),
            text: None,
            from_line_formula: false,
        })
    }

    fn default_units(&self, line: &str, column: &str) -> Option<String> {
        if let Some(cf) = self.column_formula_for(line, column) {
            cf.units.clone().or_else(|| self.units(line))
        } else {
            self.units(line)
        }
    }

    fn column_formula_for(&self, line: &str, column: &str) -> Option<&ColumnFormula> {
        let cf = self.view.column_formulas().get(column)?;
        if !cf.facts_only || self.view.facts().contains_key(line) {
            Some(cf)
        } else {
            None
        }
    }

    fn availability(
        &mut self,
        expression: &Expr,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
        path: &mut HashSet<(String, String)>,
    ) -> Result<EvaluationAvailability> {
        match expression {
            Expr::Prior(inner) => {
                let Some(prior_period) = self.view.book.prior_period(scope, column) else {
                    return Ok(EvaluationAvailability::Absent);
                };
                self.availability(inner, &prior_period, scope, current_line, path)
            }
            Expr::Ref {
                name,
                column: written_col,
                ..
            } => {
                let Some(coord) = self.view.book.coordinate(
                    name,
                    written_col.as_deref(),
                    column,
                    scope,
                    current_line,
                ) else {
                    return Ok(EvaluationAvailability::Unresolved);
                };
                let key = (coord.line.clone(), coord.column.clone());
                if !path.insert(key.clone()) {
                    return Ok(EvaluationAvailability::Unresolved);
                }
                let res = match self.cell_at(&coord.line, &coord.column) {
                    Ok(cell) => {
                        if cell.value.is_some() {
                            Ok(EvaluationAvailability::Available)
                        } else if let Some(expr) = &cell.expression {
                            let child_scope = cell.scope.as_deref().unwrap_or(scope);
                            self.availability(
                                expr,
                                &coord.column,
                                child_scope,
                                Some(&coord.line),
                                path,
                            )
                        } else {
                            Ok(EvaluationAvailability::Unresolved)
                        }
                    }
                    Err(Error::CircularRef(_)) => Ok(EvaluationAvailability::Unresolved),
                    Err(e) => Err(e),
                };
                path.remove(&key);
                res
            }
            Expr::Unary { operand, .. } => {
                self.availability(operand, column, scope, current_line, path)
            }
            Expr::Number(_) => Ok(EvaluationAvailability::Available),
            Expr::Binary { left, right, .. } | Expr::Comparison { left, right, .. } => {
                let l = self.availability(left, column, scope, current_line, path)?;
                let r = self.availability(right, column, scope, current_line, path)?;
                let combined = combine_availability(l, r);
                Ok(if combined == EvaluationAvailability::Available {
                    EvaluationAvailability::Unresolved
                } else {
                    combined
                })
            }
            Expr::Function { name, arguments } if name == "if" => {
                let cond = self.evaluate(&arguments[0], column, scope, current_line)?;
                match cond {
                    None => self.availability(&arguments[0], column, scope, current_line, path),
                    Some(c) => self.availability(
                        &arguments[if c != 0.0 { 1 } else { 2 }],
                        column,
                        scope,
                        current_line,
                        path,
                    ),
                }
            }
            Expr::Function { arguments, .. } => {
                let mut availability = EvaluationAvailability::Available;
                for arg in arguments {
                    if let Expr::Range {
                        name,
                        start_column,
                        end_column,
                        ..
                    } = arg
                    {
                        let Some(range_name) =
                            self.view.book.resolve_self(name, scope, current_line)
                        else {
                            return Ok(EvaluationAvailability::Unresolved);
                        };
                        for range_col in self.view.book.columns_in_range(
                            &range_name,
                            start_column,
                            end_column,
                        )? {
                            let synth = Expr::Ref {
                                name: range_name.clone(),
                                column: Some(range_col),
                                start: 0,
                                length: 0,
                                byte_start: 0,
                                byte_end: 0,
                            };
                            let a = self.availability(&synth, column, scope, current_line, path)?;
                            availability = combine_availability(availability, a);
                        }
                    } else {
                        let a = self.availability(arg, column, scope, current_line, path)?;
                        availability = combine_availability(availability, a);
                    }
                }
                Ok(if availability == EvaluationAvailability::Available {
                    EvaluationAvailability::Unresolved
                } else {
                    availability
                })
            }
            Expr::Range { .. } => Ok(EvaluationAvailability::Unresolved),
        }
    }

    fn evaluate_function(
        &mut self,
        name: &str,
        arguments: &[Expr],
        column: &str,
        scope: &str,
        current_line: Option<&str>,
    ) -> Result<Option<f64>> {
        if name == "if" {
            let Some(cond) = self.evaluate(&arguments[0], column, scope, current_line)? else {
                return Ok(None);
            };
            return self.evaluate(
                &arguments[if cond != 0.0 { 1 } else { 2 }],
                column,
                scope,
                current_line,
            );
        }
        if name == "eomonth" {
            let start = self.evaluate(&arguments[0], column, scope, current_line)?;
            let months = self.evaluate(&arguments[1], column, scope, current_line)?;
            return Ok(match (start, months) {
                (Some(s), Some(m)) => Some(Formatter::end_of_month(s, m)),
                _ => None,
            });
        }

        let mut values = Vec::new();
        for arg in arguments {
            if let Expr::Range {
                name: rname,
                start_column,
                end_column,
                ..
            } = arg
            {
                let Some(line_name) = self.view.book.resolve_self(rname, scope, current_line)
                else {
                    return Ok(None);
                };
                self.require_numeric(&line_name)?;
                for range_col in
                    self.view
                        .book
                        .columns_in_range(&line_name, start_column, end_column)?
                {
                    let Some(val) = self.cell_at(&line_name, &range_col)?.value else {
                        return Ok(None);
                    };
                    values.push(val);
                }
                continue;
            }
            let Some(scalar) = self.evaluate(arg, column, scope, current_line)? else {
                return Ok(None);
            };
            values.push(scalar);
        }

        let res = match name {
            "sum" => values.iter().sum(),
            "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
            "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            "average" => values.iter().sum::<f64>() / values.len() as f64,
            "median" => median(&mut values),
            _ => {
                return Err(Error::InvalidData(format!("Unknown function '{name}'")));
            }
        };
        Ok(finite(res))
    }

    fn require_numeric(&self, line: &str) -> Result<()> {
        if let Some(fact) = self.view.facts().get(line)
            && fact.text
        {
            return Err(Error::InvalidData(format!(
                "'{line}' holds text, which a formula cannot read"
            )));
        }
        Ok(())
    }

    fn require_units(&self, cell: &ResolvedCell) -> Result<()> {
        let units = cell
            .units
            .as_deref()
            .or_else(|| self.view.formatter.default_units())
            .unwrap_or("(none)");
        let text_fmt = self.view.formatter.is_text(cell.units.as_deref());
        if cell.text.is_some() && text_fmt == Some(false) {
            return Err(Error::InvalidData(format!(
                "'{}[{}]' holds text but its units '{units}' have no text format",
                cell.line, cell.column
            )));
        }
        if cell.value.is_some() && text_fmt == Some(true) {
            return Err(Error::InvalidData(format!(
                "'{}[{}]' holds a number but its units '{units}' format text",
                cell.line, cell.column
            )));
        }
        if cell.value.is_none() {
            return Ok(());
        }
        let Some(date) = cell.date else {
            return Ok(());
        };
        let Some(formatted) = self.view.formatter.is_date(cell.units.as_deref()) else {
            return Ok(());
        };
        if date == formatted {
            return Ok(());
        }
        if date {
            Err(Error::InvalidData(format!(
                "'{}[{}]' holds a date but its units '{units}' have no date format",
                cell.line, cell.column
            )))
        } else {
            Err(Error::InvalidData(format!(
                "'{}[{}]' holds a number but its units '{units}' format a date",
                cell.line, cell.column
            )))
        }
    }

    fn date_kind(
        &mut self,
        expr: &Expr,
        column: &str,
        scope: &str,
        current_line: Option<&str>,
        where_str: &str,
    ) -> Result<Option<bool>> {
        match expr {
            Expr::Number(_) => Ok(Some(false)),
            Expr::Ref {
                name,
                column: written_col,
                ..
            } => {
                let Some(coord) = self.view.book.coordinate(
                    name,
                    written_col.as_deref(),
                    column,
                    scope,
                    current_line,
                ) else {
                    return Ok(None);
                };
                Ok(self.cell_at(&coord.line, &coord.column)?.date)
            }
            Expr::Prior(inner) => {
                let Some(prior_period) = self.view.book.prior_period(scope, column) else {
                    return Ok(None);
                };
                self.date_kind(inner, &prior_period, scope, current_line, where_str)
            }
            Expr::Unary { operand, .. } => {
                let op = self.date_kind(operand, column, scope, current_line, where_str)?;
                if op == Some(true) {
                    return Err(Error::InvalidData(format!("{where_str} negates a date")));
                }
                Ok(op)
            }
            Expr::Binary { op, left, right } => {
                let l = self.date_kind(left, column, scope, current_line, where_str)?;
                let r = self.date_kind(right, column, scope, current_line, where_str)?;
                if l != Some(true) && r != Some(true) {
                    return Ok(if l.is_none() || r.is_none() {
                        None
                    } else {
                        Some(false)
                    });
                }
                match op {
                    '+' if l == Some(true) && r == Some(true) => {
                        Err(Error::InvalidData(format!("{where_str} adds two dates")))
                    }
                    '+' => Ok(if l.is_none() || r.is_none() {
                        None
                    } else {
                        Some(true)
                    }),
                    '-' if l == Some(true) && r == Some(true) => Ok(Some(false)),
                    '-' if r == Some(true) => Err(Error::InvalidData(format!(
                        "{where_str} subtracts a date from a number"
                    ))),
                    '-' => Ok(if r.is_none() { None } else { Some(true) }),
                    '*' => Err(Error::InvalidData(format!("{where_str} multiplies a date"))),
                    '/' => Err(Error::InvalidData(format!("{where_str} divides a date"))),
                    _ => Err(Error::InvalidData(format!(
                        "{where_str} raises a date to a power"
                    ))),
                }
            }
            Expr::Comparison { left, right, .. } => {
                let l = self.date_kind(left, column, scope, current_line, where_str)?;
                let r = self.date_kind(right, column, scope, current_line, where_str)?;
                if let (Some(lb), Some(rb)) = (l, r)
                    && lb != rb
                {
                    return Err(Error::InvalidData(format!(
                        "{where_str} compares a date with a number"
                    )));
                }
                Ok(Some(false))
            }
            Expr::Function { name, arguments } => {
                self.function_date_kind(name, arguments, column, scope, current_line, where_str)
            }
            Expr::Range { .. } => Ok(None),
        }
    }

    fn function_date_kind(
        &mut self,
        name: &str,
        arguments: &[Expr],
        column: &str,
        scope: &str,
        current_line: Option<&str>,
        where_str: &str,
    ) -> Result<Option<bool>> {
        if name == "if" {
            self.date_kind(&arguments[0], column, scope, current_line, where_str)?;
            let cond = self.evaluate(&arguments[0], column, scope, current_line)?;
            return match cond {
                None => Ok(None),
                Some(c) => self.date_kind(
                    &arguments[if c != 0.0 { 1 } else { 2 }],
                    column,
                    scope,
                    current_line,
                    where_str,
                ),
            };
        }
        if name == "eomonth" {
            let start = self.date_kind(&arguments[0], column, scope, current_line, where_str)?;
            let months = self.date_kind(&arguments[1], column, scope, current_line, where_str)?;
            if start == Some(false) {
                return Err(Error::InvalidData(format!(
                    "{where_str} takes the eomonth of a number"
                )));
            }
            if months == Some(true) {
                return Err(Error::InvalidData(format!(
                    "{where_str} moves eomonth by a date"
                )));
            }
            return Ok(if start.is_none() || months.is_none() {
                None
            } else {
                Some(true)
            });
        }

        let mut kinds = Vec::new();
        for arg in arguments {
            if let Expr::Range {
                name: rname,
                start_column,
                end_column,
                ..
            } = arg
            {
                if let Some(line_name) = self.view.book.resolve_self(rname, scope, current_line) {
                    for range_col in
                        self.view
                            .book
                            .columns_in_range(&line_name, start_column, end_column)?
                    {
                        kinds.push(self.cell_at(&line_name, &range_col)?.date);
                    }
                }
                continue;
            }
            kinds.push(self.date_kind(arg, column, scope, current_line, where_str)?);
        }

        if !kinds.contains(&Some(true)) {
            return Ok(if kinds.contains(&None) {
                None
            } else {
                Some(false)
            });
        }
        if kinds.contains(&Some(false)) {
            return Err(Error::InvalidData(format!(
                "{where_str} mixes dates and numbers in {name}"
            )));
        }
        if name == "min" || name == "max" {
            Ok(if kinds.contains(&None) {
                None
            } else {
                Some(true)
            })
        } else {
            Err(Error::InvalidData(format!(
                "{where_str} takes the {name} of dates"
            )))
        }
    }
}

fn finite(value: f64) -> Option<f64> {
    if value.is_finite() { Some(value) } else { None }
}

fn combine_availability(
    left: EvaluationAvailability,
    right: EvaluationAvailability,
) -> EvaluationAvailability {
    if left == EvaluationAvailability::Unresolved || right == EvaluationAvailability::Unresolved {
        EvaluationAvailability::Unresolved
    } else if left == EvaluationAvailability::Absent || right == EvaluationAvailability::Absent {
        EvaluationAvailability::Absent
    } else {
        EvaluationAvailability::Available
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    let midpoint = values.len() / 2;
    if values.len() % 2 == 1 {
        values[midpoint]
    } else {
        (values[midpoint - 1] + values[midpoint]) / 2.0
    }
}
