# Book Layout & Composition

A book is a folder containing `book.yaml`.
Subfolders are namespaces (Libreta imposes no fixed hierarchy): any folder may contain `facts/`, `formulas.yaml`, `checks.yaml`, `sensitivities.yaml`, and `view.yaml`.

## `book.yaml`

```yaml
name: Acme Inc.
short_name: Acme
units: millions
description: Optional book summary.
identifiers:
  cik: "1234567"

books:
  - id: nvidia
    path: companies/nvidia
  - id: amd
    path: companies/amd

navigation:
  - overview
  - book: nvidia
  - book: amd
```

| Key | Required | Purpose |
| --- | --- | --- |
| `name` | yes | Full human-readable name. |
| `short_name` | yes | Compact UI label or abbreviation. |
| `navigation` | yes | Ordered sidebar tree (see `--docs views`). |
| `units` | no | Book-wide default units for facts and formulas. |
| `identifiers` | no | String metadata map (quote values to keep leading zeroes). |
| `description` | no | Optional descriptive text. |
| `books` | no | Explicit child book inclusions (`id`, `path`). |

- Folders without `view.yaml` can still hold shared facts, formulas, checks, and sensitivities.
- Unit inheritance: fact (`line_items` -> table `defaults` -> `book.yaml`), formula (`units` -> `book.yaml`).
- Nested `book.yaml` folders are ignored unless explicitly listed under `books:`, so a malformed excluded book cannot break its parent.
- Included child books start a fresh inheritance chain; parent defaults never flow into them.

## Including child books

- `path` must stay inside the including book.
- `id` must start with a letter and use only letters, digits, `_`, or `-` (ids that collide after `-` -> `_` are rejected).
- Formula references write hyphens in `id` as underscores and address child lines with `::` resolved from the child root:

```yaml
formulas:
  combined_revenue:
    formula: nvidia::historical.income_statement.revenue + amd::historical.income_statement.revenue
```

- Including a child loads its facts, formulas, checks, sensitivities, views, and source metadata.
- A child uses its own local references internally, so it computes the same standalone and composed.
- Nested child books chain `::` (`parent::child::scope.line`).
- Child view ids are prefixed with `<id>/` (e.g. `nvidia/historical/income-statement`).
- Placing `- book: <id>` in `navigation` inserts the child's sidebar subtree; omitting it keeps the child's data available without showing it in the sidebar.

## Wildcard `books::`

`books` is reserved to expand across all direct child books in inclusion order:

```yaml
formulas:
  median_operating_margin:
    formula: median(books::historical.income_statement.operating_margin["2025"])
    units: percent
```

- Expands to one reference per included book, in inclusion order, so a statistic stays right as the set grows.
- Allowed only inside `sum`, `min`, `max`, `average`, and `median`, since every other position needs one value.
