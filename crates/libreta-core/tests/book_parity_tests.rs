mod common;

use std::fs;
use std::process::Command;
use std::sync::Arc;

use common::{TempFolder, ViewFixture};
use libreta_core::{Book, BookFiles, CatalogLoader, Engine, GitFiles, PayloadBuilder, View};

struct Repository {
    folder: TempFolder,
}

impl Repository {
    fn new() -> Self {
        let folder = TempFolder::new();
        let out = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&folder.root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git init failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Self { folder }
    }

    fn write(&self, rel: &str, content: &str) {
        self.folder.write(rel, content);
    }

    fn write_book(&self, folder: &str, fact: &str) {
        self.write(
            &format!("{folder}/book.yaml"),
            "name: Acme\nshort_name: Acme\nnavigation: []\n",
        );
        self.write(
            &format!("{folder}/facts/facts.csv"),
            &format!("line_item,2025\n{fact}"),
        );
        self.write(
            &format!("{folder}/facts/facts.yaml"),
            "table:\n  title: Facts\nline_items:\n  revenue:\n    label: Revenue\n",
        );
    }

    fn commit(&self) {
        for args in [
            vec!["add", "--all"],
            vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--quiet",
                "-m",
                "book",
            ],
        ] {
            let out = Command::new("git")
                .args(&args)
                .current_dir(&self.folder.root)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

struct CompositionFixture {
    folder: TempFolder,
}

impl CompositionFixture {
    fn new() -> Self {
        let folder = TempFolder::new();
        folder.write("formats.yaml", "formats:\n  millions:\n    decimals: 0");
        Self { folder }
    }

    fn join(left: &str, right: &str) -> String {
        if left.is_empty() {
            right.to_string()
        } else {
            format!("{left}/{right}")
        }
    }

    fn write_book(&self, relative: &str, name: &str, remainder: &str) {
        self.folder.write(
            &Self::join(relative, "book.yaml"),
            &format!("name: {name}\nshort_name: {name}\n{remainder}\n"),
        );
    }

    fn write_view(&self, book: &str, view: &str, lines: &str, period: &str) {
        let rows = lines
            .lines()
            .map(|l| format!("  - line: {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        self.folder.write(
            &Self::join(book, &format!("{view}/view.yaml")),
            &format!("title: {view}\ncolumns: [{period}]\nrows:\n{rows}\n"),
        );
    }

    fn write_facts(&self, book: &str, scope: &str, value: i32, period: &str) {
        let folder = Self::join(book, &format!("{scope}/facts"));
        self.folder.write(
            &format!("{folder}/facts.csv"),
            &format!("line_item,{period}\nrevenue,{value}\n"),
        );
        self.folder
            .write_bytes(&format!("{folder}/source.png"), &[1, 2, 3]);
        self.folder.write(
            &format!("{folder}/facts.yaml"),
            "table:\n  title: Facts\nsource:\n  image: source.png\nline_items:\n  revenue:\n    label: Revenue\n",
        );
    }

    fn write_formula(&self, book: &str, scope: &str, name: &str, formula: &str) {
        self.folder.write(
            &Self::join(book, &format!("{scope}/formulas.yaml")),
            &format!("formulas:\n  {name}:\n    formula: {formula}\n"),
        );
    }

    fn write_check(&self, book: &str, scope: &str, formula: &str) {
        self.folder.write(
            &Self::join(book, &format!("{scope}/checks.yaml")),
            &format!("checks:\n  balances:\n    formula: {formula}\n    expect: 0\n"),
        );
    }

    fn write_column_formula(
        &self,
        book: &str,
        scope: &str,
        name: &str,
        label: &str,
        formula: &str,
    ) {
        self.folder.append(
            &Self::join(book, &format!("{scope}/formulas.yaml")),
            &format!("column_formulas:\n  {name}:\n    label: {label}\n    formula: {formula}\n"),
        );
    }
}

struct BookFixture {
    folder: TempFolder,
}

impl BookFixture {
    fn new(csv: &str, extra_metadata: &str, metadata: Option<&str>) -> Self {
        let folder = TempFolder::new();
        folder.write(
            "book.yaml",
            "name: Test\nshort_name: Test\nnavigation: []\n",
        );
        folder.write("facts/facts.csv", csv);
        let default_meta = format!(
            "table:\n  title: Facts\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n{extra_metadata}\n"
        );
        folder.write("facts/facts.yaml", metadata.unwrap_or(&default_meta));
        Self { folder }
    }

    fn write_fact_table(&self, name: &str, csv: &str, metadata: &str) {
        self.folder.write(&format!("facts/{name}.csv"), csv);
        self.folder.write(&format!("facts/{name}.yaml"), metadata);
    }
}

// =====================================================================
// BookAtRevisionTests parity
// =====================================================================

#[test]
fn git_files_lists_folders_nested_at_any_depth() {
    let repo = Repository::new();
    repo.write("a/b/c/deep.yaml", "x: 1");
    repo.write("a/shallow.yaml", "x: 1");
    repo.commit();

    let files = GitFiles::open(&repo.folder.root, "HEAD").unwrap();
    assert_eq!(
        files.directories(&repo.folder.root).unwrap(),
        vec![repo.folder.path_to("a")]
    );
    assert_eq!(
        files.directories(&repo.folder.path_to("a")).unwrap(),
        vec![repo.folder.path_to("a/b")]
    );
    assert_eq!(
        files.directories(&repo.folder.path_to("a/b")).unwrap(),
        vec![repo.folder.path_to("a/b/c")]
    );
    assert_eq!(
        files.files(&repo.folder.path_to("a"), "*.yaml").unwrap(),
        vec![repo.folder.path_to("a/shallow.yaml")]
    );
    assert!(files.directory_exists(&repo.folder.path_to("a/b")));
    assert!(!files.directory_exists(&repo.folder.path_to("a/z")));
}

#[test]
fn git_files_reads_committed_book_ignoring_dirty_working_tree_and_deleted_files() {
    let repo = Repository::new();
    repo.write("formats.yaml", "formats:\n  millions:\n    decimals: 2\n");
    repo.write_book("books/acme", "revenue,100");
    repo.commit();
    repo.write("books/acme/facts/facts.csv", "line_item,2025\nrevenue,200");
    repo.write("books/acme/facts/later.csv", "line_item,2025\ncost,5");
    repo.write(
        "books/acme/facts/later.yaml",
        "table:\n  title: Later\nline_items:\n  cost:\n    label: Cost\n",
    );
    fs::remove_file(repo.folder.path_to("formats.yaml")).unwrap();

    let files = Arc::new(GitFiles::open(&repo.folder.path_to("books/acme"), "HEAD").unwrap());
    let book = Book::load(&repo.folder.path_to("books/acme"), files).unwrap();
    let view = View::for_line(&book, "revenue").unwrap();
    let mut engine = Engine::new(&view);
    assert_eq!(engine.cell("revenue", "2025").unwrap().value, Some(100.0));
    assert!(!book.facts.contains_key("cost"));
    assert_eq!(
        view.formatter.format(Some("millions"), 100.0).unwrap(),
        "100.00"
    );
}

// =====================================================================
// BookCompositionTests parity
// =====================================================================

#[test]
fn loads_a_child_standalone_and_composed_without_rebinding_local_references() {
    let f = CompositionFixture::new();
    f.write_book(
        "",
        "Parent",
        "navigation: [summary]\nbooks:\n  - id: alpha\n    path: children/alpha",
    );
    f.write_formula(
        "",
        "summary",
        "child_result",
        "alpha::analysis.revenue[\"double\"]",
    );
    f.write_view("", "summary", "child_result", "2025");
    f.write_book("children/alpha", "Alpha", "navigation: [analysis]");
    f.write_facts("children/alpha", "analysis", 7, "2025");
    f.write_formula("children/alpha", "analysis", "doubled", "revenue * 2");
    f.write_column_formula(
        "children/alpha",
        "analysis",
        "double",
        "Double",
        "self[\"2025\"] * 2",
    );
    f.write_check("children/alpha", "analysis", "doubled - 14");
    f.write_view("children/alpha", "analysis", "doubled", "2025");

    let standalone = Book::load_disk(&f.folder.path_to("children/alpha")).unwrap();
    let standalone_view =
        View::load(&standalone, &f.folder.path_to("children/alpha/analysis")).unwrap();
    let composed = Book::load_disk(&f.folder.root).unwrap();
    let composed_view = View::load(&composed, &f.folder.path_to("summary")).unwrap();
    let composed_child_view =
        View::load(&composed, &f.folder.path_to("children/alpha/analysis")).unwrap();

    assert_eq!(
        Engine::new(&standalone_view)
            .value("doubled", "2025")
            .unwrap(),
        Some(14.0)
    );
    assert_eq!(
        Engine::new(&composed_view)
            .value("child_result", "2025")
            .unwrap(),
        Some(14.0)
    );
    assert!(composed.facts.contains_key("alpha::analysis.revenue"));
    assert!(composed.formulas.contains_key("alpha::analysis.doubled"));
    assert_eq!(
        standalone.facts["analysis.revenue"].cells["2025"].source_image,
        "analysis/facts/source.png"
    );
    assert_eq!(
        composed.facts["alpha::analysis.revenue"].cells["2025"].source_image,
        "children/alpha/analysis/facts/source.png"
    );
    let checks = PayloadBuilder::build_checks(
        &composed_child_view,
        &mut Engine::new(&composed_child_view),
        None,
    )
    .unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].passed);
}

#[test]
fn keeps_identically_named_child_lines_distinct() {
    let f = CompositionFixture::new();
    f.write_book(
        "",
        "Parent",
        "navigation: [summary]\nbooks:\n  - id: alpha\n    path: children/alpha\n  - id: beta\n    path: children/beta",
    );
    f.write_view(
        "",
        "summary",
        "alpha::analysis.revenue\nbeta::analysis.revenue",
        "2025",
    );
    f.write_book("children/alpha", "Alpha", "navigation: [analysis]");
    f.write_book("children/beta", "Beta", "navigation: [analysis]");
    f.write_facts("children/alpha", "analysis", 7, "2025");
    f.write_facts("children/beta", "analysis", 11, "2025");
    f.write_view("children/alpha", "analysis", "revenue", "2025");
    f.write_view("children/beta", "analysis", "revenue", "2025");

    let book = Book::load_disk(&f.folder.root).unwrap();
    assert_eq!(
        book.facts["alpha::analysis.revenue"].cells["2025"].value,
        7.0
    );
    assert_eq!(
        book.facts["beta::analysis.revenue"].cells["2025"].value,
        11.0
    );
}

#[test]
fn excludes_undeclared_descendant_books_from_loading_and_catalog_discovery() {
    let f = CompositionFixture::new();
    f.write_book("", "Parent", "navigation: [summary]");
    f.write_view("", "summary", "total", "2025");
    f.write_formula("", "summary", "total", "1");
    f.write_book("children/broken", "Broken", "navigation: [missing]");
    f.write_formula("children/broken", "bad", "broken", "(");

    let book = Book::load_disk(&f.folder.root).unwrap();
    let catalog = CatalogLoader::load(&Book::load_disk(&f.folder.root).unwrap(), 1).unwrap();

    assert!(book.formulas.contains_key("summary.total"));
    assert!(!book.formulas.keys().any(|k| k.contains("broken")));
    assert_eq!(
        catalog
            .views
            .iter()
            .map(|v| v.id.as_str())
            .collect::<Vec<_>>(),
        vec!["summary"]
    );
}

#[test]
fn places_an_included_child_navigation_subtree_only_when_requested() {
    let f = CompositionFixture::new();
    f.write_book(
        "",
        "Collection",
        "navigation:\n  - overview\n  - book: alpha\nbooks:\n  - id: alpha\n    path: children/alpha",
    );
    f.write_view("", "overview", "total", "2025");
    f.write_formula("", "overview", "total", "1");
    f.write_book("children/alpha", "Alpha", "navigation: [analysis]");
    f.write_facts("children/alpha", "analysis", 7, "2025");
    f.write_view("children/alpha", "analysis", "revenue", "2025");

    let catalog = CatalogLoader::load(&Book::load_disk(&f.folder.root).unwrap(), 1).unwrap();
    assert_eq!(catalog.name, "Collection");
    assert_eq!(catalog.short_name, "Collection");
    assert_eq!(
        catalog
            .views
            .iter()
            .map(|v| v.id.as_str())
            .collect::<Vec<_>>(),
        vec!["overview", "alpha/analysis"]
    );
}

#[test]
fn inherits_metadata_defaults_within_each_owning_book() {
    let f = CompositionFixture::new();
    f.write_book(
        "",
        "Parent",
        "units: millions\nidentifiers:\n  project: parent-1\nnavigation: [summary]\nbooks:\n  - id: alpha\n    path: children/alpha",
    );
    f.write_formula("", "summary", "total", "1");
    f.write_view("", "summary", "total", "2025");
    f.write_book(
        "children/alpha",
        "Alpha",
        "units: percent\nnavigation: [analysis]",
    );
    f.write_facts("children/alpha", "analysis", 7, "2025");
    f.write_formula("children/alpha", "analysis", "doubled", "revenue * 2");
    f.write_view("children/alpha", "analysis", "doubled", "2025");

    let book = Book::load_disk(&f.folder.root).unwrap();
    let parent = &book.structure.definition.file;
    let child_fact = &book.facts["alpha::analysis.revenue"];

    assert_eq!(parent.short_name, "Parent");
    assert_eq!(parent.identifiers["project"], "parent-1");
    assert_eq!(
        book.formulas["summary.total"].units.as_deref(),
        Some("millions")
    );
    assert_eq!(child_fact.units.as_deref(), Some("percent"));
    assert_eq!(
        book.formulas["alpha::analysis.doubled"].units.as_deref(),
        Some("percent")
    );
}

#[test]
fn keeps_check_periods_inside_the_book_that_owns_the_check() {
    let f = CompositionFixture::new();
    f.write_book(
        "",
        "Parent",
        "navigation: [summary]\nbooks:\n  - id: alpha\n    path: children/alpha",
    );
    f.write_formula("", "summary", "total", "1");
    f.write_view("", "summary", "total", "2025");
    f.write_book("children/alpha", "Alpha", "navigation: [analysis]");
    f.write_facts("children/alpha", "analysis", 7, "2024");
    f.write_view("children/alpha", "analysis", "revenue", "2024");

    let book = Book::load_disk(&f.folder.root).unwrap();
    assert_eq!(book.check_periods(""), vec!["2025"]);
    assert_eq!(book.check_periods("alpha"), vec!["2024"]);
}

// =====================================================================
// BookLoadingTests parity
// =====================================================================

#[test]
fn loads_fact_values_using_invariant_culture_and_iso_dates() {
    let f1 = BookFixture::new("line_item,2025\nrevenue,1.5", "", None);
    let b1 = Book::load_disk(&f1.folder.root).unwrap();
    assert_eq!(b1.facts["revenue"].cells["2025"].value, 1.5);

    let f2 = BookFixture::new("line_item,2025\nrevenue,2026-06-30", "", None);
    let b2 = Book::load_disk(&f2.folder.root).unwrap();
    assert_eq!(b2.facts["revenue"].cells["2025"].value, 46203.0);
}

#[test]
fn rejects_unknown_yaml_properties_with_the_file_name() {
    let f = BookFixture::new("line_item,2025\nrevenue,1", "mystery: value", None);
    let err = Book::load_disk(&f.folder.root).err().unwrap().message();
    assert!(err.contains("facts.yaml"), "got: {err}");
    assert!(err.contains("mystery"), "got: {err}");
}

#[test]
fn rejects_removed_fact_table_metadata() {
    for (entry, prop) in [
        ("id: operations", "id"),
        ("periods: [2024, 2025]", "periods"),
        ("period_type: fiscal_year", "period_type"),
    ] {
        let meta = format!(
            "table:\n  title: Facts\n  {entry}\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n"
        );
        let f = BookFixture::new("line_item,2025\nrevenue,1", "", Some(&meta));
        let err = Book::load_disk(&f.folder.root).err().unwrap().message();
        assert!(err.contains("facts.yaml"), "got: {err}");
        assert!(err.contains(prop), "got: {err}");
    }
}

#[test]
fn rejects_invalid_fact_conventions() {
    for (prop, val) in [("printed", "backwards"), ("sign", "negative")] {
        let meta = format!(
            "table:\n  title: Facts\ndefaults:\n  units: millions\n  {prop}: {val}\nline_items:\n  revenue:\n    label: Revenue\n"
        );
        let f = BookFixture::new("line_item,2025\nrevenue,1", "", Some(&meta));
        let err = Book::load_disk(&f.folder.root).err().unwrap().message();
        assert!(err.contains("facts.yaml"), "got: {err}");
        assert!(err.contains(prop), "got: {err}");
        assert!(err.contains(val), "got: {err}");
    }
}

#[test]
fn rejects_duplicate_csv_periods_wrong_cell_counts_and_malformed_values() {
    let f_dup = BookFixture::new("line_item,2025,2025\nrevenue,1,2", "", None);
    let err_dup = Book::load_disk(&f_dup.folder.root).err().unwrap().message();
    assert!(err_dup.contains("facts.csv:1"), "got: {err_dup}");
    assert!(
        err_dup
            .to_ascii_lowercase()
            .contains("duplicate period '2025'"),
        "got: {err_dup}"
    );

    for (csv, actual) in [
        ("line_item,2024,2025\nrevenue,1", 2),
        ("line_item,2025\nrevenue,1,2", 3),
    ] {
        let f = BookFixture::new(csv, "", None);
        let err = Book::load_disk(&f.folder.root).err().unwrap().message();
        assert!(err.contains("facts.csv:2"), "got: {err}");
        assert!(err.contains(&format!("found {actual}")), "got: {err}");
    }

    let f_bad = BookFixture::new("line_item,2025\nrevenue,nope", "", None);
    let err_bad = Book::load_disk(&f_bad.folder.root).err().unwrap().message();
    assert!(err_bad.contains("facts.csv:2"), "got: {err_bad}");
    assert!(err_bad.contains("revenue[2025]"), "got: {err_bad}");
    assert!(err_bad.contains("nope"), "got: {err_bad}");
}

#[test]
fn resolves_source_images_and_nested_fact_tables() {
    let meta = "\
table:\n  title: Facts\nsource:\n  image: evidence.webp\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    image_regions:\n      2025: { x: 10, y: 20, width: 30, height: 40 }\n";
    let f = BookFixture::new("line_item,2025\nrevenue,1", "", Some(meta));
    f.folder.write_bytes("facts/evidence.webp", &[1, 2, 3]);
    let book = Book::load_disk(&f.folder.root).unwrap();
    let cell = &book.facts["revenue"].cells["2025"];
    assert_eq!(cell.source_image, "facts/evidence.webp");
    let region = cell.source_region.unwrap();
    assert_eq!(
        (region.x, region.y, region.width, region.height),
        (10, 20, 30, 40)
    );

    // Nested fact table in owning facts scope
    let f_nested = BookFixture::new("line_item,2025\nrevenue,1", "", None);
    f_nested.folder.write(
        "analysis/facts/2025-10-k/operations/statement.csv",
        "line_item,2025\noperating_income,42\n",
    );
    f_nested.folder.write(
        "analysis/facts/2025-10-k/operations/statement.yaml",
        "table:\n  title: Operations\nsource:\n  image: statement.png\ndefaults:\n  units: millions\nline_items:\n  operating_income:\n    label: Operating income\n",
    );
    f_nested.folder.write_bytes(
        "analysis/facts/2025-10-k/operations/statement.png",
        &[1, 2, 3],
    );
    let b_nested = Book::load_disk(&f_nested.folder.root).unwrap();
    let op = &b_nested.facts["analysis.operating_income"];
    assert_eq!(op.scope, "analysis");
    assert_eq!(op.cells["2025"].value, 42.0);
    assert_eq!(
        op.cells["2025"].source_image,
        "analysis/facts/2025-10-k/operations/statement.png"
    );
    assert!(
        !b_nested
            .facts
            .contains_key("analysis.2025_10_k.operations.operating_income")
    );

    // Does not discover nested facts directories twice
    let f_twice = BookFixture::new("line_item,2025\nrevenue,1", "", None);
    f_twice.folder.write(
        "analysis/facts/2025-10-k/facts/statement.csv",
        "line_item,2025\noperating_income,42\n",
    );
    f_twice.folder.write(
        "analysis/facts/2025-10-k/facts/statement.yaml",
        "table:\n  title: Operations\ndefaults:\n  units: millions\nline_items:\n  operating_income:\n    label: Operating income\n",
    );
    let b_twice = Book::load_disk(&f_twice.folder.root).unwrap();
    assert_eq!(
        b_twice.facts["analysis.operating_income"].cells["2025"].value,
        42.0
    );
    assert!(
        !b_twice
            .facts
            .contains_key("analysis.facts.operating_income")
    );
}

#[test]
fn rejects_invalid_source_image_regions_and_images_outside_book() {
    let meta_bad_region = "\
table:\n  title: Facts\nsource:\n  image: evidence.png\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    image_regions:\n      2025: { x: 10, y: 20, width: 0, height: 40 }\n";
    let f1 = BookFixture::new("line_item,2025\nrevenue,1", "", Some(meta_bad_region));
    f1.folder.write_bytes("facts/evidence.png", &[1, 2, 3]);
    let err1 = Book::load_disk(&f1.folder.root).err().unwrap().message();
    assert!(
        err1.contains("line_items.revenue.image_regions.2025"),
        "got: {err1}"
    );

    let meta_outside = "\
table:\n  title: Facts\nsource:\n  image: ../../evidence.png\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n";
    let f2 = BookFixture::new("line_item,2025\nrevenue,1", "", Some(meta_outside));
    let err2 = Book::load_disk(&f2.folder.root).err().unwrap().message();
    assert!(err2.contains("source.image"), "got: {err2}");
    assert!(err2.contains("inside the book"), "got: {err2}");
}

#[test]
fn combines_non_overlapping_fact_tables_without_losing_cell_sources() {
    let annual_meta = "\
table:\n  title: Annual operations\nsource:\n  url: https://example.com/annual\n  image: annual.png\nline_items:\n  revenue:\n    label: Revenue\n";
    let f = BookFixture::new("line_item,2025\nrevenue,300", "", Some(annual_meta));
    f.folder.write_bytes("facts/annual.png", &[1, 2, 3]);
    f.write_fact_table(
        "interim",
        "line_item,H1 2025,H1 2026\nrevenue,-100,-140",
        "table:\n  title: Interim operations\nsource:\n  url: https://example.com/interim\n  image: interim.png\ndefaults:\n  printed: negated\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f.folder.write_bytes("facts/interim.png", &[4, 5, 6]);
    f.folder.write(
        "formulas.yaml",
        "column_formulas:\n  LTM:\n    formula: self[\"2025\"] - self[\"H1 2025\"] + self[\"H1 2026\"]\n",
    );
    f.folder.write(
        "view.yaml",
        "title: Financials\ncolumns: [H1 2026, H1 2025, 2025, LTM]\nrows:\n  - line: revenue\n",
    );

    let book = Book::load_disk(&f.folder.root).unwrap();
    let view = View::load(&book, &f.folder.root).unwrap();
    let mut engine = Engine::new(&view);
    for (p, exp) in [
        ("H1 2026", 140.0),
        ("H1 2025", 100.0),
        ("2025", 300.0),
        ("LTM", 340.0),
    ] {
        assert_eq!(engine.value("revenue", p).unwrap(), Some(exp));
    }
    let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1).unwrap();
    let rev = &payload.rows[0];
    assert_eq!(
        rev.cells[0..3]
            .iter()
            .map(|c| c.source.as_ref().unwrap().url.as_str())
            .collect::<Vec<_>>(),
        vec![
            "https://example.com/interim",
            "https://example.com/interim",
            "https://example.com/annual"
        ]
    );
    assert_eq!(
        rev.cells[0..3]
            .iter()
            .map(|c| c.source.as_ref().unwrap().image.as_str())
            .collect::<Vec<_>>(),
        vec!["facts/interim.png", "facts/interim.png", "facts/annual.png"]
    );
    assert_eq!(
        rev.cells[0..3]
            .iter()
            .map(|c| c.source.as_ref().unwrap().table.as_str())
            .collect::<Vec<_>>(),
        vec![
            "Interim operations",
            "Interim operations",
            "Annual operations"
        ]
    );
    assert_eq!(rev.cells[3].kind, "formula");
    assert!(rev.cells[3].source.is_none());
    assert!(rev.source.is_none());
}

#[test]
fn keeps_fragment_notes_rejects_label_note_overlaps_and_conflicts() {
    let f = BookFixture::new(
        "line_item,2025\nrevenue,300",
        "    note: Includes $66 from a related party in 2025.",
        None,
    );
    f.write_fact_table(
        "interim",
        "line_item,H1 2026\nrevenue,140",
        "table:\n  title: Interim\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    note: Includes $513 from a related party in H1 2026.\n",
    );
    f.write_fact_table(
        "restated",
        "line_item,H1 2025\nrevenue,100",
        "table:\n  title: Restated\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    note: Includes $66 from a related party in 2025.\n",
    );
    let book = Book::load_disk(&f.folder.root).unwrap();
    assert_eq!(
        book.facts["revenue"].notes,
        vec![
            "Includes $66 from a related party in 2025.",
            "Includes $513 from a related party in H1 2026.",
        ]
    );

    let f_label_note = BookFixture::new(
        "line_item,2025\nrevenue,300",
        "    label_note: Printed as \"Revenue (related party of $66)\".",
        None,
    );
    let err_ln = Book::load_disk(&f_label_note.folder.root)
        .err()
        .unwrap()
        .message();
    assert!(err_ln.contains("label_note"), "got: {err_ln}");

    let f_overlap = BookFixture::new("line_item,2025\nrevenue,300", "", None);
    f_overlap.write_fact_table(
        "restatement",
        "line_item,2025\nrevenue,301",
        "table:\n  title: Restatement\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    let err_ov = Book::load_disk(&f_overlap.folder.root)
        .err()
        .unwrap()
        .message();
    assert!(
        err_ov.contains("revenue[2025]")
            && err_ov.contains("facts.csv")
            && err_ov.contains("restatement.csv"),
        "got: {err_ov}"
    );

    let f_conflict = BookFixture::new("line_item,2025\nrevenue,300", "", None);
    f_conflict.write_fact_table(
        "interim",
        "line_item,H1 2026\nrevenue,140",
        "table:\n  title: Interim\ndefaults:\n  units: percent\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    let err_cf = Book::load_disk(&f_conflict.folder.root)
        .err()
        .unwrap()
        .message();
    assert!(
        err_cf.contains("revenue")
            && err_cf.contains("Units")
            && err_cf.contains("facts.csv")
            && err_cf.contains("interim.csv"),
        "got: {err_cf}"
    );
}

#[test]
fn views_inherit_checks_only_from_ancestors_without_a_view() {
    let f = TempFolder::new();
    f.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nnavigation: []\n",
    );
    f.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
    f.write("parent/facts/facts.csv", "line_item,2025\nrevenue,10\n");
    f.write(
        "parent/facts/facts.yaml",
        "table:\n  title: Facts\nline_items:\n  revenue: {}\n",
    );
    f.write(
        "parent/checks.yaml",
        "checks:\n  ties:\n    formula: revenue - 10\n",
    );
    f.write(
        "parent/view.yaml",
        "title: Parent\ncolumns: [2025]\nrows:\n  - line: revenue\n",
    );
    f.write(
        "parent/child/view.yaml",
        "title: Child\ncolumns: [2025]\nrows:\n  - line: revenue\n",
    );
    f.write(
        "group/checks.yaml",
        "checks:\n  shared:\n    formula: parent.revenue - 10\n",
    );
    f.write(
        "group/leaf/view.yaml",
        "title: Leaf\ncolumns: [2025]\nrows:\n  - line: parent.revenue\n",
    );

    let book = Book::load_disk(&f.root).unwrap();
    let child = View::load(&book, &f.path_to("parent/child")).unwrap();
    let leaf = View::load(&book, &f.path_to("group/leaf")).unwrap();
    assert!(child.checks.is_empty());
    assert_eq!(
        leaf.checks
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        vec!["shared"]
    );
}

// =====================================================================
// NavigationHeadingTests parity
// =====================================================================

fn write_heading_view(f: &ViewFixture, folder: &str) {
    f.write(
        &format!("{folder}/formulas.yaml"),
        "formulas:\n  one:\n    formula: \"1\"\n",
    );
    f.write(
        &format!("{folder}/view.yaml"),
        &format!("title: {folder}\ncolumns: [2025]\nrows:\n  - line: one\n"),
    );
}

#[test]
fn navigation_headings_included_book_name_collisions_and_presentation_order() {
    // PlacesAnIncludedBookAndItsOwnHeadingsUnderTheParentHeading
    let f1 = ViewFixture::new();
    f1.write(
        "book.yaml",
        "name: Collection\nshort_name: COLL\nnavigation:\n  - heading: Companies\n    children:\n      - book: alpha\nbooks:\n  - id: alpha\n    path: children/alpha\n",
    );
    f1.write(
        "children/alpha/book.yaml",
        "name: Alpha\nshort_name: ALPHA\nnavigation:\n  - heading: Statements\n    children: [analysis]\n",
    );
    write_heading_view(&f1, "children/alpha/analysis");
    let cat1 = CatalogLoader::load(&Book::load_disk(&f1.folder.root).unwrap(), 1).unwrap();
    assert_eq!(cat1.views.len(), 1);
    assert_eq!(cat1.views[0].id, "alpha/analysis");
    assert_eq!(cat1.views[0].book.as_deref(), Some("alpha"));
    assert_eq!(cat1.views[0].headings.len(), 2);
    assert_eq!(
        (
            cat1.views[0].headings[0].name.as_str(),
            cat1.views[0].headings[0].depth
        ),
        ("Companies", 0)
    );
    assert_eq!(
        (
            cat1.views[0].headings[1].name.as_str(),
            cat1.views[0].headings[1].depth
        ),
        ("Statements", 1)
    );

    // ReadsAHeadingNamedLikeAViewAsAHeadingAndAViewNamedHeadingAsAView
    let f2 = ViewFixture::new();
    f2.write(
        "book.yaml",
        "name: Names\nshort_name: NAMES\nnavigation:\n  - heading: operations\n    children: [operations]\n  - heading:\n      - heading/detail\n",
    );
    write_heading_view(&f2, "operations");
    write_heading_view(&f2, "heading");
    write_heading_view(&f2, "heading/detail");
    let cat2 = CatalogLoader::load(&Book::load_disk(&f2.folder.root).unwrap(), 1).unwrap();
    assert_eq!(
        cat2.views.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        vec!["operations", "heading", "heading/detail"]
    );
    assert_eq!(cat2.views[0].headings[0].name, "operations");
    assert!(cat2.views[1].headings.is_empty());

    // NavigationOrderThroughHeadingsDecidesWhichViewPresentsALine
    let f3 = ViewFixture::new();
    f3.write(
        "book.yaml",
        "name: Shared inputs\nshort_name: SHARED\nnavigation:\n  - spread\n  - heading: Inputs\n    children:\n      - inputs/secondary\n      - inputs/primary\n",
    );
    f3.write("inputs/facts/figures.csv", "line_item,2026\nrevenue,100\n");
    f3.write("inputs/facts/figures.yaml", "table:\n  title: Figures\n");
    for id in ["primary", "secondary"] {
        f3.write(
            &format!("inputs/{id}/view.yaml"),
            "title: Inputs\ncolumns: [2026]\nrows:\n  - line: revenue\n",
        );
    }
    f3.write(
        "spread/formulas.yaml",
        "formulas:\n  revenue:\n    formula: inputs.revenue[\"2026\"]\n",
    );
    f3.write(
        "spread/view.yaml",
        "title: Spread\ncolumns: [Spread]\nrows:\n  - line: revenue\n",
    );
    let payload = f3.payload("spread").unwrap();
    let r = &payload.rows[0].formula.as_ref().unwrap().references[0];
    assert_eq!(r.source_view.as_deref(), Some("inputs/secondary"));
}
