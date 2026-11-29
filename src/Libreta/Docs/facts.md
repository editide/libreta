# Facts

Facts are entered or sourced values stored in CSV/YAML pairs anywhere beneath a folder's `facts/` directory.
Subfolders inside `facts/` organize files by source document without changing scope or line names.

## CSV format

```csv
line_item,2023,2024,2025
revenue,10387,14015,18674
operating_income,-3505,466,-2589
```

- First header must be `line_item`; remaining headers are unique period names (use `Value` for single-value tables).
- Every row must have one cell per period, including trailing empty cells.
- Use raw numbers with `.` as the decimal separator; no currency symbols or thousands separators.
- `-`, `–`, and `—` parse as `0` with dash provenance (displayed using `defaults.dash`).
- Empty cells supply no fact (unresolved unless filled by `missing: zero`, a formula, or a cell override).
- ISO dates (`YYYY-MM-DD`) make the whole row a date line; mixing dates and numbers is an error.
- Lines with `text: true` units keep each cell verbatim; quote cells containing commas (`""` escapes a quote), no multiline cells.
- Multiple CSVs in the same scope may contribute non-overlapping periods to the same line if they agree on `units`, `sign`, and `missing`; overlapping populated coordinates are an error.
- Store source-printed subtotals as facts rather than recalculating them, and reconcile in `checks.yaml`.

## Sibling YAML metadata

Each `name.csv` has a sibling `name.yaml`.
Unknown keys are rejected.

| Key | Purpose |
| --- | --- |
| `table.title` | Human-readable table title. |
| `source.url` | Link to the source filing or page. |
| `source.image` | Source image path relative to this YAML file (inside the book root). |
| `source.note` | Note applying to the whole source table. |
| `source.details` | Free-form key/value provenance map shown in written order. |
| `defaults` | Table defaults for `units`, `printed`, `sign`, `missing`. |
| `line_items.<name>` | Optional per-line metadata (`label`, `units`, `printed`, `sign`, `missing`, `note`, `cell_notes`, `image_regions`). |

```yaml
table:
  title: Consolidated Statements of Operations
source:
  url: https://www.sec.gov/Archives/edgar/...
  image: operations.png
  details:
    Document: 2025 10-K
    Page: F-6
defaults:
  units: millions
  printed: as_is
line_items:
  revenue:
    label: Revenue
  interest_expense:
    label: Interest expense
    printed: negated
    sign: contra
  legal_settlement:
    label: Legal settlement
    missing: zero
    cell_notes:
      2025: One-time settlement.
```

- `units` inherits: `line_items` -> `defaults` -> `book.yaml`.
- `label` preserves the source's wording; presentation labels belong in `view.yaml`.
- `missing: zero` (default `blank`) fills empty cells with `0` (displayed as `defaults.dash`); cell overrides and calculated columns still take precedence.
- `cell_notes` maps individual period names to cell-specific notes.

## The two sign conventions

**Invariant: facts, formulas, and checks all work in natural direction.**
An expense is a positive amount of expense, and a formula writes `operating_income - interest_expense`.
Only the rendered cell is negated.

| Setting | Values (default first) | Meaning |
| --- | --- | --- |
| `printed` | `as_is`, `negated` | Describes **the source**: `negated` flips the CSV value on load because the source printed it negated (e.g. `(50)` for an expense of `50`). |
| `sign` | `additive`, `contra` | Describes **the line**: `contra` negates the cell when rendered because it runs against its subtotal. |

- `printed: negated`, `sign: contra`, and `missing: zero` are errors on text lines.
