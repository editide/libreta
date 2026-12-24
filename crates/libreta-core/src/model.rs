use indexmap::IndexMap;

use crate::expr::Expr;
use crate::schema::{SensitivityCoordinate, SensitivityInputDefinition, SourceInfo, SourceRegion};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CellCoordinate {
    pub line: String,
    pub column: String,
}

impl CellCoordinate {
    pub fn new(line: impl Into<String>, column: impl Into<String>) -> Self {
        Self {
            line: line.into(),
            column: column.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Fact {
    pub name: String,
    pub scope: String,
    pub label: String,
    pub units: Option<String>,
    /// The line runs against its subtotal: an expense or a contra account. Stored in natural direction;
    /// only the rendered cell is negated.
    pub contra: bool,
    /// An empty period cell means the item did not occur, so it resolves to zero rather than unresolved.
    /// Calculated columns still apply, so a bridge sums the zeros rather than being replaced by them.
    pub missing_zero: bool,
    /// Its CSV cells are ISO dates, held as day serials.
    pub date: bool,
    /// Its CSV cells are labels such as credit ratings, which no formula reads.
    pub text: bool,
    /// One per fragment that wrote a distinct note, in load order.
    pub notes: Vec<String>,
    pub cells: IndexMap<String, FactCell>,
}

#[derive(Clone, Debug)]
pub struct FactCell {
    pub value: f64,
    /// The CSV cell as written, which is what its source region should show.
    pub printed: String,
    /// The cell as printed when its line holds text, in which case `value` means nothing.
    pub text: Option<String>,
    pub printed_dash: bool,
    pub note: Option<String>,
    /// The note on the line in the fact table this cell came from.
    pub line_note: Option<String>,
    pub table_title: String,
    pub source: SourceInfo,
    pub source_image: String,
    pub source_region: Option<SourceRegion>,
    pub source_path: String,
    /// The line as its table names it, the key its `line_items` entry uses.
    pub source_line: String,
}

#[derive(Clone, Debug)]
pub struct Formula {
    pub name: String,
    pub label: String,
    pub scope: String,
    pub expression: Expr,
    pub text: String,
    pub units: Option<String>,
    pub note: Option<String>,
    /// The book means a pinned formula to show its one value under every column, as a level line does.
    pub flat: bool,
    pub cell_notes: IndexMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct ColumnFormula {
    pub name: String,
    /// The name as written in its file, which a reference resolves from any scope it covers.
    pub key: String,
    pub label: String,
    pub scope: String,
    pub expression: Expr,
    pub text: String,
    pub units: Option<String>,
    pub note: Option<String>,
    pub facts_only: bool,
}

#[derive(Clone, Debug)]
pub struct CellOverride {
    pub line: String,
    pub column: String,
    pub scope: String,
    pub value: Option<f64>,
    pub expression: Option<Expr>,
    pub text: Option<String>,
    pub units: Option<String>,
    pub blank: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub name: String,
    pub scope: String,
    pub expression: Expr,
    pub text: String,
    pub expect: f64,
    pub tolerance: f64,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Sensitivity {
    pub name: String,
    pub title: String,
    pub scope: String,
    pub output: SensitivityCoordinate,
    pub inputs: Vec<SensitivityInputDefinition>,
    pub valid: Option<Expr>,
}
