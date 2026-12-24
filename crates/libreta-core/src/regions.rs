use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::book::{Book, unboxed_facts};
use crate::csv;
use crate::error::{Error, Result};
use crate::files::{DiskFiles, full_path, full_path_from, rebase, relative_path};
use crate::payloads::{UnboxedFact, to_json_html_safe};
use crate::schema::{self, SourceRegion, decode_fact_table};
use crate::structure::path_to_slash;
use crate::yaml::{self, MappingEntry, YamlKind, YamlNode};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRegionResult {
    pub regions: usize,
    pub unboxed: Vec<UnboxedFact>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceRegionRequest {
    pub image: Option<String>,
    pub regions: IndexMap<String, IndexMap<String, SourceRegion>>,
}

impl<'de> Deserialize<'de> for SourceRegionRequest {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct RequestVisitor;

        impl<'de> Visitor<'de> for RequestVisitor {
            type Value = SourceRegionRequest;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a source region request object")
            }

            fn visit_unit<E: de::Error>(self) -> std::result::Result<Self::Value, E> {
                Ok(SourceRegionRequest::default())
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut image: Option<String> = None;
                let mut regions: Option<IndexMap<String, IndexMap<String, RegionJson>>> = None;

                while let Some(key) = map.next_key::<String>()? {
                    if key.eq_ignore_ascii_case("image") {
                        image = map.next_value()?;
                    } else if key.eq_ignore_ascii_case("regions") {
                        regions = map.next_value()?;
                    } else {
                        map.next_value::<de::IgnoredAny>()?;
                    }
                }

                let converted = regions
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(line, periods)| {
                        let mapped = periods
                            .into_iter()
                            .map(|(period, r)| (period, r.0))
                            .collect();
                        (line, mapped)
                    })
                    .collect();

                Ok(SourceRegionRequest {
                    image,
                    regions: converted,
                })
            }
        }

        deserializer.deserialize_any(RequestVisitor)
    }
}

struct RegionJson(SourceRegion);

impl<'de> Deserialize<'de> for RegionJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct RegionVisitor;

        impl<'de> Visitor<'de> for RegionVisitor {
            type Value = RegionJson;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a source region object")
            }

            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut region = SourceRegion::default();
                while let Some(key) = map.next_key::<String>()? {
                    if key.eq_ignore_ascii_case("x") {
                        region.x = map.next_value()?;
                    } else if key.eq_ignore_ascii_case("y") {
                        region.y = map.next_value()?;
                    } else if key.eq_ignore_ascii_case("width") {
                        region.width = map.next_value()?;
                    } else if key.eq_ignore_ascii_case("height") {
                        region.height = map.next_value()?;
                    } else {
                        map.next_value::<de::IgnoredAny>()?;
                    }
                }
                Ok(RegionJson(region))
            }
        }

        deserializer.deserialize_map(RegionVisitor)
    }
}

/// Records regions measured by a tool outside Libreta, editing the YAML in place so comments,
/// order, and quoting survive.
pub struct SourceRegionWriter;

impl SourceRegionWriter {
    /// A request naming an image replaces every region in the table, since a new image moves every
    /// coordinate; one without updates only the regions it names. The book is then reloaded, and
    /// the table restored if it no longer loads.
    pub fn write(root: &Path, table_path: &str, regions_path: &str) -> Result<SourceRegionResult> {
        let (full_root, metadata_path, _book) = Self::fact_table(root, table_path)?;
        let csv_path = metadata_path.with_extension("csv");

        let json_text = fs::read_to_string(regions_path)?;
        let request: SourceRegionRequest = serde_json::from_str(&json_text)
            .map_err(|e| Error::InvalidData(format!("Invalid JSON in '{regions_path}': {e}")))?;

        let csv_text = fs::read_to_string(&csv_path)?;
        let csv_path_str = csv_path.to_string_lossy();
        let mut rows: Vec<Vec<String>> = Vec::new();
        for raw_line in csv_text.lines() {
            if raw_line.trim().is_empty() {
                continue;
            }
            let cells = csv::try_split(raw_line).ok_or_else(|| {
                Error::InvalidData(format!("'{csv_path_str}' has a malformed quoted cell"))
            })?;
            rows.push(cells.into_iter().map(|c| c.trim().to_string()).collect());
        }
        if rows.is_empty() {
            return Err(Error::InvalidData(format!("'{csv_path_str}' is empty")));
        }

        let periods: Vec<String> = rows[0].iter().skip(1).cloned().collect();
        let lines: HashSet<String> = rows.iter().skip(1).map(|r| r[0].clone()).collect();

        let unknown_lines: Vec<&str> = request
            .regions
            .keys()
            .filter(|line| !lines.contains(line.as_str()))
            .map(String::as_str)
            .collect();
        if !unknown_lines.is_empty() {
            return Err(Error::InvalidData(format!(
                "'{regions_path}' names lines '{csv_path_str}' does not have: {}",
                unknown_lines.join(", ")
            )));
        }

        let mut seen_unknown_periods = HashSet::new();
        let mut unknown_periods: Vec<&str> = Vec::new();
        for line_regions in request.regions.values() {
            for period in line_regions.keys() {
                if !periods.iter().any(|p| p == period)
                    && seen_unknown_periods.insert(period.as_str())
                {
                    unknown_periods.push(period.as_str());
                }
            }
        }
        if !unknown_periods.is_empty() {
            return Err(Error::InvalidData(format!(
                "'{regions_path}' names periods '{csv_path_str}' does not have: {}; its periods are {}",
                unknown_periods.join(", "),
                periods.join(", ")
            )));
        }

        let mut merged: IndexMap<String, IndexMap<String, SourceRegion>> = IndexMap::new();
        if request.image.is_none() {
            let metadata_str = metadata_path.to_string_lossy().into_owned();
            let existing = schema::load_yaml(&metadata_str, &DiskFiles, decode_fact_table)?;
            if let Some(line_items) = existing.line_items {
                for (line, item_opt) in line_items {
                    let mut period_map = IndexMap::new();
                    if let Some(item) = item_opt
                        && let Some(image_regions) = item.image_regions
                    {
                        for (period, region_opt) in image_regions {
                            if let Some(region) = region_opt {
                                period_map.insert(period, region);
                            }
                        }
                    }
                    merged.insert(line, period_map);
                }
            }
        }

        for (line, regions) in &request.regions {
            let period_regions = merged.entry(line.clone()).or_default();
            for (period, region) in regions {
                period_regions.insert(period.clone(), *region);
            }
        }

        let mut ordered: IndexMap<String, IndexMap<String, SourceRegion>> = IndexMap::new();
        for (line, period_map) in merged {
            let mut ordered_periods = IndexMap::new();
            for period in &periods {
                if let Some(region) = period_map.get(period) {
                    ordered_periods.insert(period.clone(), *region);
                }
            }
            ordered.insert(line, ordered_periods);
        }

        let original = fs::read_to_string(&metadata_path)?;
        let edited = Self::apply(&original, request.image.as_deref(), &ordered)?;
        fs::write(&metadata_path, edited.as_bytes())?;

        let book = match Book::load_disk(&full_root) {
            Ok(b) => b,
            Err(err) => {
                let _ = fs::write(&metadata_path, original.as_bytes());
                return Err(Error::InvalidData(format!(
                    "{}; '{table_path}' is unchanged",
                    err.message()
                )));
            }
        };

        let table = path_to_slash(&relative_path(&book.root, &metadata_path));
        let region_count = request.regions.values().map(IndexMap::len).sum();
        let unboxed = unboxed_facts(&book)
            .into_iter()
            .filter(|fact| fact.table == table)
            .collect();
        Ok(SourceRegionResult {
            regions: region_count,
            unboxed,
        })
    }

    /// The table's full path and the book holding it. A relative path that is not found from the
    /// working folder is read from the book root, as `--check` prints it.
    pub fn fact_table(root: &Path, table_path: &str) -> Result<(PathBuf, PathBuf, Book)> {
        let full_root = full_path(root)?;
        let table = Path::new(table_path);
        let metadata_path = if table.is_absolute() || table.exists() {
            rebase(&full_path(table)?, &full_root)
        } else {
            full_path_from(table, &full_root)
        };
        let csv_path = metadata_path.with_extension("csv");
        let book = Book::load_disk(&full_root)?;

        let mut loaded = false;
        for fact in book.facts.values() {
            for cell in fact.cells.values() {
                if full_path(Path::new(&cell.source_path))? == csv_path {
                    loaded = true;
                    break;
                }
            }
            if loaded {
                break;
            }
        }

        let is_yaml = metadata_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("yaml"));
        if !is_yaml || !loaded {
            return Err(Error::InvalidData(format!(
                "'{table_path}' is not a fact table in {}",
                full_root.display()
            )));
        }

        Ok((full_root, metadata_path, book))
    }

    /// Sets `source.image` unless `image` is `None`, and replaces every `image_regions` in the
    /// table with `regions`, adding a `line_items` entry for a line that has none.
    pub fn apply(
        yaml: &str,
        image: Option<&str>,
        regions: &IndexMap<String, IndexMap<String, SourceRegion>>,
    ) -> Result<String> {
        let newline = if yaml.contains("\r\n") { "\r\n" } else { "\n" };
        let terminated = yaml.ends_with('\n');
        let text = if terminated {
            yaml.to_string()
        } else {
            format!("{yaml}{newline}")
        };

        let root = parse_fact_table_ast(&text)?;
        let line_starts = line_starts(&text);
        let after = |line: usize| -> usize {
            if line < line_starts.len() {
                line_starts[line]
            } else {
                text.len()
            }
        };

        let mut edits: Vec<(usize, usize, String)> = Vec::new();

        if let Some(image_val) = image {
            let source = get_child(&root, "source").ok_or_else(|| {
                Error::InvalidData("Add a source mapping to record an image.".to_string())
            })?;
            let Some(source_entries) = source_block_entries(source) else {
                return Err(Error::InvalidData(
                    "source must be a block mapping to record an image.".to_string(),
                ));
            };
            if source_entries.is_empty() {
                return Err(Error::InvalidData(
                    "source must be a block mapping to record an image.".to_string(),
                ));
            }
            if let Some(existing) = get_child(source, "image") {
                // saphyr-parser places an empty block mapping value's span at the ':' token itself.
                let (start, end) = if existing.is_null()
                    && existing.span.byte_start == existing.span.byte_end
                    && text.as_bytes().get(existing.span.byte_start) == Some(&b':')
                {
                    let pos = existing.span.byte_start + 1;
                    (pos, pos)
                } else {
                    (existing.span.byte_start, existing.span.byte_end)
                };
                let prefix = if start == end { " " } else { "" };
                edits.push((start, end, format!("{prefix}{}", scalar(image_val))));
            } else {
                let indent = " ".repeat(key_indent(&source_entries[0].key));
                let at = match get_child(source, "url") {
                    None => line_starts[source_entries[0].key.span.start_line - 1],
                    Some(url) => after(url.end_line),
                };
                edits.push((
                    at,
                    at,
                    format!("{indent}image: {}{newline}", scalar(image_val)),
                ));
            }
        }

        let items = get_child(&root, "line_items");
        let has_any_regions = regions.values().any(|periods| !periods.is_empty());
        match items.and_then(source_block_entries) {
            None => {
                if has_any_regions {
                    return Err(Error::InvalidData(
                        "line_items must be a block mapping to take image_regions.".to_string(),
                    ));
                }
            }
            Some([]) => {
                if has_any_regions {
                    return Err(Error::InvalidData(
                        "line_items must be a block mapping to take image_regions.".to_string(),
                    ));
                }
            }
            Some(items_entries) => {
                let items_node = items.expect("items present");
                for item in items_entries {
                    let item_key = key_str(&text, &item.key);
                    let periods = regions.get(item_key);
                    let Some(item_entries) = source_block_entries(&item.value) else {
                        if periods.is_some_and(|p| !p.is_empty()) {
                            return Err(Error::InvalidData(format!(
                                "line_items.{item_key} must be a block mapping to take image_regions."
                            )));
                        }
                        continue;
                    };

                    for stale in item_entries
                        .iter()
                        .filter(|pair| key_str(&text, &pair.key) == "image_regions")
                    {
                        let start = line_starts[stale.key.span.start_line - 1];
                        let end = after(stale.value.end_line);
                        edits.push((start, end, String::new()));
                    }

                    if let Some(periods_map) = periods
                        && !periods_map.is_empty()
                    {
                        let last = item_entries
                            .iter()
                            .filter(|pair| key_str(&text, &pair.key) != "image_regions")
                            .map(|pair| pair.value.end_line)
                            .max()
                            .unwrap_or(item.key.span.start_line);
                        let pos = after(last);
                        let indent = key_indent(&item_entries[0].key);
                        edits.push((pos, pos, block(indent, periods_map, newline)));
                    }
                }

                let item_indent = key_indent(&items_entries[0].key);
                let mut added = String::new();
                for (line, periods_map) in regions {
                    if !periods_map.is_empty() && get_child(items_node, line).is_none() {
                        added.push_str(&format!(
                            "{}{}:{newline}",
                            " ".repeat(item_indent),
                            scalar(line)
                        ));
                        added.push_str(&block(item_indent + 2, periods_map, newline));
                    }
                }
                if !added.is_empty() {
                    let pos = after(items_node.end_line);
                    edits.push((pos, pos, added));
                }
            }
        }

        // Applied back to front so earlier offsets hold; at one offset, a removal goes before the insertion replacing it.
        edits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        let mut result = text;
        for (start, end, replacement) in edits {
            result.replace_range(start..end, &replacement);
        }

        if !terminated && result.ends_with(newline) {
            result.truncate(result.len() - newline.len());
        }
        Ok(result)
    }
}

pub fn write_regions(
    root: &Path,
    table_path: &str,
    regions_path: &str,
) -> Result<SourceRegionResult> {
    SourceRegionWriter::write(root, table_path, regions_path)
}

pub fn fact_table(root: &Path, table_path: &str) -> Result<(PathBuf, PathBuf, Book)> {
    SourceRegionWriter::fact_table(root, table_path)
}

fn block(indent: usize, periods: &IndexMap<String, SourceRegion>, newline: &str) -> String {
    let pad = " ".repeat(indent);
    let mut out = format!("{pad}image_regions:{newline}");
    for (period, region) in periods {
        out.push_str(&format!(
            "{pad}  {}: {{ x: {}, y: {}, width: {}, height: {} }}{newline}",
            scalar(period),
            region.x,
            region.y,
            region.width,
            region.height
        ));
    }
    out
}

fn scalar(value: &str) -> String {
    if is_plain_scalar(value) && !is_reserved(value) {
        value.to_string()
    } else {
        to_json_html_safe(value).expect("string JSON serialization")
    }
}

fn is_plain_scalar(value: &str) -> bool {
    static PLAIN_SCALAR: OnceLock<Regex> = OnceLock::new();
    let re = PLAIN_SCALAR.get_or_init(|| {
        Regex::new(r"\A[A-Za-z0-9_./][A-Za-z0-9 _./()-]*\z").expect("valid plain scalar regex")
    });
    !value.ends_with(' ') && re.is_match(value)
}

fn is_reserved(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "~" | "null" | "true" | "false" | "yes" | "no" | "on" | "off" | "y" | "n"
    )
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    let bytes = text.as_bytes();
    for (index, &b) in bytes.iter().enumerate().take(bytes.len().saturating_sub(1)) {
        if b == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

fn parse_fact_table_ast(text: &str) -> Result<YamlNode> {
    let docs = yaml::parse_documents(text, "fact_table").map_err(|e| match e {
        Error::InvalidData(msg) => {
            if let Some(rest) = msg.strip_prefix("Invalid YAML in 'fact_table': ") {
                Error::InvalidData(format!("Invalid YAML: {rest}"))
            } else {
                Error::InvalidData(msg)
            }
        }
        other => other,
    })?;
    let Some(root) = docs.into_iter().next() else {
        return Err(Error::InvalidData(
            "A fact table must be a mapping.".to_string(),
        ));
    };
    if !root.is_block_mapping() {
        return Err(Error::InvalidData(
            "A fact table must be a block mapping.".to_string(),
        ));
    }
    validate_plain_keys(&root)?;
    Ok(root)
}

fn validate_plain_keys(node: &YamlNode) -> Result<()> {
    match &node.kind {
        YamlKind::Mapping { entries, .. } => {
            for entry in entries {
                if matches!(
                    entry.key.kind,
                    YamlKind::Sequence { .. } | YamlKind::Mapping { .. }
                ) {
                    return Err(Error::InvalidData(format!(
                        "Line {} has a key that is not a plain value.",
                        entry.key.span.start_line
                    )));
                }
                validate_plain_keys(&entry.value)?;
            }
        }
        YamlKind::Sequence { items, .. } => {
            for item in items {
                validate_plain_keys(item)?;
            }
        }
        YamlKind::Null | YamlKind::Scalar { .. } => {}
    }
    Ok(())
}

fn source_block_entries(node: &YamlNode) -> Option<&[MappingEntry]> {
    match &node.kind {
        YamlKind::Mapping {
            entries,
            flow: false,
        } => Some(entries.as_slice()),
        _ => None,
    }
}

fn get_child<'a>(node: &'a YamlNode, key: &str) -> Option<&'a YamlNode> {
    let entries = node.as_mapping()?;
    entries
        .iter()
        .find(|entry| match &entry.key.kind {
            YamlKind::Scalar { value, .. } => value == key,
            YamlKind::Null => key.is_empty(),
            _ => false,
        })
        .map(|entry| &entry.value)
}

fn key_str<'a>(text: &'a str, key: &'a YamlNode) -> &'a str {
    match &key.kind {
        YamlKind::Scalar { value, .. } => value.as_str(),
        YamlKind::Null => &text[key.span.byte_start..key.span.byte_end],
        _ => "",
    }
}

fn key_indent(key: &YamlNode) -> usize {
    key.span.start_col.saturating_sub(1)
}
