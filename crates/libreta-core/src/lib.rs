pub mod book;
pub mod catalog;
pub mod csv;
pub mod docs;
pub mod engine;
pub mod error;
pub mod excel_formula;
pub mod excel_numfmt;
pub mod expr;
pub mod files;
pub mod formatter;
pub mod html_export;
pub mod model;
pub mod payload_builder;
pub mod payloads;
pub mod picture_cache;
pub mod region_images;
pub mod regions;
pub mod schema;
pub mod structure;
pub mod table;
pub mod view;
pub mod xlsx_export;
pub mod yaml;

pub use book::{
    Book, BookDiscovery, CellLink, ViewData, image_content_type, summarize_unboxed, unboxed_facts,
};
pub use catalog::CatalogLoader;
pub use docs::DocumentationTopic;
pub use engine::{ActiveDependency, CheckResult, Engine, FormulaReference, ResolvedCell};
pub use error::{Error, Result, YamlSpan};
pub use excel_formula::{ExcelAddress, ExcelFormula, ExcelFormulaText};
pub use excel_numfmt::excel_number_format;
pub use expr::Expr;
pub use files::{BookFiles, DiskFiles, GitFiles, full_path, full_path_from, relative_path};
pub use formatter::Formatter;
pub use html_export::{
    BookSnapshotPayload, PresentedLine, build_html, build_html_book, resolve_assets_dir,
    source_images,
};
pub use model::{
    CellCoordinate, CellOverride, Check, ColumnFormula, Fact, FactCell, Formula, Sensitivity,
};
pub use payload_builder::{PayloadBuilder, ValuePayloadBuilder, ViewTablePayloadBuilder};
pub use payloads::{
    CalculationPayload, CalculationTokenPayload, CatalogHeading, CellAnswer, CellPage, CellPayload,
    CheckPayload, CheckReportPayload, CheckedViewPayload, ColumnPayload, DependentPayload,
    FormulaPayload, FormulaReferencePayload, LinePayload, RequestedCell, RowPayload,
    SensitivityCellPayload, SensitivityInputPayload, SensitivityPayload, SourcePayload,
    SourceRegionPayload, UnboxedFact, UnitPayload, ValueCellPayload, ValuePayload,
    ValueSourcePayload, ViewCatalog, ViewCatalogEntry, ViewPayload, ViewTableCellPayload,
    ViewTableColumnPayload, ViewTablePayload, ViewTableRowPayload, to_json_html_safe,
    to_json_terminal,
};
pub use picture_cache::PictureCache;
pub use region_images::{RegionImage, SourceRegionImages, write_region_images};
pub use regions::{SourceRegionRequest, SourceRegionResult, SourceRegionWriter, write_regions};
pub use structure::{BookDefinition, BookStructure, is_within, path_to_slash};
pub use table::{ResolvedTable, TableEntry};
pub use view::{LINE_PREFIX, View};
pub use xlsx_export::{
    CONTENT_TYPE as XLSX_CONTENT_TYPE, export_xlsx_book, export_xlsx_bytes, sheet_name, write_xlsx,
};

/// The stack a thread that calculates a book needs. Formulas recurse through the lines they read, and Windows gives a
/// main thread only 1 MB.
pub const CALCULATION_STACK: usize = 64 * 1024 * 1024;
