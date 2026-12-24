use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder, ImageReader, Rgba, RgbaImage};
use regex::Regex;

use crate::error::{Error, Result};
use crate::files::full_path;
use crate::model::FactCell;
use crate::regions::SourceRegionWriter;
use crate::schema::SourceRegion;

const OUTLINE: i32 = 2;

/// One region cut from its source image, or why it could not be, beside the value the CSV records there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionImage {
    pub line: String,
    pub period: String,
    pub printed: String,
    pub file: Option<String>,
    pub problem: Option<String>,
}

/// Cuts each region a fact table records out of its source image, outlined, so whoever measured
/// the regions can read back what each one boxes.
pub struct SourceRegionImages;

impl SourceRegionImages {
    pub fn write(root: &Path, table_path: &str, folder: &Path) -> Result<Vec<RegionImage>> {
        let (_full_root, metadata_path, book) = SourceRegionWriter::fact_table(root, table_path)?;
        let csv_path = metadata_path.with_extension("csv");

        struct BoxedEntry<'a> {
            period: String,
            period_order: isize,
            cell: &'a FactCell,
        }

        let mut boxed: Vec<BoxedEntry<'_>> = Vec::new();
        for fact in book.facts.values() {
            let periods = book.periods_for(&fact.scope);
            for (period, cell) in &fact.cells {
                if cell.source_region.is_some()
                    && full_path(Path::new(&cell.source_path))? == csv_path
                {
                    let period_order = periods
                        .iter()
                        .position(|p| p == period)
                        .map(|i| i as isize)
                        .unwrap_or(-1);
                    boxed.push(BoxedEntry {
                        period: period.clone(),
                        period_order,
                        cell,
                    });
                }
            }
        }

        boxed.sort_by(|a, b| {
            a.cell
                .source_line
                .cmp(&b.cell.source_line)
                .then_with(|| a.period_order.cmp(&b.period_order))
        });

        if boxed.is_empty() {
            return Ok(Vec::new());
        }

        let image_path = &boxed[0].cell.source_image;
        let full_image_path = book.root.join(image_path);
        let decoded = ImageReader::open(&full_image_path)
            .map_err(|_| {
                Error::InvalidData(format!("'{image_path}' is not an image Libreta can read"))
            })?
            .with_guessed_format()
            .map_err(|_| {
                Error::InvalidData(format!("'{image_path}' is not an image Libreta can read"))
            })?
            .decode()
            .map_err(|_| {
                Error::InvalidData(format!("'{image_path}' is not an image Libreta can read"))
            })?;
        let rgba = decoded.to_rgba8();
        let img_width = rgba.width() as i32;
        let img_height = rgba.height() as i32;

        fs::create_dir_all(folder)?;
        let mut images = Vec::with_capacity(boxed.len());
        for entry in boxed {
            let region = entry.cell.source_region.expect("filtered to Some");
            if region.x + region.width > img_width || region.y + region.height > img_height {
                images.push(RegionImage {
                    line: entry.cell.source_line.clone(),
                    period: entry.period,
                    printed: entry.cell.printed.clone(),
                    file: None,
                    problem: Some(format!("reaches past the {img_width}×{img_height} image")),
                });
                continue;
            }
            let file_name = format!(
                "{}.{}.png",
                safe_file_name(&entry.cell.source_line),
                safe_file_name(&entry.period)
            );
            let file_path = folder.join(file_name);
            let png = crop_and_outline(&rgba, region)?;
            fs::write(&file_path, &png)?;
            let abs_file = full_path(&file_path)?.to_string_lossy().into_owned();
            images.push(RegionImage {
                line: entry.cell.source_line.clone(),
                period: entry.period,
                printed: entry.cell.printed.clone(),
                file: Some(abs_file),
                problem: None,
            });
        }

        Ok(images)
    }
}

pub fn write_region_images(
    root: &Path,
    table_path: &str,
    folder: &Path,
) -> Result<Vec<RegionImage>> {
    SourceRegionImages::write(root, table_path, folder)
}

/// Crops the region with a margin of its own height, and draws a 2px solid red outline just
/// outside it so no printed character is covered.
fn crop_and_outline(image: &RgbaImage, region: SourceRegion) -> Result<Vec<u8>> {
    let img_w = image.width() as i32;
    let img_h = image.height() as i32;

    let box_left = region.x;
    let box_top = region.y;
    let box_right = region.x + region.width;
    let box_bottom = region.y + region.height;

    let area_left = (box_left - region.height).max(0);
    let area_top = (box_top - region.height).max(0);
    let area_right = (box_right + region.height).min(img_w);
    let area_bottom = (box_bottom + region.height).min(img_h);

    let area_w = (area_right - area_left).max(0) as u32;
    let area_h = (area_bottom - area_top).max(0) as u32;

    let mut crop =
        image::imageops::crop_imm(image, area_left as u32, area_top as u32, area_w, area_h)
            .to_image();

    let rel_left = box_left - area_left;
    let rel_top = box_top - area_top;
    let rel_right = box_right - area_left;
    let rel_bottom = box_bottom - area_top;

    let out_left = (rel_left - OUTLINE).max(0);
    let out_top = (rel_top - OUTLINE).max(0);
    let out_right = (rel_right + OUTLINE).min(area_w as i32);
    let out_bottom = (rel_bottom + OUTLINE).min(area_h as i32);

    let red = Rgba([255, 0, 0, 255]);
    for y in out_top..out_bottom {
        for x in out_left..out_right {
            if x < rel_left || x >= rel_right || y < rel_top || y >= rel_bottom {
                crop.put_pixel(x as u32, y as u32, red);
            }
        }
    }

    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(crop.as_raw(), area_w, area_h, ColorType::Rgba8.into())
        .map_err(|e| Error::InvalidData(format!("PNG encode failed: {e}")))?;
    Ok(png)
}

fn safe_file_name(name: &str) -> String {
    static UNSAFE: OnceLock<Regex> = OnceLock::new();
    let re = UNSAFE.get_or_init(|| Regex::new("[^A-Za-z0-9_-]").expect("valid filename regex"));
    re.replace_all(name, "_").into_owned()
}
