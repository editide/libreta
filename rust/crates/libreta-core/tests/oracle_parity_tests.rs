mod common;

use std::collections::HashSet;
use std::process::Command;

use common::repo_root;
use libreta_core::{
    Book, CatalogLoader, CheckReportPayload, CheckedViewPayload, Engine, LinePayload,
    PayloadBuilder, ResolvedTable, ValuePayloadBuilder, View, ViewTablePayloadBuilder,
    summarize_unboxed, to_json_terminal, unboxed_facts,
};

fn oracle_bin() -> std::path::PathBuf {
    repo_root().join("src/Libreta/bin/Debug/net10.0/Libreta")
}

fn run_oracle(args: &[&str]) -> String {
    let bin = oracle_bin();
    let output = Command::new(&bin)
        .args(args)
        .current_dir(repo_root())
        .output()
        .expect("failed to execute C# oracle binary");
    assert!(
        output.status.success(),
        "oracle failed {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_string()
}

#[test]
fn spacex_matches_csharp_oracle_json_byte_for_byte() {
    if !oracle_bin().exists() {
        eprintln!("skipping live oracle parity test: C# binary not built");
        return;
    }

    let spacex = repo_root().join("books/spacex");
    let book = Book::load_disk(&spacex).unwrap();
    let catalog = CatalogLoader::load(&book, 1).unwrap();

    // 1. --list --json
    let rust_list = to_json_terminal(&catalog.views).unwrap();
    let cs_list = run_oracle(&["books/spacex", "--list", "--json"]);
    assert_eq!(rust_list, cs_list, "--list --json mismatch");

    // 2. --view <id> --json for every view in books/spacex
    for entry in &catalog.views {
        let view = book.view(&entry.id).unwrap();
        let mut engine = Engine::new(&view);
        let vp = PayloadBuilder::build(&view, &mut engine, 1).unwrap();
        let table = ViewTablePayloadBuilder::build(&entry.id, &vp);
        let rust_view = to_json_terminal(&table).unwrap();
        let cs_view = run_oracle(&["books/spacex", "--view", &entry.id, "--json"]);
        assert_eq!(rust_view, cs_view, "--view {} --json mismatch", entry.id);
    }

    // 3. --lines --json (all lines)
    let mut all_lines: Vec<String> = book
        .facts
        .keys()
        .chain(book.formulas.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    all_lines.sort();

    let mut line_payloads = Vec::new();
    for name in &all_lines {
        let line = book.resolve(name, "").unwrap();
        let fact = book.facts.get(&line);
        let scope = book.scope_of(&line).unwrap();
        let view = View::for_check_scope(&book, &book.folders_by_scope[scope]).unwrap();
        let mut engine = Engine::new(&view);
        let periods = book.periods_for(scope);
        let mut seen_keys = HashSet::new();
        let mut calculated = Vec::new();
        for cf in book.column_formulas.values() {
            if seen_keys.insert(cf.key.clone())
                && !periods.contains(&cf.key)
                && let Some(resolved_col) = book.resolve_column(&cf.key, scope)
            {
                calculated.push((cf.key.clone(), resolved_col));
            }
        }
        let mut columns = periods.clone();
        columns.extend(calculated.iter().map(|(k, _)| k.clone()));
        let mut exact = Vec::new();
        let mut display = Vec::new();
        let mut unresolved = Vec::new();
        for col in periods.iter().chain(calculated.iter().map(|(_, c)| c)) {
            let cell = engine.cell_at(&line, col).unwrap();
            let ex = match (&cell.text, cell.value) {
                (Some(t), _) => Some(t.clone()),
                (None, None) => None,
                (None, Some(v)) => {
                    Some(view.formatter.exact_for(cell.units.as_deref(), v).unwrap())
                }
            };
            let disp = if cell.unresolved() {
                view.formatter.unresolved().to_string()
            } else {
                PayloadBuilder::display(&view, &cell, false).unwrap()
            };
            exact.push(ex);
            display.push(disp);
            unresolved.push(cell.unresolved());
        }
        let any_unres = unresolved.iter().any(|&u| u);
        line_payloads.push(LinePayload {
            name: name.clone(),
            error: None,
            label: Some(view.label_of(&line)),
            kind: Some(if fact.is_none() { "formula" } else { "fact" }.to_string()),
            units: engine
                .units(&line)
                .or_else(|| view.formatter.default_units().map(str::to_string)),
            contra: if fact.is_some_and(|f| f.contra) {
                Some(true)
            } else {
                None
            },
            columns: Some(columns),
            exact: Some(exact),
            display: Some(display),
            unresolved: if any_unres { Some(unresolved) } else { None },
        });
    }
    let rust_lines = to_json_terminal(&line_payloads).unwrap();
    let cs_lines = run_oracle(&["books/spacex", "--lines", "--json"]);
    assert_eq!(rust_lines, cs_lines, "--lines --json mismatch");

    // 4. --value dcf/wacc beta 2026E --json (and an input / formula cell)
    let wacc_view = book.view("dcf/wacc").unwrap();
    let wacc_table = ResolvedTable::build(&wacc_view).unwrap();
    let line = wacc_view.resolve("wacc").unwrap();
    let col = book.coordinate_column("Value", &wacc_view.scope, &line);
    let mut pos = None;
    for r in 0..wacc_table.rows().len() {
        for c in 0..wacc_table.columns().len() {
            if let Some(coord) = wacc_table.coordinate(r, c)
                && coord.line == line
                && coord.column == col
            {
                pos = Some((r, c));
                break;
            }
        }
    }
    let (r, c) = pos.unwrap();
    let mut wacc_engine = Engine::new(&wacc_view);
    let cell_payload =
        PayloadBuilder::build_cell(&wacc_view, &mut wacc_engine, &wacc_table, r, c).unwrap();
    let val_payload =
        ValuePayloadBuilder::build(&wacc_view, &mut wacc_engine, "dcf/wacc", &cell_payload);
    let rust_value = to_json_terminal(&val_payload).unwrap();
    let cs_value = run_oracle(&[
        "books/spacex",
        "--value",
        "dcf/wacc",
        "wacc",
        "Value",
        "--json",
    ]);
    assert_eq!(
        rust_value, cs_value,
        "--value dcf/wacc wacc Value --json mismatch"
    );

    // 5. --check --json
    let mut checked_views = Vec::new();
    let mut checked_scopes = HashSet::new();
    for entry in &catalog.views {
        let view = book.view(&entry.id).unwrap();
        checked_scopes.insert(view.scope.clone());
        let table = ResolvedTable::build(&view).unwrap();
        let mut engine = Engine::new(&view);
        for coord in table.coordinates() {
            if view.facts().contains_key(&coord.line) || view.formulas().contains_key(&coord.line) {
                engine.validate_cell(&coord).unwrap();
            }
        }
        let scope_checks: Vec<_> = book
            .checks
            .iter()
            .filter(|c| c.scope == view.scope)
            .cloned()
            .collect();
        let checks = ViewTablePayloadBuilder::without_expressions(
            &PayloadBuilder::build_checks(&view, &mut engine, Some(&scope_checks)).unwrap(),
        );
        checked_views.push(CheckedViewPayload {
            id: entry.id.clone(),
            title: entry.title.clone(),
            error: None,
            checks,
            missing: Vec::new(),
        });
    }
    let passed: usize = checked_views
        .iter()
        .map(|v| v.checks.iter().filter(|c| c.passed).count())
        .sum();
    let failed: usize = checked_views
        .iter()
        .map(|v| v.checks.iter().filter(|c| !c.passed).count())
        .sum();
    let unboxed = unboxed_facts(&book);
    let _ = summarize_unboxed(&unboxed);
    let report = CheckReportPayload {
        ok: failed == 0,
        passed,
        failed,
        errors: 0,
        missing_lines: 0,
        views: Vec::new(),
        repeated: Vec::new(),
        unboxed,
    };
    let rust_check = to_json_terminal(&report).unwrap();
    let cs_check = run_oracle(&["books/spacex", "--check", "--json"]);
    assert_eq!(rust_check, cs_check, "--check --json mismatch");
}
