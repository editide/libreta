# Views

Every folder containing `view.yaml` is a view, with id equal to its path relative to the book root (e.g. `historical/income-statement`).
`view.yaml` controls presentation only; it never defines calculations.

## Basic structure

```yaml
title: Income Statement
subtitle: USD in millions
columns:
  - 2023
  - source: 2024
    note: Comparative period.
  - 2025
  - cagr

rows:
  - label: Operations
  - line: revenue
  - line: cost_of_revenue
    sign: contra
  - line: gross_profit
    style: subtotal
  - line: gross_margin
    style: supplemental
  - space: compact
  - line: net_income
    style: total
```

| Top-level key | Purpose |
| --- | --- |
| `title` | View title. |
| `subtitle` | Optional subtitle. |
| `columns` | Ordered list of periods or calculated columns (string or `{ source, label, style, note }`). If omitted, uses all scope periods. |
| `rows` | Ordered list of lines, section headers, or spacers. |
| `transpose` | `true` swaps displayed rows and columns without changing coordinates, formulas, or `--value` addressing. Disallows section headers and spacers. |
| `sensitivities` | List of sensitivity names from `sensitivities.yaml` to show below the table. |

## Row options

| Key | Purpose |
| --- | --- |
| `line` | Local or qualified line name. Resolves in the view folder, then ancestor folders; qualified names resolve from the book root. |
| `label` | Display label override. A row with `label` and no `line` is a section header. |
| `style` | Semantic role, never an appearance: `subtotal`, `total`, or `supplemental` (anything else renders as an ordinary row). |
| `sign` | Presentation-only override (`additive` or `contra`); does not alter stored values or formulas. Depreciation, say, is `contra` above EBIT and `additive` in a cash-flow bridge. |
| `indent` | Integer indentation level. |
| `space` | Spacer row role (e.g. `compact`). |

| Role | Use it for |
| --- | --- |
| `subtotal` | A line that sums the lines above it, such as gross profit or operating income. |
| `total` | A final figure, such as net income, total assets, or value per share. |
| `supplemental` | A measure read alongside the line above it, such as a margin or a growth rate. It does not mean calculated; an analytical section of formulas uses ordinary rows. |

- A column's mapping form takes the same roles; a column `note` stays attached to it when the view is transposed, and a transposed view applies each row's role to its column.
- Label fallback order: `view.yaml` `label` -> fact/formula `label` -> snake_case converted to sentence case.
- Scope periods collect CSV headers first, then extra non-calculated columns from `view.yaml`; a scope with none inherits from its nearest ancestor within the same book.

## Cross-book comparison views

Compare explicitly included child books (`books:` in `book.yaml`) with books as rows and metrics as columns:

```yaml
title: Peer Comparison
rows:
  - book: nvidia
    label: NVIDIA
  - book: amd
    label: AMD
  - space: compact
  - scope: median
    style: total
columns:
  - line: historical.income_statement.revenue
    column: "2025"
    label: Revenue
  - line: historical.income_statement.operating_margin
    column: "2025"
    label: Operating margin
    style: supplemental
```

- Each row names `book:` (an inclusion id) or `scope:` (a local/ancestor folder mirroring the column paths, e.g. `median/historical/income-statement/formulas.yaml`, for summary stats).
- Each column requires both `line` and `column` (periods are never inferred); `label`, `style`, `sign`, and `note` are optional.
- Row options: `label`, `style`, `indent`.
- A metric missing from one child book resolves as unresolved for that row.
- A `scope:` folder is found from the view outward, as a short line reference is, and its name is the row label unless the row sets one; the summary is an ordinary line, inspectable and addressable by `--value`.

## Navigation (`book.yaml`)

`navigation` in `book.yaml` defines the ordered sidebar tree and determines which view presents a line first, in the page and in both exports.

```yaml
navigation:
  - heading: Financial statements
    children:
      - historical/income-statement
      - historical/segments:
          - historical/segments/revenue
  - book: nvidia
```

- Every discovered view in the book must appear exactly once.
- `- parent-view: [child-view, ...]` nests child views under a parent view.
- `- heading: <name>` with `children: [...]` (non-empty) groups views without being a folder or view; headings nest and sibling headings must have distinct names.
- A heading mapping holds exactly `heading` and `children`; `- heading: [...]` is instead a parent view whose id is `heading`.
- A heading inside a parent view's children may hold only views nested beneath that parent; a heading owns no lines and changes no references.
- A folder without `view.yaml` over views shows as a sidebar label named after it, unless a heading groups those views.
- `- book: <id>` inserts an included child book's navigation subtree.
