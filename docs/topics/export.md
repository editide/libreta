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
- A PNG or JPEG source image goes in as WebP when smaller (lossless where that costs at most twice the lossy size), and one wider than 1400 pixels is scaled to that width with its regions.
- Encodings are cached in the user's cache folder (`~/.cache/libreta/pictures` on Linux) by a hash of the image and of Libreta's build, so a re-export encodes only changed images; one unused for a month is deleted.
- Deep-link to any cell via URL fragment: `book.html#line=<qualified.line>&column=<col>`, choosing the view as `--cell` does (updates live if the fragment changes on an already-open page).
- In a frame, a page, exported or served, starts with navigation hidden without changing the choice remembered outside one, and `Escape` posts `{ libreta: 'escape' }` to the parent unless a dialog or menu is open.
- The export icon at the foot of a served page's navigation downloads this page or the workbook, built from the book on disk; an exported page has none.

## Excel workbook (`.xlsx`)

- One worksheet per view in navigation order, plus a final `Supporting` sheet for lines referenced by formulas that no view presents.
- Facts export as raw values; formulas export as live Excel formulas referencing their dependency cells so edits recalculate in Excel.
- Contra lines export negated as displayed, and downstream Excel formulas fold the sign into their arithmetic.
- Units map to Excel number formats (exact values preserved); unresolved cells are left blank.
- Sheets are laid out like the page: subtotals and totals bold and ruled, supplemental lines italic, labels frozen, gridlines hidden.
- Numbers are colored as modelers code them: blue for hardcodes, green for links that only read another sheet, black for calculations.
- Sources and notes export as Excel notes, a line's on its label and a column's on its column label, while a cell carries only its own; source images are omitted.
