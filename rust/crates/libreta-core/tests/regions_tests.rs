mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{TempFolder, repo_root};
use image::{ColorType, ImageEncoder, ImageReader, Rgba, RgbaImage};
use indexmap::IndexMap;
use libreta_core::schema::SourceRegion;
use libreta_core::{
    Book, Error, RegionImage, SourceRegionImages, SourceRegionResult, SourceRegionWriter,
    unboxed_facts,
};

const METADATA: &str = "\
table:
  title: Facts

# Captured from the filing.
source:
  url: https://example.com/10-k
  note: Selected lines.
defaults:
  units: millions
line_items:
  revenue:
    label: Revenue
    image_regions:
      2024: { x: 1, y: 1, width: 1, height: 1 }
    note: Net of returns.
  cost:
    label: Cost of revenue # as printed
    printed: negated
  margin:
    label: Margin
    image_regions:
      2025: { x: 2, y: 2, width: 2, height: 2 }";

fn region(x: i32, y: i32, width: i32, height: i32) -> SourceRegion {
    SourceRegion {
        x,
        y,
        width,
        height,
    }
}

fn oracle_bin() -> PathBuf {
    repo_root().join("src/Libreta/bin/Debug/net10.0/Libreta")
}

struct RegionBookFixture {
    folder: TempFolder,
}

impl RegionBookFixture {
    fn new() -> Self {
        let folder = TempFolder::new();
        folder.write("book.yaml", "name: Test\nshort_name: Test\nnavigation: []");
        folder.write(
            "facts/facts.csv",
            "line_item,2024,2025\nrevenue,1,2\ncost,3,",
        );
        folder.write(
            "facts/facts.yaml",
            "\
source:
  image: facts.png
line_items:
  revenue:
    label: Revenue
  cost:
    label: Cost",
        );
        folder.write_bytes("facts/facts.png", &[1, 2, 3]);
        Self { folder }
    }

    fn root(&self) -> &Path {
        &self.folder.root
    }

    fn path_to(&self, rel: &str) -> PathBuf {
        self.folder.path_to(rel)
    }

    fn write(&self, rel: &str, content: &str) {
        self.folder.write(rel, content);
    }
}

struct ImageBookFixture {
    folder: TempFolder,
}

impl ImageBookFixture {
    fn new(region_yaml: &str, period: &str) -> Self {
        let folder = TempFolder::new();
        folder.write("book.yaml", "name: Test\nshort_name: Test\nnavigation: []");
        folder.write(
            "facts/facts.csv",
            &format!("line_item,{period}\nrevenue,1.5\n"),
        );
        folder.write(
            "facts/facts.yaml",
            &format!(
                "\
source:
  image: facts.png
line_items:
  revenue:
    image_regions:
      {region_yaml}"
            ),
        );

        let img = RgbaImage::from_pixel(100, 60, Rgba([255, 255, 255, 255]));
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(img.as_raw(), 100, 60, ColorType::Rgba8.into())
            .unwrap();
        folder.write_bytes("facts/facts.png", &png);
        Self { folder }
    }

    fn root(&self) -> &Path {
        &self.folder.root
    }

    fn path_to(&self, rel: &str) -> PathBuf {
        self.folder.path_to(rel)
    }
}

#[test]
fn apply_replaces_every_region_and_sets_the_image_without_disturbing_the_rest() {
    let mut rev_periods = IndexMap::new();
    rev_periods.insert("2024".to_string(), region(10, 20, 30, 40));
    rev_periods.insert("H1 2025".to_string(), region(50, 60, 70, 80));

    let mut cost_periods = IndexMap::new();
    cost_periods.insert("2024".to_string(), region(5, 6, 7, 8));

    let mut regions = IndexMap::new();
    regions.insert("revenue".to_string(), rev_periods);
    regions.insert("cost".to_string(), cost_periods);

    let written = SourceRegionWriter::apply(METADATA, Some("facts.png"), &regions).unwrap();

    assert_eq!(
        written,
        "\
table:
  title: Facts

# Captured from the filing.
source:
  url: https://example.com/10-k
  image: facts.png
  note: Selected lines.
defaults:
  units: millions
line_items:
  revenue:
    label: Revenue
    note: Net of returns.
    image_regions:
      2024: { x: 10, y: 20, width: 30, height: 40 }
      H1 2025: { x: 50, y: 60, width: 70, height: 80 }
  cost:
    label: Cost of revenue # as printed
    printed: negated
    image_regions:
      2024: { x: 5, y: 6, width: 7, height: 8 }
  margin:
    label: Margin"
    );
}

#[test]
fn apply_replaces_an_existing_image_and_adds_a_line_the_metadata_does_not_list() {
    let metadata = "\
source:
  image: old.png
line_items:
  revenue:
    label: Revenue
";
    let mut other_periods = IndexMap::new();
    other_periods.insert("2025".to_string(), region(1, 2, 3, 4));
    let mut regions = IndexMap::new();
    regions.insert("other_income".to_string(), other_periods);

    let written = SourceRegionWriter::apply(metadata, Some("new: shot.png"), &regions).unwrap();

    assert_eq!(
        written,
        "\
source:
  image: \"new: shot.png\"
line_items:
  revenue:
    label: Revenue
  other_income:
    image_regions:
      2025: { x: 1, y: 2, width: 3, height: 4 }
"
    );
}

#[test]
fn apply_handles_empty_image_crlf_utf8_comments_and_missing_trailing_newline() {
    let yaml =
        "# Café résumé (€)\r\nsource:\r\n  image:\r\nline_items:\r\n  rev:\r\n    label: \"Rev\"";
    let mut periods = IndexMap::new();
    periods.insert("2024".to_string(), region(1, 2, 3, 4));
    let mut regions = IndexMap::new();
    regions.insert("rev".to_string(), periods);

    let written = SourceRegionWriter::apply(yaml, Some("shot.png"), &regions).unwrap();
    assert_eq!(
        written,
        "# Café résumé (€)\r\nsource:\r\n  image: shot.png\r\nline_items:\r\n  rev:\r\n    label: \"Rev\"\r\n    image_regions:\r\n      2024: { x: 1, y: 2, width: 3, height: 4 }"
    );
}

#[test]
fn write_records_regions_in_period_order_and_reports_what_is_still_unboxed() {
    let fixture = RegionBookFixture::new();
    fixture.write(
        "regions.json",
        r#"{
  "image": "facts.png",
  "regions": {
    "revenue": { "2025": { "x": 1, "y": 2, "width": 3, "height": 4 }, "2024": { "x": 5, "y": 6, "width": 7, "height": 8 } }
  }
}"#,
    );

    let result: SourceRegionResult = SourceRegionWriter::write(
        fixture.root(),
        fixture.path_to("facts/facts.yaml").to_str().unwrap(),
        fixture.path_to("regions.json").to_str().unwrap(),
    )
    .unwrap();

    assert_eq!(result.regions, 2);
    let unboxed_labels: Vec<String> = result
        .unboxed
        .iter()
        .map(|fact| format!("{}[{}]", fact.line, fact.period))
        .collect();
    assert_eq!(unboxed_labels, vec!["cost[2024]"]);

    let written = fs::read_to_string(fixture.path_to("facts/facts.yaml")).unwrap();
    assert!(
        written.contains(
            "    image_regions:\n      2024: { x: 5, y: 6, width: 7, height: 8 }\n      2025: { x: 1, y: 2, width: 3, height: 4 }"
        ),
        "written YAML was:\n{written}"
    );
    let reloaded = Book::load_disk(fixture.root()).unwrap();
    assert_eq!(
        reloaded.facts["revenue"].cells["2025"]
            .source_region
            .unwrap()
            .x,
        1
    );
}

#[test]
fn write_without_an_image_updates_only_the_regions_it_names() {
    let fixture = RegionBookFixture::new();
    fixture.write(
        "full.json",
        r#"{ "image": "facts.png", "regions": { "revenue": { "2024": { "x": 1, "y": 1, "width": 1, "height": 1 }, "2025": { "x": 2, "y": 2, "width": 2, "height": 2 } } } }"#,
    );
    fixture.write(
        "fix.json",
        r#"{ "regions": { "revenue": { "2025": { "x": 9, "y": 9, "width": 9, "height": 9 } }, "cost": { "2024": { "x": 3, "y": 3, "width": 3, "height": 3 } } } }"#,
    );
    SourceRegionWriter::write(
        fixture.root(),
        fixture.path_to("facts/facts.yaml").to_str().unwrap(),
        fixture.path_to("full.json").to_str().unwrap(),
    )
    .unwrap();

    let result = SourceRegionWriter::write(
        fixture.root(),
        fixture.path_to("facts/facts.yaml").to_str().unwrap(),
        fixture.path_to("fix.json").to_str().unwrap(),
    )
    .unwrap();

    assert!(result.unboxed.is_empty());
    let book = Book::load_disk(fixture.root()).unwrap();
    let revenue = &book.facts["revenue"].cells;
    assert_eq!(revenue["2024"].source_region.unwrap().x, 1);
    assert_eq!(revenue["2025"].source_region.unwrap().x, 9);
}

#[test]
fn write_rejects_regions_the_book_cannot_load_and_leaves_the_table_untouched() {
    let cases = [
        (
            r#"{ "regions": { "revenu": { "2025": { "x": 1, "y": 1, "width": 1, "height": 1 } } } }"#,
            "revenu",
        ),
        (
            r#"{ "regions": { "revenue": { "2026": { "x": 1, "y": 1, "width": 1, "height": 1 } } } }"#,
            "2026",
        ),
        (
            r#"{ "regions": { "revenue": { "2025": { "x": 1, "y": 1, "width": 0, "height": 1 } } } }"#,
            "width",
        ),
        (
            r#"{ "image": "missing.png", "regions": {} }"#,
            "missing.png",
        ),
    ];

    for (json, expected) in cases {
        let fixture = RegionBookFixture::new();
        fixture.write("regions.json", json);
        let before = fs::read_to_string(fixture.path_to("facts/facts.yaml")).unwrap();

        let err = SourceRegionWriter::write(
            fixture.root(),
            fixture.path_to("facts/facts.yaml").to_str().unwrap(),
            fixture.path_to("regions.json").to_str().unwrap(),
        )
        .unwrap_err();

        match err {
            Error::InvalidData(msg) => {
                assert!(
                    msg.contains(expected),
                    "expected '{expected}' in error message, got: {msg}"
                );
            }
            other => panic!("expected InvalidData, got: {other:?}"),
        }
        assert_eq!(
            fs::read_to_string(fixture.path_to("facts/facts.yaml")).unwrap(),
            before
        );
    }
}

#[test]
fn write_rejects_a_file_that_is_not_a_fact_table_in_the_book() {
    let fixture = RegionBookFixture::new();
    fixture.write("regions.json", r#"{ "regions": {} }"#);

    let err = SourceRegionWriter::write(
        fixture.root(),
        fixture.path_to("book.yaml").to_str().unwrap(),
        fixture.path_to("regions.json").to_str().unwrap(),
    )
    .unwrap_err();

    assert!(
        err.message().contains("not a fact table"),
        "got: {}",
        err.message()
    );
}

#[test]
fn unboxed_lists_only_valued_facts_of_tables_with_an_image() {
    let fixture = RegionBookFixture::new();
    fixture.write("facts/plain.csv", "line_item,2024,2025\nshares,10,11");
    fixture.write(
        "facts/plain.yaml",
        "line_items:\n  shares:\n    label: Shares",
    );

    let book = Book::load_disk(fixture.root()).unwrap();
    let unboxed = unboxed_facts(&book);
    let formatted: Vec<String> = unboxed
        .iter()
        .map(|fact| format!("{}: {}[{}]", fact.table, fact.line, fact.period))
        .collect();

    assert_eq!(
        formatted,
        vec![
            "facts/facts.yaml: cost[2024]",
            "facts/facts.yaml: revenue[2024]",
            "facts/facts.yaml: revenue[2025]",
        ]
    );
}

#[test]
fn crops_each_region_with_its_outline_and_what_the_csv_records() {
    let fixture = ImageBookFixture::new("2024: { x: 40, y: 20, width: 20, height: 10 }", "2024");

    let images: Vec<RegionImage> = SourceRegionImages::write(
        fixture.root(),
        "facts/facts.yaml",
        &fixture.path_to("regions"),
    )
    .unwrap();

    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert_eq!(image.line, "revenue");
    assert_eq!(image.period, "2024");
    assert_eq!(image.printed, "1.5");
    assert!(image.problem.is_none());

    let crop = ImageReader::open(image.file.as_ref().unwrap())
        .unwrap()
        .decode()
        .unwrap()
        .to_rgba8();
    assert_eq!(crop.width(), 40);
    assert_eq!(crop.height(), 30);
    assert_eq!(*crop.get_pixel(9, 15), Rgba([255, 0, 0, 255]));
    assert_eq!(*crop.get_pixel(20, 15), Rgba([255, 255, 255, 255]));
}

#[test]
fn keeps_a_crop_near_the_edge_inside_the_image() {
    let fixture = ImageBookFixture::new("2024: { x: 0, y: 0, width: 20, height: 10 }", "2024");

    let images = SourceRegionImages::write(
        fixture.root(),
        "facts/facts.yaml",
        &fixture.path_to("regions"),
    )
    .unwrap();
    let image = &images[0];

    let crop = ImageReader::open(image.file.as_ref().unwrap())
        .unwrap()
        .decode()
        .unwrap()
        .to_rgba8();
    assert_eq!(crop.width(), 30);
    assert_eq!(crop.height(), 20);
}

#[test]
fn reports_a_region_outside_its_image() {
    let fixture = ImageBookFixture::new("2024: { x: 180, y: 100, width: 40, height: 20 }", "2024");

    let images = SourceRegionImages::write(
        fixture.root(),
        "facts/facts.yaml",
        &fixture.path_to("regions"),
    )
    .unwrap();
    let image = &images[0];

    assert!(image.file.is_none());
    assert_eq!(
        image.problem.as_deref(),
        Some("reaches past the 100×60 image")
    );
}

#[test]
fn names_a_file_for_every_period_it_can_hold() {
    let fixture = ImageBookFixture::new(
        "H1 2025: { x: 40, y: 20, width: 20, height: 10 }",
        "H1 2025",
    );

    let images = SourceRegionImages::write(
        fixture.root(),
        "facts/facts.yaml",
        &fixture.path_to("regions"),
    )
    .unwrap();
    let file_name = Path::new(images[0].file.as_ref().unwrap())
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    assert_eq!(file_name, "revenue.H1_2025.png");
}

#[test]
fn rejects_a_path_that_is_not_a_fact_table() {
    let fixture = ImageBookFixture::new("2024: { x: 40, y: 20, width: 20, height: 10 }", "2024");

    let err = SourceRegionImages::write(fixture.root(), "book.yaml", &fixture.path_to("regions"))
        .unwrap_err();

    assert!(
        err.message().contains("'book.yaml' is not a fact table"),
        "got: {}",
        err.message()
    );
}

#[test]
fn regions_and_region_images_match_csharp_oracle() {
    let oracle = oracle_bin();
    if !oracle.exists() {
        eprintln!(
            "skipping oracle parity check: {} not found",
            oracle.display()
        );
        return;
    }

    // Compare SourceRegionWriter::write and SourceRegionImages::write against C# CLI oracle.
    let rust_fix = ImageBookFixture::new("2024: { x: 1, y: 1, width: 1, height: 1 }", "2024");
    let cs_fix = ImageBookFixture::new("2024: { x: 1, y: 1, width: 1, height: 1 }", "2024");

    let json = r#"{
  "image": "facts.png",
  "regions": {
    "revenue": { "2024": { "x": 40, "y": 20, "width": 20, "height": 10 } }
  }
}"#;
    rust_fix.folder.write("regions.json", json);
    cs_fix.folder.write("regions.json", json);

    SourceRegionWriter::write(
        rust_fix.root(),
        "facts/facts.yaml",
        rust_fix.path_to("regions.json").to_str().unwrap(),
    )
    .unwrap();

    let set_out = Command::new(&oracle)
        .args([
            cs_fix.root().to_str().unwrap(),
            "--set-regions",
            "facts/facts.yaml",
            cs_fix.path_to("regions.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        set_out.status.success(),
        "oracle --set-regions failed: {}",
        String::from_utf8_lossy(&set_out.stderr)
    );

    let rust_yaml = fs::read_to_string(rust_fix.path_to("facts/facts.yaml")).unwrap();
    let cs_yaml = fs::read_to_string(cs_fix.path_to("facts/facts.yaml")).unwrap();
    assert_eq!(rust_yaml, cs_yaml, "YAML edit mismatch vs C# oracle");

    let rust_imgs = SourceRegionImages::write(
        rust_fix.root(),
        "facts/facts.yaml",
        &rust_fix.path_to("regions"),
    )
    .unwrap();
    let show_out = Command::new(&oracle)
        .args([
            cs_fix.root().to_str().unwrap(),
            "--show-regions",
            "facts/facts.yaml",
            cs_fix.path_to("regions").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        show_out.status.success(),
        "oracle --show-regions failed: {}",
        String::from_utf8_lossy(&show_out.stderr)
    );

    let rust_crop = ImageReader::open(rust_imgs[0].file.as_ref().unwrap())
        .unwrap()
        .decode()
        .unwrap()
        .to_rgba8();
    let cs_crop = ImageReader::open(cs_fix.path_to("regions/revenue.2024.png"))
        .unwrap()
        .decode()
        .unwrap()
        .to_rgba8();
    assert_eq!(rust_crop.dimensions(), cs_crop.dimensions());
    assert_eq!(
        rust_crop.as_raw(),
        cs_crop.as_raw(),
        "cropped PNG pixel mismatch vs C# oracle"
    );
}
