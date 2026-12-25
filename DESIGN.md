# Design guidance: Bromine

Bromine is a developer tool, so the design brief is "dense, quiet, and legible
for hours", not "friendly". It sits next to a terminal all day.

## Principles

1. **The data is the interface.** Chrome should recede. No borders around
   containers that do not need them, no shadows on panels, no decoration.
2. **Density over airiness.** A CSV grid earns its screen space. Row height is
   compact and consistent, because `uniform_list` needs uniform heights anyway.
3. **Monospace for values, proportional for chrome.** Cell contents, keys, and
   paths are monospace. Labels and menus are not.
4. **Nothing moves unless it means something.** Sorting a column, filtering a
   view, and switching files are the motions. Hover states get a background
   change, not a transform.
5. **Always show the truth about the file.** Show row and column counts, show
   when ragged input was repaired, show when a file was decoded lossily. A
   viewer that silently normalizes data is lying to the person reading it.

## Tokens

Define one set of tokens in `crates/bromine-ui/src/theme.rs` and use them
everywhere. Views must not inline raw colors.

| Role | Purpose |
| :--- | :------ |
| `background` | Window background |
| `surface` | The header row and the search bar |
| `surface_active` | The header of the column currently sorted by |
| `row_alternate` | Every second data row, so wide rows stay readable across |
| `border` | Separators between regions |
| `border_subtle` | Separators between cells, quieter than a region border |
| `text` | Primary text |
| `text_muted` | Labels, counts, secondary metadata |
| `accent` | The sorted column and interactive affordances |
| `warning` | Something the user needs to know about the data itself, such as a repaired or lossily decoded file |
| `scrollbar` | The drawn scrollbar thumbs |
| `selection` | The wash behind a marked cell, row, or column |
| `selection_strong` | The wash behind the one cell that was clicked, so it stands out from the row it is in |
| `code_surface` | Inline code and fenced blocks in the Markdown view |
| `quote_bar` | The vertical rule beside a blockquote |
| `image_placeholder` | The box standing in for an image that cannot be shown |
| `highlight` | Text marked with `<mark>` in the Markdown view |
| `code_token` | Keywords, strings, comments, and the like in a fenced block |
| `alert` | The bar, icon, and title of a GitHub alert, one colour per kind |

Add a token rather than a one-off colour. If a colour appears twice in views and
is not a token, it should be one.

## The icon

The Dock icon is the app's only illustration, so it follows the same rules as
the window.

- **Vector source, one drawing at every size.** `assets/icon.svg` is the source,
  and `scripts/make-icon.sh` rasterizes every iconset entry from it. Do not
  replace it with a hand-pixeled 16 px variant: the small icon is the same
  drawing, not a different one.
- **Letterforms are paths, never `<text>`.** A `<text>` element makes the icon
  depend on fonts installed wherever it is rendered; rasterizing on a machine
  without that face would produce a different mark.
- **Palette only.** The tile is `background`, its edge is `border`, and the mark
  is `accent`. The grid lines behind the letters are the theme's slate, not a
  new colour.
- **Legible at 16 px.** The mark is chunky enough to read as "Br" in a Finder
  list. A change that only works at 512 px is not finished.
- **macOS geometry.** A 1024 canvas with an 824 px rounded tile centred in it is
  Apple's icon grid. The transparent margin is what keeps the icon the same
  weight in the Dock as the apps beside it.

## Type scale

Three sizes are enough for chrome and data: a small size for metadata, a base
size for cells and labels, and one larger size for a file name or heading.
Resist adding a fourth. The Markdown view is the exception, because a heading
level there is content rather than chrome; its six sizes are the document's
hierarchy, not a new scale for the app.

## Layout

- A tab strip: one tab per open file, named after the file, with its close
  affordance on the tab itself and "new" and "open" actions at the far right. The visible
  tab is distinguished by background, not by an underline or a heavier border.
  Tabs shrink and truncate rather than scrolling; a tab bar that scrolls is a
  later problem.
- A native menu bar: **Bromine** (Services, Quit) and **File** (New…, Open…,
  Save, Close Tab). The key equivalent shown beside an item comes from the app's
  keymap, so the menu names the key the app actually listens for. There is
  deliberately no Edit menu yet: Copy and Cut are bound only inside the text
  editors' `TextEditor` context, and a menu item needs a global action. Save is
  global because every editable tab implements the same `save` entry point.
- Quit is guarded the way Close Tab is. With unsaved edits the first Cmd+Q
  explains itself in the error strip and the second quits; one keystroke must
  not be able to throw work away. `Workspace::request_quit` owns that rule so
  the menu item, the key equivalent, and any future dock menu share it.
- A new-file strip, under the tab strip, only while it is asking. It offers the
  four formats and underlines the letter that picks each one. It is a strip and
  not a dialog for the same reason errors are: nothing covers the document, and
  clicking back into the document is an answer too.
- A new document is untitled until it is saved. The tab carries a working name
  such as `Untitled.csv`, the status strip says "not saved yet" rather than
  "saved", and the first Cmd+S asks where to put it. Saving never changes which
  view a tab uses, so text saved as `.json` stays editable.
- Saving never replaces a file the user was not asked about. The system panel asks
  only about the name as typed, so when Bromine adds an extension and that file
  exists, it refuses and says so.
- A search bar, kept minimal: one field and a match count.
- A find bar under it, only while it is open. The search bar answers "which rows"
  and hides the rest; the find bar answers "which cell" and hides nothing. It
  searches and replaces only in the rows the filter shows, so a replacement never
  touches something the user cannot see.
- The grid, which takes all remaining space and scrolls in both directions. Its
  header row scrolls sideways with the rows and stays put vertically.
- One axis per gesture. A trackpad reports both axes in the same event, and a
  grid that moved on both feels drunk; a gesture keeps the axis it started on
  until the fingers lift. A mouse wheel picks per event, because it has no
  gesture to keep.
- Thin scrollbars along the right and bottom edges, drawn only when that axis
  actually overflows. They are indicators of position and proportion, not
  controls: a bar you can drag is a later increment.
- A status strip along the bottom carrying the row and column counts, the row
  and column edit buttons, the saved state, any repair warning, and, for a view
  that cannot write, a read only notice. While a cell is open it also names that
  cell, the way a spreadsheet's name box does. The file name lives in the tab, so
  it is not repeated here, and the status strip sits below the grid so the eye
  finds nothing between the tabs and the data.
- Row numbers down the left edge and column letters along the top, in the
  convention every spreadsheet shares: numbers count from one and do not scroll
  sideways, letters read `A` to `Z` then `AA`. A reader who has used Excel or
  Numbers should not have to learn where row 12,000 is. The letters mark a
  column where the names below them sort by one, so the two affordances stay
  distinct.
- An error strip, under the tab strip, only when opening a file failed. It is
  dismissable and never covers the grid.
- Column widths are measured from the content a column holds: the widest value
  in it, or its header if that is wider. Widths are computed when a file opens
  and after an edit, never per frame, and clamped to 56–420 px so a single pathological
  value cannot crowd out every other column. A table wider than the window
  scrolls sideways rather than squeezing columns below their measured width.
- Dragging a header's right edge overrides the measured width until a double
  click on the edge fits it again. A dragged width belongs to the column, so it
  follows the column when others are added, removed, or moved around it.

## Marking, copying, and editing

- A mark is a block of cells, a run of rows, or a run of columns. Clicking a cell
  marks it, clicking a row number marks that row, clicking a letter marks that
  column, and the arrow keys move the mark one cell at a time. Dragging, a Shift
  click, or Shift with an arrow key stretches the mark from where it began. There
  is exactly one mark, never several apart from each other, and the status strip
  gives its size once it is more than one cell.
- The marked cells are washed with `selection`. The one cell the mark began
  at gets `selection_strong`, and the letter above it and the number beside
  it turn `accent`, so a mark inside a wide row still says where it started.
- Cmd+C copies the mark as text: a cell as its value, a row as tab-separated
  values, a column as one value per line. Tab and newline are the shapes a
  spreadsheet and a text editor paste back into place. With a cell open it copies
  the selected part of that value instead, because a caret's selection outranks
  the mark.
- With a mark and no cell open, the keyboard acts on the whole mark: cut, paste,
  clear, fill, and adding, removing, duplicating, and moving rows and columns.
  Each is one undo step. Letters and digits still filter, so Backspace has two
  jobs: it empties the mark, and edits the filter when there is none. Typing a
  filter drops the mark, so the two never compete. Paste follows the same rule,
  for one value: a block with nowhere to go is refused, because as a filter it
  would only hide every row. A caret in the search bar shows when both belong to
  the filter, and clicking the bar drops the mark.
- A paste repeats only when the mark is a whole number of blocks tall or wide.
  Past the last row or column it adds what it needs instead of dropping values.
- Rows move only in file order. In a sorted or filtered view the row next door on
  screen is not the row next door in the file, so the grid says so and refuses.
- One click on a column name sorts by it and a double click renames it, putting
  back the sort the first click changed. The name is a draft until it is
  committed, by the same gestures that commit a cell.
- Sorting or filtering drops the mark, because a position stops naming the same
  row the moment the order or the filter changes.
- A cell is edited in place. Double-clicking it, or marking it and pressing
  Enter, opens the value under a caret; Escape puts the value back exactly as it
  was. Enter commits and steps one row down, Tab commits and steps one column
  right, both because that is what every spreadsheet does and a grid that breaks
  those keys costs the reader a habit. Clicking anywhere else commits too, and so
  does sorting, filtering, saving, or a structural edit: no gesture may silently
  throw away a half-typed value.
- One exception to the mark's usual silence: while a cell is open the status
  strip names it (`D7`), because the value under the caret says nothing about
  where in the file it lives. The name is the same row and column the header and
  gutter light up.
- A cell holds one line while it is open. A paste or composition that contains a
  line break or a tab is refused whole and explained in the strip, rather than being flattened
  into something the file never contained.
- Undo covers the grid, not just its cells. Typing, adding a row, and removing a
  column share one history, because "undo" means the last thing that happened,
  not the last thing that happened in the current category. Typing and runs of
  backspace coalesce; moving the caret, switching cells, and committing start a
  new step. Cancelling an edit leaves no step behind.
- A new row lands below the marked row in the file, whatever the sort, or at the end of the file when nothing
  is marked. A new column lands to the right of the marked column, or at the
  right edge. Every edit is resolved against the table through the view, so a
  row removed from a filtered view removes the row the user is looking at.
- Edit then save; never save as you type. Cmd+S writes the file back and the
  status strip says "unsaved changes" until it does.
- A file that was decoded lossily is never written back: the replacement
  characters would overwrite bytes the viewer could not read, so the grid
  refuses and says why. Repairs applied at load (padded rows, unnamed columns)
  do not block a save, because they are visible in the status strip and what gets
  written is the rectangle the user is looking at.

## The JSON view

- **A line view, not a tree.** A tree hides most of the file behind folds and
  makes the thing a developer usually wants, the line a parser complained about,
  hard to reach. One line per formatted line with numbers down the side is
  duller and more useful. A collapsible tree is a later view, not a better
  first one.
- **Format and minify are both offered** because they answer different
  questions: indented is for reading, one line is for confirming the shape of a
  record. The buttons sit in a strip above the text and the active one is the
  accented one, the same way the sorted column header is.
- **Formatting never reorders keys.** What is written is the document that was
  opened, with different whitespace.
- **A very large document is not put on one line.** Minifying shapes the whole
  document as one run of text, and a run of millions of characters freezes the
  window before anything is drawn. Past 400 KB the view stays formatted and says
  why in the status strip. An instant refusal is better than a stall, and the
  reader can still see every byte.
- **Line numbers, not scrollbar math.** The gutter is the same construction as
  the grid's row numbers: it follows the text vertically and never sideways, so
  a line number always describes the line beside it.
- **Read only, and it says so.** There is no edit path for JSON yet, so the
  status strip says "read only" rather than leaving the reader to discover it.
  When editing arrives it goes through the same edit-then-save model as the
  grid, not through a save-on-type field.

## The text view

Plain text is shown, not interpreted. One monospace size, line numbers down
the side, tabs expanded to four spaces, and no wrapping: a log line that runs
past the window scrolls sideways rather than folding into an unreadable block.
The caret is a steady accent bar rather than a blinking one, because a blinking
caret in a read-mostly window is movement that does not mean anything.

The status strip carries line and column, the line count, the saved state, and
the reason a save was refused. A file decoded lossily can be read but never
written back.

## The Markdown view

Markdown is a writing surface, and it should feel like Bear rather than like a
word processor with a toolbar. What it shows is what GitHub shows: a README
should look the same here as on its repository page.

- **GitHub is the specification.** Sizes, margins, line breaks, table widths,
  and which HTML survives are GitHub's, found by measuring its pages rather than
  chosen by eye. When something looks off, compare it with GitHub before
  adjusting it; `scripts/markdown-parity.py` does that for the structure. Colours
  are the exception, and stay this app's own.
- **One column, 830 px of text, centred.** That is the width of a README on a
  repository page, so lines and rows of badges break where their author saw them
  break.
- **The source is the truth.** Every edit reparses the document, so row N stays
  line N and a click can always be turned back into a byte offset.
- **The page you write is the page you read.** A block keeps its format while the
  caret is in it: a heading is large from the moment `# ` is typed, and a bullet
  is a bullet. Only the markers of the words the caret is in come back, faint, so
  they can be edited. That is the Bear arrangement, and it keeps the page quiet
  without hiding how the file is written.
- **Bear is the specification for the keys.** Return goes on with a list and ends
  it on an empty item, Backspace takes a marker before it takes a line, and the
  format shortcuts are Bear's own. When a key feels wrong, try it there first.
- **One accent colour.** Links, active controls, and the caret share `accent`.
  Inline code gets `code_surface`, a blockquote gets `quote_bar`, and nothing
  gets a border it does not need.
- **Lists are a gutter, not punctuation.** Bullets, numbers, and checkboxes sit
  in a narrow gutter so the text itself starts at the same place on every item.
  Clicking a checkbox rewrites `[ ]` or `[x]` in the source.
- **A table is a grid, and the pipes are never shown.** It looks the same while
  it is edited. Alignment is a control in the status strip, not a row of dashes.
  Cell edits are clamped to the cell's own source range, so typing cannot eat a
  pipe.
- **Images are part of the line.** Badges sit side by side and wrap like words,
  `align="right"` makes text flow around a picture, and GIFs play. A local path
  resolves relative to the Markdown file; `http` and `https` go through the
  app's image loader. An image that cannot be shown leaves its alt text in a
  bordered box, because a blank hole says less than an explanation.
- **HTML is content, not chrome.** Markdown and the HTML inside it are read into
  one tree, as a browser would, so a `<div align="center">` centres the Markdown
  within it and a `<details>` opens and closes. It is GitHub's sanitized subset
  and not a browser: a `<script>` is shown as text and never run, and a link
  with an unsafe scheme loses its target.
- **Editing one line does not move the others.** Neither does putting the caret
  in it: a code block's fences appear in its own padding, and a rule's dashes on
  the rule. HTML and paragraphs with images are the exception, and show their
  source while the caret is in them.
- **A very large file is read only.** Past 2 MB or 20,000 rows the view falls
  back to monospace lines and says why. An instant, honest refusal is better
  than a window that freezes while it shapes the file.

The table controls are the one piece of chrome that appears on demand. They are
in the status strip while the caret is in a table, where they cannot push the
page down or cover it.
