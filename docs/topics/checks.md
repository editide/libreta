# Checks

Checks assert that extracted facts and calculations reconcile with source totals.
Definitions live in `checks.yaml` inside any folder.

```yaml
checks:
  operating_income:
    formula: revenue - total_costs_and_expenses - operating_income
    expect: 0
  eps_basic:
    formula: net_income / weighted_average_shares_basic - eps_basic
    expect: 0
    tolerance: 0.005
    note: Absorbs per-share rounding.
```

| Key | Default | Purpose |
| --- | --- | --- |
| `formula` | required | Expression evaluated in the folder's scope. |
| `expect` | `0` | Expected numeric result. |
| `tolerance` | `0` | Inclusive absolute tolerance (`abs(actual - expect) <= tolerance`). |
| `note` | none | Optional explanation (e.g. why a tolerance is needed). |

## Evaluation rules

- Checks run across the folder's own or inherited periods (including periods a view omits), falling back to periods from descendant folders when the scope has none.
- Checks work in natural direction (same as facts and formulas).
- Structurally unavailable periods (e.g. first period of `prior(x)`) are omitted.
- Periods where every fact referenced by the check is empty are omitted (e.g. balance-sheet ties skip income-statement-only periods).
- Periods with some required facts present and others missing fail with no numeric delta.
- A check omitted from every period fails (it verified nothing).
- Checks report rather than blocking rendering.

## Running `--check`

```bash
libreta [<book-root>] --check [--verbose] [--json] [--at <rev>]
```

`--check` validates the whole book and prints only views with problems (plus warnings and the totals line); pass `--verbose` to include every passing view.
It reports:
- **Check failures** (with per-period deltas) -> exit 1.
- **View/calculation errors** (invalid formulas, cycles, type/date/text errors) -> exit 1.
- **Missing lines** (a `view.yaml` row resolving to neither a fact nor a formula) -> exit 1.
- **Repeated lines** (a column-pinned formula repeating across 2+ un-overridden columns in a multi-column folder without `flat: true`) -> warning only (exit 0).
- **Unboxed facts** (facts in tables that set `source.image` but lack `image_regions`; tables without `source.image` are ignored) -> warning only (exit 0).
