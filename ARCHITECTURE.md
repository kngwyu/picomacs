# Architecture

picomacs is a small, modeless TUI editor for editing prompts. One buffer per
process, one window, no plugins. This document describes the current
structure and data flow.

## Module map

| File | Responsibility |
|---|---|
| `src/main.rs` | Entry point: parse the command line (`[FILE]`, `--config`, `--help`, `--version`), load config, run the terminal event loop, translate key events into commands. |
| `src/editor.rs` | All mutable editor state (`Editor`): buffer, cursor, mark, scroll, viewport size, mode, kill ring, undo snapshot, search/yank-history state. Editing and motion operations live here. |
| `src/buffer.rs` | `Buffer`: `ropey::Rope` plus edit primitives (insert, delete, line/char lookup, load/save). Columns are counted in `char`s, not bytes. |
| `src/display.rs` | Shared grapheme-aware terminal layout: Unicode cluster display widths, logical char column ↔ display cell conversion, grapheme-safe slicing/truncation, and soft-wrap row ranges. |
| `src/cursor.rs` | Logical `Cursor { line, col }` (char offsets), movement (char, word, line), and the logical ↔ visual mapping used for soft wrapping, with visual columns in terminal display cells. |
| `src/command.rs` | `Command` enum, name → command mapping for config files, and `execute()` dispatch into `Editor`. |
| `src/config.rs` | `Config` struct (`keybindings`, `wrap`, `tab_width`, `show_tabs`), config path resolution, JSON merge over built-in defaults. |
| `src/keymap.rs` | Key notation parser (`C-x`, `M-f`, `C-Space`, `DEL`, sequences), crossterm event → `Key`, and pending-sequence resolution. |
| `src/syntax.rs` | `Highlighter`: syntect setup (fancy-regex backend, two-face syntax and theme sets), file → syntax (whose name the modeline shows), theme lookup, modeline colours from the theme, per-line styled spans with a version-keyed cache. |
| `src/ui.rs` | ratatui rendering: soft-wrapped text area, cursor placement, modeline, message line. |
| `config/default.json` | Documented copy of the built-in default keybindings. |

## Data flow

```
terminal key event
      │
      ▼
keymap::from_event            KeyEvent → Key (Ctrl/Alt/named keys)
      │
      ▼
main::handle_key              C-g cancel check, search-mode routing
      │
      ▼
keymap::resolve(pending)      Prefix → wait; Matched(name) → command;
      │                       None → self-insert printable chars
      ▼
Command::from_name + execute
      │
      ▼
Editor methods                motion / edit / search / save
      │
      ▼
Buffer (ropey)                actual text mutation, version += 1
      │
      ▼
ui::draw                      highlights (if version changed), lays out
                              wrapped rows, candidate popup, modeline,
                              cursor + message line
```

Rendering happens once per loop iteration, i.e. after each input event; there
is no timer.

The bottom of the screen is a modeline followed by a message line, both one
row and both outside the text area, so `Editor::height` — and therefore
paging — accounts for them.

The modeline uses colours from the active syntax theme: `line_highlight` as
the background and `foreground` for its text. It reads like a stripped-down
doom-modeline:

```
 file.rs * 1344:15 [scrollbar] 72%            Rust
```

left to right: the file name (`[No Name]` for an unnamed buffer) with `*` when
modified, `row:col` (1-based), a 12-cell mlscroll-style scrollbar, and the
percentage of the buffer above point (`0%` on the first line, `100%` on the
last, line-based like Emacs' `%p`). The scrollbar is purely visual (no mouse
handling): like mlscroll's terminal UI it uses background bands rather than
glyph cells, with a thumb sized by the visible visual rows relative to the
whole buffer and track split between rows above and below the window. The
scrollbar track uses the theme's `background` colour and its thumb uses the
theme's `accent` colour (falling back to `caret`, then the theme's keyword
colour; `line_highlight` falls back to `background` when omitted).
The detected syntax name (`Rust`, `Python`, `Plain Text`, …) is flush right;
alignment, padding and truncation use terminal display widths so Japanese
file names line up correctly. On a terminal too narrow for both, the left part
is shortened with `…` on a grapheme boundary first, so the mode name stays
visible.

Below it the message line carries the active prompt, the last message, or the
keys of a pending prefix, in the terminal's normal colours so it does not read
as part of the modeline. When a prompt asks for typed input (`Save file:`) the
terminal cursor blinks in it; otherwise the cursor stays in the text area.

## Modes

The editor is modeless: every printable key that is not bound inserts itself.
Transient modes exist:

- **Search**: two shapes share one mode, selected by `SearchKind`.
  - *Incremental* (`C-s` / `C-r`) is Emacs i-search: typing moves point to the
    first match at or after the origin, and `C-s`/`C-r` step through every
    occurrence. No list is shown.
  - *Lines* (`M-s l`, `M-s o`, command `search-lines`) is consult-line: every
    matching line is listed in a popup above the modeline while the cursor
    previews the selection; `C-n`/`C-p` (or `DOWN`/`UP`, or `C-s`/`C-r`) walk
    the list, wrapping around.

  In both, printable keys extend the query, `RET` accepts and stays at the
  match, `C-g` cancels and restores the original point.
- **Confirm**: a yes/no question shown in the message line. `y` accepts, `n`,
  `ESC`, or `C-g` declines. All other keys are ignored so they cannot leak
  into the buffer. It is currently used only when saving would need to create
  missing parent directories.
- **AskFilename**: the `Save file:` prompt shown when an unnamed buffer is
  saved. Printable keys and `BACKSPACE` edit the name, `RET` accepts, `ESC` or
  `C-g` cancels. Accepting binds the path to the buffer, updates the
  highlighter (so the new extension drives syntax highlighting), and then runs
  the normal save, which may chain into the **Confirm** question above. The
  terminal cursor is drawn inside the prompt text rather than in the buffer.
- **YankHistory** (`M-y`, command `consult-yank-pop`): a consult-yank-pop style
  picker over the kill ring. Entries are listed in a popup above the modeline
  from top (most recent) to bottom (least recent), with a `Yank: <query>`
  prompt and `[i/n]` counter in the message line. Printable keys filter with
  smart case, `C-n`/`C-p` (or arrows) move with wrap-around and preview the
  selection, `RET` keeps it, and `C-g`/`ESC` restores the previous state.
  Invoked right after `C-y` it replaces that just-yanked text (restoring it on
  cancel); invoked standalone it previews the top entry and undoes the whole
  insert on cancel. Newlines are shown as `↵` so every entry fits one row.

`C-g` is hard-wired to cancel so it also aborts a pending prefix such as
`C-x` or an open question. On its own — no pending sequence and no mode — it
additionally deactivates the mark (`Quit`), mirroring Emacs' `keyboard-quit`;
cancelling a prefix or a mode leaves the mark alone. Other bindings come from
the keymap.

## Meta keys

Terminals have no portable Meta modifier, so three spellings are accepted as
`M-` and all reach the same bindings:

- `Alt` (``-prefixed keys, or the kitty protocol's `Alt` bit) — always on.
- `Meta`, reported by the kitty keyboard protocol — always on.
- A lone `ESC` followed by a key (`meta_esc`, default on). `main` reads the
  `ESC`, polls for [`ESC_META_TIMEOUT`] (60 ms) and folds `ESC x` into `M-x`;
  without a following key it stays `ESC`, which is what search accepts with.
- `Super` (Command on macOS) when `meta_super` is set. That flag also pushes
  `KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES` on startup and pops it
  on exit, because crossterm only reports `SUPER`/`META` once the terminal has
  been asked for the kitty keyboard protocol; terminals without support ignore
  the request.
- The composed character the macOS US layout produces for `Option+letter`
  (`meta_option`, default on). A terminal with Option-as-Meta off sends no
  modifier at all: `Option+s` arrives as `ß`. `keymap::option_letter` maps the
  26 letters back, so `M-s` works without any terminal configuration. The
  trade-off is that those symbols (`ß`, `ƒ`, `©`, `µ`, `π`, …) can then not be
  typed; `meta_option = false` restores them. Uppercase results and the dead
  keys (`Option+e`, `i`, `n`, `u`, which macOS composes with the next key)
  are deliberately not mapped, and neither is Option+backtick, whose result
  is an ordinary backtick.

With `meta_super` off, events carrying `Super` or `Hyper` are dropped instead
of being treated as text, so `Cmd+s` can never insert an `s`.

`picomacs --keys` prints every press as `raw modifiers → picomacs notation`,
including the `ESC` + key combination, which is how a user finds out what a
remapped key (for example the right Command key) actually sends.

## Cursor and wrapping

- Two coordinate systems are kept deliberately separate:
  - **Logical columns** are Unicode scalar-value (`char`) offsets: `Buffer`
    indices and `line_len`, `Cursor { line, col }`, search `Hit.col` and match
    lengths, regions, and the modeline's logical `row:col` all use these. They
    never change into grapheme-cluster units, so editing, backspace, and
    motion commands keep their existing char-level semantics.
  - **Display cells** are terminal cells used only for visual layout: cursor
    screen coordinates, wrapping, horizontal scrolling, truncation, the
    line-search popup window, and right-aligning the modeline. Wide Japanese
    characters and emoji occupy two cells; combining marks occupy none.
- `src/display.rs` is the single layout path. Text is segmented into grapheme
  clusters with `unicode-segmentation`, and each cluster's width is measured
  as a whole with `unicode-width` (so combining marks, variation selectors,
  and joined emoji stay together). It converts logical char columns to
  display cells and back, slices/truncates on grapheme boundaries, and computes
  wrapped logical-char ranges for each visual row.
- With wrapping enabled, a logical line is split into rows no wider than
  `width` cells. A wide grapheme that does not fit the remaining cells of a
  row moves whole to the next row. An exactly full last row is followed by a
  trailing empty row so a cursor at EOL has a place to sit. `Cursor::visual()`
  maps a logical cursor to an absolute visual `(row, cell)`;
  `Cursor::from_visual()` is its inverse. `C-n`/`C-p` go through this mapping,
  so they traverse soft-wrapped rows and skip correctly across short lines.
  The remembered goal column is a display cell; if a target falls inside a
  wide grapheme it resolves to a valid grapheme boundary instead of splitting
  it.
- `Editor::wrap_width()` returns the terminal width when `wrap` is true and
  `0` otherwise. Width `0` means one visual row per logical line; long lines
  are then horizontally scrolled in display cells to keep the cursor visible,
  with the offset snapped to a grapheme boundary and shared by both text
  slicing and cursor placement.
- Tabs are treated as one cell by `display.rs` and rendered as one cell, so a
  tab never widens to the next tab stop. `show_tabs` (on by default) draws it
  as a dimmed `»` instead of a blank, so indentation made with tabs is
  visible; with it off the tab is a plain space. picomacs itself inserts
  `tab_width` spaces, so tabs only arrive from files written by other tools.
  The line-search popup uses the same marker and windows long lines in display
  cells with `…` markers, keeping wide graphemes whole.

## Highlighting

Syntax definitions come from `two-face` (`syntax::extra_newlines()`), which is
bat's syntax set: `syntect`'s defaults plus the definitions it lacks, such as
TOML, TypeScript/TSX, Dockerfile, Nix, or CMake — 221 definitions in total.
The `syntect-fancy` feature keeps the pure-Rust `fancy-regex` engine (no C
oniguruma); the few oniguruma-only grammars are simply absent.

Colours come from `two_face`'s theme set (32 themes: base16 variants, Catppuccin,
Dracula, GitHub, gruvbox, Nord, OneHalf, Monokai, Solarized, zenburn, …),
selected with the `theme` config key; `picomacs --themes` lists the names.
Lookup ignores case, and an unknown name falls back to
`base16-ocean.dark` with a message-line warning at startup. Only the foreground
colours are applied — the background stays whatever the terminal provides — so
a theme should roughly match the terminal's light/dark background.

The syntax is chosen by trying lookup tokens in order: the file extension,
then the whole file name, each lowercased and in its original case. The file
name matters for definitions that are named after their file (`Dockerfile`,
`Makefile`, `.gitignore`). Unknown names and unnamed buffers fall back to plain
text.

Because syntect parsing is stateful across lines, the highlighter re-runs over
the whole buffer whenever `Buffer::version()` changes and caches the styled
spans per line. Prompt-sized files make this cheap, and it avoids stale-state
bugs. If highlighting fails for a line, the UI falls back to unstyled text.

## Editing semantics

- **Undo** is single-step: before every mutation the previous text and cursor
  are stored, replacing any earlier snapshot. `C-_` / `C-x u` restores it
  once.
- **Kill ring** is a `Vec<String>`; `C-k`, `C-w` push, `C-y` yanks the most
  recent entry, and `M-y` (`consult-yank-pop`) opens the history picker
  described under transient modes. No appending of consecutive kills.
- **Region** uses `mark` (`C-Space`) and point. `C-w` kills, `M-w` copies;
  `C-x C-x` swaps point and mark. `Editor::region_range()` exposes the
  char-index range, which `ui` clips per line and paints with its own
  background (ANSI 24 with a fixed light foreground, ANSI 231), so the
  selection is visible whatever the syntax colours or terminal background are.
  A search match inside the region wins over the region's background, and the
  newline that ends a selected line is not painted. Like Emacs, the mark is
  deactivated afterwards: `C-w` and `M-w` clear it (only a non-empty region
  counts, so a failed copy keeps it), and a bare `C-g` does too; point does not
  move. `C-x C-x` needs an active mark, so it reports `No mark set` after one.
- **Search** is plain substring matching over logical lines — no regex — with
  Emacs' smart case: an all-lowercase query ignores case, any uppercase
  character makes it case-sensitive.

  Every keystroke recomputes `Search::matches`, *all* non-overlapping
  occurrences in the buffer, which drives the highlighting. `Editor::find`
  walks them for i-search; a line search instead works on
  `Editor::line_candidates()` — the index of the first match on each line — so
  the list shows one row per line while the cursor still lands on a real
  match. It starts at the first candidate at or after the origin (wrapping to
  the top when the query only matches earlier), and `C-n`/`C-p` move the
  selection. A failing i-search leaves point where it was, like Emacs.

  While searching, `ui::search_marks` paints every match in the text area and
  in the candidate rows: the one under the cursor gets a bright yellow
  background (ANSI 11, bold), the others a duller one (ANSI 3) — Emacs'
  `isearch` versus `lazy-highlight` distinction, using palette indices so it
  follows the terminal theme. `Editor::current_match` is `None` when point is
  not on a match, which happens as soon as a typed prefix stops matching.

  The line search's message line shows `[i/n]`, or `[no match]` when nothing
  matches — search feedback lives there rather than in `Editor::message`, which
  the popup's rows would otherwise compete with.

  The candidate list is computed on every keystroke; prompt-sized buffers make
  that free. Rows show the line number, the highlighter's colours, the match in
  yellow bold, and the selection on a highlighted background; long lines are
  windowed around the match by display width with `…` marking each clipped
  side, never splitting wide graphemes, and the list scrolls to keep the
  selection visible (at most 10 rows).
- Files are loaded as UTF-8 with CRLF normalized to LF and saved as LF. A
  non-existent path opens an empty buffer bound to that path.
- `C-x C-s` saves. An unnamed buffer (started without a file argument) asks
  for a name first; a leading `~` in the typed name expands to `$HOME`. There
  is no separate "save as" command for named buffers. `C-x C-c` quits
  immediately, without asking about unsaved changes.
- If the saved file's parent directory does not exist (for example
  `picomacs new/dir/file.txt`), the save asks `Create new/dir? (y or n)` in
  the message line. `y` runs `create_dir_all` and then writes; anything else
  leaves the buffer untouched and modified. An existing parent directory
  never prompts.

## Configuration

Defaults are embedded in `src/config.rs` and mirrored in
`config/default.json`. On startup picomacs reads
`$XDG_CONFIG_HOME/picomacs/config.json` or, if unset,
`~/.config/picomacs/config.json`. If the file exists, its `keybindings` are
merged over the defaults, and `wrap` / `tab_width` / `show_tabs` / `theme`
override their defaults.
Unknown JSON keys are ignored; a malformed file is reported on stderr and the
defaults are used. An empty (or whitespace-only) file counts as absent and is
ignored silently, because `picomacs --config > <that file>` truncates it before
picomacs starts.

A binding's key side is the notation described in `keymap.rs`; its value must
be one of the command names listed in `Command::from_name`, or `""` to remove
a default binding. The longest
matching sequence wins, but any sequence that is a prefix of a longer binding
waits for more input (Emacs-style `C-x` prefixes).

`picomacs --config` prints the *effective* configuration — defaults merged with
the user file — as pretty JSON on stdout and exits without touching the
terminal, so `picomacs --config > ~/.config/picomacs/config.json` produces an
editable file. `Config::to_json` starts from the shipped `config/default.json`
(keeping its `_comment` block) and overwrites `wrap`, `tab_width`, `show_tabs`,
and the whole `keybindings` map, sorted for a stable diff. Because the output is a complete
config, writing it back is a no-op round trip.

## Non-goals

No mouse, tabs/panes, multiple buffers, LSP, plugins, syntax theme selection,
regex search, or multi-level undo. The editor targets short prompt files.
