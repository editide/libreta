use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use saphyr_parser::{Event, Parser, ScalarStyle as SaphyrScalarStyle, Span, SpannedEventReceiver};

use crate::error::{Error, Result, YamlSpan};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarStyle {
    Plain,
    SingleQuoted,
    DoubleQuoted,
    Literal,
    Folded,
}

impl From<SaphyrScalarStyle> for ScalarStyle {
    fn from(s: SaphyrScalarStyle) -> Self {
        match s {
            SaphyrScalarStyle::Plain => ScalarStyle::Plain,
            SaphyrScalarStyle::SingleQuoted => ScalarStyle::SingleQuoted,
            SaphyrScalarStyle::DoubleQuoted => ScalarStyle::DoubleQuoted,
            SaphyrScalarStyle::Literal => ScalarStyle::Literal,
            SaphyrScalarStyle::Folded => ScalarStyle::Folded,
        }
    }
}

#[derive(Clone, Debug)]
pub struct MappingEntry {
    pub key: YamlNode,
    pub value: YamlNode,
}

#[derive(Clone, Debug)]
pub enum YamlKind {
    Null,
    Scalar {
        value: String,
        style: ScalarStyle,
        tag: Option<String>,
    },
    Sequence {
        items: Vec<YamlNode>,
        flow: bool,
    },
    Mapping {
        entries: Vec<MappingEntry>,
        flow: bool,
    },
}

#[derive(Clone, Debug)]
pub struct YamlNode {
    pub kind: YamlKind,
    pub span: YamlSpan,
    pub end_line: usize,
}

impl YamlNode {
    pub fn is_null(&self) -> bool {
        matches!(self.kind, YamlKind::Null)
    }

    pub fn as_scalar_str(&self) -> Option<&str> {
        match &self.kind {
            YamlKind::Scalar { value, .. } => Some(value.as_str()),
            _ => None,
        }
    }

    pub fn as_mapping(&self) -> Option<&[MappingEntry]> {
        match &self.kind {
            YamlKind::Mapping { entries, .. } => Some(entries.as_slice()),
            _ => None,
        }
    }

    pub fn as_sequence(&self) -> Option<&[YamlNode]> {
        match &self.kind {
            YamlKind::Sequence { items, .. } => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn is_block_mapping(&self) -> bool {
        matches!(self.kind, YamlKind::Mapping { flow: false, .. })
    }
}

struct CharIndexMap {
    char_to_byte: Vec<usize>,
}

impl CharIndexMap {
    fn new(text: &str) -> Self {
        let mut char_to_byte: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
        char_to_byte.push(text.len());
        Self { char_to_byte }
    }

    fn to_byte(&self, char_idx: usize) -> usize {
        self.char_to_byte
            .get(char_idx)
            .copied()
            .unwrap_or_else(|| *self.char_to_byte.last().unwrap_or(&0))
    }

    fn span(&self, s: Span) -> YamlSpan {
        YamlSpan {
            byte_start: self.to_byte(s.start.index()),
            byte_end: self.to_byte(s.end.index()),
            start_line: s.start.line(),
            start_col: s.start.col() + 1,
            end_line: s.end.line(),
            end_col: s.end.col() + 1,
        }
    }
}

struct EventCollector<'input> {
    events: Vec<(Event<'input>, Span)>,
}

impl<'input> SpannedEventReceiver<'input> for EventCollector<'input> {
    fn on_event(&mut self, ev: Event<'input>, span: Span) {
        self.events.push((ev, span));
    }
}

pub fn parse_documents(text: &str, path: &str) -> Result<Vec<YamlNode>> {
    let map = CharIndexMap::new(text);
    let mut parser = Parser::new_from_str(text);
    let mut collector = EventCollector { events: Vec::new() };
    parser
        .load(&mut collector, true)
        .map_err(|e| Error::InvalidData(format!("Invalid YAML in '{path}': {e}")))?;

    let mut pos = 0usize;
    let events = collector.events;

    if matches!(events.get(pos), Some((Event::StreamStart, _))) {
        pos += 1;
    }

    let mut docs = Vec::new();
    while pos < events.len() {
        match &events[pos].0 {
            Event::StreamEnd => break,
            Event::DocumentStart(_) => {
                pos += 1;
                let mut anchors: HashMap<usize, YamlNode> = HashMap::new();
                let mut active_anchors: HashSet<usize> = HashSet::new();
                let doc = read_node(
                    text,
                    &map,
                    &events,
                    &mut pos,
                    &mut anchors,
                    &mut active_anchors,
                    path,
                )?;
                if matches!(events.get(pos), Some((Event::DocumentEnd, _))) {
                    pos += 1;
                }
                docs.push(doc);
            }
            other => {
                return Err(Error::InvalidData(format!(
                    "Invalid YAML in '{path}': unexpected event {other:?}"
                )));
            }
        }
    }
    Ok(docs)
}

pub fn parse_single_optional(text: &str, path: &str) -> Result<Option<YamlNode>> {
    let docs = parse_documents(text, path)?;
    match docs.len() {
        0 => Ok(None),
        1 => {
            let doc = docs.into_iter().next().unwrap();
            if doc.is_null() {
                Ok(None)
            } else {
                Ok(Some(doc))
            }
        }
        _ => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected a single document, found {}",
            docs.len()
        ))),
    }
}

fn read_node<'input>(
    text: &str,
    map: &CharIndexMap,
    events: &[(Event<'input>, Span)],
    pos: &mut usize,
    anchors: &mut HashMap<usize, YamlNode>,
    active_anchors: &mut HashSet<usize>,
    path: &str,
) -> Result<YamlNode> {
    let Some((ev, raw_span)) = events.get(*pos) else {
        return Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': unexpected end of YAML stream"
        )));
    };
    *pos += 1;
    let span = map.span(*raw_span);

    match ev {
        Event::Alias(anchor_id) => {
            if active_anchors.contains(anchor_id) {
                return Err(Error::InvalidData(format!(
                    "Invalid YAML in '{path}': cyclic alias"
                )));
            }
            anchors.get(anchor_id).cloned().ok_or_else(|| {
                Error::InvalidData(format!("Invalid YAML in '{path}': unknown alias"))
            })
        }
        Event::Scalar(val, style, anchor_id, tag) => {
            let style = ScalarStyle::from(*style);
            let tag_str = tag.as_ref().map(|t| {
                if t.is_yaml_core_schema() {
                    format!("!!{}", t.suffix)
                } else {
                    t.to_string()
                }
            });
            let is_null = style == ScalarStyle::Plain
                && tag_str.is_none()
                && matches!(val.as_ref(), "" | "~" | "null" | "Null" | "NULL");
            let end_line = span.adjusted_end_line();
            let node = if is_null {
                YamlNode {
                    kind: YamlKind::Null,
                    span,
                    end_line,
                }
            } else {
                YamlNode {
                    kind: YamlKind::Scalar {
                        value: val.as_ref().to_string(),
                        style,
                        tag: tag_str,
                    },
                    span,
                    end_line,
                }
            };
            if *anchor_id != 0 {
                anchors.insert(*anchor_id, node.clone());
            }
            Ok(node)
        }
        Event::SequenceStart(anchor_id, _tag) => {
            let flow = text[span.byte_start..].starts_with('[');
            if *anchor_id != 0 {
                active_anchors.insert(*anchor_id);
            }
            let mut items = Vec::new();
            let mut max_end_line = span.adjusted_end_line();
            while *pos < events.len() {
                if let Event::SequenceEnd = events[*pos].0 {
                    let end_span = map.span(events[*pos].1);
                    *pos += 1;
                    if flow {
                        max_end_line = end_span.adjusted_end_line();
                    }
                    break;
                }
                let item = read_node(text, map, events, pos, anchors, active_anchors, path)?;
                max_end_line = max_end_line.max(item.end_line);
                items.push(item);
            }
            let node = YamlNode {
                kind: YamlKind::Sequence { items, flow },
                span,
                end_line: max_end_line,
            };
            if *anchor_id != 0 {
                active_anchors.remove(anchor_id);
                anchors.insert(*anchor_id, node.clone());
            }
            Ok(node)
        }
        Event::MappingStart(anchor_id, _tag) => {
            let flow = text[span.byte_start..].starts_with('{');
            if *anchor_id != 0 {
                active_anchors.insert(*anchor_id);
            }
            let mut entries = Vec::new();
            let mut max_end_line = span.adjusted_end_line();
            while *pos < events.len() {
                if let Event::MappingEnd = events[*pos].0 {
                    let end_span = map.span(events[*pos].1);
                    *pos += 1;
                    if flow {
                        max_end_line = end_span.adjusted_end_line();
                    }
                    break;
                }
                let key = read_node(text, map, events, pos, anchors, active_anchors, path)?;
                let value = read_node(text, map, events, pos, anchors, active_anchors, path)?;
                max_end_line = max_end_line.max(value.end_line);
                entries.push(MappingEntry { key, value });
            }
            let node = YamlNode {
                kind: YamlKind::Mapping { entries, flow },
                span,
                end_line: max_end_line,
            };
            if *anchor_id != 0 {
                active_anchors.remove(anchor_id);
                anchors.insert(*anchor_id, node.clone());
            }
            Ok(node)
        }
        other => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': unexpected event {other:?}"
        ))),
    }
}

pub fn mapping_entries<'a>(
    node: &'a YamlNode,
    path: &str,
    context: &str,
) -> Result<&'a [MappingEntry]> {
    node.as_mapping().ok_or_else(|| {
        Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected mapping for {context}"
        ))
    })
}

pub fn mapping_key_str<'a>(key: &'a YamlNode, path: &str) -> Result<&'a str> {
    if key.is_null() {
        return Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': mapping key cannot be null (line {})",
            key.span.start_line
        )));
    }
    key.as_scalar_str().ok_or_else(|| {
        Error::InvalidData(format!(
            "Invalid YAML in '{path}': mapping key must be a scalar (line {})",
            key.span.start_line
        ))
    })
}

pub fn expect_scalar_string(node: &YamlNode, path: &str, context: &str) -> Result<String> {
    match &node.kind {
        YamlKind::Scalar { value, .. } => Ok(value.clone()),
        YamlKind::Null => Ok(String::new()),
        _ => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected scalar for {context} (line {})",
            node.span.start_line
        ))),
    }
}

pub fn expect_opt_string(node: &YamlNode, path: &str, context: &str) -> Result<Option<String>> {
    match &node.kind {
        YamlKind::Null => Ok(None),
        YamlKind::Scalar { value, .. } => Ok(Some(value.clone())),
        _ => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected scalar or null for {context} (line {})",
            node.span.start_line
        ))),
    }
}

pub fn expect_bool(node: &YamlNode, path: &str, context: &str) -> Result<bool> {
    match &node.kind {
        YamlKind::Scalar { value, .. } => {
            if value.eq_ignore_ascii_case("true") {
                Ok(true)
            } else if value.eq_ignore_ascii_case("false") {
                Ok(false)
            } else {
                Err(Error::InvalidData(format!(
                    "Invalid YAML in '{path}': expected boolean for {context}, got '{value}' (line {})",
                    node.span.start_line
                )))
            }
        }
        _ => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected boolean for {context} (line {})",
            node.span.start_line
        ))),
    }
}

pub fn expect_opt_bool(node: &YamlNode, path: &str, context: &str) -> Result<Option<bool>> {
    if node.is_null() {
        return Ok(None);
    }
    expect_bool(node, path, context).map(Some)
}

pub fn expect_f64(node: &YamlNode, path: &str, context: &str) -> Result<f64> {
    match &node.kind {
        YamlKind::Scalar { value, .. } => parse_yaml_f64(value).ok_or_else(|| {
            Error::InvalidData(format!(
                "Invalid YAML in '{path}': expected number for {context}, got '{value}' (line {})",
                node.span.start_line
            ))
        }),
        _ => Err(Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected number for {context} (line {})",
            node.span.start_line
        ))),
    }
}

pub fn expect_opt_f64(node: &YamlNode, path: &str, context: &str) -> Result<Option<f64>> {
    if node.is_null() {
        return Ok(None);
    }
    expect_f64(node, path, context).map(Some)
}

/// Parses a YAML 1.1 integer into `i32`, matching YamlDotNet:
/// - Trims whitespace inside quoted integer strings
/// - Rejects floats / exponentials (`1.0`, `1e2`)
/// - Enforces `i32` bounds
/// - Supports decimal (`1_000`, `+5`, `-0`), hex (`0x10`), and YAML 1.1 octal (`012` -> `10`).
pub fn expect_i32(node: &YamlNode, path: &str, context: &str) -> Result<i32> {
    let raw = match &node.kind {
        YamlKind::Scalar { value, .. } => value.trim(),
        _ => {
            return Err(Error::InvalidData(format!(
                "Invalid YAML in '{path}': expected integer for {context} (line {})",
                node.span.start_line
            )));
        }
    };
    parse_yaml_i32(raw).ok_or_else(|| {
        Error::InvalidData(format!(
            "Invalid YAML in '{path}': expected 32-bit integer for {context}, got '{raw}' (line {})",
            node.span.start_line
        ))
    })
}

pub fn expect_opt_i32(node: &YamlNode, path: &str, context: &str) -> Result<Option<i32>> {
    if node.is_null() {
        return Ok(None);
    }
    expect_i32(node, path, context).map(Some)
}

pub fn parse_yaml_i32(raw: &str) -> Option<i32> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (negative, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    if rest.is_empty() {
        return None;
    }

    let cleaned: String = rest.chars().filter(|&c| c != '_').collect();
    if cleaned.is_empty() {
        return None;
    }

    let val_i64: i64 = if let Some(hex) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        if hex.is_empty() {
            return None;
        }
        let mag = i64::from_str_radix(hex, 16).ok()?;
        if negative { -mag } else { mag }
    } else if cleaned.len() > 1 && cleaned.starts_with('0') {
        if !cleaned.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
            return None;
        }
        let mag = i64::from_str_radix(&cleaned, 8).ok()?;
        if negative { -mag } else { mag }
    } else {
        if !cleaned.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mag = cleaned.parse::<i64>().ok()?;
        if negative { -mag } else { mag }
    };

    i32::try_from(val_i64).ok()
}

pub fn parse_yaml_f64(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if s.eq_ignore_ascii_case(".inf") || s.eq_ignore_ascii_case("+.inf") {
        return Some(f64::INFINITY);
    }
    if s.eq_ignore_ascii_case("-.inf") {
        return Some(f64::NEG_INFINITY);
    }
    if s.eq_ignore_ascii_case(".nan") {
        return Some(f64::NAN);
    }
    let cleaned: String = s.chars().filter(|&c| c != '_').collect();
    cleaned.parse::<f64>().ok()
}

pub fn decode_map<T, F>(
    node: &YamlNode,
    path: &str,
    context: &str,
    mut decode_val: F,
) -> Result<IndexMap<String, T>>
where
    F: FnMut(&YamlNode, &str) -> Result<T>,
{
    let entries = mapping_entries(node, path, context)?;
    let mut map = IndexMap::new();
    for entry in entries {
        let key = mapping_key_str(&entry.key, path)?.to_string();
        let val = decode_val(&entry.value, &key)?;
        map.insert(key, val);
    }
    Ok(map)
}
