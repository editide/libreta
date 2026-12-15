#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use libreta_core::{Book, Engine, PayloadBuilder, View, ViewPayload};

static COUNTER: AtomicU64 = AtomicU64::new(1);

pub struct TempFolder {
    pub root: PathBuf,
}

impl TempFolder {
    pub fn new() -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let root = std::env::temp_dir()
            .join("libreta-rust-tests")
            .join(format!("{pid}-{id}"));
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    pub fn path_to(&self, relative: &str) -> PathBuf {
        let mut p = self.root.clone();
        for seg in relative.split('/') {
            if !seg.is_empty() {
                p.push(seg);
            }
        }
        p
    }

    pub fn write(&self, relative: &str, content: &str) {
        let p = self.path_to(relative);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        let body = if content.ends_with('\n') {
            content.to_string()
        } else {
            format!("{content}\n")
        };
        fs::write(p, body).unwrap();
    }

    pub fn write_bytes(&self, relative: &str, content: &[u8]) {
        let p = self.path_to(relative);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, content).unwrap();
    }

    pub fn append(&self, relative: &str, content: &str) {
        let p = self.path_to(relative);
        let mut existing = fs::read_to_string(&p).unwrap_or_default();
        existing.push_str(content);
        existing.push('\n');
        fs::write(p, existing).unwrap();
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub struct ViewFixture {
    pub folder: TempFolder,
}

impl ViewFixture {
    pub fn new() -> Self {
        let folder = TempFolder::new();
        folder.write("formats.yaml", "formats:\n  millions:\n    decimals: 0\n");
        Self { folder }
    }

    pub fn write(&self, rel: &str, content: &str) {
        self.folder.write(rel, content);
    }

    pub fn write_bytes(&self, rel: &str, content: &[u8]) {
        self.folder.write_bytes(rel, content);
    }

    pub fn append(&self, rel: &str, content: &str) {
        self.folder.append(rel, content);
    }

    pub fn path_to(&self, rel: &str) -> PathBuf {
        self.folder.path_to(rel)
    }

    pub fn write_statement(&self) {
        self.write(
            "book.yaml",
            "name: Statement book\nshort_name: STMT\nnavigation: [statement]\n",
        );
        self.write(
            "statement/facts/income.csv",
            "line_item,2024,2025\nrevenue,90,120\ncost_of_revenue,-40,-50\n",
        );
        self.write(
            "statement/facts/income.yaml",
            "table:\n  title: Income statement\ndefaults:\n  printed: negated\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n    printed: as_is\n  cost_of_revenue:\n    label: Cost of revenue\n    sign: contra\n",
        );
        self.write(
            "statement/formulas.yaml",
            "formulas:\n  gross_profit:\n    formula: revenue - cost_of_revenue\n",
        );
        self.write(
            "statement/view.yaml",
            "title: Statement\ncolumns: [2024, 2025]\nrows:\n  - line: revenue\n  - line: cost_of_revenue\n  - line: gross_profit\n    label: Gross profit\n",
        );
    }

    pub fn write_comparison(&self, columns: Option<&str>) {
        self.write(
            "book.yaml",
            "name: Comparison book\nshort_name: COMPS\nnavigation:\n  - comps\n  - book: alpha\n  - book: beta\nbooks:\n  - id: alpha\n    path: children/alpha\n  - id: beta\n    path: children/beta\n",
        );
        self.write_child("alpha", "Alpha book", "ALPHA", 90, 100);
        self.write_child("beta", "Beta book", "BETA", 250, 300);
        let cols = columns.unwrap_or(
            "columns:\n  - line: metrics.revenue\n    column: \"2025\"\n    label: Revenue\n  - line: metrics.doubled\n    column: double\n    label: Doubled\n",
        );
        self.write(
            "comps/view.yaml",
            &format!("title: Comparison\nrows:\n  - book: alpha\n    label: Alpha\n  - book: beta\n{cols}"),
        );
    }

    pub fn write_spread(&self, formula: &str) {
        self.write(
            "summary/formulas.yaml",
            &format!("formulas:\n  spread:\n    formula: {formula}\n"),
        );
        self.write(
            "summary/view.yaml",
            "title: Summary\ncolumns: [\"2025\"]\nrows:\n  - line: spread\n",
        );
    }

    fn write_child(&self, id: &str, name: &str, short_name: &str, prior: i32, current: i32) {
        self.write(
            &format!("children/{id}/book.yaml"),
            &format!("name: {name}\nshort_name: {short_name}\nnavigation: [metrics]\n"),
        );
        self.write(
            &format!("children/{id}/metrics/facts/figures.csv"),
            &format!("line_item,2024,2025\nrevenue,{prior},{current}\n"),
        );
        self.write(
            &format!("children/{id}/metrics/facts/figures.yaml"),
            "table:\n  title: Figures\ndefaults:\n  units: millions\nline_items:\n  revenue:\n    label: Revenue\n",
        );
        self.write(
            &format!("children/{id}/metrics/formulas.yaml"),
            "formulas:\n  doubled:\n    formula: revenue * 2\ncolumn_formulas:\n  double:\n    label: Double\n    formula: self[\"2025\"]\n",
        );
        self.write(
            &format!("children/{id}/metrics/view.yaml"),
            "title: Metrics\ncolumns: [2024, 2025]\nrows:\n  - line: revenue\n  - line: doubled\n    label: Doubled\n",
        );
    }

    pub fn payload(&self, view_id: &str) -> libreta_core::Result<ViewPayload> {
        let book = Book::load_disk(&self.folder.root)?;
        let view = View::load(&book, &self.path_to(view_id))?;
        let mut engine = Engine::new(&view);
        PayloadBuilder::build(&view, &mut engine, 1)
    }
}

pub fn repo_root() -> PathBuf {
    // CARGO_MANIFEST_DIR is rust/crates/libreta-core
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}
