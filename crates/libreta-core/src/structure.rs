use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use indexmap::IndexMap;
use regex::Regex;

use crate::error::{Error, Result};
use crate::files::{BookFiles, DiskFiles, full_path, full_path_from, relative_path};
use crate::schema::{BookFile, BookInclusion, NavigationItem};
use crate::yaml::{self, YamlKind, YamlNode};

pub const INCLUSION_WILDCARD: &str = "books";

fn inclusion_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_-]*$").unwrap())
}

#[derive(Clone, Debug)]
pub struct BookDefinition {
    pub id: String,
    pub root: PathBuf,
    pub namespace: String,
    pub view_prefix: String,
    pub file: BookFile,
    pub children: Vec<BookDefinition>,
}

pub struct BookStructure {
    pub root: PathBuf,
    pub definition: BookDefinition,
    pub definitions: Vec<BookDefinition>,
}

impl BookStructure {
    pub fn load(root: &Path, source: &dyn BookFiles) -> Result<Self> {
        let full_root = full_path(root)?;
        let mut ancestors = HashSet::new();
        let definition = load_definition(source, &full_root, "", "", "", &mut ancestors)?;
        let mut definitions = Vec::new();
        flatten(&definition, &mut definitions);
        Ok(Self {
            root: full_root,
            definition,
            definitions,
        })
    }

    pub fn load_disk(root: &Path) -> Result<Self> {
        Self::load(root, &DiskFiles::INSTANCE)
    }

    pub fn files(
        &self,
        definition: &BookDefinition,
        file_name: &str,
        source: &dyn BookFiles,
    ) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = self
            .owned_directories_for(definition, source)
            .into_iter()
            .map(|dir| dir.join(file_name))
            .filter(|p| source.file_exists(p))
            .collect();
        found.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
        found
    }

    pub fn files_below(
        &self,
        definition: &BookDefinition,
        search_pattern: &str,
        required_parent: &str,
        source: &dyn BookFiles,
    ) -> Result<Vec<(PathBuf, PathBuf)>> {
        let mut out = Vec::new();
        for dir in self.owned_directories_for(definition, source) {
            if let Some(root_ancestor) = outermost_named_ancestor(definition, &dir, required_parent)
            {
                let scope_folder = root_ancestor
                    .parent()
                    .unwrap_or(&definition.root)
                    .to_path_buf();
                for path in source.files(&dir, search_pattern)? {
                    out.push((path, scope_folder.clone()));
                }
            }
        }
        out.sort_by(|a, b| a.0.to_string_lossy().cmp(&b.0.to_string_lossy()));
        Ok(out)
    }

    pub fn owned_directories(&self, source: &dyn BookFiles) -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for def in &self.definitions {
            for dir in self.owned_directories_for(def, source) {
                if seen.insert(dir.clone()) {
                    out.push(dir);
                }
            }
        }
        out
    }

    pub fn owned_directories_for(
        &self,
        definition: &BookDefinition,
        source: &dyn BookFiles,
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut pending = vec![definition.root.clone()];
        while let Some(directory) = pending.pop() {
            out.push(directory.clone());
            if let Ok(mut children) = source.directories(&directory) {
                children.sort_by(|a, b| b.to_string_lossy().cmp(&a.to_string_lossy()));
                for child in children {
                    if source.file_exists(&child.join("book.yaml")) {
                        continue;
                    }
                    pending.push(child);
                }
            }
        }
        out
    }

    pub fn local_scope(definition: &BookDefinition, folder: &Path) -> String {
        let rel = relative_path(&definition.root, folder);
        if rel == Path::new(".") {
            String::new()
        } else {
            let dotted = path_to_slash(&rel).replace('/', ".");
            normalize(&dotted)
        }
    }

    /// A view's id within its own book, and its id from the root book's navigation.
    pub fn view_id(definition: &BookDefinition, folder: &Path) -> (String, String) {
        let local_id = path_to_slash(&relative_path(&definition.root, folder));
        let full_id = if definition.view_prefix.is_empty() {
            local_id.clone()
        } else {
            format!("{}/{}", definition.view_prefix, local_id)
        };
        (local_id, full_id)
    }

    pub fn scope(definition: &BookDefinition, folder: &Path) -> String {
        Self::qualify(
            &definition.namespace,
            &Self::local_scope(definition, folder),
        )
    }

    pub fn qualify(book_namespace: &str, local_name: &str) -> String {
        let normalized = normalize(local_name);
        if book_namespace.is_empty() {
            normalized
        } else if normalized.is_empty() {
            book_namespace.to_string()
        } else {
            format!("{book_namespace}::{normalized}")
        }
    }

    pub fn normalize(name: &str) -> String {
        normalize(name)
    }

    pub fn is_self(reference: &str) -> bool {
        reference == "self" || reference.ends_with(".self")
    }
}

pub fn normalize(name: &str) -> String {
    name.replace('/', ".").replace('-', "_")
}

pub fn path_to_slash(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            std::path::Component::CurDir => Some(".".to_string()),
            std::path::Component::ParentDir => Some("..".to_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub fn is_within(root: &Path, path: &Path) -> bool {
    let rel = relative_path(root, path);
    if rel.is_absolute() {
        return false;
    }
    let s = path_to_slash(&rel);
    s != ".." && !s.starts_with("../")
}

fn flatten(definition: &BookDefinition, out: &mut Vec<BookDefinition>) {
    out.push(definition.clone());
    for child in &definition.children {
        flatten(child, out);
    }
}

fn outermost_named_ancestor(
    definition: &BookDefinition,
    directory: &Path,
    name: &str,
) -> Option<PathBuf> {
    let mut matched: Option<PathBuf> = None;
    let mut current = directory;
    loop {
        if current.file_name().and_then(|n| n.to_str()) == Some(name) {
            matched = Some(current.to_path_buf());
        }
        if current == definition.root {
            return matched;
        }
        match current.parent() {
            Some(parent) => current = parent,
            None => return matched,
        }
    }
}

fn load_definition(
    source: &dyn BookFiles,
    root: &Path,
    id: &str,
    book_namespace: &str,
    view_prefix: &str,
    ancestors: &mut HashSet<PathBuf>,
) -> Result<BookDefinition> {
    let canonical_root = full_path(root)?;
    if !ancestors.insert(canonical_root.clone()) {
        return Err(Error::InvalidData(format!(
            "book.yaml contains a recursive inclusion at '{}'",
            canonical_root.display()
        )));
    }

    let path = canonical_root.join("book.yaml");
    let path_str = path.to_string_lossy().into_owned();
    let text = source.read_all_text(&path)?;
    let file = load_book_file(&text, &path_str)?;

    let mut children = Vec::new();
    let mut ids = HashSet::new();
    let mut normalized_ids = HashSet::new();

    for inclusion in &file.books {
        if !inclusion_id_regex().is_match(&inclusion.id) {
            return Err(Error::InvalidData(format!(
                "'{path_str}' inclusion id '{}' must begin with a letter and contain only letters, digits, _ or -",
                inclusion.id
            )));
        }
        if !ids.insert(inclusion.id.clone()) {
            return Err(Error::InvalidData(format!(
                "'{path_str}' repeats inclusion id '{}'",
                inclusion.id
            )));
        }
        let normalized_id = normalize(&inclusion.id);
        if normalized_id == INCLUSION_WILDCARD {
            return Err(Error::InvalidData(format!(
                "'{path_str}' inclusion id '{}' is reserved: a formula writes it to mean every included book",
                inclusion.id
            )));
        }
        if !normalized_ids.insert(normalized_id.clone()) {
            return Err(Error::InvalidData(format!(
                "'{path_str}' has a normalized inclusion id collision at '{}'",
                inclusion.id
            )));
        }
        let inc_path = Path::new(&inclusion.path);
        if inclusion.path.is_empty() || inc_path.is_absolute() {
            return Err(Error::InvalidData(format!(
                "'{path_str}' inclusion '{}' must use a relative path",
                inclusion.id
            )));
        }
        let child_root = full_path_from(inc_path, &canonical_root);
        if !is_within(&canonical_root, &child_root) {
            return Err(Error::InvalidData(format!(
                "'{path_str}' inclusion '{}' must stay inside the parent book",
                inclusion.id
            )));
        }
        if !source.file_exists(&child_root.join("book.yaml")) {
            return Err(Error::InvalidData(format!(
                "Included book '{}' at '{}' does not contain book.yaml",
                inclusion.id,
                child_root.display()
            )));
        }

        let child_namespace = BookStructure::qualify(book_namespace, &normalized_id);
        let child_view_prefix = if view_prefix.is_empty() {
            inclusion.id.clone()
        } else {
            format!("{view_prefix}/{}", inclusion.id)
        };
        let mut child_ancestors = ancestors.clone();
        children.push(load_definition(
            source,
            &child_root,
            &inclusion.id,
            &child_namespace,
            &child_view_prefix,
            &mut child_ancestors,
        )?);
    }

    Ok(BookDefinition {
        id: id.to_string(),
        root: canonical_root,
        namespace: book_namespace.to_string(),
        view_prefix: view_prefix.to_string(),
        file,
        children,
    })
}

pub fn load_book_file(text: &str, path: &str) -> Result<BookFile> {
    let docs = yaml::parse_documents(text, path)?;
    if docs.len() != 1 {
        return Err(Error::InvalidData(format!(
            "'{path}' must contain one mapping"
        )));
    }
    let root = &docs[0];
    let Some(entries) = root.as_mapping() else {
        return Err(Error::InvalidData(format!(
            "'{path}' must contain one mapping"
        )));
    };

    const ALLOWED: &[&str] = &[
        "name",
        "short_name",
        "description",
        "units",
        "identifiers",
        "navigation",
        "books",
    ];

    let mut by_key: IndexMap<String, &YamlNode> = IndexMap::new();
    for entry in entries {
        let Some(key_str) = entry.key.as_scalar_str() else {
            return Err(Error::InvalidData(format!(
                "book.yaml contains unknown property: {}",
                describe_node(&entry.key)
            )));
        };
        if !ALLOWED.contains(&key_str) {
            return Err(Error::InvalidData(format!(
                "book.yaml contains unknown property: {key_str}"
            )));
        }
        by_key.insert(key_str.to_string(), &entry.value);
    }

    let name = scalar_prop(&by_key, "name");
    let short_name = scalar_prop(&by_key, "short_name");
    let description = scalar_prop(&by_key, "description");
    let units = scalar_prop(&by_key, "units");

    if name.is_empty() {
        return Err(Error::InvalidData(format!("'{path}' must define name")));
    }
    if short_name.is_empty() {
        return Err(Error::InvalidData(format!(
            "'{path}' must define short_name"
        )));
    }

    let identifiers = if let Some(node) = by_key.get("identifiers") {
        let Some(ident_entries) = node.as_mapping() else {
            return Err(Error::InvalidData(
                "book.yaml identifiers must be a mapping".to_string(),
            ));
        };
        parse_identifiers(ident_entries)?
    } else {
        IndexMap::new()
    };

    let navigation = match by_key.get("navigation") {
        Some(node) => match node.as_sequence() {
            Some(seq) => parse_navigation(seq)?,
            None => {
                return Err(Error::InvalidData(
                    "book.yaml must define navigation as a list".to_string(),
                ));
            }
        },
        None => {
            return Err(Error::InvalidData(
                "book.yaml must define navigation as a list".to_string(),
            ));
        }
    };

    let books = if let Some(node) = by_key.get("books") {
        let Some(seq) = node.as_sequence() else {
            return Err(Error::InvalidData(
                "book.yaml books must be a list".to_string(),
            ));
        };
        parse_books(seq)?
    } else {
        Vec::new()
    };

    Ok(BookFile {
        name,
        short_name,
        description,
        units,
        identifiers,
        navigation,
        books,
    })
}

fn scalar_prop(map: &IndexMap<String, &YamlNode>, key: &str) -> String {
    map.get(key)
        .and_then(|n| n.as_scalar_str())
        .unwrap_or("")
        .to_string()
}

fn describe_node(node: &YamlNode) -> String {
    match &node.kind {
        YamlKind::Null => String::new(),
        YamlKind::Scalar { value, .. } => value.clone(),
        YamlKind::Sequence { .. } => "sequence".to_string(),
        YamlKind::Mapping { .. } => "mapping".to_string(),
    }
}

fn parse_navigation(sequence: &[YamlNode]) -> Result<Vec<NavigationItem>> {
    let mut navigation: Vec<NavigationItem> = Vec::new();
    for node in sequence {
        if let Some(view) = node.as_scalar_str() {
            navigation.push(NavigationItem {
                view: view.to_string(),
                ..Default::default()
            });
            continue;
        }
        if let Some(entries) = node.as_mapping() {
            if is_heading(entries) {
                let heading = parse_heading(entries)?;
                if navigation
                    .iter()
                    .any(|sibling| sibling.heading == heading.heading)
                {
                    return Err(Error::InvalidData(format!(
                        "Navigation repeats heading '{}'",
                        heading.heading
                    )));
                }
                navigation.push(heading);
                continue;
            }
            if entries.len() != 1 {
                return Err(Error::InvalidData(
                    "Each navigation item must be a view id, one view id with nested children, a heading with children, or a book entry".to_string(),
                ));
            }
            let entry = &entries[0];
            let Some(key_str) = entry.key.as_scalar_str() else {
                return Err(Error::InvalidData(
                    "A navigation mapping must have a scalar key".to_string(),
                ));
            };
            if key_str == "book"
                && let Some(book) = entry.value.as_scalar_str()
            {
                navigation.push(NavigationItem {
                    book: book.to_string(),
                    ..Default::default()
                });
                continue;
            }
            let Some(children) = entry.value.as_sequence() else {
                return Err(Error::InvalidData(
                    "A nested navigation item must map one view id to a list of children"
                        .to_string(),
                ));
            };
            navigation.push(NavigationItem {
                view: key_str.to_string(),
                children: parse_navigation(children)?,
                ..Default::default()
            });
            continue;
        }
        return Err(Error::InvalidData(
            "Each navigation item must be a view id, one view id with nested children, a heading with children, or a book entry".to_string(),
        ));
    }
    Ok(navigation)
}

fn is_heading(entries: &[crate::yaml::MappingEntry]) -> bool {
    let mut has_scalar_heading = false;
    for entry in entries {
        let Some(k) = entry.key.as_scalar_str() else {
            return false;
        };
        if k == "heading" {
            if entry.value.as_scalar_str().is_some() || entry.value.is_null() {
                has_scalar_heading = true;
            } else {
                return false;
            }
        } else if k != "children" {
            return false;
        }
    }
    has_scalar_heading
}

fn parse_heading(entries: &[crate::yaml::MappingEntry]) -> Result<NavigationItem> {
    let mut name = String::new();
    let mut children_node: Option<&YamlNode> = None;
    for entry in entries {
        match entry.key.as_scalar_str() {
            Some("heading") => {
                name = entry.value.as_scalar_str().unwrap_or("").to_string();
            }
            Some("children") => {
                children_node = Some(&entry.value);
            }
            _ => {}
        }
    }
    if name.trim().is_empty() {
        return Err(Error::InvalidData(
            "A navigation heading must have a name".to_string(),
        ));
    }
    let Some(children) = children_node.and_then(|n| n.as_sequence()) else {
        return Err(Error::InvalidData(format!(
            "Navigation heading '{name}' must list children"
        )));
    };
    if children.is_empty() {
        return Err(Error::InvalidData(format!(
            "Navigation heading '{name}' must list children"
        )));
    }
    Ok(NavigationItem {
        heading: name,
        children: parse_navigation(children)?,
        ..Default::default()
    })
}

fn parse_books(sequence: &[YamlNode]) -> Result<Vec<BookInclusion>> {
    let mut books = Vec::new();
    for node in sequence {
        let Some(entries) = node.as_mapping() else {
            return Err(Error::InvalidData(
                "Each book inclusion must define id and path".to_string(),
            ));
        };
        let mut by_key: IndexMap<String, &YamlNode> = IndexMap::new();
        for entry in entries {
            let Some(key_str) = entry.key.as_scalar_str() else {
                return Err(Error::InvalidData(format!(
                    "book inclusion contains unknown property: {}",
                    describe_node(&entry.key)
                )));
            };
            if key_str != "id" && key_str != "path" {
                return Err(Error::InvalidData(format!(
                    "book inclusion contains unknown property: {key_str}"
                )));
            }
            by_key.insert(key_str.to_string(), &entry.value);
        }
        let id = scalar_prop(&by_key, "id");
        let path = scalar_prop(&by_key, "path");
        if id.is_empty() || path.is_empty() {
            return Err(Error::InvalidData(
                "Each book inclusion must define id and path".to_string(),
            ));
        }
        books.push(BookInclusion { id, path });
    }
    Ok(books)
}

fn parse_identifiers(entries: &[crate::yaml::MappingEntry]) -> Result<IndexMap<String, String>> {
    let mut identifiers = IndexMap::new();
    for entry in entries {
        let Some(k) = entry.key.as_scalar_str() else {
            return Err(Error::InvalidData(
                "book.yaml identifiers must map non-empty names to non-empty scalar values"
                    .to_string(),
            ));
        };
        let Some(v) = entry.value.as_scalar_str() else {
            return Err(Error::InvalidData(
                "book.yaml identifiers must map non-empty names to non-empty scalar values"
                    .to_string(),
            ));
        };
        if k.is_empty() || v.is_empty() {
            return Err(Error::InvalidData(
                "book.yaml identifiers must map non-empty names to non-empty scalar values"
                    .to_string(),
            ));
        }
        identifiers.insert(k.to_string(), v.to_string());
    }
    Ok(identifiers)
}
