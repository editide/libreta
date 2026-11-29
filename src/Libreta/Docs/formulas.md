# Formulas

Derived lines, calculated columns, and cell overrides live in `formulas.yaml` inside any folder.

## Line formulas

```yaml
formulas:
  gross_profit:
    label: Gross profit
    formula: revenue - cost_of_revenue
  gross_margin:
    formula: gross_profit / revenue
    units: percent
  revenue_growth:
    formula: revenue / prior(revenue) - 1
    units: percent
```

| Key | Purpose |
| --- | --- |
| `formula` | Required expression. |
| `label` | Optional display name; fallback turns snake_case into sentence case (`ebitda` -> `Ebitda`, so set `label` for acronyms). |
| `units` | Optional; falls back to `book.yaml` `units`. |
| `note` | Optional methodology note shown for the line and its cells. |
| `cell_notes` | Optional map of column -> cell-specific note. |
| `flat` | Set `true` if a column-pinned formula is intentionally repeated across every period (silences `--check` repeated-line warning). |

## References and scoping

- Local names resolve in the current folder, then ancestor folders up to the book root.
- Qualified names resolve from the book root using `.` for folders and `_` for hyphens (e.g. `historical.income_statement.revenue`).
- Child books use `::` (e.g. `nvidia::historical.income_statement.revenue`; see `--docs composition`).
- Bare `revenue` reads the current column; `revenue["2023"]` pins a specific column.
- `prior(x)` reads `x` in the preceding period in the formula scope's period order (not calendar arithmetic or display order).
- `self` refers to the current row's line (for `column_formulas`); `other_scope.self` reads the same line name in another folder (unresolved if absent, not an error).

## Single values

- A figure that holds once rather than per period belongs in a single-column (`Value`) folder.
- A formula-only folder with no ancestor periods gets `Value` automatically; beneath a period folder, set `columns: [Value]` in its `view.yaml`.

## Operators, functions, dates, and text

- Arithmetic: `+`, `-`, `*`, `/`, `^` (right-associative, binds tighter than unary `-`), parentheses.
- **YAML gotcha:** omit the space after a leading unary minus (`formula: -purchases + maturities`), because `- ` starts a YAML sequence.
- Comparisons: `<`, `<=`, `>`, `>=`, `==`, `!=`.
- `if(cond, when_true, when_false)` evaluates only the chosen branch.
- Aggregates: `sum`, `min`, `max`, `average`, `median` accept comma-separated expressions and inclusive ranges (`sum(fcf["2026E":"2030E"])` in the referenced line's scope period order).
- Dates are day counts: `date - date` -> days; `date +/- days` -> date; `min`/`max`/comparisons of dates; `eomonth(date, months)` -> month-end date.
  Date formulas must declare `units: date` (or another format with `date:`); all other date operations are errors.
- Text lines (`text: true` units) cannot be read by formulas or checks; calculated columns leave them empty.
- Missing inputs yield unresolved (never `0`); calculations use IEEE 754 double precision.

## Calculated columns (`column_formulas`)

Supplies a default formula for a column across rows in the folder (and its sub-folders).

```yaml
column_formulas:
  cagr:
    label: CAGR
    formula: (self["2025"] / self["2023"]) ^ (1 / 2) - 1
    units: percent
  LTM:
    formula: self["FY2025"] - self["H1 2025"] + self["H1 2026"]
    applies_to: facts
```

- Keys: `formula` (required), `label`, `units` (if omitted, each cell keeps its line's units), `note`, `applies_to` (`all` default, or `facts`).
- `applies_to: facts` applies the column formula only to fact lines so formula lines evaluate their own formula in that column (e.g. LTM margins divide LTM profit by LTM revenue).
- A column formula may share a name with a CSV period header; sourced cells win and the formula fills only empty cells.
- Avoid giving a parent's `column_formulas` the same name as a sub-folder's period column, since sub-folders inherit parent `column_formulas`.

## Cell overrides (`cell_overrides`)

```yaml
cell_overrides:
  forecast_year:
    2026E:
      value: 1
  gross_margin:
    cagr:
      blank: true
  revenue:
    cagr:
      formula: revenue["2025"] / revenue["2023"] - 1
      units: percent
      note: Simple change.
```

- Each cell override uses at most one of `value` (numeric fact with no source), `formula`, or `blank: true`.
- `units` and `note` are optional (`units` alone changes only the cell's format).
- For a date line's first stepped period, use `formula` (e.g. `eomonth(...)`), since `value` is always numeric.

## Cell resolution order

1. Sourced fact (authoritative; cannot be overridden at a populated coordinate).
2. Explicit `cell_overrides` entry.
3. `column_formulas` (unless `applies_to: facts` on a formula line).
4. Row `formulas` definition.
5. Unresolved.
