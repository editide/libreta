# Formats

`formats.yaml` maps unit names (declared via `units:`) to display rules.
Every displayed unit must have a matching format; an unknown unit is an error.

## Built-in units

Libreta provides these defaults without needing a `formats.yaml`:

| Unit | Definition |
| --- | --- |
| `percent` | `scale: 100`, `decimals: 1`, `suffix: "%"` |
| `times` | `decimals: 2`, `suffix: "x"` |
| `ratio` | `decimals: 2` |
| `dollars` | `prefix: "$"`, `decimals: 2` |
| `date` | `date: "MMM d, yyyy"` |
| `text` | `text: true` |

Built-in defaults: `scale: 1`, `decimals: 0`, `separator: true`, `decimal: "."`, `prefix: ""`, `suffix: ""`, `negative: parentheses`, `dash: "-"`, `zero: "-"`, `unresolved: ""`.

## Structure and properties

```yaml
defaults:
  units: millions
  negative: minus
  dash: "-"
  zero: "-"
  unresolved: ""

formats:
  millions:
    decimals: 0
  dollars_per_share:
    prefix: "$"
    decimals: 2
  iso_date:
    date: yyyy-MM-dd
```

### Format properties (`formats.<unit>` and `defaults`)

| Property | Purpose |
| --- | --- |
| `scale` | Multiplier before display (e.g. `100` renders `0.4118` as `41.18`; `0.001` shows millions as billions). |
| `decimals` | Digits after the decimal point. |
| `separator` | Thousands separator: `true` for `,`, `false` for none, or a character such as `"."` or `" "`. |
| `decimal` | Decimal mark (default `"."`, e.g. `","`). |
| `prefix` / `suffix` | Text before/after the magnitude (e.g. `$`, `%`, `x`). |
| `negative` | `parentheses` (`(125)`) or `minus` (`-125`). |
| `date` | .NET date format string (e.g. `yyyy-MM-dd`); ignores other properties and marks the unit as date-typed. |
| `text` | `true` marks the unit as text-typed (cells kept verbatim); ignores other properties. |

### `defaults`-only properties

| Property | Purpose |
| --- | --- |
| `units` | Fallback unit when a fact, formula, or override omits `units`; without it, such a value is a plain number formatted by `defaults`. |
| `dash` | Display text for CSV dashes (`-`/`–`/`—`) and `missing: zero` cells. |
| `zero` | Display text for calculated or hardcoded-override exact zeros (sourced `0` facts are unaffected, since a printed `0` can mean an amount that rounds to zero). |
| `unresolved` | Display text for unresolved cells. |

## Lookup and merging

- Lookup walks up from the view folder to the enclosing Git worktree root (or nearest `formats.yaml` at/above the book root if not in Git), merging from farthest to nearest.
- Each property in a custom unit merges independently across files (e.g. a book can override only `decimals: 1` on `millions`).
- A named-unit property beats `defaults` from any folder, however near.
- **Gotcha:** defining a built-in unit name (e.g. `percent`) in any `formats.yaml` replaces the built-in definition completely rather than merging with it; redefining `percent` without `suffix: "%"` drops `%`.
- A file's `defaults` apply to the built-in units it leaves alone.
- Prefer adding a new unit at the root over redefining one locally, so two tables never spell the same unit differently.
- Comparison views format all cells using the comparison view's folder, so a comps folder can rescale `millions` without altering child books.
