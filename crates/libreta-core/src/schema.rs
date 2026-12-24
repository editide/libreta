use indexmap::IndexMap;

use crate::error::{Error, Result};
use crate::files::BookFiles;
use crate::yaml::{
    self, YamlKind, YamlNode, decode_map, expect_bool, expect_f64, expect_i32, expect_opt_bool,
    expect_opt_f64, expect_opt_i32, expect_opt_string, expect_scalar_string, mapping_entries,
    mapping_key_str,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookFile {
    pub name: String,
    pub short_name: String,
    pub description: String,
    pub units: String,
    pub identifiers: IndexMap<String, String>,
    pub navigation: Vec<NavigationItem>,
    pub books: Vec<BookInclusion>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavigationItem {
    pub view: String,
    pub book: String,
    pub heading: String,
    pub children: Vec<NavigationItem>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookInclusion {
    pub id: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactTableFile {
    pub table: Option<TableInfo>,
    pub source: Option<SourceInfo>,
    pub defaults: Option<Defaults>,
    pub line_items: Option<IndexMap<String, Option<LineItem>>>,
}

impl Default for FactTableFile {
    fn default() -> Self {
        Self {
            table: Some(TableInfo::default()),
            source: Some(SourceInfo::default()),
            defaults: Some(Defaults::default()),
            line_items: Some(IndexMap::new()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceInfo {
    pub url: String,
    pub image: String,
    pub note: String,
    pub details: Option<IndexMap<String, Option<String>>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TableInfo {
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Defaults {
    pub units: String,
    pub printed: String,
    pub sign: String,
    pub missing: String,
}

impl Default for Defaults {
    fn default() -> Self {
        Self {
            units: String::new(),
            printed: "as_is".to_string(),
            sign: "additive".to_string(),
            missing: "blank".to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineItem {
    pub label: String,
    pub units: Option<String>,
    pub printed: Option<String>,
    pub sign: Option<String>,
    pub missing: Option<String>,
    pub note: Option<String>,
    pub cell_notes: Option<IndexMap<String, Option<String>>>,
    pub image_regions: Option<IndexMap<String, Option<SourceRegion>>>,
}

impl Default for LineItem {
    fn default() -> Self {
        Self {
            label: String::new(),
            units: None,
            printed: None,
            sign: None,
            missing: None,
            note: None,
            cell_notes: Some(IndexMap::new()),
            image_regions: Some(IndexMap::new()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceRegion {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Default)]
pub struct FormulasFile {
    pub formulas: IndexMap<String, FormulaDefinition>,
    pub column_formulas: IndexMap<String, ColumnFormulaDefinition>,
    pub cell_overrides: IndexMap<String, IndexMap<String, CellOverrideDefinition>>,
}

#[derive(Clone, Debug, Default)]
pub struct FormulaDefinition {
    pub label: String,
    pub formula: String,
    pub units: Option<String>,
    pub note: Option<String>,
    pub flat: bool,
    pub cell_notes: IndexMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct ColumnFormulaDefinition {
    pub label: String,
    pub formula: String,
    pub units: Option<String>,
    pub note: Option<String>,
    pub applies_to: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CellOverrideDefinition {
    pub value: Option<f64>,
    pub formula: Option<String>,
    pub units: Option<String>,
    pub blank: bool,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ChecksFile {
    pub checks: IndexMap<String, CheckDefinition>,
}

#[derive(Clone, Debug, Default)]
pub struct CheckDefinition {
    pub formula: String,
    pub expect: f64,
    pub tolerance: f64,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ViewFile {
    pub title: String,
    pub subtitle: String,
    pub transpose: bool,
    pub columns: Vec<ViewColumn>,
    pub rows: Vec<ViewRow>,
    pub sensitivities: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SensitivitiesFile {
    pub sensitivities: IndexMap<String, SensitivityDefinition>,
}

#[derive(Clone, Debug, Default)]
pub struct SensitivityDefinition {
    pub title: String,
    pub output: SensitivityCoordinate,
    pub inputs: Vec<SensitivityInputDefinition>,
    pub valid: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SensitivityCoordinate {
    pub line: String,
    pub column: String,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct SensitivityInputDefinition {
    pub line: String,
    pub column: String,
    pub label: String,
    pub values: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct FormatsFile {
    pub default_units: Option<String>,
    pub plain: FormatSpec,
    pub unresolved: String,
    pub dash: String,
    pub zero: Option<String>,
    pub formats: IndexMap<String, FormatSpec>,
}

impl Default for FormatsFile {
    fn default() -> Self {
        Self {
            default_units: None,
            plain: FormatSpec::default(),
            unresolved: "—".to_string(),
            dash: "-".to_string(),
            zero: None,
            formats: IndexMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormatSpec {
    pub scale: f64,
    pub decimals: i32,
    pub separator: String,
    pub decimal: String,
    pub prefix: String,
    pub suffix: String,
    pub negative: String,
    pub date: Option<String>,
    pub text: bool,
}

impl Default for FormatSpec {
    fn default() -> Self {
        Self {
            scale: 1.0,
            decimals: 0,
            separator: ",".to_string(),
            decimal: ".".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            negative: "parentheses".to_string(),
            date: None,
            text: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct FormatsOverride {
    pub defaults: DefaultsOverride,
    pub formats: IndexMap<String, FormatSpecOverride>,
}

#[derive(Clone, Debug, Default)]
pub struct DefaultsOverride {
    pub units: Option<String>,
    pub unresolved: Option<String>,
    pub dash: Option<String>,
    pub zero: Option<String>,
    pub spec: FormatSpecOverride,
}

#[derive(Clone, Debug, Default)]
pub struct FormatSpecOverride {
    pub scale: Option<f64>,
    pub decimals: Option<i32>,
    pub separator: Option<String>,
    pub decimal: Option<String>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub negative: Option<String>,
    pub date: Option<String>,
    pub text: Option<bool>,
}

#[derive(Clone, Debug, Default)]
pub struct ViewRow {
    pub line: Option<String>,
    pub book: Option<String>,
    pub scope: Option<String>,
    pub label: Option<String>,
    pub style: Option<String>,
    pub sign: Option<String>,
    pub indent: i32,
    pub space: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ViewColumn {
    pub source: Option<String>,
    pub line: Option<String>,
    pub column: Option<String>,
    pub label: Option<String>,
    pub style: Option<String>,
    pub sign: Option<String>,
    pub note: Option<String>,
}

fn unknown_property(path: &str, type_name: &str, key: &str, line: usize) -> Error {
    Error::InvalidData(format!(
        "Invalid YAML in '{path}': Property '{key}' not found on type '{type_name}' (line {line})."
    ))
}

pub fn load_yaml<T>(
    path: &str,
    source: &dyn BookFiles,
    decode: fn(&YamlNode, &str) -> Result<T>,
) -> Result<T>
where
    T: Default,
{
    let text = source.read_all_text(std::path::Path::new(path))?;
    parse_yaml(&text, path, decode)
}

pub fn parse_yaml<T>(text: &str, path: &str, decode: fn(&YamlNode, &str) -> Result<T>) -> Result<T>
where
    T: Default,
{
    match yaml::parse_single_optional(text, path)? {
        None => Ok(T::default()),
        Some(node) => decode(&node, path),
    }
}

pub fn parse_fact_table_opt(text: &str, path: &str) -> Result<Option<FactTableFile>> {
    match yaml::parse_single_optional(text, path)? {
        None => Ok(None),
        Some(node) => decode_fact_table(&node, path).map(Some),
    }
}

pub fn decode_fact_table(node: &YamlNode, path: &str) -> Result<FactTableFile> {
    let entries = mapping_entries(node, path, "FactTableFile")?;
    let mut out = FactTableFile::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "table" => {
                out.table = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_table_info(&entry.value, path)?)
                };
            }
            "source" => {
                out.source = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_source_info(&entry.value, path)?)
                };
            }
            "defaults" => {
                out.defaults = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_defaults(&entry.value, path)?)
                };
            }
            "line_items" => {
                out.line_items = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_map(&entry.value, path, "line_items", |v, _| {
                        if v.is_null() {
                            Ok(None)
                        } else {
                            decode_line_item(v, path).map(Some)
                        }
                    })?)
                };
            }
            other => {
                return Err(unknown_property(
                    path,
                    "FactTableFile",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_table_info(node: &YamlNode, path: &str) -> Result<TableInfo> {
    let entries = mapping_entries(node, path, "TableInfo")?;
    let mut out = TableInfo::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "title" => out.title = expect_scalar_string(&entry.value, path, "table.title")?,
            other => {
                return Err(unknown_property(
                    path,
                    "TableInfo",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_source_info(node: &YamlNode, path: &str) -> Result<SourceInfo> {
    let entries = mapping_entries(node, path, "SourceInfo")?;
    let mut out = SourceInfo::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "url" => out.url = expect_scalar_string(&entry.value, path, "source.url")?,
            "image" => out.image = expect_scalar_string(&entry.value, path, "source.image")?,
            "note" => out.note = expect_scalar_string(&entry.value, path, "source.note")?,
            "details" => {
                out.details = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_map(&entry.value, path, "source.details", |v, k| {
                        expect_opt_string(v, path, &format!("source.details.{k}"))
                    })?)
                };
            }
            other => {
                return Err(unknown_property(
                    path,
                    "SourceInfo",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_defaults(node: &YamlNode, path: &str) -> Result<Defaults> {
    let entries = mapping_entries(node, path, "Defaults")?;
    let mut out = Defaults::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "units" => out.units = expect_scalar_string(&entry.value, path, "defaults.units")?,
            "printed" => {
                out.printed = expect_scalar_string(&entry.value, path, "defaults.printed")?
            }
            "sign" => out.sign = expect_scalar_string(&entry.value, path, "defaults.sign")?,
            "missing" => {
                out.missing = expect_scalar_string(&entry.value, path, "defaults.missing")?
            }
            other => {
                return Err(unknown_property(
                    path,
                    "Defaults",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_line_item(node: &YamlNode, path: &str) -> Result<LineItem> {
    let entries = mapping_entries(node, path, "LineItem")?;
    let mut out = LineItem::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "label" => out.label = expect_scalar_string(&entry.value, path, "line_item.label")?,
            "units" => out.units = expect_opt_string(&entry.value, path, "line_item.units")?,
            "printed" => out.printed = expect_opt_string(&entry.value, path, "line_item.printed")?,
            "sign" => out.sign = expect_opt_string(&entry.value, path, "line_item.sign")?,
            "missing" => out.missing = expect_opt_string(&entry.value, path, "line_item.missing")?,
            "note" => out.note = expect_opt_string(&entry.value, path, "line_item.note")?,
            "cell_notes" => {
                out.cell_notes = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_map(&entry.value, path, "cell_notes", |v, k| {
                        expect_opt_string(v, path, &format!("cell_notes.{k}"))
                    })?)
                };
            }
            "image_regions" => {
                out.image_regions = if entry.value.is_null() {
                    None
                } else {
                    Some(decode_map(&entry.value, path, "image_regions", |v, _| {
                        if v.is_null() {
                            Ok(None)
                        } else {
                            decode_source_region(v, path).map(Some)
                        }
                    })?)
                };
            }
            other => {
                return Err(unknown_property(
                    path,
                    "LineItem",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_source_region(node: &YamlNode, path: &str) -> Result<SourceRegion> {
    let entries = mapping_entries(node, path, "SourceRegion")?;
    let mut out = SourceRegion::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "x" => out.x = expect_i32(&entry.value, path, "image_region.x")?,
            "y" => out.y = expect_i32(&entry.value, path, "image_region.y")?,
            "width" => out.width = expect_i32(&entry.value, path, "image_region.width")?,
            "height" => out.height = expect_i32(&entry.value, path, "image_region.height")?,
            other => {
                return Err(unknown_property(
                    path,
                    "SourceRegion",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

pub fn decode_formulas_file(node: &YamlNode, path: &str) -> Result<FormulasFile> {
    let entries = mapping_entries(node, path, "FormulasFile")?;
    let mut out = FormulasFile::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "formulas" => {
                if !entry.value.is_null() {
                    out.formulas = decode_map(&entry.value, path, "formulas", |v, _| {
                        if v.is_null() {
                            Ok(FormulaDefinition::default())
                        } else {
                            decode_formula_def(v, path)
                        }
                    })?;
                }
            }
            "column_formulas" => {
                if !entry.value.is_null() {
                    out.column_formulas =
                        decode_map(&entry.value, path, "column_formulas", |v, _| {
                            if v.is_null() {
                                Ok(ColumnFormulaDefinition::default())
                            } else {
                                decode_column_formula_def(v, path)
                            }
                        })?;
                }
            }
            "cell_overrides" => {
                if !entry.value.is_null() {
                    out.cell_overrides =
                        decode_map(&entry.value, path, "cell_overrides", |v, line_key| {
                            if v.is_null() {
                                Ok(IndexMap::new())
                            } else {
                                decode_map(v, path, line_key, |cv, _| {
                                    if cv.is_null() {
                                        Ok(CellOverrideDefinition::default())
                                    } else {
                                        decode_cell_override_def(cv, path)
                                    }
                                })
                            }
                        })?;
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "FormulasFile",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_formula_def(node: &YamlNode, path: &str) -> Result<FormulaDefinition> {
    let entries = mapping_entries(node, path, "FormulaDefinition")?;
    let mut out = FormulaDefinition::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "label" => out.label = expect_scalar_string(&entry.value, path, "formula.label")?,
            "formula" => out.formula = expect_scalar_string(&entry.value, path, "formula.formula")?,
            "units" => out.units = expect_opt_string(&entry.value, path, "formula.units")?,
            "note" => out.note = expect_opt_string(&entry.value, path, "formula.note")?,
            "flat" => {
                if !entry.value.is_null() {
                    out.flat = expect_bool(&entry.value, path, "formula.flat")?;
                }
            }
            "cell_notes" => {
                if !entry.value.is_null() {
                    out.cell_notes =
                        decode_map(&entry.value, path, "formula.cell_notes", |v, k| {
                            expect_scalar_string(v, path, &format!("cell_notes.{k}"))
                        })?;
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "FormulaDefinition",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_column_formula_def(node: &YamlNode, path: &str) -> Result<ColumnFormulaDefinition> {
    let entries = mapping_entries(node, path, "ColumnFormulaDefinition")?;
    let mut out = ColumnFormulaDefinition::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "label" => {
                out.label = expect_scalar_string(&entry.value, path, "column_formula.label")?
            }
            "formula" => {
                out.formula = expect_scalar_string(&entry.value, path, "column_formula.formula")?
            }
            "units" => out.units = expect_opt_string(&entry.value, path, "column_formula.units")?,
            "note" => out.note = expect_opt_string(&entry.value, path, "column_formula.note")?,
            "applies_to" => {
                out.applies_to = expect_opt_string(&entry.value, path, "column_formula.applies_to")?
            }
            other => {
                return Err(unknown_property(
                    path,
                    "ColumnFormulaDefinition",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_cell_override_def(node: &YamlNode, path: &str) -> Result<CellOverrideDefinition> {
    let entries = mapping_entries(node, path, "CellOverrideDefinition")?;
    let mut out = CellOverrideDefinition::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "value" => out.value = expect_opt_f64(&entry.value, path, "cell_override.value")?,
            "formula" => {
                out.formula = expect_opt_string(&entry.value, path, "cell_override.formula")?
            }
            "units" => out.units = expect_opt_string(&entry.value, path, "cell_override.units")?,
            "blank" => {
                if !entry.value.is_null() {
                    out.blank = expect_bool(&entry.value, path, "cell_override.blank")?;
                }
            }
            "note" => out.note = expect_opt_string(&entry.value, path, "cell_override.note")?,
            other => {
                return Err(unknown_property(
                    path,
                    "CellOverrideDefinition",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

pub fn decode_checks_file(node: &YamlNode, path: &str) -> Result<ChecksFile> {
    let entries = mapping_entries(node, path, "ChecksFile")?;
    let mut out = ChecksFile::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "checks" => {
                if !entry.value.is_null() {
                    out.checks = decode_map(&entry.value, path, "checks", |v, _| {
                        if v.is_null() {
                            Ok(CheckDefinition::default())
                        } else {
                            decode_check_def(v, path)
                        }
                    })?;
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "ChecksFile",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_check_def(node: &YamlNode, path: &str) -> Result<CheckDefinition> {
    let entries = mapping_entries(node, path, "CheckDefinition")?;
    let mut out = CheckDefinition::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "formula" => out.formula = expect_scalar_string(&entry.value, path, "check.formula")?,
            "expect" => {
                if !entry.value.is_null() {
                    out.expect = expect_f64(&entry.value, path, "check.expect")?;
                }
            }
            "tolerance" => {
                if !entry.value.is_null() {
                    out.tolerance = expect_f64(&entry.value, path, "check.tolerance")?;
                }
            }
            "note" => out.note = expect_opt_string(&entry.value, path, "check.note")?,
            other => {
                return Err(unknown_property(
                    path,
                    "CheckDefinition",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

pub fn decode_sensitivities_file(node: &YamlNode, path: &str) -> Result<SensitivitiesFile> {
    let entries = mapping_entries(node, path, "SensitivitiesFile")?;
    let mut out = SensitivitiesFile::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "sensitivities" => {
                if !entry.value.is_null() {
                    out.sensitivities = decode_map(&entry.value, path, "sensitivities", |v, _| {
                        if v.is_null() {
                            Ok(SensitivityDefinition::default())
                        } else {
                            decode_sensitivity_def(v, path)
                        }
                    })?;
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "SensitivitiesFile",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_sensitivity_def(node: &YamlNode, path: &str) -> Result<SensitivityDefinition> {
    let entries = mapping_entries(node, path, "SensitivityDefinition")?;
    let mut out = SensitivityDefinition::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "title" => out.title = expect_scalar_string(&entry.value, path, "sensitivity.title")?,
            "output" => {
                if !entry.value.is_null() {
                    out.output = decode_sensitivity_coord(&entry.value, path)?;
                }
            }
            "inputs" => {
                if !entry.value.is_null() {
                    let items = entry.value.as_sequence().ok_or_else(|| {
                        Error::InvalidData(format!(
                            "Invalid YAML in '{path}': expected sequence for sensitivity.inputs"
                        ))
                    })?;
                    for item in items {
                        out.inputs.push(decode_sensitivity_input(item, path)?);
                    }
                }
            }
            "valid" => out.valid = expect_opt_string(&entry.value, path, "sensitivity.valid")?,
            other => {
                return Err(unknown_property(
                    path,
                    "SensitivityDefinition",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_sensitivity_coord(node: &YamlNode, path: &str) -> Result<SensitivityCoordinate> {
    let entries = mapping_entries(node, path, "SensitivityCoordinate")?;
    let mut out = SensitivityCoordinate::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "line" => out.line = expect_scalar_string(&entry.value, path, "coordinate.line")?,
            "column" => out.column = expect_scalar_string(&entry.value, path, "coordinate.column")?,
            "label" => out.label = expect_scalar_string(&entry.value, path, "coordinate.label")?,
            other => {
                return Err(unknown_property(
                    path,
                    "SensitivityCoordinate",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_sensitivity_input(node: &YamlNode, path: &str) -> Result<SensitivityInputDefinition> {
    let entries = mapping_entries(node, path, "SensitivityInputDefinition")?;
    let mut out = SensitivityInputDefinition::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "line" => out.line = expect_scalar_string(&entry.value, path, "input.line")?,
            "column" => out.column = expect_scalar_string(&entry.value, path, "input.column")?,
            "label" => out.label = expect_scalar_string(&entry.value, path, "input.label")?,
            "values" => {
                if !entry.value.is_null() {
                    let items = entry.value.as_sequence().ok_or_else(|| {
                        Error::InvalidData(format!(
                            "Invalid YAML in '{path}': expected sequence for input.values"
                        ))
                    })?;
                    for item in items {
                        out.values.push(expect_f64(item, path, "input.values[]")?);
                    }
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "SensitivityInputDefinition",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

pub fn decode_view_file(node: &YamlNode, path: &str) -> Result<ViewFile> {
    let entries = mapping_entries(node, path, "ViewFile")?;
    let mut out = ViewFile::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "title" => out.title = expect_scalar_string(&entry.value, path, "view.title")?,
            "subtitle" => out.subtitle = expect_scalar_string(&entry.value, path, "view.subtitle")?,
            "transpose" => {
                if !entry.value.is_null() {
                    out.transpose = expect_bool(&entry.value, path, "view.transpose")?;
                }
            }
            "columns" => {
                if !entry.value.is_null() {
                    let items = entry.value.as_sequence().ok_or_else(|| {
                        Error::InvalidData(format!(
                            "Invalid YAML in '{path}': expected sequence for view.columns"
                        ))
                    })?;
                    for item in items {
                        out.columns.push(decode_view_column(item, path)?);
                    }
                }
            }
            "rows" => {
                if !entry.value.is_null() {
                    let items = entry.value.as_sequence().ok_or_else(|| {
                        Error::InvalidData(format!(
                            "Invalid YAML in '{path}': expected sequence for view.rows"
                        ))
                    })?;
                    for item in items {
                        out.rows.push(decode_view_row(item, path)?);
                    }
                }
            }
            "sensitivities" => {
                if !entry.value.is_null() {
                    let items = entry.value.as_sequence().ok_or_else(|| {
                        Error::InvalidData(format!(
                            "Invalid YAML in '{path}': expected sequence for view.sensitivities"
                        ))
                    })?;
                    for item in items {
                        out.sensitivities.push(expect_scalar_string(
                            item,
                            path,
                            "view.sensitivities[]",
                        )?);
                    }
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "ViewFile",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_view_column(node: &YamlNode, path: &str) -> Result<ViewColumn> {
    match &node.kind {
        YamlKind::Scalar { value, .. } => Ok(ViewColumn {
            source: Some(value.clone()),
            ..Default::default()
        }),
        YamlKind::Null => Ok(ViewColumn {
            source: Some(String::new()),
            ..Default::default()
        }),
        YamlKind::Mapping { entries, .. } => {
            let mut col = ViewColumn::default();
            for entry in entries {
                let key = mapping_key_str(&entry.key, path)?;
                let val = match &entry.value.kind {
                    YamlKind::Scalar { value, .. } => value.clone(),
                    YamlKind::Null => String::new(),
                    _ => {
                        return Err(Error::InvalidData(format!(
                            "Invalid YAML in '{path}': expected scalar for view column '{key}' (line {})",
                            entry.value.span.start_line
                        )));
                    }
                };
                match key {
                    "source" => col.source = Some(val),
                    "line" => col.line = Some(val),
                    "column" => col.column = Some(val),
                    "label" => col.label = Some(val),
                    "style" => col.style = Some(val),
                    "sign" => col.sign = Some(val),
                    "note" => col.note = Some(val),
                    other => {
                        return Err(Error::InvalidData(format!(
                            "A view column has no property '{other}'"
                        )));
                    }
                }
            }
            Ok(col)
        }
        YamlKind::Sequence { .. } => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected scalar or mapping for view column (line {})",
            node.span.start_line
        ))),
    }
}

fn decode_view_row(node: &YamlNode, path: &str) -> Result<ViewRow> {
    let entries = mapping_entries(node, path, "ViewRow")?;
    let mut out = ViewRow::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "line" => out.line = expect_opt_string(&entry.value, path, "row.line")?,
            "book" => out.book = expect_opt_string(&entry.value, path, "row.book")?,
            "scope" => out.scope = expect_opt_string(&entry.value, path, "row.scope")?,
            "label" => out.label = expect_opt_string(&entry.value, path, "row.label")?,
            "style" => out.style = expect_opt_string(&entry.value, path, "row.style")?,
            "sign" => out.sign = expect_opt_string(&entry.value, path, "row.sign")?,
            "indent" => {
                if !entry.value.is_null() {
                    out.indent = expect_i32(&entry.value, path, "row.indent")?;
                }
            }
            "space" => out.space = expect_opt_string(&entry.value, path, "row.space")?,
            other => {
                return Err(unknown_property(
                    path,
                    "ViewRow",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

pub fn decode_formats_override(node: &YamlNode, path: &str) -> Result<FormatsOverride> {
    let entries = mapping_entries(node, path, "FormatsOverride")?;
    let mut out = FormatsOverride::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "defaults" => {
                if !entry.value.is_null() {
                    out.defaults = decode_defaults_override(&entry.value, path)?;
                }
            }
            "formats" => {
                if !entry.value.is_null() {
                    out.formats = decode_map(&entry.value, path, "formats", |v, _| {
                        if v.is_null() {
                            Ok(FormatSpecOverride::default())
                        } else {
                            decode_format_spec_override(v, path)
                        }
                    })?;
                }
            }
            other => {
                return Err(unknown_property(
                    path,
                    "FormatsOverride",
                    other,
                    entry.key.span.start_line,
                ));
            }
        }
    }
    Ok(out)
}

fn decode_defaults_override(node: &YamlNode, path: &str) -> Result<DefaultsOverride> {
    let entries = mapping_entries(node, path, "DefaultsOverride")?;
    let mut out = DefaultsOverride::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        match key {
            "units" => out.units = expect_opt_string(&entry.value, path, "defaults.units")?,
            "unresolved" => {
                out.unresolved = expect_opt_string(&entry.value, path, "defaults.unresolved")?
            }
            "dash" => out.dash = expect_opt_string(&entry.value, path, "defaults.dash")?,
            "zero" => out.zero = expect_opt_string(&entry.value, path, "defaults.zero")?,
            _ => apply_format_spec_override_field(
                &mut out.spec,
                key,
                &entry.value,
                path,
                entry.key.span.start_line,
            )?,
        }
    }
    Ok(out)
}

fn decode_format_spec_override(node: &YamlNode, path: &str) -> Result<FormatSpecOverride> {
    let entries = mapping_entries(node, path, "FormatSpecOverride")?;
    let mut out = FormatSpecOverride::default();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?;
        apply_format_spec_override_field(
            &mut out,
            key,
            &entry.value,
            path,
            entry.key.span.start_line,
        )?;
    }
    Ok(out)
}

fn apply_format_spec_override_field(
    spec: &mut FormatSpecOverride,
    key: &str,
    value: &YamlNode,
    path: &str,
    line: usize,
) -> Result<()> {
    match key {
        "scale" => spec.scale = expect_opt_f64(value, path, "format.scale")?,
        "decimals" => spec.decimals = expect_opt_i32(value, path, "format.decimals")?,
        "separator" => {
            let raw = expect_opt_string(value, path, "format.separator")?;
            spec.separator = normalize_separator(raw);
        }
        "decimal" => spec.decimal = expect_opt_string(value, path, "format.decimal")?,
        "prefix" => spec.prefix = expect_opt_string(value, path, "format.prefix")?,
        "suffix" => spec.suffix = expect_opt_string(value, path, "format.suffix")?,
        "negative" => spec.negative = expect_opt_string(value, path, "format.negative")?,
        "date" => spec.date = expect_opt_string(value, path, "format.date")?,
        "text" => spec.text = expect_opt_bool(value, path, "format.text")?,
        other => return Err(unknown_property(path, "FormatSpecOverride", other, line)),
    }
    Ok(())
}

fn normalize_separator(value: Option<String>) -> Option<String> {
    let v = value?;
    if v.eq_ignore_ascii_case("true") {
        Some(",".to_string())
    } else if v.eq_ignore_ascii_case("false") {
        Some(String::new())
    } else {
        Some(v)
    }
}
