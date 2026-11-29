# Export

Export a book to a self-contained HTML page or an Excel workbook.
The file extension selects the format (`.html`/`.htm` or `.xlsx`).

```bash
libreta [<book-root>] --export book.html [--at <rev>]
libreta [<book-root>] --export book.xlsx [--at <rev>]
```

Export fails if any view fails to load.

## Self-contained HTML (`.html`)

- Bundles all views, calculations, provenance, and source images into one offline file.
- Static snapshot (no live reload); displays export date.
- Deep-link to any cell via URL fragment: `book.html#line=<qualified.line>&column=<col>` (updates live if fragment changes on an already-open page).
- When embedded in an iframe, navigation starts collapsed and pressing `Escape` posts `{ libreta: 'escape' }` to the parent window.

## Excel workbook (`.xlsx`)

- One worksheet per view in navigation order, plus a final `Supporting` sheet for lines referenced by formulas that no view presents.
- Facts export as raw values; formulas export as live Excel formulas referencing their dependency cells so edits recalculate in Excel.
- Contra lines export negated as displayed, and downstream Excel formulas fold the sign into their arithmetic.
- Units map to Excel number formats (exact values preserved); unresolved cells are left blank.
- Line sources and notes export as Excel notes on labels/cells; source images are omitted.
