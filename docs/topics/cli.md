# CLI & Headless Commands

Book commands accept an optional `<book-root>` (folder with `book.yaml`) before options.
Omitting `<book-root>` searches the working directory up to 3 levels deep (skipping hidden dirs, `bin`, `obj`, symlinks); fails if 0 or >1 books match.
Use one headless command per invocation; `--help`, `--version`, and `--docs` need no book.

## Server & browser commands

| Command | Purpose |
| --- | --- |
| `libreta [<root>] [--port <n>] [--no-open]` | Start or reuse live-reloading server (probes upward from 5173 if `--port` omitted; explicit `--port` errors on conflict). |
| `libreta [<root>] --url` | Print URL of an already-running server for this book without opening a tab. |
| `libreta [<root>] --cell <line> <col> [--no-open] [--json]` | Open/focus the first view presenting `<line>` at `<col>` (qualified line name). `--json` prints `{"url":"...","pages":N}`. |

- The server opens a browser tab and prints its address, for sessions with no browser such as SSH.
- Editing a book file recalculates its views in place; a book that fails to load shows the error in the page instead of stopping the server.
- It stops about ten seconds after its last tab closes, long enough for a reload to reconnect, and runs until a first tab connects; `Ctrl+C` stops it any time.
  Started with `--no-open`, it stops ten seconds later if no page connects.
- An explicit `--port` also exits if the book is already served on another port.
- `--cell` on a line no view presents opens a page of its own, above the lines its formula reads.
  With a page already open, that page selects the cell instead of a new tab opening; a page in a background tab cannot bring itself forward, and one in a frame selects without taking focus.
- Narrower than about 830 pixels, the view list opens over the table and the inspector docks below it; on a narrow touch screen the inspector fills the window, and back returns to the table.

## Headless read & check commands

Add `--at <git-rev>` to any of `--list`, `--view`, `--value`, `--lines`, `--check`, or `--export` to read the book from git without touching the working tree.
A book since moved or deleted still reads at the path it had, errors name files as the working tree would, and formats inherit from the `formats.yaml` files the revision had.

| Command | Output & behavior |
| --- | --- |
| `libreta [<root>] --list [--json]` | View ids in navigation order. |
| `libreta [<root>] --view <view-id>... [--json]` | One or more views as Markdown tables (or JSON: object for one view, array for multiple). Markdown shortens rows in the view's own scope and drops all-empty columns. |
| `libreta [<root>] --value <view-id> <line> <col> [--json]` | Exact unrounded value for one presented cell (addresses underlying line/column even if transposed). Exits `1` if unresolved or not presented; with `--json`, still prints payload before exiting so missing `inputs` are visible. |
| `libreta [<root>] --lines [<line\|pattern>...] [--names] [--json]` | One or more qualified lines or `*` wildcards (or every line if omitted) across scope periods + applicable column formulas, formatted by each scope's `formats.yaml`. Plain output omits empty/unresolved columns; `--names` lists matching line names without evaluating cells. Exits `1` only on unknown/unmatched/error lines. |
| `libreta [<root>] --check [--verbose] [--json]` | Validate checks, formulas, missing lines, repeated lines, unboxed facts; prints only views with problems unless `--verbose` is passed (see `--docs checks`). |
| `libreta [<root>] --set-regions <table.yaml> <regions.json>` | Write source image regions (see `--docs regions`). |
| `libreta [<root>] --show-regions <table.yaml> <dir>` | Render cropped region verification images (see `--docs regions`). |
| `libreta [<root>] --export <file.html\|file.xlsx>` | Export offline HTML or Excel workbook (see `--docs export`). |

## `--json` payload summary

- `--list --json`: array of `{ id, title, ... }` in navigation order.
- `--view --json`: `{ columns, rows, checks, sensitivities, ... }` with exact and displayed values (no formula graphs/sources; use `--value` for provenance). Comparison/transposed rows include per-cell `cells` (`line`, `column`).
- `--value --json`: `{ line, column, exact, display, units, formula, note, source, calculation, inputs, dependents }`. Unpresented inputs inline their own `formula`/`calculation`/`inputs`; out-of-range `prior()` inputs carry `missing` instead of `column`.
- `--lines --json`: compact array of `{ name, label, kind, units, contra?, columns, exact, display, unresolved }` (or `{ name, error }` for unknown/unmatched lines; array of strings with `--names`). Values stay in natural direction; `contra: true` flags negated display.
- `--check --json`: compact summary with `ok`, totals, `views` (problem views and failing checks only unless `--verbose`), `repeated`, and `unboxed`.

All commands write results to stdout, errors to stderr, and exit nonzero on failure.
