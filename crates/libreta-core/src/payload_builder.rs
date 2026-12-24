use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use crate::engine::{Engine, ResolvedCell};
use crate::error::{Error, Result};
use crate::expr::Expr;
use crate::formatter::Formatter;
use crate::model::{CellCoordinate, Check, Fact, FactCell};
use crate::payloads::{
    CalculationPayload, CalculationTokenPayload, CellPayload, CheckPayload, ColumnPayload,
    DependentPayload, FormulaPayload, FormulaReferencePayload, RowPayload, SensitivityCellPayload,
    SensitivityInputPayload, SensitivityPayload, SourcePayload, SourceRegionPayload,
    ValueCellPayload, ValuePayload, ValueSourcePayload, ViewPayload, ViewTableCellPayload,
    ViewTableColumnPayload, ViewTablePayload, ViewTableRowPayload,
};
use crate::table::{ResolvedTable, TableEntry};
use crate::view::View;

struct Presentation {
    coordinates: HashSet<CellCoordinate>,
    inline_expansions: bool,
    calculations: IndexMap<String, CalculationPayload>,
    formulas: IndexMap<String, FormulaPayload>,
}

impl Presentation {
    fn new(coords: impl IntoIterator<Item = CellCoordinate>, inline_expansions: bool) -> Self {
        Self {
            coordinates: coords.into_iter().collect(),
            inline_expansions,
            calculations: IndexMap::new(),
            formulas: IndexMap::new(),
        }
    }

    fn shows(&self, line: &str, column: Option<&str>) -> bool {
        column.is_some_and(|c| self.coordinates.contains(&CellCoordinate::new(line, c)))
    }

    fn shows_line(&self, line: &str) -> bool {
        self.coordinates.iter().any(|c| c.line == line)
    }
}

struct LineDetail {
    units: String,
    source_view: Option<String>,
    formula: Option<FormulaPayload>,
    source: Option<SourcePayload>,
    note: Option<String>,
}

struct LinkedCell {
    linked: bool,
    source_view: Option<String>,
    line: Option<String>,
    column: Option<String>,
}

pub struct PayloadBuilder;

impl PayloadBuilder {
    pub fn build(
        view: &View<'_>,
        engine: &mut Engine<'_, '_>,
        version: i64,
    ) -> Result<ViewPayload> {
        let table = ResolvedTable::build(view)?;
        let mut presentation = Presentation::new(table.coordinates(), false);
        let readers = engine.presented_readers();
        let mut rows = Vec::new();
        let mut grid: Vec<Vec<CellCoordinate>> = Vec::new();

        for (index, entry) in table.rows().iter().enumerate() {
            if entry.kind == "spacer" {
                rows.push(RowPayload {
                    name: String::new(),
                    label: String::new(),
                    style: entry.style.clone(),
                    kind: "spacer".to_string(),
                    source_view: None,
                    indent: 0,
                    units: String::new(),
                    cells: Vec::new(),
                    formula: None,
                    source: None,
                    note: None,
                });
                continue;
            }
            if entry.kind == "header" {
                rows.push(RowPayload {
                    name: String::new(),
                    label: entry.label.clone(),
                    style: "header".to_string(),
                    kind: "header".to_string(),
                    source_view: None,
                    indent: 0,
                    units: String::new(),
                    cells: Vec::new(),
                    formula: None,
                    source: None,
                    note: None,
                });
                continue;
            }

            let mut cells = Vec::new();
            let mut coordinates = Vec::new();
            for col_idx in 0..table.columns().len() {
                let coord = table
                    .coordinate(index, col_idx)
                    .expect("non-header/spacer row has coordinate")
                    .clone();
                let resolved = engine.cell_at_coord(&coord)?;
                let line_entry = table.line_entry(index, col_idx);
                let cell_payload = build_cell_payload(
                    view,
                    engine,
                    line_entry,
                    &coord,
                    &resolved,
                    &mut presentation,
                    &readers,
                )?;
                coordinates.push(coord);
                cells.push(cell_payload);
            }

            rows.push(build_row_payload(
                view,
                engine,
                entry,
                &coordinates,
                cells,
                &mut presentation,
            )?);
            grid.push(coordinates);
        }

        let complete = grid.len() == table.rows().len();
        let mut columns = Vec::new();
        for (index, col_entry) in table.columns().iter().enumerate() {
            columns.push(build_column_payload(
                view,
                engine,
                col_entry,
                index,
                if complete { Some(&grid) } else { None },
                &mut presentation,
            )?);
        }

        let mut seen_periods = HashSet::new();
        let mut period_columns = Vec::new();
        for coord in table.coordinates() {
            if !view.book.column_formulas.contains_key(&coord.column)
                && seen_periods.insert(coord.column.clone())
            {
                period_columns.push(coord.column);
            }
        }

        let checks = build_checks_inner(view, engine, None, Some(&mut presentation))?;
        let sensitivities = build_sensitivities(view)?;

        Ok(ViewPayload {
            title: view.presentation.title.clone(),
            subtitle: view.presentation.subtitle.clone(),
            columns,
            period_columns,
            rows,
            checks,
            sensitivities,
            calculations: presentation.calculations,
            formulas: presentation.formulas,
            units: view.formatter.units(),
            error: None,
            version,
        })
    }

    pub fn build_checks(
        view: &View<'_>,
        engine: &mut Engine<'_, '_>,
        requested_checks: Option<&[Check]>,
    ) -> Result<Vec<CheckPayload>> {
        build_checks_inner(view, engine, requested_checks, None)
    }

    pub fn build_cell(
        view: &View<'_>,
        engine: &mut Engine<'_, '_>,
        table: &ResolvedTable,
        row: usize,
        column: usize,
    ) -> Result<CellPayload> {
        let coord = table
            .coordinate(row, column)
            .expect("cell coordinate must exist")
            .clone();
        let mut presentation = Presentation::new(table.coordinates(), true);
        let readers = engine.presented_readers();
        let resolved = engine.cell_at_coord(&coord)?;
        build_cell_payload(
            view,
            engine,
            table.line_entry(row, column),
            &coord,
            &resolved,
            &mut presentation,
            &readers,
        )
    }

    pub fn display(view: &View<'_>, cell: &ResolvedCell, contra: bool) -> Result<String> {
        if let Some(text) = &cell.text {
            return Ok(text.clone());
        }
        let val = cell.value.expect("resolved non-text cell has value");
        let value = if contra { -val } else { val };
        if value == 0.0
            && let Some(zero) = zero_display(view, cell)
        {
            return Ok(zero.to_string());
        }
        view.formatter.format(cell.units.as_deref(), value)
    }
}

pub fn zero_display<'a>(view: &'a View<'_>, cell: &ResolvedCell) -> Option<&'a str> {
    if cell.fact_cell.as_ref().is_some_and(|fc| fc.printed_dash) || cell.omitted {
        return Some(view.formatter.dash());
    }
    if cell.kind == "formula" || cell.fact_cell.is_none() {
        view.formatter.zero()
    } else {
        None
    }
}

fn entry_kind(view: &View<'_>, entry: &TableEntry) -> String {
    if entry.kind != "line" {
        return entry.kind.clone();
    }
    if entry.column.is_some() {
        return "metric".to_string();
    }
    line_kind(view, &entry.name).to_string()
}

fn line_kind(view: &View<'_>, name: &str) -> &'static str {
    if view.facts().contains_key(name) {
        "fact"
    } else if view.formulas().contains_key(name) {
        "formula"
    } else {
        "missing"
    }
}

fn build_column_payload(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    entry: &TableEntry,
    index: usize,
    grid: Option<&Vec<Vec<CellCoordinate>>>,
    presentation: &mut Presentation,
) -> Result<ColumnPayload> {
    let kind = entry_kind(view, entry);
    let mut col = ColumnPayload {
        label: entry.label.clone(),
        kind: kind.clone(),
        name: entry.name.clone(),
        style: entry.style.clone(),
        note: entry.note.clone(),
        source_view: None,
        formula: None,
        source: None,
    };
    let Some(g) = grid else {
        return Ok(col);
    };
    if !matches!(kind.as_str(), "fact" | "formula" | "missing") {
        return Ok(col);
    }
    let col_coords: Vec<CellCoordinate> = g.iter().map(|row| row[index].clone()).collect();
    let detail = build_line_detail(view, engine, entry, &col_coords, presentation)?;
    col.note = detail.note;
    col.source_view = detail.source_view;
    col.formula = detail.formula;
    col.source = detail.source;
    Ok(col)
}

fn build_row_payload(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    entry: &TableEntry,
    coordinates: &[CellCoordinate],
    cells: Vec<CellPayload>,
    presentation: &mut Presentation,
) -> Result<RowPayload> {
    let kind = entry_kind(view, entry);
    let mut row = RowPayload {
        name: entry.name.clone(),
        label: entry.label.clone(),
        style: entry.style.clone(),
        kind: kind.clone(),
        source_view: None,
        indent: entry.indent,
        units: String::new(),
        cells,
        formula: None,
        source: None,
        note: entry.note.clone(),
    };
    if !matches!(kind.as_str(), "fact" | "formula" | "missing") {
        return Ok(row);
    }
    let detail = build_line_detail(view, engine, entry, coordinates, presentation)?;
    row.source_view = detail.source_view;
    row.units = detail.units;
    row.formula = detail.formula;
    row.note = detail.note;
    row.source = detail.source;
    Ok(row)
}

fn build_line_detail(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    entry: &TableEntry,
    coordinates: &[CellCoordinate],
    presentation: &mut Presentation,
) -> Result<LineDetail> {
    let name = &entry.name;
    let fact = view.facts().get(name);
    let formula = view.formulas().get(name);
    let units = engine
        .units(name)
        .or_else(|| view.formatter.default_units().map(str::to_string))
        .unwrap_or_default();
    let line_scope = fact
        .map(|f| f.scope.as_str())
        .or_else(|| formula.map(|f| f.scope.as_str()));
    let sv = source_view(view, name, coordinates, line_scope);
    let formula_payload = match formula {
        None => None,
        Some(f) => {
            let mut path = HashSet::new();
            build_formula_payload(
                view,
                engine,
                Some(&f.text),
                Some(&f.expression),
                &f.scope,
                Some(name),
                None,
                presentation,
                &mut path,
            )?
        }
    };
    let source_payload = fact.and_then(source_from_fact);
    let note = fact
        .and_then(|f| paragraphs(&f.notes))
        .or_else(|| formula.and_then(|f| f.note.clone()));

    Ok(LineDetail {
        units,
        source_view: sv,
        formula: formula_payload,
        source: source_payload,
        note,
    })
}

fn build_cell_payload(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    line_entry: &TableEntry,
    coord: &CellCoordinate,
    cell: &ResolvedCell,
    presentation: &mut Presentation,
    readers: &IndexMap<CellCoordinate, Vec<CellCoordinate>>,
) -> Result<CellPayload> {
    let fact = view.facts().get(&coord.line);
    let formula = view.formulas().get(&coord.line);

    let line_note = cell
        .fact_cell
        .as_ref()
        .and_then(|fc| fc.line_note.clone())
        .or_else(|| {
            if cell.from_line_formula {
                formula.and_then(|f| f.note.clone())
            } else {
                None
            }
        });

    let contra = cell.text.is_none()
        && is_contra(line_entry.sign.as_deref(), fact)?
        && cell.units == engine.units(&coord.line);

    let scope = cell.scope.as_deref().unwrap_or(&view.scope);
    let link = linked_cell_for(view, cell, &coord.line);
    let calculation = match &cell.expression {
        None => None,
        Some(expr) => Some(build_calculation(
            view,
            engine,
            expr,
            scope,
            &coord.line,
            &coord.column,
            presentation,
        )?),
    };

    let display = if cell.unresolved() {
        view.formatter.unresolved().to_string()
    } else {
        PayloadBuilder::display(view, cell, contra)?
    };
    let exact = match (&cell.text, cell.value) {
        (Some(t), _) => Some(t.clone()),
        (None, None) => None,
        (None, Some(v)) => Some(view.formatter.exact_for(cell.units.as_deref(), v)?),
    };

    let mut formula_path = HashSet::new();
    formula_path.insert(coord_key(coord));
    let formula_payload = build_formula_payload(
        view,
        engine,
        cell.formula.as_deref(),
        cell.expression.as_ref(),
        scope,
        Some(&coord.line),
        Some(&coord.column),
        presentation,
        &mut formula_path,
    )?;

    let source_payload = source_from_fact_cell(cell.fact_cell.as_ref(), true)
        .or_else(|| linked_source(engine, &link));

    let mut note_parts = Vec::new();
    if let Some(n) = &cell.note {
        note_parts.push(n.clone());
    }
    if let Some(ln) = line_note {
        note_parts.push(ln);
    }

    let rounded = cell.text.is_none()
        && cell
            .value
            .map(|v| view.formatter.is_rounded(cell.units.as_deref(), v))
            .transpose()?
            .unwrap_or(false);

    let display_exact = if contra
        && cell.text.is_none()
        && let Some(v) = cell.value
        && v != 0.0
    {
        Some(view.formatter.exact_for(cell.units.as_deref(), -v)?)
    } else {
        None
    };

    let dep_list = build_dependents(
        view,
        engine,
        readers.get(coord).map(Vec::as_slice),
        presentation,
    )?;

    Ok(CellPayload {
        line: coord.line.clone(),
        column: coord.column.clone(),
        display,
        exact,
        unresolved: cell.unresolved(),
        kind: cell.kind.clone(),
        linked: link.linked,
        units: cell
            .units
            .clone()
            .or_else(|| view.formatter.default_units().map(str::to_string))
            .unwrap_or_default(),
        formula: formula_payload,
        calculation,
        source: source_payload,
        contra,
        source_view: link.source_view,
        note: paragraphs(&note_parts),
        text: cell.text.is_some(),
        rounded,
        display_exact,
        dependents: dep_list,
    })
}

fn build_dependents(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    readers: Option<&[CellCoordinate]>,
    presentation: &Presentation,
) -> Result<Vec<DependentPayload>> {
    let mut dependents = Vec::new();
    for reader in readers.unwrap_or(&[]) {
        let cell = safe_cell(engine, reader);
        let shown = presentation.shows(&reader.line, Some(&reader.column));
        let source_view = if shown {
            None
        } else {
            view.book
                .presenting_view(&reader.line, Some(&reader.column), &view.id, None)
        };
        let value = match cell.as_ref().and_then(|c| c.value) {
            None => view.formatter.unresolved().to_string(),
            Some(v) => calculation_value(view, cell.as_ref().unwrap().units.as_deref(), v)?,
        };
        dependents.push(DependentPayload {
            line: reader.line.clone(),
            column: reader.column.clone(),
            label: view.label_of(&reader.line),
            column_label: view.column_label(&reader.column),
            value,
            kind: cell
                .map(|c| c.kind)
                .unwrap_or_else(|| "missing".to_string()),
            source_view: source_view.clone(),
            hidden: !shown && source_view.is_none(),
        });
    }
    Ok(dependents)
}

fn build_checks_inner(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    requested_checks: Option<&[Check]>,
    mut presentation: Option<&mut Presentation>,
) -> Result<Vec<CheckPayload>> {
    let checks: Vec<Check> = requested_checks.unwrap_or(&view.checks).to_vec();
    let mut payloads = Vec::new();
    for check in checks {
        let results = engine.run_checks(Some(std::slice::from_ref(&check)))?;
        let expression = match presentation.as_deref_mut() {
            None => None,
            Some(pres) => {
                let mut path = HashSet::new();
                build_formula_payload(
                    view,
                    engine,
                    Some(&check.text),
                    Some(&check.expression),
                    &check.scope,
                    None,
                    None,
                    pres,
                    &mut path,
                )?
            }
        };
        let periods: Vec<String> = results.iter().map(|r| r.period.clone()).collect();
        let deltas: Vec<String> = results
            .iter()
            .map(|r| match r.delta {
                None => "unresolved".to_string(),
                Some(d) => Formatter::exact(d),
            })
            .collect();
        let passed = !results.is_empty() && results.iter().all(|r| r.passed);
        payloads.push(CheckPayload {
            name: check.name,
            formula: check.text,
            periods,
            deltas,
            passed,
            note: check.note,
            expression,
        });
    }
    Ok(payloads)
}

fn build_sensitivities(view: &View<'_>) -> Result<Vec<SensitivityPayload>> {
    let mut payloads = Vec::new();
    for selected in &view.presentation.sensitivities {
        let name = view
            .book
            .resolve_sensitivity(selected, &view.scope)
            .ok_or_else(|| {
                Error::InvalidData(format!(
                    "Unknown sensitivity '{selected}' selected by view '{}'",
                    view.scope
                ))
            })?;
        let sensitivity = &view.book.sensitivities[&name];
        let output_line = resolve_sensitivity_line(
            view,
            &sensitivity.output.line,
            &sensitivity.scope,
            &name,
            "output",
        )?;
        let output_column = resolve_sensitivity_column(
            view,
            &sensitivity.output.column,
            &sensitivity.scope,
            &output_line,
            &name,
            "output",
        )?;

        let mut inputs = Vec::new();
        for input in &sensitivity.inputs {
            let line =
                resolve_sensitivity_line(view, &input.line, &sensitivity.scope, &name, "input")?;
            let column = resolve_sensitivity_column(
                view,
                &input.column,
                &sensitivity.scope,
                &line,
                &name,
                "input",
            )?;
            inputs.push((input, line, column));
        }

        let unique_coords: HashSet<(&str, &str)> = inputs
            .iter()
            .map(|(_, l, c)| (l.as_str(), c.as_str()))
            .collect();
        if unique_coords.len() != inputs.len() {
            return Err(Error::InvalidData(format!(
                "Sensitivity '{name}' repeats an input coordinate"
            )));
        }

        let mut input_payloads = Vec::new();
        let mut base_engine = Engine::new(view);
        for (def, line, column) in &inputs {
            let base_cell = base_engine.cell(line, column)?;
            if base_cell.value.is_none() {
                return Err(Error::InvalidData(format!(
                    "Sensitivity '{name}' input '{line}[{column}]' is unresolved"
                )));
            }
            let label = if def.label.is_empty() {
                view.label_of(line)
            } else {
                def.label.clone()
            };
            let mut displays = Vec::with_capacity(def.values.len());
            for &val in &def.values {
                displays.push(view.formatter.format(base_cell.units.as_deref(), val)?);
            }
            input_payloads.push(SensitivityInputPayload {
                label,
                line: line.clone(),
                column: column.clone(),
                source_view: view
                    .book
                    .presenting_view_including_current(line, column, &view.id),
                units: base_cell
                    .units
                    .or_else(|| view.formatter.default_units().map(str::to_string))
                    .unwrap_or_default(),
                values: def.values.clone(),
                displays,
            });
        }

        let row_values: Vec<f64> = if inputs.len() == 1 {
            vec![0.0]
        } else {
            inputs[1].0.values.clone()
        };

        let mut cells = Vec::new();
        for &row_val in &row_values {
            let mut row = Vec::new();
            for &col_val in &inputs[0].0.values {
                let mut substitutions = HashMap::new();
                substitutions.insert((inputs[0].1.clone(), inputs[0].2.clone()), col_val);
                let mut trial_values = vec![col_val];
                if inputs.len() == 2 {
                    substitutions.insert((inputs[1].1.clone(), inputs[1].2.clone()), row_val);
                    trial_values.push(row_val);
                }

                let mut output: Option<ResolvedCell> = None;
                let mut unavailable_reason: Option<String> = None;
                let mut trial = Engine::with_substitutions(view, substitutions);

                let eval_result: Result<()> = (|| {
                    let valid = match &sensitivity.valid {
                        None => Some(1.0),
                        Some(v) => trial.evaluate(v, &output_column, &sensitivity.scope, None)?,
                    };
                    if valid == Some(0.0) {
                        unavailable_reason = Some(
                            "The trial does not satisfy the sensitivity's valid condition."
                                .to_string(),
                        );
                    } else if valid.is_none() {
                        unavailable_reason = Some(
                            "The sensitivity's valid condition is unresolved for this trial."
                                .to_string(),
                        );
                    } else {
                        let out_cell = trial.cell_at(&output_line, &output_column)?;
                        if out_cell.value.is_none() {
                            unavailable_reason =
                                Some("The output is unresolved for this trial.".to_string());
                        } else {
                            output = Some(out_cell);
                        }
                    }
                    Ok(())
                })();

                if let Err(err) = eval_result {
                    match err {
                        Error::InvalidData(_) | Error::CircularRef(_) | Error::Format(_) => {
                            unavailable_reason =
                                Some(format!("The trial could not be calculated: {err}"));
                        }
                        other => return Err(other),
                    }
                }

                let is_valid = output.as_ref().and_then(|o| o.value).is_some();
                let (display, exact) = if is_valid {
                    let out = output.as_ref().unwrap();
                    let val = out.value.unwrap();
                    (
                        view.formatter
                            .format_calculated(out.units.as_deref(), val)?,
                        Some(Formatter::exact(val)),
                    )
                } else {
                    (view.formatter.unresolved().to_string(), None)
                };

                row.push(SensitivityCellPayload {
                    display,
                    exact,
                    valid: is_valid,
                    inputs: trial_values,
                    unavailable_reason,
                });
            }
            cells.push(row);
        }

        let output_base = base_engine.cell(&output_line, &output_column)?;
        if output_base.value.is_none() {
            return Err(Error::InvalidData(format!(
                "Sensitivity '{name}' output '{output_line}[{output_column}]' is unresolved"
            )));
        }

        payloads.push(SensitivityPayload {
            name: sensitivity.name.clone(),
            title: sensitivity.title.clone(),
            output_label: if sensitivity.output.label.is_empty() {
                view.label_of(&output_line)
            } else {
                sensitivity.output.label.clone()
            },
            output_source_view: view.book.presenting_view_including_current(
                &output_line,
                &output_column,
                &view.id,
            ),
            output_line,
            output_column,
            output_units: output_base
                .units
                .or_else(|| view.formatter.default_units().map(str::to_string))
                .unwrap_or_default(),
            inputs: input_payloads,
            cells,
        });
    }
    Ok(payloads)
}

fn resolve_sensitivity_line(
    view: &View<'_>,
    requested: &str,
    scope: &str,
    sensitivity: &str,
    role: &str,
) -> Result<String> {
    view.book.resolve(requested, scope).ok_or_else(|| {
        Error::InvalidData(format!(
            "Sensitivity '{sensitivity}' has unknown {role} line '{requested}'"
        ))
    })
}

fn resolve_sensitivity_column(
    view: &View<'_>,
    requested: &str,
    scope: &str,
    line: &str,
    sensitivity: &str,
    role: &str,
) -> Result<String> {
    view.book
        .resolve_coordinate_column(requested, scope, line)
        .ok_or_else(|| {
            Error::InvalidData(format!(
                "Sensitivity '{sensitivity}' has unknown {role} column '{requested}' for line '{line}'"
            ))
        })
}

fn is_contra(sign: Option<&str>, fact: Option<&Fact>) -> Result<bool> {
    match sign {
        None => Ok(fact.is_some_and(|f| f.contra)),
        Some("additive") => Ok(false),
        Some("contra") => Ok(true),
        Some(other) => Err(Error::InvalidData(format!("Unknown row sign '{other}'"))),
    }
}

fn linked_cell_for(view: &View<'_>, cell: &ResolvedCell, line: &str) -> LinkedCell {
    let Some(Expr::Ref {
        name,
        column: written_col,
        ..
    }) = &cell.expression
    else {
        return LinkedCell {
            linked: false,
            source_view: None,
            line: None,
            column: None,
        };
    };
    let scope = cell.scope.as_deref().unwrap_or(&view.scope);
    let resolved = view.book.resolve_self(name, scope, Some(line));
    let resolved_scope = resolved.as_deref().and_then(|r| view.book.scope_of(r));
    let linked = resolved_scope.is_some_and(|rs| rs != scope);
    let col = resolved.as_deref().and_then(|r| {
        view.book
            .reference_column(written_col.as_deref(), Some(&cell.column), scope, r)
    });
    let sv = match (resolved.as_deref(), linked) {
        (Some(r), true) => view.book.presenting_view(
            r,
            col.as_deref(),
            &view.id,
            linked_view(view, resolved_scope, scope).as_deref(),
        ),
        _ => None,
    };
    LinkedCell {
        linked,
        source_view: sv,
        line: if linked { resolved } else { None },
        column: if linked { col } else { None },
    }
}

fn linked_source(engine: &mut Engine<'_, '_>, link: &LinkedCell) -> Option<SourcePayload> {
    let (Some(line), Some(col)) = (&link.line, &link.column) else {
        return None;
    };
    let cell = engine.cell_at(line, col).ok()?;
    source_from_fact_cell(cell.fact_cell.as_ref(), true)
}

fn source_view(
    view: &View<'_>,
    line: &str,
    coordinates: &[CellCoordinate],
    scope: Option<&str>,
) -> Option<String> {
    let s = scope?;
    if encloses(s, &view.scope) {
        return None;
    }
    let owned = view.book.view_ids_by_scope.get(s).map(String::as_str);
    coordinates.iter().find_map(|coord| {
        view.book
            .presenting_view(line, Some(&coord.column), &view.id, owned)
    })
}

fn linked_view(view: &View<'_>, scope: Option<&str>, referring_scope: &str) -> Option<String> {
    let s = scope?;
    if s != referring_scope {
        view.book.view_ids_by_scope.get(s).cloned()
    } else {
        None
    }
}

fn encloses(scope: &str, view_scope: &str) -> bool {
    scope.is_empty() || view_scope == scope || view_scope.starts_with(&format!("{scope}."))
}

fn reference_view(
    view: &View<'_>,
    line: &str,
    column: Option<&str>,
    referring_scope: &str,
    shown: bool,
) -> Option<String> {
    let scope = view.book.scope_of(line)?;
    if shown {
        return linked_view(view, Some(scope), referring_scope);
    }
    let owned = if scope == view.scope {
        None
    } else {
        view.book.view_ids_by_scope.get(scope).map(String::as_str)
    };
    view.book.presenting_view(line, column, &view.id, owned)
}

fn coord_key(coord: &CellCoordinate) -> String {
    format!("{}\0{}", coord.line, coord.column)
}

fn paragraphs(notes: &[String]) -> Option<String> {
    if notes.is_empty() {
        None
    } else {
        Some(notes.join("\n\n"))
    }
}

fn source_from_fact(fact: &Fact) -> Option<SourcePayload> {
    let first = fact.cells.values().next()?;
    if fact
        .cells
        .values()
        .all(|c| c.source_path == first.source_path)
    {
        source_from_fact_cell(Some(first), false)
    } else {
        None
    }
}

fn source_from_fact_cell(
    fact_cell: Option<&FactCell>,
    include_region: bool,
) -> Option<SourcePayload> {
    let fc = fact_cell?;
    let region = if include_region {
        fc.source_region.map(|r| SourceRegionPayload {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        })
    } else {
        None
    };
    let note = if fc.source.note.trim().is_empty() {
        None
    } else {
        Some(fc.source.note.trim().to_string())
    };
    Some(SourcePayload {
        table: fc.table_title.clone(),
        url: fc.source.url.clone(),
        image: fc.source_image.clone(),
        region,
        details: fc.source.details.clone().unwrap_or_default(),
        note,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_formula_payload(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    text: Option<&str>,
    expression: Option<&Expr>,
    scope: &str,
    line: Option<&str>,
    column: Option<&str>,
    presentation: &mut Presentation,
    path: &mut HashSet<String>,
) -> Result<Option<FormulaPayload>> {
    let (Some(text), Some(expression)) = (text, expression) else {
        return Ok(None);
    };

    let mut references = Vec::new();
    for r in engine.references(expression, column, scope, line) {
        let shown = match &r.column {
            None => presentation.shows_line(&r.line),
            Some(c) => presentation.shows(&r.line, Some(c)),
        };
        let sv = reference_view(view, &r.line, r.column.as_deref(), scope, shown);
        let linked = !shown && (sv.is_some() || view.book.scope_of(&r.line) != Some(scope));
        let formula_id = if shown {
            None
        } else {
            expansion(
                view,
                engine,
                &r.line,
                r.column.as_deref(),
                presentation,
                path,
            )?
        };
        references.push(FormulaReferencePayload {
            start: r.start,
            length: r.length,
            label: view.label_of(&r.line),
            kind: line_kind(view, &r.line).to_string(),
            line: r.line,
            column: r.column,
            source_view: sv,
            linked,
            formula_id,
        });
    }

    Ok(Some(FormulaPayload {
        text: text.to_string(),
        references,
    }))
}

fn expansion(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    line: &str,
    column: Option<&str>,
    presentation: &mut Presentation,
    path: &mut HashSet<String>,
) -> Result<Option<String>> {
    let Some(col) = column else {
        return Ok(None);
    };
    let coord = CellCoordinate::new(line, col);
    let key = coord_key(&coord);
    if presentation.formulas.contains_key(&key) {
        return Ok(Some(key));
    }
    if !path.insert(key.clone()) {
        return Ok(None);
    }

    let res = (|| -> Result<Option<String>> {
        let Some(cell) = safe_cell(engine, &coord) else {
            return Ok(None);
        };
        let exp = build_formula_payload(
            view,
            engine,
            cell.formula.as_deref(),
            cell.expression.as_ref(),
            cell.scope.as_deref().unwrap_or(&view.scope),
            Some(&coord.line),
            Some(&coord.column),
            presentation,
            path,
        )?;
        let Some(exp) = exp else {
            return Ok(None);
        };
        presentation.formulas.insert(key.clone(), exp);
        Ok(Some(key.clone()))
    })();

    path.remove(&key);
    res
}

fn build_calculation(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    expression: &Expr,
    scope: &str,
    current_line: &str,
    column: &str,
    presentation: &mut Presentation,
) -> Result<CalculationPayload> {
    let mut tokens = Vec::new();
    let mut expansion_path = HashSet::new();
    expansion_path.insert(coord_key(&CellCoordinate::new(current_line, column)));
    append_calculation(
        view,
        engine,
        expression,
        scope,
        current_line,
        Some(column),
        0,
        false,
        '\0',
        presentation,
        &mut expansion_path,
        &mut tokens,
    )?;
    Ok(CalculationPayload { tokens })
}

#[allow(clippy::too_many_arguments)]
fn append_calculation(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    expr: &Expr,
    scope: &str,
    current_line: &str,
    column: Option<&str>,
    parent_precedence: i32,
    right_operand: bool,
    parent_operator: char,
    presentation: &mut Presentation,
    expansion_path: &mut HashSet<String>,
    tokens: &mut Vec<CalculationTokenPayload>,
) -> Result<()> {
    if let Expr::Prior(inner) = expr {
        let prior_column = column.and_then(|c| view.book.prior_period(scope, c));
        let first = tokens.len();
        append_calculation(
            view,
            engine,
            inner,
            scope,
            current_line,
            prior_column.as_deref(),
            parent_precedence,
            right_operand,
            parent_operator,
            presentation,
            expansion_path,
            tokens,
        )?;
        if let Some(col) = column
            && prior_column.is_none()
        {
            for tok in &mut tokens[first..] {
                if tok.dependency.is_some() {
                    tok.missing = Some(format!("no period before {}", view.column_label(col)));
                }
            }
        }
        return Ok(());
    }

    let prec = precedence(expr);
    let parenthesize = prec < parent_precedence
        || (right_operand && prec == parent_precedence && matches!(parent_operator, '-' | '/'))
        || (!right_operand && prec == parent_precedence && parent_operator == '^');
    if parenthesize {
        tokens.push(plain_token("("));
    }

    match expr {
        Expr::Number(n) => {
            tokens.push(plain_token(Formatter::exact(*n)));
        }
        Expr::Ref {
            name,
            column: written_col,
            ..
        } => {
            let coord = column.and_then(|c| {
                view.book
                    .coordinate(name, written_col.as_deref(), c, scope, Some(current_line))
            });
            let dependency = coord
                .as_ref()
                .map(|c| c.line.clone())
                .or_else(|| view.book.resolve_self(name, scope, Some(current_line)))
                .unwrap_or_else(|| name.clone());
            let resolved_col = coord.map(|c| c.column).or_else(|| {
                view.book
                    .reference_column(written_col.as_deref(), column, scope, &dependency)
            });
            tokens.push(reference_token(
                view,
                engine,
                &dependency,
                resolved_col.as_deref(),
                scope,
                presentation,
                expansion_path,
            )?);
        }
        Expr::Range {
            name,
            start_column,
            end_column,
            ..
        } => {
            let range_dep = view
                .book
                .resolve_self(name, scope, Some(current_line))
                .unwrap_or_else(|| name.clone());
            let range_cols = view
                .book
                .columns_in_range(&range_dep, start_column, end_column)?;
            for (idx, rc) in range_cols.iter().enumerate() {
                tokens.push(reference_token(
                    view,
                    engine,
                    &range_dep,
                    Some(rc),
                    scope,
                    presentation,
                    expansion_path,
                )?);
                if idx + 1 < range_cols.len() {
                    tokens.push(plain_token(", "));
                }
            }
        }
        Expr::Unary { op, operand } => {
            tokens.push(plain_token("−"));
            append_calculation(
                view,
                engine,
                operand,
                scope,
                current_line,
                column,
                prec,
                false,
                *op,
                presentation,
                expansion_path,
                tokens,
            )?;
        }
        Expr::Binary { op, left, right } => {
            append_calculation(
                view,
                engine,
                left,
                scope,
                current_line,
                column,
                prec,
                false,
                *op,
                presentation,
                expansion_path,
                tokens,
            )?;
            tokens.push(plain_token(format!(" {} ", operator_symbol(*op))));
            append_calculation(
                view,
                engine,
                right,
                scope,
                current_line,
                column,
                prec,
                true,
                *op,
                presentation,
                expansion_path,
                tokens,
            )?;
        }
        Expr::Comparison { op, left, right } => {
            append_calculation(
                view,
                engine,
                left,
                scope,
                current_line,
                column,
                prec,
                false,
                '\0',
                presentation,
                expansion_path,
                tokens,
            )?;
            tokens.push(plain_token(format!(" {op} ")));
            append_calculation(
                view,
                engine,
                right,
                scope,
                current_line,
                column,
                prec,
                true,
                '\0',
                presentation,
                expansion_path,
                tokens,
            )?;
        }
        Expr::Function { name, arguments } => {
            tokens.push(plain_token(format!("{name}(")));
            if name == "if" {
                append_calculation(
                    view,
                    engine,
                    &arguments[0],
                    scope,
                    current_line,
                    column,
                    0,
                    false,
                    '\0',
                    presentation,
                    expansion_path,
                    tokens,
                )?;
                let cond = match column {
                    None => None,
                    Some(c) => engine.evaluate(&arguments[0], c, scope, Some(current_line))?,
                };
                let selected: isize = match cond {
                    None => -1,
                    Some(v) => {
                        if v == 0.0 {
                            2
                        } else {
                            1
                        }
                    }
                };
                for (idx, arg) in arguments.iter().enumerate().skip(1) {
                    tokens.push(plain_token(", "));
                    if idx as isize == selected {
                        append_calculation(
                            view,
                            engine,
                            arg,
                            scope,
                            current_line,
                            column,
                            0,
                            false,
                            '\0',
                            presentation,
                            expansion_path,
                            tokens,
                        )?;
                    } else {
                        tokens.push(plain_token("not evaluated"));
                    }
                }
                tokens.push(plain_token(")"));
            } else {
                for (idx, arg) in arguments.iter().enumerate() {
                    append_calculation(
                        view,
                        engine,
                        arg,
                        scope,
                        current_line,
                        column,
                        0,
                        false,
                        '\0',
                        presentation,
                        expansion_path,
                        tokens,
                    )?;
                    if idx + 1 < arguments.len() {
                        tokens.push(plain_token(", "));
                    }
                }
                tokens.push(plain_token(")"));
            }
        }
        Expr::Prior(_) => unreachable!(),
    }

    if parenthesize {
        tokens.push(plain_token(")"));
    }
    Ok(())
}

fn plain_token(text: impl Into<String>) -> CalculationTokenPayload {
    CalculationTokenPayload {
        text: text.into(),
        dependency: None,
        column: None,
        column_label: None,
        source_view: None,
        expansion: None,
        expansion_id: None,
        label: None,
        missing: None,
    }
}

fn reference_token(
    view: &View<'_>,
    engine: &mut Engine<'_, '_>,
    dependency: &str,
    column: Option<&str>,
    scope: &str,
    presentation: &mut Presentation,
    expansion_path: &mut HashSet<String>,
) -> Result<CalculationTokenPayload> {
    let cell = column.and_then(|c| safe_cell(engine, &CellCoordinate::new(dependency, c)));
    let text = match cell.as_ref().and_then(|c| c.value) {
        None => view.formatter.unresolved().to_string(),
        Some(v) => calculation_value(view, cell.as_ref().unwrap().units.as_deref(), v)?,
    };
    let shown = presentation.shows(dependency, column);
    let mut exp: Option<Box<CalculationPayload>> = None;
    let mut exp_id: Option<String> = None;

    if !shown
        && let Some(col) = column
        && let Some(c) = &cell
        && let Some(expr) = &c.expression
    {
        let key = coord_key(&CellCoordinate::new(dependency, col));
        let mut built = presentation.calculations.get(&key).cloned();
        if built.is_none() && expansion_path.insert(key.clone()) {
            let mut exp_tokens = Vec::new();
            let exp_scope = c.scope.as_deref().unwrap_or(scope);
            let res = append_calculation(
                view,
                engine,
                expr,
                exp_scope,
                dependency,
                Some(col),
                0,
                false,
                '\0',
                presentation,
                expansion_path,
                &mut exp_tokens,
            );
            expansion_path.remove(&key);
            res?;
            let calc = CalculationPayload { tokens: exp_tokens };
            presentation.calculations.insert(key.clone(), calc.clone());
            built = Some(calc);
        }
        if presentation.inline_expansions {
            exp = built.map(Box::new);
        } else if built.is_some() {
            exp_id = Some(key);
        }
    }

    Ok(CalculationTokenPayload {
        text,
        dependency: Some(dependency.to_string()),
        column: column.map(str::to_string),
        column_label: column.map(|c| view.column_label(c)),
        source_view: reference_view(view, dependency, column, scope, shown),
        expansion: exp,
        expansion_id: exp_id,
        label: Some(view.label_of(dependency)),
        missing: None,
    })
}

fn precedence(expr: &Expr) -> i32 {
    match expr {
        Expr::Comparison { .. } => 0,
        Expr::Binary { op: '+' | '-', .. } => 1,
        Expr::Binary { op: '*' | '/', .. } => 2,
        Expr::Unary { .. } => 3,
        Expr::Binary { op: '^', .. } => 4,
        Expr::Prior(inner) => precedence(inner),
        _ => 5,
    }
}

fn safe_cell(engine: &mut Engine<'_, '_>, coord: &CellCoordinate) -> Option<ResolvedCell> {
    match engine.cell_at_coord(coord) {
        Ok(cell) => Some(cell),
        Err(Error::InvalidData(_) | Error::CircularRef(_) | Error::Format(_)) => None,
        Err(_) => None,
    }
}

fn operator_symbol(op: char) -> char {
    match op {
        '*' => '×',
        '/' => '÷',
        '-' => '−',
        other => other,
    }
}

fn calculation_value(view: &View<'_>, units: Option<&str>, value: f64) -> Result<String> {
    let formatted = view.formatter.format(units, value)?;
    if value < 0.0 && formatted.starts_with('(') && formatted.ends_with(')') {
        Ok(format!("−{}", &formatted[1..formatted.len() - 1]))
    } else {
        Ok(formatted)
    }
}

pub struct ViewTablePayloadBuilder;

impl ViewTablePayloadBuilder {
    pub fn build(id: &str, payload: &ViewPayload) -> ViewTablePayload {
        let columns: Vec<ViewTableColumnPayload> = payload
            .columns
            .iter()
            .map(|c| ViewTableColumnPayload {
                name: c.name.clone(),
                label: c.label.clone(),
            })
            .collect();
        let rows: Vec<ViewTableRowPayload> = payload
            .rows
            .iter()
            .map(|r| Self::row(r, &columns))
            .collect();
        ViewTablePayload {
            id: id.to_string(),
            title: payload.title.clone(),
            subtitle: present(&payload.subtitle),
            columns,
            rows,
            checks: Self::without_expressions(&payload.checks),
            sensitivities: payload.sensitivities.clone(),
        }
    }

    pub fn without_expressions(checks: &[CheckPayload]) -> Vec<CheckPayload> {
        checks
            .iter()
            .map(|c| CheckPayload {
                name: c.name.clone(),
                formula: c.formula.clone(),
                periods: c.periods.clone(),
                deltas: c.deltas.clone(),
                passed: c.passed,
                note: c.note.clone(),
                expression: None,
            })
            .collect()
    }

    fn row(row: &RowPayload, columns: &[ViewTableColumnPayload]) -> ViewTableRowPayload {
        let has_cells = !row.cells.is_empty();
        let elsewhere = row
            .cells
            .iter()
            .enumerate()
            .any(|(i, c)| c.line != row.name || c.column != columns[i].name);
        ViewTableRowPayload {
            name: present(&row.name),
            label: present(&row.label),
            kind: row.kind.clone(),
            style: present(&row.style),
            indent: if row.indent == 0 {
                None
            } else {
                Some(row.indent)
            },
            units: present(&row.units),
            exact: if has_cells {
                Some(row.cells.iter().map(|c| c.exact.clone()).collect())
            } else {
                None
            },
            display: if has_cells {
                Some(row.cells.iter().map(|c| c.display.clone()).collect())
            } else {
                None
            },
            unresolved: if row.cells.iter().any(|c| c.unresolved) {
                Some(row.cells.iter().map(|c| c.unresolved).collect())
            } else {
                None
            },
            contra: if row.cells.iter().any(|c| c.contra) {
                Some(row.cells.iter().map(|c| c.contra).collect())
            } else {
                None
            },
            cells: if elsewhere {
                Some(
                    row.cells
                        .iter()
                        .map(|c| ViewTableCellPayload {
                            line: c.line.clone(),
                            column: c.column.clone(),
                        })
                        .collect(),
                )
            } else {
                None
            },
        }
    }
}

fn present(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

pub struct ValuePayloadBuilder;

impl ValuePayloadBuilder {
    pub fn build(
        view: &View<'_>,
        engine: &mut Engine<'_, '_>,
        view_id: &str,
        cell: &CellPayload,
    ) -> ValuePayload {
        let column_label = view.column_label(&cell.column);
        let dependents = if cell.dependents.is_empty() {
            None
        } else {
            Some(
                cell.dependents
                    .iter()
                    .map(|d| ValueCellPayload {
                        line: d.line.clone(),
                        column: Some(d.column.clone()),
                        label: Some(d.label.clone()),
                        display: Some(d.value.clone()),
                        view: d.source_view.clone(),
                        ..Default::default()
                    })
                    .collect(),
            )
        };
        ValuePayload {
            view: view_id.to_string(),
            line: cell.line.clone(),
            column: cell.column.clone(),
            label: Some(view.label_of(&cell.line)),
            column_label: if column_label == cell.column {
                None
            } else {
                Some(column_label)
            },
            kind: cell.kind.clone(),
            units: if cell.units.is_empty() {
                None
            } else {
                Some(cell.units.clone())
            },
            value: cell.exact.clone(),
            display: cell.display.clone(),
            unresolved: if cell.unresolved { Some(true) } else { None },
            contra: if cell.contra { Some(true) } else { None },
            formula: cell.formula.as_ref().map(|f| f.text.clone()),
            calculation: cell.calculation.as_ref().map(Self::text),
            inputs: cell
                .calculation
                .as_ref()
                .and_then(|c| Self::inputs(engine, c)),
            note: cell.note.clone(),
            source: cell.source.as_ref().map(|s| ValueSourcePayload {
                table: s.table.clone(),
                url: s.url.clone(),
                image: s.image.clone(),
                details: s.details.clone(),
                note: s.note.clone(),
            }),
            dependents,
        }
    }

    fn text(calculation: &CalculationPayload) -> String {
        calculation
            .tokens
            .iter()
            .map(|token| {
                if token.dependency.is_some() && token.text.is_empty() {
                    "?"
                } else {
                    token.text.as_str()
                }
            })
            .collect::<String>()
    }

    fn inputs(
        engine: &mut Engine<'_, '_>,
        calculation: &CalculationPayload,
    ) -> Option<Vec<ValueCellPayload>> {
        let mut seen = HashSet::new();
        let mut inputs = Vec::new();
        for token in &calculation.tokens {
            let Some(dep) = &token.dependency else {
                continue;
            };
            let key = (dep.clone(), token.column.clone());
            if !seen.insert(key) {
                continue;
            }
            let (formula, calc, sub_inputs) = match &token.expansion {
                None => (None, None, None),
                Some(exp) => {
                    let f = engine
                        .cell_at(dep, token.column.as_deref().unwrap_or(""))
                        .ok()
                        .and_then(|c| c.formula);
                    let c = Some(Self::text(exp));
                    let i = Self::inputs(engine, exp);
                    (f, c, i)
                }
            };
            inputs.push(ValueCellPayload {
                line: dep.clone(),
                column: token.column.clone(),
                label: token.label.clone(),
                display: if token.missing.is_none() {
                    Some(token.text.clone())
                } else {
                    None
                },
                view: token.source_view.clone(),
                missing: token.missing.clone(),
                formula,
                calculation: calc,
                inputs: sub_inputs,
            });
        }
        if inputs.is_empty() {
            None
        } else {
            Some(inputs)
        }
    }
}
