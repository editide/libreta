# Source Images & Regions

Fact tables can attach a source image (`source.image`) and per-cell pixel bounding boxes (`image_regions`) so reviewers can inspect the exact printed figure.

## Metadata in `facts/<table>.yaml`

```yaml
source:
  image: operations.png
line_items:
  revenue:
    label: Revenue
    image_regions:
      2025: { x: 100, y: 200, width: 80, height: 24 }
```

- `source.image`: PNG, JPEG, or WebP path relative to the YAML file, inside the book root (prefer lossless PNG for crisp digits; no baked-in highlights).
- `image_regions.<period>`: `{ x, y, width, height }` in original-image pixels (`x >= 0`, `y >= 0`, `width > 0`, `height > 0`).
- Period must exist in the CSV and `source.image` must be set.
- Regions are optional per cell; unmapped cells show the full image.
- **Scale gotcha:** measure from the image's top-left corner in its native pixels (multiply/offset coordinates if captured at 2x scale or cropped), and do not resize the image afterward.
- Box the full printed value including commas, decimals, minus signs, or parentheses.

## Recording regions (`--set-regions`)

Writes measured regions into a fact table YAML in place (preserving comments/order; rolls back if the book fails to load):

```bash
libreta [<book-root>] --set-regions historical/facts/10-k.yaml regions.json
```

`regions.json` format:

```json
{
  "image": "10-k.png",
  "regions": {
    "revenue": { "2025": { "x": 100, "y": 200, "width": 80, "height": 24 } }
  }
}
```

- Table path resolves from the working directory, then from the book root (as printed by `--check`).
- Including `"image"` replaces **all** existing regions in the table (since a new image invalidates old coordinates).
- Omitting `"image"` merges/updates only the listed regions.
- Prints how many regions were written and any remaining unboxed facts in the table.

## Reading back regions (`--show-regions`)

`--check` cannot tell if a box sits on the wrong row or period; verify crops with:

```bash
libreta [<book-root>] --show-regions historical/facts/10-k.yaml <out-dir>
```

- Crops each region with a vertical margin and red outline into `<out-dir>`, printing `line[period]  printed_value  crop_path`.
- Exits `1` if any region extends past the image edge (usually a scale mismatch).
