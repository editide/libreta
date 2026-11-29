# Sensitivities

Sensitivity tables recalculate one output while temporarily substituting one or two exact input coordinates.
Definitions live in `sensitivities.yaml`; views select them by name.

## `sensitivities.yaml`

```yaml
sensitivities:
  equity_value:
    title: Equity value sensitivity
    output:
      line: dcf.equity_value
      column: Value
      label: Equity value
    inputs:
      - line: dcf.terminal_value.perpetual_growth_rate
        column: Value
        label: Perpetual growth rate
        values: [0.02, 0.03, 0.04]
      - line: dcf.wacc.wacc
        column: Value
        label: WACC
        values: [0.08, 0.09, 0.10]
    valid: dcf.terminal_value.perpetual_growth_rate["Value"] < dcf.wacc.wacc["Value"]
```

| Key | Purpose |
| --- | --- |
| `title` | Optional display title. |
| `output` | `{ line, column, label? }` coordinate to recalculate. |
| `inputs` | 1 or 2 entries, each `{ line, column, label?, values: [...] }`. |
| `valid` | Optional boolean/numeric formula evaluated under trial inputs (`0` -> unavailable; any other resolved number -> allowed). |

## Rules

- Input 1 runs across columns; optional input 2 runs down rows.
- Each input can target either a fact or a formula cell; its `column` must be a known period for that line's scope or a calculated column resolvable from the sensitivity's scope.
- Two inputs cannot resolve to the same coordinate.
- Trial values never mutate the book or base results.
- An unresolved `valid` expression, unresolved output, or calculation error marks only that trial cell unavailable with its error detail; a valid output of `0` is a normal result.

## Attaching to a view

In `view.yaml`:

```yaml
columns: [Value]
sensitivities: [equity_value]
```
