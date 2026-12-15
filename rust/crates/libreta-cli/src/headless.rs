use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};
use libreta_core::structure::BookStructure;
use libreta_core::{
    Book, BookFiles, CatalogLoader, Check, CheckPayload, CheckReportPayload, CheckedViewPayload,
    DiskFiles, Engine, Error, GitFiles, LinePayload, PayloadBuilder, ResolvedTable, Result,
    SourceRegionImages, SourceRegionWriter, UnboxedFact, ValuePayloadBuilder, View, ViewCatalog,
    ViewPayload, ViewTablePayload, ViewTablePayloadBuilder, build_html, export_xlsx_bytes,
    resolve_assets_dir, summarize_unboxed, to_json_terminal, unboxed_facts,
};
use libreta_server::InstanceRegistry;
use regex::Regex;

use crate::cli::{CommandLineOptions, HeadlessCommand, ViewQuery};

pub fn run(root: &Path, options: &CommandLineOptions) -> Result<i32> {
    let command = options
        .command
        .expect("headless::run requires a headless command");
    match command {
        HeadlessCommand::Url => run_url(root),
        HeadlessCommand::Export => run_export(
            root,
            options.output.as_deref().expect("export output required"),
            options.at.as_deref(),
        ),
        HeadlessCommand::SetRegions => run_set_regions(
            root,
            options
                .regions_table
                .as_deref()
                .expect("regions table required"),
            options
                .regions_file
                .as_deref()
                .expect("regions file required"),
        ),
        HeadlessCommand::ShowRegions => run_show_regions(
            root,
            options
                .regions_table
                .as_deref()
                .expect("regions table required"),
            options.output.as_deref().expect("output folder required"),
        ),
        _ => {
            let mut stdout = std::io::stdout().lock();
            let mut stderr = std::io::stderr().lock();
            run_with_writers(
                root,
                command,
                options.query.as_ref(),
                options.json,
                options.lines.as_deref(),
                options.at.as_deref(),
                options.names,
                options.verbose,
                options.views.as_deref(),
                &mut stdout,
                &mut stderr,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_with_writers<WOut: Write, WErr: Write>(
    root: &Path,
    command: HeadlessCommand,
    query: Option<&ViewQuery>,
    json: bool,
    lines: Option<&[String]>,
    at: Option<&str>,
    names: bool,
    verbose: bool,
    views: Option<&[String]>,
    out: &mut WOut,
    err: &mut WErr,
) -> Result<i32> {
    let source: Arc<dyn BookFiles> = match at {
        Some(rev) => Arc::new(GitFiles::open(root, rev)?),
        None => Arc::new(DiskFiles),
    };
    let book = Book::load(root, source)?;
    match command {
        HeadlessCommand::List => run_list(&book, json, out),
        HeadlessCommand::Lines => run_lines(&book, lines.unwrap_or(&[]), json, names, out, err),
        HeadlessCommand::Check => run_check(&book, json, verbose, out),
        HeadlessCommand::View => {
            let view_ids: Vec<String> = match views {
                Some(v) => v.to_vec(),
                None => vec![query.expect("view query required").view_id.clone()],
            };
            run_views(&book, &view_ids, json, out)
        }
        HeadlessCommand::Value => {
            let q = query.expect("value query required");
            let catalog = CatalogLoader::load(&book, 1)?;
            let view = load_view(&book, &catalog, &q.view_id)?;
            run_value(&view, q, json, out)
        }
        HeadlessCommand::Url
        | HeadlessCommand::Export
        | HeadlessCommand::SetRegions
        | HeadlessCommand::ShowRegions => Err(Error::InvalidData(
            "Command is not implemented in Milestone 1.".to_string(),
        )),
    }
}

fn run_url(root: &Path) -> Result<i32> {
    let registry = InstanceRegistry::default_registry();
    let Some(running) = registry.find(root) else {
        eprintln!("no server is running {}.", root.display());
        return Ok(1);
    };
    println!("{}", running.url());
    Ok(0)
}

fn run_export(root: &Path, output: &str, at: Option<&str>) -> Result<i32> {
    let source: Arc<dyn BookFiles> = match at {
        Some(rev) => Arc::new(GitFiles::open(root, rev)?),
        None => Arc::new(DiskFiles),
    };
    let is_xlsx = Path::new(output)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("xlsx"));
    if is_xlsx {
        let bytes = export_xlsx_bytes(root, Some(source))?;
        std::fs::write(output, &bytes)?;
    } else {
        let assets = resolve_assets_dir();
        let html = build_html(root, &assets, None, Some(source))?;
        std::fs::write(output, html.as_bytes())?;
    }
    let size_kb = std::fs::metadata(output)?.len() / 1024;
    println!("  wrote {output} ({size_kb} KB)");
    Ok(0)
}

fn run_set_regions(root: &Path, table: &str, file: &str) -> Result<i32> {
    let result = SourceRegionWriter::write(root, table, file)?;
    println!("  wrote {} regions to {table}", result.regions);
    if !result.unboxed.is_empty() {
        println!("  unboxed: {}", summarize_unboxed(&result.unboxed));
    }
    Ok(0)
}

fn run_show_regions(root: &Path, table: &str, output: &str) -> Result<i32> {
    let images = SourceRegionImages::write(root, table, Path::new(output))?;
    let width = images
        .iter()
        .map(|img| img.line.chars().count() + img.period.chars().count() + 2)
        .max()
        .unwrap_or(0);
    let printed_width = images
        .iter()
        .map(|img| img.printed.chars().count())
        .max()
        .unwrap_or(0);
    for image in &images {
        let cell = format!("{}[{}]", image.line, image.period);
        let detail = image
            .file
            .as_deref()
            .or(image.problem.as_deref())
            .unwrap_or("");
        println!(
            "  {cell:<width$}  {:<printed_width$}  {detail}",
            image.printed
        );
    }
    let written = images.iter().filter(|img| img.file.is_some()).count();
    println!("  {written} regions written to {output}");
    let has_problem = images.iter().any(|img| img.problem.is_some());
    Ok(if has_problem { 1 } else { 0 })
}

fn run_list<W: Write>(book: &Book, json: bool, out: &mut W) -> Result<i32> {
    let catalog = CatalogLoader::load(book, 1)?;
    if json {
        let serialized = to_json_terminal(&catalog.views)
            .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
        writeln!(out, "{serialized}")?;
        return Ok(0);
    }
    for entry in &catalog.views {
        writeln!(out, "{}", entry.id)?;
    }
    Ok(0)
}

fn run_lines<WOut: Write, WErr: Write>(
    book: &Book,
    requests: &[String],
    json: bool,
    names_only: bool,
    out: &mut WOut,
    err: &mut WErr,
) -> Result<i32> {
    let resolved = resolve_line_requests(book, requests);
    if names_only {
        return run_line_names(book, &resolved, json, out, err);
    }

    let mut scope_views: HashMap<String, View<'_>> = HashMap::new();
    let mut lines = Vec::with_capacity(resolved.len());
    for (name, error) in resolved {
        if let Some(err_msg) = error {
            lines.push(LinePayload {
                name,
                error: Some(err_msg),
                ..Default::default()
            });
        } else {
            lines.push(read_line(book, &mut scope_views, name));
        }
    }

    if json {
        let serialized = to_json_terminal(&lines)
            .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
        writeln!(out, "{serialized}")?;
    } else {
        for line in &lines {
            if let Some(err_msg) = &line.error {
                writeln!(out, "{}  error: {err_msg}", line.name)?;
                continue;
            }
            let values = populated_values(line).join(", ");
            if values.is_empty() {
                writeln!(out, "{}", line.name)?;
            } else {
                writeln!(out, "{}  {values}", line.name)?;
            }
        }
    }

    let any_error = lines.iter().any(|line| line.error.is_some());
    Ok(if any_error { 1 } else { 0 })
}

fn run_line_names<WOut: Write, WErr: Write>(
    book: &Book,
    resolved: &[(String, Option<String>)],
    json: bool,
    out: &mut WOut,
    err: &mut WErr,
) -> Result<i32> {
    let mut names = Vec::new();
    let mut failed = false;
    for (name, error) in resolved {
        if let Some(err_msg) = error {
            writeln!(err, "{err_msg}")?;
            failed = true;
            continue;
        }
        let Some(canonical) = book.resolve(name, "") else {
            writeln!(err, "Unknown line '{name}'.")?;
            failed = true;
            continue;
        };
        names.push(canonical);
    }

    if json {
        let serialized = to_json_terminal(&names)
            .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
        writeln!(out, "{serialized}")?;
    } else {
        for name in &names {
            writeln!(out, "{name}")?;
        }
    }

    Ok(if failed { 1 } else { 0 })
}

fn resolve_line_requests(book: &Book, requests: &[String]) -> Vec<(String, Option<String>)> {
    let mut all_set: HashSet<String> = HashSet::new();
    let mut all: Vec<String> = Vec::new();
    for name in book.facts.keys().chain(book.formulas.keys()) {
        if all_set.insert(name.clone()) {
            all.push(name.clone());
        }
    }
    all.sort();

    if requests.is_empty() {
        return all.into_iter().map(|name| (name, None)).collect();
    }

    let mut resolved = Vec::new();
    let mut seen = HashSet::new();
    for request in requests {
        if request.contains('*') {
            let pattern = wildcard_regex(request);
            let matches: Vec<&String> = all.iter().filter(|name| pattern.is_match(name)).collect();
            if matches.is_empty() {
                resolved.push((
                    request.clone(),
                    Some(format!("No lines matching '{request}'.")),
                ));
                continue;
            }
            for m in matches {
                if seen.insert(m.clone()) {
                    resolved.push((m.clone(), None));
                }
            }
        } else {
            let name = book.resolve(request, "").unwrap_or_else(|| request.clone());
            if seen.insert(name.clone()) {
                resolved.push((name, None));
            }
        }
    }
    resolved
}

fn wildcard_regex(pattern: &str) -> Regex {
    let normalized = BookStructure::normalize(pattern);
    let escaped = regex::escape(&normalized).replace(r"\*", ".*");
    Regex::new(&format!("^{escaped}$")).expect("escaped wildcard regex is valid")
}

fn populated_values(line: &LinePayload) -> Vec<String> {
    let Some(columns) = line.columns.as_ref() else {
        return Vec::new();
    };
    let Some(display) = line.display.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..columns.len() {
        if line.unresolved.as_ref().and_then(|u| u.get(index)).copied() == Some(true)
            || display.get(index).is_none_or(String::is_empty)
        {
            continue;
        }
        out.push(format!("{} {}", columns[index], display[index]));
    }
    out
}

fn read_line<'a>(
    book: &'a Book,
    views: &mut HashMap<String, View<'a>>,
    name: String,
) -> LinePayload {
    let Some(line) = book.resolve(&name, "") else {
        return LinePayload {
            name: name.clone(),
            error: Some(format!("Unknown line '{name}'.")),
            ..Default::default()
        };
    };

    let result: Result<LinePayload> = (|| {
        let fact = book.facts.get(&line);
        let scope = book
            .scope_of(&line)
            .ok_or_else(|| Error::InvalidData(format!("Unknown line '{name}'.")))?
            .to_string();

        if !views.contains_key(&scope) {
            let folder = book
                .folders_by_scope
                .get(&scope)
                .map(Path::new)
                .unwrap_or(&book.root);
            let view = View::for_check_scope(book, folder)?;
            views.insert(scope.clone(), view);
        }
        let view = &views[&scope];
        let mut engine = Engine::new(view);

        let periods = book.periods_for(&scope);
        let mut seen_keys = HashSet::new();
        let mut calculated = Vec::new();
        for cf in book.column_formulas.values() {
            if seen_keys.insert(cf.key.clone())
                && !periods.contains(&cf.key)
                && let Some(col) = book.resolve_column(&cf.key, &scope)
            {
                calculated.push((cf.key.clone(), col));
            }
        }

        let mut columns = periods.clone();
        for (col_name, _) in &calculated {
            columns.push(col_name.clone());
        }

        let mut cells = Vec::with_capacity(columns.len());
        for col in periods
            .iter()
            .chain(calculated.iter().map(|(_, resolved_col)| resolved_col))
        {
            cells.push(engine.cell_at(&line, col)?);
        }

        let formatter = &view.formatter;
        let units = engine
            .units(&line)
            .or_else(|| formatter.default_units().map(str::to_string));
        let contra = if fact.is_some_and(|f| f.contra) {
            Some(true)
        } else {
            None
        };

        let mut exact = Vec::with_capacity(cells.len());
        let mut display = Vec::with_capacity(cells.len());
        let mut unresolved_flags = Vec::with_capacity(cells.len());
        let mut any_unresolved = false;

        for cell in &cells {
            let ex = match (&cell.text, cell.value) {
                (Some(text), _) => Some(text.clone()),
                (None, None) => None,
                (None, Some(value)) => Some(formatter.exact_for(cell.units.as_deref(), value)?),
            };
            exact.push(ex);
            let is_unresolved = cell.unresolved();
            if is_unresolved {
                any_unresolved = true;
                display.push(formatter.unresolved().to_string());
            } else {
                display.push(PayloadBuilder::display(view, cell, false)?);
            }
            unresolved_flags.push(is_unresolved);
        }

        Ok(LinePayload {
            name: name.clone(),
            error: None,
            label: Some(view.label_of(&line)),
            kind: Some(if fact.is_none() {
                "formula".to_string()
            } else {
                "fact".to_string()
            }),
            units,
            contra,
            columns: Some(columns),
            exact: Some(exact),
            display: Some(display),
            unresolved: if any_unresolved {
                Some(unresolved_flags)
            } else {
                None
            },
        })
    })();

    match result {
        Ok(payload) => payload,
        Err(err @ (Error::InvalidData(_) | Error::CircularRef(_) | Error::Format(_))) => {
            LinePayload {
                name,
                error: Some(err.message()),
                ..Default::default()
            }
        }
        Err(err) => LinePayload {
            name,
            error: Some(err.message()),
            ..Default::default()
        },
    }
}

fn run_check<W: Write>(book: &Book, json: bool, verbose: bool, out: &mut W) -> Result<i32> {
    let catalog = CatalogLoader::load(book, 1)?;
    let mut checked_views: Vec<CheckedViewPayload> = Vec::new();
    let mut checked_scopes: HashSet<String> = HashSet::new();

    for entry in &catalog.views {
        let view = book
            .view(&entry.id)
            .ok_or_else(|| Error::InvalidData(format!("Unknown view '{}'.", entry.id)))?;
        checked_scopes.insert(view.scope.clone());

        let result: Result<(Vec<CheckPayload>, Vec<String>)> = (|| {
            let table = ResolvedTable::build(&view)?;
            let mut missing_set = IndexSet::new();
            for coord in table.coordinates() {
                if !view.facts().contains_key(&coord.line)
                    && !view.formulas().contains_key(&coord.line)
                {
                    missing_set.insert(coord.line);
                }
            }
            let missing: Vec<String> = missing_set.into_iter().collect();

            let mut engine = Engine::new(&view);
            for coord in table.coordinates() {
                if view.facts().contains_key(&coord.line)
                    || view.formulas().contains_key(&coord.line)
                {
                    engine.validate_cell(&coord)?;
                }
            }

            let checks: Vec<Check> = book
                .checks
                .iter()
                .filter(|c| c.scope == view.scope)
                .cloned()
                .collect();
            let check_payloads = ViewTablePayloadBuilder::without_expressions(
                &PayloadBuilder::build_checks(&view, &mut engine, Some(&checks))?,
            );
            Ok((check_payloads, missing))
        })();

        match result {
            Ok((checks, missing)) => checked_views.push(CheckedViewPayload {
                id: entry.id.clone(),
                title: entry.title.clone(),
                error: None,
                checks,
                missing,
            }),
            Err(err) => checked_views.push(CheckedViewPayload {
                id: entry.id.clone(),
                title: entry.title.clone(),
                error: Some(err.message()),
                checks: Vec::new(),
                missing: Vec::new(),
            }),
        }
    }

    let mut orphaned_groups: IndexMap<String, Vec<Check>> = IndexMap::new();
    for check in &book.checks {
        if !checked_scopes.contains(&check.scope) {
            orphaned_groups
                .entry(check.scope.clone())
                .or_default()
                .push(check.clone());
        }
    }

    for (scope, checks) in orphaned_groups {
        let id = scope.replace('.', "/");
        let result: Result<Vec<CheckPayload>> = (|| {
            let folder = book
                .folders_by_scope
                .get(&scope)
                .map(Path::new)
                .unwrap_or(&book.root);
            let view = View::for_check_scope(book, folder)?;
            let mut engine = Engine::new(&view);
            Ok(ViewTablePayloadBuilder::without_expressions(
                &PayloadBuilder::build_checks(&view, &mut engine, Some(&checks))?,
            ))
        })();
        match result {
            Ok(check_payloads) => checked_views.push(CheckedViewPayload {
                id: id.clone(),
                title: id,
                error: None,
                checks: check_payloads,
                missing: Vec::new(),
            }),
            Err(err) => checked_views.push(CheckedViewPayload {
                id: id.clone(),
                title: id,
                error: Some(err.message()),
                checks: Vec::new(),
                missing: Vec::new(),
            }),
        }
    }

    let passed: usize = checked_views
        .iter()
        .map(|v| v.checks.iter().filter(|c| c.passed).count())
        .sum();
    let failed: usize = checked_views
        .iter()
        .map(|v| v.checks.iter().filter(|c| !c.passed).count())
        .sum();
    let errors: usize = checked_views.iter().filter(|v| v.error.is_some()).count();
    let missing_lines: usize = checked_views.iter().map(|v| v.missing.len()).sum();

    let mut repeated: Vec<String> = book
        .formulas
        .values()
        .filter(|formula| {
            !formula.flat
                && formula.expression.pinned()
                && book
                    .periods_for(&formula.scope)
                    .iter()
                    .filter(|column| {
                        !book
                            .cell_overrides
                            .contains_key(&(formula.name.clone(), (*column).clone()))
                    })
                    .count()
                    > 1
        })
        .map(|formula| formula.name.clone())
        .collect();
    repeated.sort();

    let unboxed = unboxed_facts(book);
    let ok = failed == 0 && errors == 0 && missing_lines == 0;

    if json {
        let reported_views: Vec<CheckedViewPayload> = if verbose {
            checked_views
        } else {
            checked_views
                .into_iter()
                .filter(has_problems)
                .map(|mut view| {
                    view.checks.retain(|c| !c.passed);
                    view
                })
                .collect()
        };
        let report = CheckReportPayload {
            ok,
            passed,
            failed,
            errors,
            missing_lines,
            views: reported_views,
            repeated,
            unboxed,
        };
        let serialized = to_json_terminal(&report)
            .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
        writeln!(out, "{serialized}")?;
        return Ok(if ok { 0 } else { 1 });
    }

    let printed_views: Vec<&CheckedViewPayload> = if verbose {
        checked_views.iter().collect()
    } else {
        checked_views.iter().filter(|v| has_problems(v)).collect()
    };
    let width = printed_views
        .iter()
        .map(|v| v.id.chars().count())
        .max()
        .unwrap_or(0);

    for view in &printed_views {
        writeln!(out, "{:<width$}  {}", view.id, summarize_view(view))?;
        for check in view.checks.iter().filter(|c| !c.passed) {
            writeln!(out, "    {}: {}", check.name, deltas(check))?;
        }
        for line in &view.missing {
            writeln!(out, "    missing line: {line}")?;
        }
    }
    for line in &repeated {
        writeln!(
            out,
            "repeated line: {line}, the same in every column; move it to a folder of one column"
        )?;
    }

    let mut unboxed_by_table: IndexMap<&str, Vec<UnboxedFact>> = IndexMap::new();
    for fact in &unboxed {
        unboxed_by_table
            .entry(fact.table.as_str())
            .or_default()
            .push(fact.clone());
    }
    for (table, facts) in &unboxed_by_table {
        writeln!(out, "unboxed: {table} {}", summarize_unboxed(facts))?;
    }

    if !printed_views.is_empty() || !repeated.is_empty() || !unboxed.is_empty() {
        writeln!(out)?;
    }

    let repeated_note = if repeated.is_empty() {
        String::new()
    } else {
        format!(
            ", {} repeated {}",
            repeated.len(),
            plural(repeated.len(), "line")
        )
    };
    let unboxed_note = if unboxed.is_empty() {
        String::new()
    } else {
        format!(
            ", {} unboxed {}",
            unboxed.len(),
            plural(unboxed.len(), "fact")
        )
    };

    writeln!(
        out,
        "{} checks in {} views: {} passed, {} failed, {} {} in error, {} missing {}{}{}",
        passed + failed,
        checked_views.len(),
        passed,
        failed,
        errors,
        plural(errors, "view"),
        missing_lines,
        plural(missing_lines, "line"),
        repeated_note,
        unboxed_note
    )?;

    Ok(if ok { 0 } else { 1 })
}

fn has_problems(view: &CheckedViewPayload) -> bool {
    view.error.is_some() || !view.missing.is_empty() || view.checks.iter().any(|c| !c.passed)
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        word.to_string()
    } else {
        format!("{word}s")
    }
}

fn summarize_view(view: &CheckedViewPayload) -> String {
    if let Some(err) = &view.error {
        return format!("error: {err}");
    }
    let failed = view.checks.iter().filter(|c| !c.passed).count();
    let checks = if view.checks.is_empty() {
        "no checks".to_string()
    } else if failed == 0 {
        format!("{} passed", view.checks.len())
    } else {
        format!("{} passed, {} failed", view.checks.len() - failed, failed)
    };
    if view.missing.is_empty() {
        checks
    } else {
        format!("{checks}, {} missing", view.missing.len())
    }
}

fn deltas(check: &CheckPayload) -> String {
    if check.periods.is_empty() {
        "no period carries its facts".to_string()
    } else {
        check
            .periods
            .iter()
            .zip(check.deltas.iter())
            .map(|(period, delta)| format!("{period} {delta}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn run_views<W: Write>(book: &Book, view_ids: &[String], json: bool, out: &mut W) -> Result<i32> {
    let catalog = CatalogLoader::load(book, 1)?;
    let mut built: Vec<(&str, View<'_>, ViewPayload)> = Vec::with_capacity(view_ids.len());
    for id in view_ids {
        let view = load_view(book, &catalog, id)?;
        let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1)?;
        built.push((id.as_str(), view, payload));
    }

    if json {
        if built.len() == 1 {
            let table = ViewTablePayloadBuilder::build(built[0].0, &built[0].2);
            let serialized = to_json_terminal(&table)
                .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
            writeln!(out, "{serialized}")?;
        } else {
            let tables: Vec<ViewTablePayload> = built
                .iter()
                .map(|(id, _, payload)| ViewTablePayloadBuilder::build(id, payload))
                .collect();
            let serialized = to_json_terminal(&tables)
                .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
            writeln!(out, "{serialized}")?;
        }
    } else {
        for (index, (_, view, payload)) in built.iter().enumerate() {
            if index > 0 {
                writeln!(out)?;
                writeln!(out, "---")?;
                writeln!(out)?;
            }
            write_table(view, payload, out)?;
        }
    }

    Ok(0)
}

fn run_value<W: Write>(view: &View<'_>, query: &ViewQuery, json: bool, out: &mut W) -> Result<i32> {
    let table = ResolvedTable::build(view)?;
    let requested_line = query.line.as_deref().unwrap_or("");
    let requested_col = query.column.as_deref().unwrap_or("");

    let line = view.resolve(requested_line).ok_or_else(|| {
        Error::InvalidData(format!(
            "Unknown line '{requested_line}' in view '{}'.",
            query.view_id
        ))
    })?;
    let column = view
        .book
        .coordinate_column(requested_col, &view.scope, &line);

    let mut position: Option<(usize, usize)> = None;
    for row in 0..table.rows().len() {
        for candidate in 0..table.columns().len() {
            if let Some(coord) = table.coordinate(row, candidate)
                && coord.line == line
                && coord.column == column
            {
                position = Some((row, candidate));
                break;
            }
        }
        if position.is_some() {
            break;
        }
    }

    let Some((row, col_idx)) = position else {
        let mut columns_seen = IndexSet::new();
        for coord in table.coordinates() {
            if coord.line == line {
                columns_seen.insert(short_column(&coord.column, &view.scope).to_string());
            }
        }
        let cols: Vec<String> = columns_seen.into_iter().collect();
        return Err(Error::InvalidData(format!(
            "'{requested_line}[{requested_col}]' is not presented by view '{}'. Columns for this line: {}",
            query.view_id,
            cols.join(", ")
        )));
    };

    let mut engine = Engine::new(view);
    let cell = PayloadBuilder::build_cell(view, &mut engine, &table, row, col_idx)?;
    let unresolved = cell.unresolved || cell.exact.is_none();

    if json {
        let payload = ValuePayloadBuilder::build(view, &mut engine, &query.view_id, &cell);
        let serialized = to_json_terminal(&payload)
            .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;
        writeln!(out, "{serialized}")?;
        return Ok(if unresolved { 1 } else { 0 });
    }

    if unresolved {
        return Err(Error::InvalidData(format!(
            "Value '{requested_line}[{requested_col}]' is unresolved."
        )));
    }

    writeln!(out, "{}", cell.exact.as_deref().unwrap_or(""))?;
    Ok(0)
}

fn short_column<'a>(column: &'a str, scope: &str) -> &'a str {
    if scope.is_empty() {
        return column;
    }
    let prefix = format!("{scope}.");
    column.strip_prefix(&prefix).unwrap_or(column)
}

fn load_view<'a>(book: &'a Book, catalog: &ViewCatalog, id: &str) -> Result<View<'a>> {
    if !catalog.views.iter().any(|entry| entry.id == id) {
        let suggestions = suggest_views(catalog, id);
        let hint = if suggestions.is_empty() {
            String::new()
        } else {
            format!(" Did you mean: {}?", suggestions.join(", "))
        };
        return Err(Error::InvalidData(format!(
            "Unknown view '{id}'.{hint} Run with --list to list all views."
        )));
    }
    book.view(id)
        .ok_or_else(|| Error::InvalidData(format!("Unknown view '{id}'.")))
}

fn suggest_views(catalog: &ViewCatalog, requested: &str) -> Vec<String> {
    let normalized = requested.replace('.', "/").replace('_', "-");
    let norm_lower = normalized.to_ascii_lowercase();
    let suffix = format!("/{norm_lower}");

    let mut matches: Vec<(&str, bool, bool)> = catalog
        .views
        .iter()
        .filter_map(|entry| {
            let cand = entry.id.as_str();
            let cand_lower = cand.to_ascii_lowercase();
            let exact = cand_lower == norm_lower;
            let ends = cand_lower.ends_with(&suffix);
            let contains = cand_lower.contains(&norm_lower) || norm_lower.contains(&cand_lower);
            if exact || ends || contains {
                Some((cand, exact, ends))
            } else {
                None
            }
        })
        .collect();

    matches.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
    matches
        .into_iter()
        .take(5)
        .map(|(cand, _, _)| cand.to_string())
        .collect()
}

fn write_table<W: Write>(view: &View<'_>, payload: &ViewPayload, out: &mut W) -> Result<()> {
    let rows: Vec<&_> = payload
        .rows
        .iter()
        .filter(|row| row.kind != "spacer")
        .collect();
    let prefix = if view.scope.is_empty() {
        String::new()
    } else {
        format!("{}.", view.scope)
    };
    let shorten_scope = !prefix.is_empty() && rows.iter().any(|row| row.name.starts_with(&prefix));

    writeln!(out, "{}", payload.title)?;
    if !payload.subtitle.is_empty() {
        writeln!(out, "{}", payload.subtitle)?;
    }
    if shorten_scope {
        writeln!(out, "Scope: {}", view.scope)?;
    }
    writeln!(out)?;

    let mut kept_columns: Vec<usize> = (0..payload.columns.len())
        .filter(|&index| {
            rows.iter()
                .any(|row| row.cells.get(index).is_some_and(|c| !c.display.is_empty()))
        })
        .collect();
    if kept_columns.is_empty() {
        kept_columns = (0..payload.columns.len()).collect();
    }

    let mut header = vec!["Row".to_string(), "Label".to_string()];
    header.extend(
        kept_columns
            .iter()
            .map(|&index| payload.columns[index].label.clone()),
    );
    write_markdown_row(&header, out)?;
    let separator: Vec<String> = header.iter().map(|_| "---".to_string()).collect();
    write_markdown_row(&separator, out)?;

    for row in &rows {
        let row_name = if shorten_scope {
            row.name.strip_prefix(&prefix).unwrap_or(&row.name)
        } else {
            &row.name
        };
        let mut values = Vec::with_capacity(2 + kept_columns.len());
        values.push(row_name.to_string());
        values.push(row.label.clone());
        for &index in &kept_columns {
            values.push(
                row.cells
                    .get(index)
                    .map(|c| c.display.clone())
                    .unwrap_or_default(),
            );
        }
        write_markdown_row(&values, out)?;
    }

    if payload.checks.is_empty() {
        return Ok(());
    }
    let passed = payload.checks.iter().filter(|c| c.passed).count();
    writeln!(out)?;
    writeln!(
        out,
        "Checks: {} passed, {} failed",
        passed,
        payload.checks.len() - passed
    )?;
    for check in payload.checks.iter().filter(|c| !c.passed) {
        writeln!(out, "- {}: {}", check.name, deltas(check))?;
    }
    Ok(())
}

fn write_markdown_row<W: Write>(values: &[String], out: &mut W) -> Result<()> {
    let escaped: Vec<String> = values.iter().map(|v| escape_markdown(v)).collect();
    writeln!(out, "| {} |", escaped.join(" | "))?;
    Ok(())
}

fn escape_markdown(value: &str) -> String {
    value.replace('|', "\\|").replace(['\r', '\n'], " ")
}
