use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use libreta_core::{Book, CatalogLoader, Engine, PayloadBuilder, ResolvedTable};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn stats(times_ms: &mut [f64]) -> (f64, f64, f64, f64) {
    times_ms.sort_by(|a, b| a.total_cmp(b));
    let min = times_ms[0];
    let max = times_ms[times_ms.len() - 1];
    let median = times_ms[times_ms.len() / 2];
    let mean = times_ms.iter().sum::<f64>() / times_ms.len() as f64;
    (min, median, mean, max)
}

fn bench_cli(bin: &Path, cwd: &Path, args: &[&str], iters: usize) -> (f64, f64, f64, f64) {
    // 1 warmup
    let warm = Command::new(bin)
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("warmup failed");
    assert!(
        warm.success(),
        "warmup failed for {} {:?}",
        bin.display(),
        args
    );

    let mut times = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        let st = Command::new(bin)
            .args(args)
            .current_dir(cwd)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("bench run failed");
        assert!(
            st.success(),
            "bench run failed for {} {:?}",
            bin.display(),
            args
        );
        times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    stats(&mut times)
}

struct TempBenchDir {
    root: PathBuf,
}

impl TempBenchDir {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }
}

impl Drop for TempBenchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_file(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

/// Generates a synthetic multi-table book:
/// - 4 child books x 10 views each = 40 child views (plus 1 root comparison view = 41 views)
/// - 40 fact tables, 30 fact lines x 12 periods each = 14,400 fact cells
/// - 600 formulas (15 per view) + 5 column formulas + 80 checks
fn generate_synthetic_book(root: &Path) {
    write_file(
        &root.join("formats.yaml"),
        "defaults:\n  decimals: 1\nformats:\n  millions:\n    decimals: 1\n  percent:\n    scale: 100\n    decimals: 1\n    suffix: \"%\"\n",
    );

    let mut nav = String::from(
        "name: Synthetic Multi-Table Benchmark\nshort_name: BENCH\nunits: millions\nnavigation:\n  - comps\n",
    );
    let mut books_cfg = String::from("books:\n");

    let periods = [
        "2015", "2016", "2017", "2018", "2019", "2020", "2021", "2022", "2023", "2024", "2025",
        "2026",
    ];
    let header = format!("line_item,{}\n", periods.join(","));

    for b in 0..4 {
        let bid = format!("unit_{b}");
        nav.push_str(&format!("  - book: {bid}\n"));
        books_cfg.push_str(&format!("  - id: {bid}\n    path: children/{bid}\n"));

        let croot = root.join("children").join(&bid);
        let mut cnav = format!("name: Unit {b}\nshort_name: U{b}\nunits: millions\nnavigation:\n");
        for v in 0..10 {
            let vid = format!("seg_{v}");
            cnav.push_str(&format!("  - {vid}\n"));
            let vdir = croot.join(&vid);

            let mut csv = header.clone();
            let mut fyaml =
                String::from("table:\n  title: Facts\ndefaults:\n  units: millions\nline_items:\n");
            for r in 0..30 {
                let lname = format!("f_{r}");
                csv.push_str(&lname);
                for p in 0..12 {
                    let val = ((b + 1) * (v + 1) * (r + 1) * (p + 1)) as f64 * 1.25;
                    csv.push_str(&format!(",{val:.2}"));
                }
                csv.push('\n');
                fyaml.push_str(&format!("  {lname}:\n    label: Fact {r}\n"));
            }
            write_file(&vdir.join("facts/table.csv"), &csv);
            write_file(&vdir.join("facts/table.yaml"), &fyaml);

            let mut form = String::from("formulas:\n");
            let mut rows = String::new();
            for r in 0..30 {
                rows.push_str(&format!("  - line: f_{r}\n"));
            }
            for k in 0..15 {
                let a = (k * 2) % 30;
                let b_idx = (k * 2 + 1) % 30;
                let expr = if k == 0 {
                    format!("f_{a} + f_{b_idx}")
                } else if k % 3 == 0 {
                    format!("calc_{} / f_{a} - 1", k - 1)
                } else {
                    format!("calc_{} + f_{a} - f_{b_idx}", k - 1)
                };
                let unit = if k % 3 == 0 { "percent" } else { "millions" };
                form.push_str(&format!(
                    "  calc_{k}:\n    formula: {expr}\n    units: {unit}\n"
                ));
                rows.push_str(&format!("  - line: calc_{k}\n"));
            }
            if v == 0 {
                form.push_str(
                    "column_formulas:\n  c1:\n    label: C1\n    formula: self[\"2026\"] - self[\"2025\"]\n  c2:\n    label: C2\n    formula: self[\"2026\"] / self[\"2025\"] - 1\n    units: percent\n  c3:\n    label: C3\n    formula: self[\"2024\"] + self[\"2025\"]\n  c4:\n    label: C4\n    formula: self[\"2020\"] + self[\"2021\"]\n  c5:\n    label: C5\n    formula: self[\"2026\"] - self[\"2015\"]\n",
                );
            }
            write_file(&vdir.join("formulas.yaml"), &form);

            let mut view_yaml = format!(
                "title: Segment {v}\ncolumns: [{}]\nrows:\n{rows}",
                periods.join(", ")
            );
            if v == 0 {
                view_yaml = format!(
                    "title: Segment {v}\ncolumns: [{}, c1, c2, c3, c4, c5]\nrows:\n{rows}",
                    periods.join(", ")
                );
            }
            write_file(&vdir.join("view.yaml"), &view_yaml);

            let checks = "checks:\n  c0:\n    formula: f_0 + f_1 - calc_0\n  c1:\n    formula: (calc_0 + f_2 - f_3) - calc_1\n";
            write_file(&vdir.join("checks.yaml"), checks);
        }
        write_file(&croot.join("book.yaml"), &cnav);
    }

    write_file(&root.join("book.yaml"), &format!("{nav}{books_cfg}"));
    write_file(
        &root.join("comps/view.yaml"),
        "title: Comparison\nrows:\n  - book: unit_0\n  - book: unit_1\n  - book: unit_2\n  - book: unit_3\ncolumns:\n  - line: seg_0.calc_0\n    column: \"2026\"\n    label: Calc 0\n  - line: seg_0.calc_1\n    column: \"2026\"\n    label: Calc 1\n",
    );
}

fn main() {
    let root = repo_root();
    let spacex = root.join("books/spacex");
    let rust_release = root.join("rust/target/release/libreta");
    let cs_debug = root.join("src/Libreta/bin/Debug/net10.0/Libreta");

    println!("=== Libreta Milestone 1 Load-Time Benchmark ===");
    println!("Repo: {}", root.display());

    // 1. In-process Rust on books/spacex
    let t0 = Instant::now();
    let b0 = Book::load_disk(&spacex).unwrap();
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let _ = CatalogLoader::load(&b0, 1).unwrap();

    let mut load_times = Vec::with_capacity(20);
    for _ in 0..20 {
        let t = Instant::now();
        let _ = Book::load_disk(&spacex).unwrap();
        load_times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (lmin, lmed, lmean, lmax) = stats(&mut load_times);

    let mut all_times = Vec::with_capacity(10);
    for _ in 0..10 {
        let t = Instant::now();
        let b = Book::load_disk(&spacex).unwrap();
        let cat = CatalogLoader::load(&b, 1).unwrap();
        for entry in &cat.views {
            let v = b.view(&entry.id).unwrap();
            let mut eng = Engine::new(&v);
            let _ = PayloadBuilder::build(&v, &mut eng, 1).unwrap();
        }
        all_times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (amin, amed, amean, amax) = stats(&mut all_times);

    println!("\n[1] In-Process Rust (books/spacex):");
    println!("  Book::load_disk cold: {cold_ms:.2} ms");
    println!(
        "  Book::load_disk warm (20 runs): min={lmin:.2} ms  median={lmed:.2} ms  mean={lmean:.2} ms  max={lmax:.2} ms"
    );
    println!(
        "  Load+Catalog+All15Views warm (10 runs): min={amin:.2} ms  median={amed:.2} ms  mean={amean:.2} ms  max={amax:.2} ms"
    );

    // Optionally build C# Release into a temp folder (without touching src/Libreta/bin/Release)
    let cs_rel_dir = TempBenchDir::new("libreta-cs-release");
    let cs_rel_build = Command::new("dotnet")
        .args([
            "build",
            "src/Libreta/Libreta.csproj",
            "-c",
            "Release",
            "--no-restore",
            "-o",
            cs_rel_dir.root.to_str().unwrap(),
        ])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let cs_release = cs_rel_dir.root.join("Libreta");
    let has_cs_rel = cs_rel_build.is_ok_and(|s| s.success()) && cs_release.exists();

    // 2. CLI process latency on books/spacex
    if rust_release.exists() && cs_debug.exists() {
        println!("\n[2] CLI Process Latency on books/spacex (15 runs after 1 warmup):");
        for args in [
            vec!["books/spacex", "--list", "--json"],
            vec!["books/spacex", "--check", "--json"],
            vec!["books/spacex", "--lines", "--json"],
            vec!["books/spacex", "--view", "dcf", "--json"],
        ] {
            let (rmin, rmed, rmean, rmax) = bench_cli(&rust_release, &root, &args, 15);
            let (dmin, dmed, dmean, dmax) = bench_cli(&cs_debug, &root, &args, 15);
            println!("  Command: {}", args[1..].join(" "));
            println!(
                "    Rust release : min={rmin:.1} ms  median={rmed:.1} ms  mean={rmean:.1} ms  max={rmax:.1} ms"
            );
            println!(
                "    C# Debug     : min={dmin:.1} ms  median={dmed:.1} ms  mean={dmean:.1} ms  max={dmax:.1} ms  ({:.1}x slower)",
                dmed / rmed
            );
            if has_cs_rel {
                let (cmin, cmed, cmean, cmax) = bench_cli(&cs_release, &root, &args, 15);
                println!(
                    "    C# Release   : min={cmin:.1} ms  median={cmed:.1} ms  mean={cmean:.1} ms  max={cmax:.1} ms  ({:.1}x slower)",
                    cmed / rmed
                );
            }
        }
    } else {
        println!("\n[2] Skipping CLI process comparison (missing rust release or C# binary)");
    }

    // 3. Synthetic multi-table book benchmark
    let synth = TempBenchDir::new("libreta-synth-bench");
    generate_synthetic_book(&synth.root);

    let mut synth_inproc = Vec::with_capacity(10);
    for _ in 0..10 {
        let t = Instant::now();
        let b = Book::load_disk(&synth.root).unwrap();
        let cat = CatalogLoader::load(&b, 1).unwrap();
        for entry in &cat.views {
            let v = b.view(&entry.id).unwrap();
            let table = ResolvedTable::build(&v).unwrap();
            let mut eng = Engine::new(&v);
            for coord in table.coordinates() {
                if v.facts().contains_key(&coord.line) || v.formulas().contains_key(&coord.line) {
                    eng.validate_cell(&coord).unwrap();
                }
            }
            let scope_checks: Vec<_> = b
                .checks
                .iter()
                .filter(|c| c.scope == v.scope)
                .cloned()
                .collect();
            let _ = PayloadBuilder::build_checks(&v, &mut eng, Some(&scope_checks)).unwrap();
        }
        synth_inproc.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (smin, smed, smean, smax) = stats(&mut synth_inproc);
    println!(
        "\n[3] Synthetic Multi-Table Book (41 views, 40 fact tables, 14,400 fact cells, 600 formulas, 80 checks):"
    );
    println!(
        "  In-process Rust Load+Check (10 runs): min={smin:.2} ms  median={smed:.2} ms  mean={smean:.2} ms  max={smax:.2} ms"
    );

    if rust_release.exists() && cs_debug.exists() {
        let synth_arg = synth.root.to_str().unwrap();
        let args = [synth_arg, "--check", "--json"];
        let (rmin, rmed, rmean, rmax) = bench_cli(&rust_release, &root, &args, 5);
        let (dmin, dmed, dmean, dmax) = bench_cli(&cs_debug, &root, &args, 5);
        println!("  CLI --check --json (5 runs):");
        println!(
            "    Rust release : min={rmin:.1} ms  median={rmed:.1} ms  mean={rmean:.1} ms  max={rmax:.1} ms"
        );
        println!(
            "    C# Debug     : min={dmin:.1} ms  median={dmed:.1} ms  mean={dmean:.1} ms  max={dmax:.1} ms  ({:.1}x slower)",
            dmed / rmed
        );
        if has_cs_rel {
            let (cmin, cmed, cmean, cmax) = bench_cli(&cs_release, &root, &args, 5);
            println!(
                "    C# Release   : min={cmin:.1} ms  median={cmed:.1} ms  mean={cmean:.1} ms  max={cmax:.1} ms  ({:.1}x slower)",
                cmed / rmed
            );
        }
    }
}
