# CLI Token Efficiency Audit & Plan

Grounded in real Claude Code usage logs from `~/.claude/projects/-home-daniel-projects-decks-gta` (102 sessions, 404 `libreta` calls, 1.35M chars / ~337k tokens) and cross-checked against `anthropic-s-1` (493 calls, 1.46M chars).

## 1. `--docs`: split into topics and cut dense prose/narrative

### Findings

- `libreta --docs format` dumps all 842 lines (38,580 bytes / ~9.6k tokens) at once, which exceeds Claude Code's inline Bash output limit and forces truncation.
- In `gta`, 42 of 47 `--docs` calls (231 KB total) piped through `grep`, `sed`, or `head`; in `anthropic-s-1`, `--docs` was the #1 token consumer (64 calls, 414 KB).
- Both `docs/format.md` (38.6 KB) and `docs/running.md` (14.1 KB) are written as essay-style guides with dense prose, design rationale, and multi-block narrative examples rather than terse CLI/agent reference:
  - `docs/format.md`: 40-line project structure tree + sidebar narrative, 55-line book composition essay, 35 lines of screenshot/modal/device-scale prose under `Source images`, 81 lines with 5 YAML blocks for calculated columns/overrides, 169 lines of presentation/comparison/navigation prose.
  - `docs/running.md`: 51 lines of browser/mobile-UI prose (830px/480px touch layouts, browser back button, iframe focus, 10s idle timeout), 22 lines of HTML export internals (WebP lossy/lossless heuristic, 1400px scaling, cache eviction), 18 lines of Excel visual styling prose, and 50 lines of prose describing JSON payloads instead of concise schemas.

### Plan

- Replace the two monolithic topics (`format`, `running`) in `src/Libreta/Documentation.cs` and `src/Libreta/CommandLine.cs` with focused `--docs <topic>` pages (e.g. `facts`, `formulas`, `views`, `checks`, `formats`, `composition`, `sensitivities`, `regions`, `cli`, `export`).
- Have `libreta --docs` print a compact topic index with one-line descriptions.
- Rewrite the embedded `--docs` content in terse reference style: key tables, minimal canonical examples, and common gotchas/invariants (such as the sign invariant), trimming UI/browser/implementation narrative that an agent does not need.
- Decide whether `docs/format.md` and `docs/running.md` stay as human-oriented docs while embedded topic docs live under `docs/topics/` (or `src/Libreta/Docs/`), or whether `docs/` itself is refactored into topic files.

## 2. `--lines`: drop padding, omit empty cells, add filtering

### Findings

- In `gta`: 108 calls, 358 KB (~90k tokens); in `anthropic-s-1`: 115 calls, 314 KB.
- `HeadlessRunner.RunLines` (`src/Libreta/HeadlessRunner.cs:124-131`) pads every line name to `max(line.Name.Length)` across the entire output, wasting 70,436 chars (21.8% of all plain `--lines` output in `gta`) on pure spaces.
- `HeadlessRunner.RunLines` (`src/Libreta/HeadlessRunner.cs:129`) prints every period in the scope even when `Display` is empty (`FY2020 Q3 , FY2021 Q2 , ...`).
- Across `gta`, 2,595 of 7,099 printed column entries (36.6%) were blank, and wide time-series lines hit 2,521 chars per line.
- There is no prefix/scope filter or names-only mode, so 59 of 108 `--lines` calls piped to `grep` and 77 piped to `cut`/`head`.
- `--lines --json` (`src/Libreta/HeadlessRunner.cs:120`) uses `IndentedTerminalOptions` and emits 4 parallel arrays (`columns`, `exact`, `display`, `unresolved`), expanding sparse lines into ~100 lines of mostly `null`/`""`/`true`.

### Plan

- Omit empty/unresolved columns in plain `--lines` output so only populated `column value` pairs print.
- Remove global `PadRight(width)` in plain `--lines` output (use a fixed separator such as two spaces or a tab).
- Add prefix/scope filtering (e.g. `--lines gta.*` or `--scope <prefix>`) and consider a names-only mode (e.g. `--names` or `--list-lines`) for discovery.
- Switch `--lines --json` to compact `TerminalOptions` (and evaluate whether sparse representation or omitting redundant empty entries is safe for existing callers).

## 3. `--check`: quiet passing views by default

### Findings

- In `gta`: 98 calls, 149 KB (~37k tokens); in `anthropic-s-1`: 138 calls, 115 KB.
- `HeadlessRunner.RunCheck` (`src/Libreta/HeadlessRunner.cs:281-293`) prints one padded line per view (80 lines / ~5.5–6 KB in `gta`) even when every view passes or has `no checks`.
- As a result, 95 of 98 `--check` calls (97%) in `gta` were piped to `tail -5`, `grep`, or `head`, which also risks hiding failures earlier in the output.
- `--check --json` (`src/Libreta/HeadlessRunner.cs:265-277`) serializes every passing view and every passing check with `IndentedTerminalOptions`.

### Plan

- Print only views with problems (failed checks, view errors, missing lines), plus repeated lines, unboxed facts, and the 1-line totals summary — matching `pintura --check`.
- Optionally add `--verbose` (or similar) if full per-view listing is ever needed.
- Switch `--check --json` to compact `TerminalOptions` and consider omitting clean views or passing check details unless requested (verify downstream callers first).

## 4. `--view`: strip UI-only JSON fields and reduce sparse table bloat

### Findings

- In `gta`: 112 calls, 431 KB (~108k tokens, #1 in `gta`); in `anthropic-s-1`: 81 calls, 371 KB.
- `RunView` (`src/Libreta/HeadlessRunner.cs:342-345`) calls `PayloadBuilder.Build` with `presentation` enabled, so `--view --json` leaks `CheckPayload.Expression` (`FormulaReferencePayload` token spans used only for browser syntax highlighting).
- Wide sparse Markdown tables emit many empty `|  |` cells and repeat the full qualified scope prefix (`gta.online_metrics.*`) on every row in the `Row` column.
- 61 of 112 `--view` calls in `gta` ran shell `for` loops over multiple view IDs, paying repeated cold starts.

### Plan

- Strip `CheckPayload.Expression` (`check with { Expression = null }`) inside `ViewTablePayloadBuilder.Build` (`src/Libreta/HeadlessRunner.cs:473-487`).
- Evaluate compacting `Row` names in Markdown tables when rows belong to the view's own scope (e.g. show the scope once or shorten local names) and dropping all-empty columns if any exist.
- Consider allowing multiple view IDs on `--view <id>...` to avoid shell loops.

## 5. JSON compactness & CLI error/help hygiene

### Findings

- `PayloadJson.IndentedTerminalOptions` (`src/Libreta/Payloads.cs:23-26`) is used by `--list --json`, `--lines --json`, `--check --json`, and `--value --json` (+30–40% pure whitespace tokens), while `--view --json` and `--cell --json` already use compact `TerminalOptions`.
- `Program.cs` (`src/Libreta/Program.cs:29-31`, `L70-L71`) dumps the entire 24-line `--help` usage (~1.6 KB) to stderr on any argument error or missing `book.yaml`.
- `HeadlessRunner.LoadView` (`src/Libreta/HeadlessRunner.cs:415-416`) dumps all 80 view IDs on an unknown view error (frequently triggered by dot-vs-slash mixups like `--view gta.timeline`).
- `--list --json` (`src/Libreta/HeadlessRunner.cs:98`) repeats full `headings` objects on every view entry.

### Plan

- Switch `--list --json`, `--lines --json`, `--check --json`, and `--value --json` to compact `TerminalOptions` (check tests that assert exact JSON formatting).
- On CLI parse errors or missing book root, print the error message plus a 1-line hint (`Run 'libreta --help' for usage.`) instead of dumping full usage.
- On `Unknown view`, suggest close matches (especially `.` → `/` normalization) and point to `--list` instead of dumping every view ID in the book.
- Tighten `--help` wording where verbose (`src/Libreta/CommandLine.cs:222-249`).

## Verification

- Run `dotnet test src/Libreta.Tests` and `node --test src/Libreta.Tests/*.js` after each change.
- Update CLI output tests in `src/Libreta.Tests` to match the tightened formats.
- Benchmark output sizes before/after against a real book (e.g. `books/spacex` and `~/projects/decks/gta/research/book`).
