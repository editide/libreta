# AGENTS.md

Libreta keeps spreadsheets as plain text: a local web app that renders tables from plain-text books under `books/`.

## Running it

Libreta needs a stable Rust toolchain and a C compiler, which builds libwebp.

```bash
cargo run -- books/spacex
```

Books and the interface reload as you edit; Rust does not.
Launching a book that is already served reuses the old server, so stop it before running a rebuilt one, or your change seems to do nothing.

Before killing processes, check for an instance the user is already running with `pgrep -af libreta`, and match `pkill` patterns tightly enough to spare it.

Start a server only when the user asks to review something, since starting one opens a tab in their browser.
`--url` prints a running server's address without opening anything.

[docs/topics/cli.md](docs/topics/cli.md) covers book discovery, ports, reloading and the headless commands.

## Vocabulary

Use these five terms precisely.

- **book** — a folder under `books/` holding `book.yaml`: historical statements, a projection, a comps set, anything built from figures over periods, and not necessarily a model.
- **view** — a folder below a book containing `view.yaml`, rendered as one table, and `View` in the Rust.
- **line** — a named row of values across periods, either a fact or a formula, written `line:` in `view.yaml`.
- **fact** — an entered value rather than a calculated one, usually a line the source printed, extracted into `facts/`, authoritative and never restated anywhere else.
  A cell override that hardcodes a value is also a fact, one with no source behind it.
- **formula** — a line calculated from other lines, defined in `formulas.yaml`.

## Layout

A view folder holds `facts/` (what the source printed), `formulas.yaml` (everything derived), `checks.yaml` (assertions against figures the source prints), and `view.yaml` (presentation only).

[docs/topics/](docs/topics/index.md) is the full reference, one topic per file, as `libreta --docs` prints it.
Read the topics you need before adding or restructuring book files.

## The sign invariant

`printed: negated` describes **the source**; `sign: contra` describes **the line**.
**Facts, formulas and checks all work in natural direction**; only the rendered cell is negated.
Getting this wrong corrupts data, not just display; see [docs/topics/facts.md](docs/topics/facts.md#the-two-sign-conventions).

## Code

The Rust lives in `crates/`: `libreta-core` reads books and calculates, `libreta-server` serves the page, and `libreta-cli` is the command.
`libreta-core/src/payloads.rs` holds the JSON payloads the page consumes, so change it and `app.js` together.

The interface is `interface/`: `index.html`, `app.js`, `app.css`.
Vanilla JavaScript loaded by one `<script>` tag — no modules, no bundler, no npm, and nothing to build.
Keep it that way; a build step would break the hot reload, which depends on the running app serving these files straight from source.

Test the Rust with `cargo test --workspace`, and `app.js` with `node --test tests/interface/*.js`.
Some Rust tests compare output for the SpaceX book with `tests/fixtures`.
When a change to the output is intended, build, run those tests with `LIBRETA_RECORD_FIXTURES` set to the absolute path of the built `libreta`, and review the fixtures' diff.
`tests/fixtures/server` is edited by hand.
They do not cover the books themselves; verify a book with `--check`.
Take a browser screenshot when rendering is what needs verifying, such as layout or a source-image overlay; skip it for changes the tests or `--check` already cover.
The user reviews the interface either way.

## Conventions

A view names what a row is, such as `style: subtotal`; the interface decides how that looks.

The engine knows no accounting: a request to "support" EBITDA or free cash flow is a formula in a book file, not a branch in `engine.rs`.

## Style

- Rust follows `rustfmt`.
- Markdown gets one sentence per line.
- Comments earn their place or do not appear.
  Write for someone reading the file cold, never narrating the edit — git already records what changed.

## Rust builds

- Use the default `target/` directory: don't set `CARGO_TARGET_DIR` or pass `--target-dir`.
- Don't change `RUSTFLAGS`, profiles or feature flags between runs, since each variation can leave another full set of build files.
- While iterating, test only the crate you changed with `cargo test -p <crate>`, and run the full workspace tests once at the end.
- Don't run `cargo clean` or delete `target/`.
  Oversized debug builds are cleared automatically, and installed commands may run from `target/release`.
