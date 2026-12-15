use std::collections::HashMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as Base64Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use indexmap::{IndexMap, IndexSet};
use rayon::prelude::*;
use regex::Regex;
use serde::Serialize;

use crate::book::{Book, ViewData, image_content_type};
use crate::catalog::CatalogLoader;
use crate::engine::Engine;
use crate::error::{Error, Result};
use crate::files::{BookFiles, DiskFiles, full_path_from, normalize_lexical};
use crate::payload_builder::PayloadBuilder;
use crate::payloads::{SourcePayload, ViewCatalog, ViewPayload, to_json_html_safe};
use crate::picture_cache::PictureCache;
use crate::view::View;

const ICON_TAG: &str = "<link rel=\"icon\" href=\"favicon.png\" type=\"image/png\">";
const STYLE_TAG: &str = "<link rel=\"stylesheet\" href=\"app.css\">";
const SCRIPT_TAG: &str = "<script src=\"app.js\"></script>";

/// Twice the width a page of a filing has on screen, so its text stays sharp zoomed in, at half the
/// bytes of a capture at twice that.
const MAX_IMAGE_WIDTH: u32 = 1400;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentedLine {
    pub view: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<IndexMap<String, String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookSnapshotPayload {
    pub catalog: ViewCatalog,
    pub views: IndexMap<String, ViewPayload>,
    pub images: IndexMap<String, String>,
    pub lines: IndexMap<String, PresentedLine>,
    pub exported: String,
}

/// Resolves `src/Libreta/wwwroot` read-only from workspace or executable ancestors.
pub fn resolve_assets_dir() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors() {
            let candidate = ancestor.join("src").join("Libreta").join("wwwroot");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            let candidate = ancestor.join("src").join("Libreta").join("wwwroot");
            if candidate.is_dir() {
                return candidate;
            }
        }
        if let Some(exe_dir) = exe.parent() {
            let candidate = exe_dir.join("wwwroot");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }

    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let candidate = normalize_lexical(
            &Path::new(manifest_dir)
                .join("..")
                .join("..")
                .join("..")
                .join("src")
                .join("Libreta")
                .join("wwwroot"),
        );
        if candidate.is_dir() {
            return candidate;
        }
    }

    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("wwwroot")))
        .unwrap_or_else(|| PathBuf::from("wwwroot"))
}

pub fn build_html(
    root: &Path,
    assets: &Path,
    pictures: Option<&PictureCache>,
    source: Option<Arc<dyn BookFiles>>,
) -> Result<String> {
    let source = source.unwrap_or_else(|| Arc::new(DiskFiles));
    let book = Book::load(root, source)?;
    build_html_book(&book, assets, pictures)
}

pub fn build_html_book(
    book: &Book,
    assets: &Path,
    pictures: Option<&PictureCache>,
) -> Result<String> {
    let pictures = pictures.unwrap_or_else(|| PictureCache::user());
    let (mut snapshot, scales) = snapshot(book, pictures)?;
    scale_regions(&mut snapshot.views, &scales);

    let script = fs::read_to_string(assets.join("app.js"))?;
    if script.to_ascii_lowercase().contains("</script") {
        return Err(Error::InvalidData(
            "app.js contains '</script' and cannot be inlined.".to_string(),
        ));
    }

    let html = fs::read_to_string(assets.join("index.html"))?;
    let icon_uri = data_uri(&assets.join("favicon.png"))?;
    let html = replace_tag(
        &html,
        ICON_TAG,
        &format!("<link rel=\"icon\" href=\"{icon_uri}\" type=\"image/png\">"),
    )?;

    let css = fs::read_to_string(assets.join("app.css"))?;
    let style = inline_fonts(&css, assets)?;
    let html = replace_tag(&html, STYLE_TAG, &format!("<style>{style}</style>"))?;

    let snapshot_json = to_json_html_safe(&snapshot)
        .map_err(|e| Error::InvalidData(format!("JSON serialization failed: {e}")))?;

    replace_tag(
        &html,
        SCRIPT_TAG,
        &format!(
            "<script type=\"application/json\" id=\"libreta-snapshot\">{snapshot_json}</script>\n  <script>{script}</script>"
        ),
    )
}

fn snapshot(
    book: &Book,
    pictures: &PictureCache,
) -> Result<(BookSnapshotPayload, HashMap<String, f64>)> {
    let catalog = CatalogLoader::load(book, 1)?;
    let mut views: IndexMap<String, ViewPayload> = IndexMap::new();
    for (id, view_data) in &book.views {
        let view = as_view(book, view_data);
        views.insert(
            id.clone(),
            PayloadBuilder::build(&view, &mut Engine::new(&view), 1)?,
        );
    }

    let mut lines = presented_lines(book);
    for line in book.formulas.keys().chain(book.facts.keys()) {
        if !lines.contains_key(line) {
            let view = View::for_line(book, line)?;
            let payload = PayloadBuilder::build(&view, &mut Engine::new(&view), 1)?;
            views.insert(view.id.clone(), payload);
            lines.insert(
                line.clone(),
                PresentedLine {
                    view: view.id,
                    columns: None,
                },
            );
        }
    }

    let image_list: Vec<String> = source_images(book).into_iter().collect();
    let encoded_images: Vec<Result<(String, (String, f64))>> = image_list
        .par_iter()
        .map(|image| {
            let full = full_path_from(Path::new(image), &book.root);
            let embedded = source_image(&full, pictures, book.source.as_ref())?;
            Ok((image.clone(), embedded))
        })
        .collect();

    let mut images = IndexMap::new();
    let mut scales = HashMap::new();
    for item in encoded_images {
        let (name, (uri, scale)) = item?;
        images.insert(name.clone(), uri);
        scales.insert(name, scale);
    }

    let exported = chrono::Local::now().to_rfc3339();
    Ok((
        BookSnapshotPayload {
            catalog,
            views,
            images,
            lines,
            exported,
        },
        scales,
    ))
}

fn scale_regions(views: &mut IndexMap<String, ViewPayload>, scales: &HashMap<String, f64>) {
    for view in views.values_mut() {
        for col in &mut view.columns {
            if let Some(source) = &mut col.source {
                scale_source_region(source, scales);
            }
        }
        for row in &mut view.rows {
            if let Some(source) = &mut row.source {
                scale_source_region(source, scales);
            }
            for cell in &mut row.cells {
                if let Some(source) = &mut cell.source {
                    scale_source_region(source, scales);
                }
            }
        }
    }
}

fn scale_source_region(source: &mut SourcePayload, scales: &HashMap<String, f64>) {
    let Some(&scale) = scales.get(&source.image) else {
        return;
    };
    if scale == 1.0 {
        return;
    }
    if let Some(region) = &mut source.region {
        region.x = ((region.x as f64) * scale).round_ties_even() as i32;
        region.y = ((region.y as f64) * scale).round_ties_even() as i32;
        region.width = (((region.width as f64) * scale).round_ties_even() as i32).max(1);
        region.height = (((region.height as f64) * scale).round_ties_even() as i32).max(1);
    }
}

fn presented_lines(book: &Book) -> IndexMap<String, PresentedLine> {
    let mut grouped: IndexMap<String, Vec<(String, String)>> = IndexMap::new();
    for coord in book.presented_coordinates() {
        grouped
            .entry(coord.line.clone())
            .or_default()
            .push((coord.line.clone(), coord.column.clone()));
    }

    let mut out = IndexMap::new();
    for (line, coords) in grouped {
        let view = book
            .presenting_view(&line, None, "", None)
            .expect("presented line has presenting view");
        let mut columns = IndexMap::new();
        for (c_line, c_col) in coords {
            let col_view = book
                .presenting_view(&c_line, Some(&c_col), "", None)
                .expect("presented coordinate has presenting view");
            if col_view != view {
                columns.insert(c_col, col_view);
            }
        }
        out.insert(
            line,
            PresentedLine {
                view,
                columns: if columns.is_empty() {
                    None
                } else {
                    Some(columns)
                },
            },
        );
    }
    out
}

pub fn source_images(book: &Book) -> IndexSet<String> {
    let mut set = IndexSet::new();
    for fact in book.facts.values() {
        for cell in fact.cells.values() {
            if !cell.source_image.is_empty() {
                set.insert(cell.source_image.clone());
            }
        }
    }
    set
}

fn data_uri(path: &Path) -> Result<String> {
    let content_type = image_content_type(path).ok_or_else(|| {
        Error::InvalidData(format!(
            "not an image the page can show: {}",
            path.display()
        ))
    })?;
    let bytes = fs::read(path)?;
    Ok(format!(
        "data:{content_type};base64,{}",
        BASE64.encode(bytes)
    ))
}

fn source_image(
    path: &Path,
    pictures: &PictureCache,
    source: &dyn BookFiles,
) -> Result<(String, f64)> {
    let content_type = image_content_type(path).ok_or_else(|| {
        Error::InvalidData(format!(
            "not an image the page can show: {}",
            path.display()
        ))
    })?;
    let original = source.read_all_bytes(path)?;
    let webp = if matches!(content_type, "image/png" | "image/jpeg") {
        pictures.get(&original, "webp", || encode_webp(&original))
    } else {
        None
    };

    if let Some(webp_bytes) = webp
        && webp_bytes.len() < original.len()
    {
        let scale = header_scale(&original).unwrap_or(1.0);
        Ok((
            format!("data:image/webp;base64,{}", BASE64.encode(webp_bytes)),
            scale,
        ))
    } else {
        Ok((
            format!("data:{content_type};base64,{}", BASE64.encode(original)),
            1.0,
        ))
    }
}

fn header_scale(picture: &[u8]) -> Option<f64> {
    let reader = ImageReader::new(Cursor::new(picture))
        .with_guessed_format()
        .ok()?;
    let (width, _) = reader.into_dimensions().ok()?;
    if width == 0 {
        return Some(1.0);
    }
    Some((MAX_IMAGE_WIDTH as f64 / width as f64).min(1.0))
}

/// Lossless when that costs at most twice the lossy size, as flat colors and hard edges such as a
/// chart's do; lossy otherwise, as for a photograph or a page of small text.
fn encode_webp(picture: &[u8]) -> Option<Vec<u8>> {
    let reader = ImageReader::new(Cursor::new(picture))
        .with_guessed_format()
        .ok()?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return None;
    }
    let mut decoder = reader.into_decoder().ok()?;

    // Browsers turn a photo by its EXIF orientation and draw a wide-gamut one in its own colors,
    // and WebP would keep neither.
    if decoder.orientation().ok()? != Orientation::NoTransforms {
        return None;
    }
    if let Some(icc) = decoder.icc_profile().ok()?
        && !is_srgb_icc(&icc)
    {
        return None;
    }

    let img = DynamicImage::from_decoder(decoder).ok()?;
    let has_alpha = img.color().has_alpha();
    let width = img.width();
    let height = img.height();
    if width == 0 || height == 0 {
        return None;
    }

    let scale = (MAX_IMAGE_WIDTH as f64 / width as f64).min(1.0);
    let resized = if scale < 1.0 {
        let new_height = ((height as f64) * scale).round_ties_even().max(1.0) as u32;
        img.resize_exact(MAX_IMAGE_WIDTH, new_height, FilterType::CatmullRom)
    } else {
        img
    };

    let normalized = if has_alpha {
        DynamicImage::ImageRgba8(resized.to_rgba8())
    } else {
        DynamicImage::ImageRgb8(resized.to_rgb8())
    };
    let encoder = webp::Encoder::from_image(&normalized).ok()?;
    let lossless = encoder.encode_simple(true, 25.0).ok()?;
    let lossy = encoder.encode_simple(false, 80.0).ok()?;
    if lossless.len() <= 2 * lossy.len() {
        Some(lossless.to_vec())
    } else {
        Some(lossy.to_vec())
    }
}

/// Checks whether an embedded ICC profile describes standard sRGB (versus Display P3, Adobe RGB, etc.).
fn is_srgb_icc(icc: &[u8]) -> bool {
    if icc.len() < 132 || &icc[36..40] != b"acsp" || &icc[16..20] != b"RGB " {
        return false;
    }
    let tag_count = u32::from_be_bytes(icc[128..132].try_into().unwrap()) as usize;
    if icc.len() < 132 + tag_count.saturating_mul(12) {
        return false;
    }

    let mut r_xyz: Option<[f64; 3]> = None;
    let mut g_xyz: Option<[f64; 3]> = None;
    let mut b_xyz: Option<[f64; 3]> = None;
    let mut desc_mentions_srgb = false;
    let mut linear_trc = false;

    for i in 0..tag_count {
        let entry = &icc[132 + i * 12..132 + (i + 1) * 12];
        let sig = &entry[0..4];
        let offset = u32::from_be_bytes(entry[4..8].try_into().unwrap()) as usize;
        let size = u32::from_be_bytes(entry[8..12].try_into().unwrap()) as usize;
        if offset.checked_add(size).is_none_or(|end| end > icc.len()) {
            continue;
        }
        let data = &icc[offset..offset + size];
        match sig {
            b"rXYZ" => r_xyz = parse_xyz(data),
            b"gXYZ" => g_xyz = parse_xyz(data),
            b"bXYZ" => b_xyz = parse_xyz(data),
            b"rTRC" | b"gTRC" | b"bTRC" => {
                if data.len() >= 14 && &data[0..4] == b"curv" {
                    let count = u32::from_be_bytes(data[8..12].try_into().unwrap());
                    if count == 1 && u16::from_be_bytes(data[12..14].try_into().unwrap()) == 0x0100
                    {
                        linear_trc = true;
                    }
                }
            }
            b"desc" => {
                let ascii: String = data
                    .iter()
                    .filter(|&&b| (0x20..=0x7E).contains(&b))
                    .map(|&b| b as char)
                    .collect();
                if ascii.to_ascii_lowercase().contains("srgb") {
                    desc_mentions_srgb = true;
                }
            }
            _ => {}
        }
    }

    if linear_trc {
        return false;
    }

    if let (Some(r), Some(g), Some(b)) = (r_xyz, g_xyz, b_xyz) {
        const SRGB_R: [f64; 3] = [0.43607, 0.22249, 0.01392];
        const SRGB_G: [f64; 3] = [0.38515, 0.71687, 0.09708];
        const SRGB_B: [f64; 3] = [0.14307, 0.06061, 0.71410];
        return approx_vec(&r, &SRGB_R) && approx_vec(&g, &SRGB_G) && approx_vec(&b, &SRGB_B);
    }

    desc_mentions_srgb
}

fn parse_xyz(data: &[u8]) -> Option<[f64; 3]> {
    if data.len() < 20 || &data[0..4] != b"XYZ " {
        return None;
    }
    let x = i32::from_be_bytes(data[8..12].try_into().ok()?) as f64 / 65536.0;
    let y = i32::from_be_bytes(data[12..16].try_into().ok()?) as f64 / 65536.0;
    let z = i32::from_be_bytes(data[16..20].try_into().ok()?) as f64 / 65536.0;
    Some([x, y, z])
}

fn approx_vec(a: &[f64; 3], b: &[f64; 3]) -> bool {
    a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 0.015)
}

fn inline_fonts(css: &str, assets: &Path) -> Result<String> {
    let re = Regex::new(r#"url\("(fonts/[^"]+\.woff2)"\)"#).unwrap();
    let mut result = String::with_capacity(css.len());
    let mut last = 0;
    for caps in re.captures_iter(css) {
        let m = caps.get(0).unwrap();
        let rel = caps.get(1).unwrap().as_str();
        result.push_str(&css[last..m.start()]);
        let font = fs::read(assets.join(rel))?;
        result.push_str(&format!(
            "url(\"data:font/woff2;base64,{}\")",
            BASE64.encode(font)
        ));
        last = m.end();
    }
    result.push_str(&css[last..]);
    Ok(result)
}

fn replace_tag(html: &str, tag: &str, replacement: &str) -> Result<String> {
    if !html.contains(tag) {
        return Err(Error::InvalidData(format!(
            "index.html no longer contains {tag}; update the export to match."
        )));
    }
    Ok(html.replace(tag, replacement))
}

fn as_view<'a>(book: &'a Book, data: &ViewData) -> View<'a> {
    View {
        book,
        id: data.id.clone(),
        scope: data.scope.clone(),
        checks: data.checks.clone(),
        presentation: data.presentation.clone(),
        formatter: data.formatter.clone(),
    }
}
