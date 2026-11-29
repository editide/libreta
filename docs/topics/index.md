# Libreta documentation

Libreta keeps spreadsheets as plain text: facts in CSV, formulas in YAML, rendered as live tables.
Run `libreta --docs <topic>` for one topic.

- `facts`: CSV tables, sibling YAML metadata, missing values, and sign conventions.
- `formulas`: `formulas.yaml` expressions, references, dates, calculated columns, and overrides.
- `views`: `view.yaml` rows, columns, styles, comparisons, transpose, and navigation.
- `checks`: `checks.yaml` reconciliation assertions and `--check` diagnostics.
- `formats`: `formats.yaml` built-in units, number, date and text formatting, and inheritance.
- `composition`: `book.yaml`, folder layout, child books, `::` references, and the `books::` wildcard.
- `sensitivities`: `sensitivities.yaml` one- and two-input tables and attaching them to views.
- `regions`: `source.image`, `image_regions` coordinates, `--set-regions`, and `--show-regions`.
- `cli`: book discovery, the server, headless queries, `--at`, and JSON payloads.
- `export`: offline HTML snapshots and live-formula Excel workbooks.

The invariant that matters most: facts, formulas and checks all work in natural direction; only the rendered cell is negated (see `facts`).