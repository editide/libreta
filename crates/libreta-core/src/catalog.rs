use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use crate::book::Book;
use crate::error::{Error, Result};
use crate::payloads::{CatalogHeading, ViewCatalog, ViewCatalogEntry};
use crate::schema::NavigationItem;
use crate::structure::{BookDefinition, BookStructure};

pub struct CatalogLoader;

impl CatalogLoader {
    pub fn load(book: &Book, version: i64) -> Result<ViewCatalog> {
        let structure = &book.structure;
        let mut views_by_book: HashMap<String, IndexMap<String, ViewCatalogEntry>> = HashMap::new();

        for definition in &structure.definitions {
            let mut discovered = IndexMap::new();
            for path in structure.files(definition, "view.yaml", book.source.as_ref()) {
                let (local_id, id) = BookStructure::view_id(definition, path.parent().unwrap());
                let title = &book.presentations[&id].title;
                let display_title = if !title.is_empty() {
                    title.clone()
                } else {
                    let seg = local_id.rsplit('/').next().unwrap_or(&local_id);
                    label(seg)
                };
                let book_prefix = if definition.view_prefix.is_empty() {
                    None
                } else {
                    Some(definition.view_prefix.clone())
                };
                discovered.insert(
                    local_id,
                    ViewCatalogEntry {
                        id,
                        title: display_title,
                        headings: Vec::new(),
                        book: book_prefix,
                    },
                );
            }
            validate_local_navigation(definition, &discovered)?;
            views_by_book.insert(definition.view_prefix.clone(), discovered);
        }

        let mut views = Vec::new();
        let root_depth = depth(&structure.definition.view_prefix);
        add_navigation(
            &structure.definition,
            &structure.definition.file.navigation,
            &views_by_book,
            &mut views,
            &[],
            root_depth,
        );

        Ok(ViewCatalog {
            name: structure.definition.file.name.clone(),
            short_name: structure.definition.file.short_name.clone(),
            views,
            version,
            error: None,
        })
    }
}

fn validate_local_navigation(
    definition: &BookDefinition,
    discovered: &IndexMap<String, ViewCatalogEntry>,
) -> Result<()> {
    let mut included = HashSet::new();
    validate_local_items(
        definition,
        &definition.file.navigation,
        None,
        discovered,
        &mut included,
    )?;

    let mut omitted: Vec<&str> = discovered
        .keys()
        .filter(|k| !included.contains(k.as_str()))
        .map(String::as_str)
        .collect();
    omitted.sort();
    if !omitted.is_empty() {
        return Err(Error::InvalidData(format!(
            "'{}' navigation omits: {}",
            definition.root.join("book.yaml").display(),
            omitted.join(", ")
        )));
    }
    Ok(())
}

fn validate_local_items(
    definition: &BookDefinition,
    items: &[NavigationItem],
    parent: Option<&str>,
    discovered: &IndexMap<String, ViewCatalogEntry>,
    included: &mut HashSet<String>,
) -> Result<()> {
    for item in items {
        if !item.heading.is_empty() {
            validate_local_items(definition, &item.children, parent, discovered, included)?;
            continue;
        }
        if !item.book.is_empty() {
            if !definition.children.iter().any(|c| c.id == item.book) {
                return Err(Error::InvalidData(format!(
                    "Navigation references unknown included book: {}",
                    item.book
                )));
            }
            continue;
        }
        if let Some(p) = parent
            && !item.view.starts_with(&format!("{p}/"))
        {
            return Err(Error::InvalidData(format!(
                "Navigation view '{}' is not nested beneath '{p}'",
                item.view
            )));
        }
        if !discovered.contains_key(&item.view) {
            return Err(Error::InvalidData(format!(
                "Navigation references unknown view: {}",
                item.view
            )));
        }
        if !included.insert(item.view.clone()) {
            return Err(Error::InvalidData(format!(
                "Navigation repeats view: {}",
                item.view
            )));
        }
        validate_local_items(
            definition,
            &item.children,
            Some(&item.view),
            discovered,
            included,
        )?;
    }
    Ok(())
}

fn add_navigation(
    definition: &BookDefinition,
    items: &[NavigationItem],
    views_by_book: &HashMap<String, IndexMap<String, ViewCatalogEntry>>,
    views: &mut Vec<ViewCatalogEntry>,
    headings: &[CatalogHeading],
    current_depth: i32,
) {
    for item in items {
        if !item.heading.is_empty() {
            let mut nested = headings.to_vec();
            nested.push(CatalogHeading {
                name: item.heading.clone(),
                depth: current_depth,
            });
            add_navigation(
                definition,
                &item.children,
                views_by_book,
                views,
                &nested,
                current_depth,
            );
            continue;
        }
        if !item.book.is_empty() {
            let child = definition
                .children
                .iter()
                .find(|c| c.id == item.book)
                .expect("validated child book");
            add_navigation(
                child,
                &child.file.navigation,
                views_by_book,
                views,
                headings,
                depth(&child.view_prefix),
            );
            continue;
        }
        let mut entry = views_by_book[&definition.view_prefix][&item.view].clone();
        entry.headings = headings.to_vec();
        let entry_id = entry.id.clone();
        views.push(entry);
        add_navigation(
            definition,
            &item.children,
            views_by_book,
            views,
            headings,
            depth(&entry_id),
        );
    }
}

fn depth(path: &str) -> i32 {
    if path.is_empty() {
        0
    } else {
        path.split('/').count() as i32
    }
}

fn label(segment: &str) -> String {
    segment
        .split('-')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => {
                    let mut out = first.to_uppercase().to_string();
                    out.push_str(chars.as_str());
                    out
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
