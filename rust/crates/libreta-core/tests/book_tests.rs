mod common;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{TempFolder, ViewFixture};
use libreta_core::{
    Book, BookDiscovery, BookFiles, CatalogLoader, CellLink, DiskFiles, GitFiles, View,
    docs::{self, DocumentationTopic},
};

#[test]
fn book_loading_validation_and_parallel_first_error() {
    // Missing short_name
    let f = TempFolder::new();
    f.write("book.yaml", "name: Test\nnavigation: []\n");
    f.write("facts/facts.csv", "line_item,2025\nrevenue,1");
    f.write("facts/facts.yaml", "table:\n  title: Facts\n");
    let err = Book::load_disk(&f.root).err().unwrap().message();
    assert!(err.contains("short_name"));

    // First broken table in path order
    let f2 = TempFolder::new();
    f2.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nnavigation: []\n",
    );
    for i in 0..40 {
        f2.write(
            &format!("facts/table-{i:02}.csv"),
            &format!("line_item,2025\nline_{i},1"),
        );
        f2.write(&format!("facts/table-{i:02}.yaml"), "line_items: {}\n");
    }
    f2.write("facts/table-10.csv", "line_item,2025\nbroken");
    f2.write("facts/table-30.yaml", "line_items: [\n");
    let err2 = Book::load_disk(&f2.root).err().unwrap().message();
    assert!(err2.contains("table-10.csv"), "got: {err2}");

    // Preserves unquoted leading-zero identifier like cik: 0000946581
    let f3 = TempFolder::new();
    f3.write(
        "book.yaml",
        "name: CIK\nshort_name: CIK\nidentifiers:\n  cik: 0000946581\nnavigation: []\n",
    );
    let b3 = Book::load_disk(&f3.root).unwrap();
    assert_eq!(
        b3.structure.definition.file.identifiers["cik"],
        "0000946581"
    );
}

struct CountingFiles {
    reads: std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, usize>>,
    counter: AtomicUsize,
}

impl CountingFiles {
    fn new() -> Self {
        Self {
            reads: std::sync::Mutex::new(std::collections::HashMap::new()),
            counter: AtomicUsize::new(0),
        }
    }

    fn count(&self, path: &Path) -> usize {
        let full = libreta_core::full_path(path).unwrap();
        *self.reads.lock().unwrap().get(&full).unwrap_or(&0)
    }
}

impl BookFiles for CountingFiles {
    fn file_exists(&self, path: &Path) -> bool {
        DiskFiles::INSTANCE.file_exists(path)
    }
    fn directory_exists(&self, path: &Path) -> bool {
        DiskFiles::INSTANCE.directory_exists(path)
    }
    fn read_all_bytes(&self, path: &Path) -> libreta_core::Result<Vec<u8>> {
        let full = libreta_core::full_path(path).unwrap();
        *self.reads.lock().unwrap().entry(full).or_insert(0) += 1;
        self.counter.fetch_add(1, Ordering::Relaxed);
        DiskFiles::INSTANCE.read_all_bytes(path)
    }
    fn files(&self, folder: &Path, pattern: &str) -> libreta_core::Result<Vec<std::path::PathBuf>> {
        DiskFiles::INSTANCE.files(folder, pattern)
    }
    fn directories(&self, folder: &Path) -> libreta_core::Result<Vec<std::path::PathBuf>> {
        DiskFiles::INSTANCE.directories(folder)
    }
}

#[test]
fn reads_each_formats_file_once_for_whole_book() {
    let f = TempFolder::new();
    f.write(
        "book.yaml",
        "name: Test\nshort_name: Test\nnavigation: []\n",
    );
    f.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
    f.write("report/facts/first.csv", "line_item,2025\nrevenue,10\n");
    f.write(
        "report/facts/first.yaml",
        "table:\n  title: First\nline_items:\n  revenue: {}\n",
    );
    f.write("report/facts/second.csv", "line_item,2025\ncost,4\n");
    f.write(
        "report/facts/second.yaml",
        "table:\n  title: Second\nline_items:\n  cost: {}\n",
    );
    f.write(
        "report/view.yaml",
        "title: Report\ncolumns: [2025]\nrows:\n  - line: revenue\n",
    );

    let counter = Arc::new(CountingFiles::new());
    let book = Book::load(&f.root, counter.clone()).unwrap();
    View::load(&book, &f.path_to("report")).unwrap();
    View::load(&book, &f.path_to("report")).unwrap();
    assert_eq!(counter.count(&f.path_to("formats.yaml")), 1);
}

#[test]
fn book_composition_and_invalid_inclusions() {
    let f = TempFolder::new();
    f.write("formats.yaml", "formats:\n  millions:\n    decimals: 0");
    f.write(
        "book.yaml",
        "name: Parent\nshort_name: Parent\nnavigation: [summary]\nbooks:\n  - id: alpha\n    path: children/alpha\n",
    );
    f.write(
        "summary/formulas.yaml",
        "formulas:\n  child_result:\n    formula: alpha::analysis.revenue[\"double\"]\n",
    );
    f.write(
        "summary/view.yaml",
        "title: summary\ncolumns: [\"2025\"]\nrows:\n  - line: child_result\n",
    );
    f.write(
        "children/alpha/book.yaml",
        "name: Alpha\nshort_name: Alpha\nnavigation: [analysis]\n",
    );
    f.write(
        "children/alpha/analysis/facts/facts.csv",
        "line_item,2025\nrevenue,7\n",
    );
    f.write_bytes("children/alpha/analysis/facts/source.png", &[1, 2, 3]);
    f.write(
        "children/alpha/analysis/facts/facts.yaml",
        "table:\n  title: Facts\nsource:\n  image: source.png\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    f.write(
        "children/alpha/analysis/formulas.yaml",
        "formulas:\n  doubled:\n    formula: revenue * 2\ncolumn_formulas:\n  double:\n    label: Double\n    formula: self[\"2025\"] * 2\n",
    );
    f.write(
        "children/alpha/analysis/checks.yaml",
        "checks:\n  balances:\n    formula: doubled - 14\n    expect: 0\n",
    );
    f.write(
        "children/alpha/analysis/view.yaml",
        "title: analysis\ncolumns: [\"2025\"]\nrows:\n  - line: doubled\n",
    );

    let composed = Book::load_disk(&f.root).unwrap();
    assert!(composed.facts.contains_key("alpha::analysis.revenue"));
    assert_eq!(
        composed.facts["alpha::analysis.revenue"].cells["2025"].source_image,
        "children/alpha/analysis/facts/source.png"
    );

    // Invalid inclusions
    for (decl, expected) in [
        (
            "books:\n  - id: missing\n    path: children/missing",
            "does not contain book.yaml",
        ),
        (
            "books:\n  - id: same-name\n    path: children/alpha\n  - id: same_name\n    path: children/beta",
            "normalized inclusion id",
        ),
        ("books:\n  - id: parent\n    path: .", "recursive inclusion"),
        (
            "books:\n  - id: outside\n    path: ../outside",
            "must stay inside",
        ),
        (
            "books:\n  - id: books\n    path: children/alpha",
            "reserved",
        ),
    ] {
        let bad = TempFolder::new();
        bad.write(
            "book.yaml",
            &format!("name: Parent\nshort_name: Parent\nnavigation: []\n{decl}\n"),
        );
        bad.write(
            "children/alpha/book.yaml",
            "name: Alpha\nshort_name: Alpha\nnavigation: []\n",
        );
        bad.write(
            "children/beta/book.yaml",
            "name: Beta\nshort_name: Beta\nnavigation: []\n",
        );
        let err = Book::load_disk(&bad.root)
            .err()
            .unwrap()
            .message()
            .to_lowercase();
        assert!(
            err.contains(&expected.to_lowercase()),
            "expected '{expected}', got '{err}'"
        );
    }
}

#[test]
fn navigation_headings_and_validation() {
    let f = ViewFixture::new();
    f.write(
        "book.yaml",
        "name: Headings\nshort_name: HEAD\nnavigation:\n  - heading: Statements\n    children:\n      - operations\n      - heading: Detail\n        children:\n          - balance\n  - parent:\n      - heading: Breakdown\n        children:\n          - parent/child\n",
    );
    for id in ["operations", "balance", "parent", "parent/child"] {
        f.write(
            &format!("{id}/formulas.yaml"),
            "formulas:\n  one:\n    formula: \"1\"\n",
        );
        f.write(
            &format!("{id}/view.yaml"),
            &format!("title: {id}\ncolumns: [2025]\nrows:\n  - line: one\n"),
        );
    }

    let book = Book::load_disk(&f.folder.root).unwrap();
    let catalog = CatalogLoader::load(&book, 1).unwrap();
    assert_eq!(
        catalog
            .views
            .iter()
            .map(|v| v.id.as_str())
            .collect::<Vec<_>>(),
        vec!["operations", "balance", "parent", "parent/child"]
    );
    assert_eq!(catalog.views[0].headings.len(), 1);
    assert_eq!(catalog.views[1].headings.len(), 2);
    assert_eq!(catalog.views[2].headings.len(), 0);
    assert_eq!(catalog.views[3].headings[0].depth, 1);

    // Malformed headings
    for (nav, msg) in [
        (
            "- heading: Group\n  children: []",
            "Navigation heading 'Group' must list children",
        ),
        (
            "- heading: Group",
            "Navigation heading 'Group' must list children",
        ),
        (
            "- heading: ''\n  children: [alpha]",
            "A navigation heading must have a name",
        ),
        (
            "- heading: Group\n  children: [alpha]\n  extra: 1",
            "Each navigation item must be",
        ),
        (
            "- heading: Group\n  children: [alpha]\n- heading: Group\n  children: [beta]",
            "Navigation repeats heading 'Group'",
        ),
        (
            "- heading: Group\n  children: [alpha]",
            "navigation omits: beta",
        ),
        (
            "- alpha:\n    - heading: Group\n      children: [beta]",
            "Navigation view 'beta' is not nested beneath 'alpha'",
        ),
    ] {
        let bf = ViewFixture::new();
        let indented = nav
            .split('\n')
            .map(|l| format!("  {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        bf.write(
            "book.yaml",
            &format!("name: Bad\nshort_name: BAD\nnavigation:\n{indented}\n"),
        );
        for id in ["alpha", "beta"] {
            bf.write(
                &format!("{id}/formulas.yaml"),
                "formulas:\n  one:\n    formula: \"1\"\n",
            );
            bf.write(
                &format!("{id}/view.yaml"),
                &format!("title: {id}\ncolumns: [2025]\nrows:\n  - line: one\n"),
            );
        }
        let res = (|| -> libreta_core::Result<()> {
            let b = Book::load_disk(&bf.folder.root)?;
            CatalogLoader::load(&b, 1)?;
            Ok(())
        })();
        let err = res.unwrap_err().message();
        assert!(err.contains(msg), "expected '{msg}', got '{err}'");
    }
}

#[test]
fn git_files_reads_committed_and_deleted_books() {
    let repo = TempFolder::new();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo.root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "--quiet"]);
    repo.write("formats.yaml", "formats:\n  millions:\n    decimals: 2\n");
    repo.write(
        "books/acme/book.yaml",
        "name: Acme\nshort_name: Acme\nnavigation: []\n",
    );
    repo.write("books/acme/facts/facts.csv", "line_item,2025\nrevenue,100");
    repo.write_bytes("books/acme/facts/source.png", &[1, 2, 3]);
    repo.write(
        "books/acme/facts/facts.yaml",
        "table:\n  title: Facts\nsource:\n  image: source.png\nline_items:\n  revenue:\n    label: Revenue\n",
    );
    git(&["add", "--all"]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.com",
        "commit",
        "--quiet",
        "-m",
        "book",
    ]);

    // Modify working tree and delete books/ entirely
    std::fs::remove_file(repo.path_to("formats.yaml")).unwrap();
    std::fs::remove_dir_all(repo.path_to("books")).unwrap();

    let files = Arc::new(GitFiles::open(&repo.path_to("books/acme"), "HEAD").unwrap());
    let book = Book::load(&repo.path_to("books/acme"), files.clone()).unwrap();
    assert_eq!(book.facts["revenue"].cells["2025"].value, 100.0);
    assert_eq!(
        files
            .read_all_bytes(&repo.path_to("books/acme/facts/source.png"))
            .unwrap(),
        vec![1, 2, 3]
    );
    let view = View::for_line(&book, "revenue").unwrap();
    assert_eq!(
        view.formatter.format(Some("millions"), 100.0).unwrap(),
        "100.00"
    );

    let missing_rev = GitFiles::open(&repo.path_to("books/acme"), "nowhere");
    assert!(missing_rev.err().unwrap().message().contains("nowhere"));
}

#[test]
fn book_discovery_cell_link_and_docs() {
    let tree = TempFolder::new();
    tree.write("books/spacex/book.yaml", "name: Book");
    tree.write("books/spacex/historical/book.yaml", "name: Nested");
    tree.write("books/acme/book.yaml", "name: Acme");
    tree.write("one/two/three/book.yaml", "name: Three");
    tree.write("one/two/three/four/book.yaml", "name: Four");
    tree.write("bin/spacex/book.yaml", "name: Bin");
    tree.write(".git/spacex/book.yaml", "name: Git");
    let found = BookDiscovery::find(&tree.root);
    assert_eq!(
        found,
        vec![
            tree.path_to("books/acme"),
            tree.path_to("books/spacex"),
            tree.path_to("one/two/three"),
        ]
    );

    let vf = ViewFixture::new();
    vf.write_statement();
    assert_eq!(
        CellLink::query(&vf.folder.root, "statement.gross_profit", "2025").unwrap(),
        "/?view=statement&line=statement.gross_profit&column=2025"
    );
    assert!(CellLink::query(&vf.folder.root, "statement.missing", "2025").is_err());

    assert_eq!(
        docs::try_parse_topic("facts"),
        Some(DocumentationTopic::Facts)
    );
    assert_eq!(docs::try_parse_topic("index"), None);
    assert!(docs::content(DocumentationTopic::Index).contains("# Libreta documentation"));
}
