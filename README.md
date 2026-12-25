<p align="center">
  <img src="assets/icon.svg" width="112" alt="Bromine app icon">
</p>

<h1 align="center">Bromine</h1>

<p align="center">
  <strong>The data viewer for files you keep opening in a terminal.</strong><br>
  CSV, TSV, JSON, Markdown, and text in a fast, native macOS window.
</p>

<p align="center">
  <a href="https://github.com/Jbcampbe/bromine/releases/latest">
    <img src="https://img.shields.io/badge/Download_for_macOS-dmg-67BFE4?style=for-the-badge&amp;logo=apple&amp;logoColor=11161a" alt="Download for macOS">
  </a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/macOS-11%2B-222428?style=flat-square&amp;logo=apple&amp;logoColor=DDDFE3" alt="macOS 11 or newer">
  <img src="https://img.shields.io/badge/Rust-1.90%2B-222428?style=flat-square&amp;logo=rust&amp;logoColor=67BFE4" alt="Rust 1.90 or newer">
  <img src="https://img.shields.io/badge/license-MIT-222428?style=flat-square" alt="MIT license">
</p>

---

Every developer has a folder of files that are *almost* data: a CSV export from
a dashboard, a JSON response saved to disk, a TSV someone pasted into Slack.
Bromine is the window for those files.

It opens a file, draws only the rows you can see, and tells you the truth about
what is there instead of quietly normalizing it. No import step, no database, no
upload, no telemetry.

![Bromine showing an API request log as a CSV grid, sorted by latency, with the slowest cell marked](docs/screenshots/grid.png)

<p align="center"><em>A 32-row request log sorted by <code>latency_ms</code>. The marked cell, its row number, and its column letter all agree on where the mark is.</em></p>

## What you get

- **One window for the awkward formats.** Comma- and tab-delimited text, quoted
  commas and embedded newlines, ragged rows, JSON with keys in the order they
  were written, Markdown that stays formatted while you write it, and plain
  text with honest line numbers.
- **Speed that holds up on big files.** Rows and JSON lines are virtualized. A
  200,000-row CSV is parsed once and only the visible rows are ever laid out.
- **The spreadsheet conventions you already know.** Row numbers down the left
  edge, column letters `A` to `Z` to `AA` along the top, and a header that sorts.
- **Enough editing to fix the file you opened.** Type into a cell, paste a block,
  fill a column, find and replace, rename a header, rearrange rows and columns,
  undo any of it, then write it back with `Cmd+S`. No save-as-you-type.
- **Bad news, stated plainly.** Repaired rows, lossily decoded bytes, and
  read-only files show up in the status strip instead of disappearing.

## Sort, filter, mark, copy

![Bromine filtering a CSV to the four POST requests, with a match count and clear action](docs/screenshots/filter.png)

Click a column header to sort it. Numeric columns sort as numbers, so `9` comes
before `10`, clicking the same header again reverses the order, and `clear sort`
goes back to file order. Type into the
search bar to filter as you type; each tab keeps its own sort and query. `Cmd+V`
pastes one value into the search when nothing is marked. A caret in the search bar
says so, and clicking the bar drops the mark to get there.

A mark is a block of cells, a run of rows, or a run of columns. Click a cell, a
row number, or a column letter, or move the mark with the arrow keys. Drag,
`Shift`-click, or hold `Shift` with the arrow keys to mark more than one, and
`Cmd+A` to mark everything shown. The mark gets a
wash, and the row number and column letter beside it light up, so a mark inside a
wide row still says where it started.

`Cmd+C` copies the mark in the shape a spreadsheet or text editor expects:

| Mark | Copied as |
| :--- | :--- |
| Cell | Its value |
| Row | One row of tab-separated values |
| Column | One value per line |
| Block | One line per row, tab-separated |

Scroll in one axis at a time: a trackpad gesture keeps the direction it started
in, so a diagonal swipe does not drag the grid diagonally. Thin scrollbars along
the right and bottom edges show where in the file you are.

## Edit a cell

Double-click a cell, or mark it and press `Enter`, and type. A double click puts
the caret where the pointer is; `Enter` puts it at the end of the value. While a
cell is open the arrow keys, `Home`/`End`, `Shift` to select, `Backspace` and
`Delete`, and `Cmd+A`/`Cmd+C`/`Cmd+X`/`Cmd+V` work on the value instead of on the
grid. `Enter` commits and steps one row down, `Tab` commits and steps one column
right, clicking another cell commits, and `Escape` puts back the value the cell
had when you opened it.

A cell cannot hold a line break or a tab, so a paste that contains one is refused
whole, with the reason in the status strip.

With no cell open, typing still filters the table. The search box never needs a
click to come back.

Every edit shares one undo history: typing in a cell, adding a row, and removing
a column all undo with `Cmd+Z` and redo with `Shift+Cmd+Z`.

## Edit a block

These work on whatever is marked, with no cell open:

| Keys | What they do |
| :--- | :--- |
| `Cmd+X` / `Cmd+V` | Cut, or paste with the top-left corner at the mark |
| `Backspace` or `Delete` | Empty the marked cells |
| `Cmd+D` / `Cmd+R` | Fill down from the top row, or right from the left column |
| `Cmd+Enter` / `Shift+Cmd+Enter` | Add a row below or above |
| `Option+Cmd+Right` / `Option+Cmd+Left` | Add a column to the right or left |
| `Cmd+Backspace` | Remove the marked rows, or the marked columns |
| `Option+Cmd+Backspace` | Remove the columns the mark is in |
| `Shift+Cmd+D` | Duplicate the marked rows or columns |
| `Option` + arrow keys | Move the marked rows or columns |

A paste that runs past the last row or column adds the ones it needs. One copied
value, or a block that fits a whole number of times, fills the whole mark. Rows
move only in file order, so clear the sort and the filter first. `Backspace` and
`Cmd+V` edit the filter when nothing is marked.

Double-click a column name to rename it, or mark the column and press `Enter`.
Drag the right edge of a header to resize the column, and double-click that edge
to fit the contents again. Widths are not saved: a CSV has nowhere to keep them.

## Find and replace

`Cmd+F` opens the find bar. `Enter` marks the next matching cell, `Shift+Enter`
the previous one, and `Cmd+G` and `Shift+Cmd+G` do the same from the grid. `Tab`
moves to the replacement, where `Enter` replaces in the marked cell and goes on to
the next. `replace all` is one undo step. Only the rows the filter shows are
searched or changed, and headers are not searched. `Aa` makes case matter.

## JSON, line by line

![Bromine showing a package.json as formatted lines with line numbers and format/minify controls](docs/screenshots/json.png)

Bromine shows JSON as a numbered line view, not a tree. The line a parser
complained about stays easy to reach, and the whole file stays visible.

- **Format or minify.** Indented is for reading; one line is for confirming the
  shape of a record. The active mode is accented.
- **The order of keys is the file's order.** Formatting changes whitespace and
  nothing else.
- **A giant document is never flattened.** Past 400 KB minified, the view stays
  formatted and says why, because shaping millions of characters onto one line
  would freeze the window.
- **Parse errors name the place.** A malformed file reports
  `path:line:column: message`.
- **Read only, and it says so** in the status strip.

## Markdown and text

Markdown is formatted as you write it. Type `# ` and the line is a heading, type
`- ` and it is a bullet. The punctuation stays out of sight, except around the
words the caret is in: put it in a **bold** word and the `**` on either side
shows up, faint, until you move on. Nothing else on the page moves. If you know
Bear, you know how this works.

- **Lists continue themselves.** `Enter` after a list item starts the next one,
  keeping the numbers in order and giving a task a new checkbox. `Enter` on an
  empty item steps out of the list, and `Backspace` at the start of an item takes
  its bullet away. `Tab` and `Shift+Tab` nest and unnest an item with everything
  under it. Clicking a checkbox writes `[x]` back to the source.
- **One `Enter` is a line break only while you type.** GitHub joins lines that
  have no blank line between them, so they join here too when the caret leaves
  the paragraph. Press `Enter` twice for a new paragraph, or `Shift+Enter` for a
  line break that stays.
- **Tables are grids, not pipes.** The delimiter row never appears. `Tab` goes to
  the next cell and adds a row after the last one; `Enter` goes down the column
  and leaves the table at the bottom. The status strip has buttons for rows,
  columns, and alignment while you are in a table. A cell edit is clamped to that
  cell, so typing can never eat a pipe.
- **Paste an address over some words** and they become a link to it.
- **It looks like GitHub.** Alerts, footnotes, `:emoji:`, autolinks, highlighted
  code, collapsible `<details>`, and the HTML that README files use for centred
  logos and tables of sponsors are laid out as they are on a repository page,
  down to where the lines break. HTML is never executed.
- **Images sit in the text.** Badges line up in a row, text flows around a
  floated picture, and GIFs play. A relative path resolves beside the Markdown
  file. An image that cannot be loaded leaves its alt text in a bordered box.
- **Not drawn yet:** Mermaid diagrams and math show their source, a video shows
  as a link, and clicking a link places the caret instead of opening it.
- **Very large files are read only.** Past 2 MB or 20,000 rows a document opens
  that way, with the reason in the status strip.

The shortcuts are Bear's. Each one that formats takes its format away again when
pressed twice.

| Keys | What they do |
| --- | --- |
| `Cmd+B` / `Cmd+I` / `Cmd+U` | Bold, italic, underline |
| `Shift+Cmd+U` / `Option+Cmd+C` | Strikethrough, inline code |
| `Cmd+K` | Make a link |
| `Cmd+1` to `Cmd+6` | Heading of that level |
| `Cmd+L` / `Shift+Cmd+L` | Bulleted list, numbered list |
| `Cmd+T` / `Cmd+.` | Make a task, tick it |
| `Shift+Cmd+T` | Quote |
| `Option+Cmd+S` / `Option+Cmd+T` | Insert a line across the page, or a table |
| `Option+Cmd+Up` / `Option+Cmd+Down` | Move the line, or the whole item, up or down |
| `Option+Cmd+Left` / `Option+Cmd+Right` | Unnest or nest an item |
| `Ctrl+Cmd+Down` / `Ctrl+Cmd+Up` | Add a table row below or above |
| `Ctrl+Cmd+Right` / `Ctrl+Cmd+Left` | Add a table column after or before |
| `Ctrl+Cmd+Backspace` / `Ctrl+Shift+Cmd+Backspace` | Remove the row, or the column |

Plain text (`.txt`, `.text`, `.log`) is one monospace size with line numbers,
tabs expanded to four spaces, and no wrapping. A long log line scrolls sideways
instead of folding. The status strip carries line and column, the line count,
and the saved state. CRLF line endings and a UTF-8 byte-order mark survive a
round trip; a file that was not valid UTF-8 can be read but is never written
back.

Every edit, in either view, supports undo and redo. Typing and runs of
backspace coalesce into one step, and moving the caret starts a new one.

## New files

`Cmd+N` asks what to make, and one letter answers: `C` for CSV, `J` for JSON, `M`
for Markdown, `T` for text. The new tab is untitled and nothing is on disk until
`Cmd+S`, which asks for a name and a folder the first time. A name without an
extension gets the right one, and a CSV saved as `.tsv` is written with tabs.

- A new CSV starts as one column and one row, with its cell marked: paste a block
  and the table grows to fit, or press `Enter` to type.
- A new JSON file is edited as plain text, because the JSON view only reads. Close
  it and open it again to see it formatted.

## Tabs, edits, and saves

Keep several files open at once as tabs. `Cmd+O` opens files from a native panel,
`Cmd+W` closes the visible one, and reopening a path you already have focuses its
tab instead of making a duplicate. Every tab keeps its own scroll, sort, and
search.

Rows and columns can be added and removed from the status strip, and any cell can
be typed into. A new row lands below the marked row, or at the end of the file
when nothing is marked; a new column lands to the right of the marked column.
Edit first, then save: the strip says "unsaved changes" until `Cmd+S` has written
the file. Sorting or filtering while a cell is open commits it first, so an edit
is never lost to a header click.

Closing a dirty tab, or quitting the app, asks twice. One keystroke must not be
able to throw work away.

## Honest about the file

The status strip is the app's conscience. It reports the row and column counts,
whether the file has unsaved changes, and anything the parser had to do to make
the file displayable.

- Ragged rows are padded, unnamed columns are named, and the strip says how many.
- A file that is not valid UTF-8 is decoded lossily and marked read-only, because
  writing it back would replace bytes Bromine could not read.
- Repairs made at load do not block a save: what gets written is the rectangle
  you are looking at.
- Edits in the grid, the text view, and the Markdown view all have undo and redo,
  so an edit-then-save file is recoverable keystroke by keystroke until it is
  written.

## Install

Download the dmg for your Mac from the
[latest release](https://github.com/Jbcampbe/bromine/releases/latest), drag
**Bromine** onto the **Applications** shortcut, and launch it. No Rust toolchain
is needed.

- **Apple Silicon** (M1 and later): `Bromine-<version>-aarch64.dmg`
- **Intel**: `Bromine-<version>-x86_64.dmg`

Requires macOS 11 or newer.

Bromine declares CSV, TSV, JSON, Markdown, and plain text as document types, so
Finder offers it in **Open With**. The bundle ranks itself as the default
handler for each; macOS still lets you choose another app in **Get Info**.

These builds are **ad-hoc signed, not notarized**: there is no paid Apple
Developer ID behind them, so macOS quarantine refuses the first launch. Either
right-click the app and choose **Open** once, or clear the flag:

```bash
xattr -dr com.apple.quarantine /Applications/Bromine.app
```

`SHA256SUMS.txt` on the release verifies a download:

```bash
shasum -a 256 -c SHA256SUMS.txt
```

## Under the hood

Bromine is Rust 2024 on [GPUI](https://gpui.rs), the UI framework behind Zed. It
is a native window with native text shaping and a native menu bar, not a web view
in a trench coat.

| Layer | Responsibility |
| :--- | :--- |
| `crates/bromine-core` | CSV/TSV, JSON, Markdown, and plain-text models, the table model, sorting, searching, write-back, and undo history. **No GPUI dependency.** |
| `crates/bromine-ui` | The GPUI views: tab strip, CSV grid, JSON line view, text view, Markdown editor, status strip, and theme tokens. |
| `crates/bromine` | The binary: arguments, menu bar, file loading, and window setup. |

That crate boundary is a hard rule, not an aspiration. Every behaviour worth
trusting lives in core, where tests run headlessly. The full suite is **351
tests**: 180 core, 10 fixture contracts, 150 views, and 11 CLI. The view tests
drive real GPUI frames: they type into the window, double-click a grid cell and
edit it, click headers and status buttons, dispatch wheel events, send `Cmd+C`,
`Cmd+S`, and `Cmd+W` through the real keymap, and assert on laid-out bounds.

GPUI is pinned to exactly `0.2.2` and is not upgraded as a side effect. The
workspace enables its `runtime_shaders` feature so the app builds with Xcode
Command Line Tools alone; Metal shaders compile on first launch instead of at
build time.

Some measured numbers from a dev build:

| Fixture | Work | Time |
| :--- | :--- | ---: |
| 200,000-row CSV | Parse, then measure every column width | 231 ms + 22 ms |
| 26 MB JSON, 200,000 records | Read, parse, format to 40 MB, split into 2.4 M lines, scan | ~1.2 s |

After that, only what is on screen is drawn.

## Status

Bromine is early, deliberately small, and open source. CSV/TSV, JSON, Markdown,
and plain text are wired end to end. What is not there yet:

- Editing JSON, or collapsing it into a tree
- Drag-selection that auto-scrolls past the viewport, and dragging a fill handle
- A blinking caret, merged or multi-line table cells, and inline images that flow
  inside a paragraph
- Spellcheck, find, tags, and a focus mode for Markdown
- Draggable scrollbars, and reordering tabs
- Searching inside a JSON document

## Development

### Requirements

- macOS 11 or newer. GPUI is cross-platform, but this app has only been built
  and run on macOS.
- Rust 1.90 or newer.
- Xcode Command Line Tools. Full Xcode is not required; see the `runtime_shaders`
  note above.

### Run it

```bash
cargo run -p bromine -- fixtures/people.csv fixtures/quirky.csv   # two tabs
cargo run -p bromine -- fixtures/notes.md fixtures/readme.txt     # Markdown and text
cargo run -p bromine                                              # empty window
```

The first build takes several minutes (measured: about 6 minutes and 3 GB of
artifacts) because the GPUI dependency tree is compiled optimized. Later builds
of our own code take seconds. `cargo check` gives fast type feedback without
paying that cost.

### Test and lint

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

A passing suite does not show that a window renders. For any UI change, launch
the app on a fixture and look at it:

```bash
cargo run -p bromine -- fixtures/people.csv
```

Large fixtures for grid and JSON work come from
`./scripts/make-large-fixture.sh 200000`, which writes `large.csv` and
`large.json` under `fixtures/generated/` (not committed).

### Where things live

| Path | What lives there |
| :--- | :--- |
| `crates/bromine-core` | Format engines. Parsing, the table model, sort, search, write-back. No UI. |
| `crates/bromine-ui` | GPUI views. The CSV grid, the JSON view, the workspace, and the theme tokens. |
| `crates/bromine` | The binary: arguments, menu bar, window. |
| `assets/` | `icon.svg` (the icon source) and the committed `AppIcon.icns`. |
| `packaging/` | The `Info.plist` template the bundle script stamps. |
| `.github/workflows/` | The tag-driven release workflow. |
| `fixtures/` | Sample data shared by tests, development, and QA runs. |
| `scripts/` | Developer helpers: large fixtures, icon rendering, and the macOS bundler. |
| `docs/screenshots/` | The images in this README. |

`AGENTS.md` documents the hard rules and the GPUI 0.2.2 API notes that cost a
compile cycle to learn. `DESIGN.md` records the visual brief.

### Build a bundle

```bash
cargo build --release --target aarch64-apple-darwin -p bromine
./scripts/bundle-macos.sh aarch64-apple-darwin 0.3.0 aarch64
```

That writes `dist/Bromine.app` and `dist/Bromine-0.3.0-aarch64.dmg`. Set
`SIGN_IDENTITY` to a Developer ID identity to sign with it instead of ad-hoc.
The icon is regenerated from `assets/icon.svg` with `./scripts/make-icon.sh`
(needs `rsvg-convert`).

### Releases

A tag that starts with `v` builds both architectures on GitHub's macOS runners,
runs the workspace tests on each, and publishes one GitHub Release with both
dmgs and a single `SHA256SUMS.txt`:

```bash
git tag v0.1.0
git push origin v0.1.0
```

The workflow lives in `.github/workflows/release.yml`. Releases need no secrets;
the default build is ad-hoc signed. Setting `MACOS_CERT_P12`,
`MACOS_CERT_PASSWORD`, `APPLE_ID`, `APPLE_TEAM_ID`, and `APPLE_APP_PASSWORD`
switches it to a Developer ID signature and notarizes the dmgs.

## License

[MIT](LICENSE) © 2026 Josiah Campbell
