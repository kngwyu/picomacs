# Changelog

## 0.2.0

Initial version.

- Modeless TUI editor: type to insert, Emacs-style default keybindings.
- Text buffer backed by a rope; Unicode- and CRLF-safe loading.
- Soft line wrapping (toggle with `wrap` in the config), with cursor movement
  across wrapped rows.
- Syntax highlighting via syntect with the pure-Rust `fancy-regex` backend;
  syntax definitions come from `two-face` (bat's set, 221 languages), so
  formats missing from syntect's defaults such as TOML, TypeScript/TSX,
  Dockerfile, Nix, CMake, and Zig all highlight. Language detection uses the
  file extension, then the file name (`Dockerfile`, `Makefile`), with a
  plain-text fallback.
- `theme` config key selects the highlighting theme from `two_face`'s set of
  32 (base16 variants, Catppuccin, Dracula, GitHub, gruvbox, Nord, OneHalf,
  Monokai, Solarized, zenburn, …); `picomacs --themes` lists them. Unknown
  names fall back to `base16-ocean.dark`. The terminal background is not
  painted, so pick a theme that matches your light/dark background.
- Meta keys: `ESC` + key acts as `M-` (`meta_esc`, on by default), and
  Super/Command can act as Meta with `meta_super`, which turns on the kitty
  keyboard protocol so terminals report it. `picomacs --keys` shows how the
  terminal reports each key, including combined `ESC`+key.
- Option works as Meta even in a terminal that has Option-as-Meta off:
  `meta_option` (on by default) maps the characters the macOS US layout
  produces for Option+letter back to the letter, so `Option+s` (`ß`) runs
  `M-s` instead of inserting `ß`. The symbols themselves cannot be typed
  while this is on; set `meta_option` to false to type them.
- JSON keybinding configuration at `$XDG_CONFIG_HOME/picomacs/config.json`
  (defaults merged with the user file), including multi-key sequences such as
  `C-x C-s`.
- Motion: `C-f` `C-b` `C-n` `C-p` `C-a` `C-e` `M-f` `M-b` `C-v` `M-v` plus
  arrow/Home/End/PageUp/PageDown keys.
- Editing: `C-d`, `DEL`/`C-h`, `C-k`, `C-o`, `C-w`, `M-w`, `C-y`, mark with
  `C-Space` and `C-x C-x`, single-step undo via `C-_` or `C-x u`.
- `M-y` (`consult-yank-pop`) opens the kill-ring history in a popup above the
  modeline, ordered from most recent at the top to least recent at the bottom,
  with a `Yank: <query>` prompt in the message line. Typing filters the list,
  `C-n`/`C-p` or arrows move with wrap-around and preview the selection,
  `RET` accepts, and `C-g`/`ESC` cancels. Right after `C-y` it replaces the
  yanked text (and restores it on cancel); standalone it previews from point.
- The active region is drawn on its own background (dark blue, light text), so
  a `C-Space` selection is visible instead of looking like ordinary text; a
  search match inside the region still uses the search colour.
- `C-s`/`C-r` are incremental search: they move point match by match, with no
  list.
- Both search kinds highlight every match in the buffer: the one under the
  cursor brightly, the rest dimmer (Emacs `isearch` / `lazy-highlight`). The
  line-search rows highlight all matches on the listed lines.
- Line search (`M-s l` or `M-s o`, command `search-lines`) lists every matching
  line in a popup above the status bar while the cursor previews the selection.
  `C-n`/`C-p` (or `C-s`/`C-r`) cycle with wrap-around, `RET` accepts, `C-g`
  cancels. Matching is substring with smart case; rows keep their syntax
  colours and the match is highlighted.
- The message line now sits under a dim `─` rule and is drawn in the
  terminal's inverted colours, which reads much better than the fixed dark
  grey background it had.
- File handling: open one file from the command line, `C-x C-s` saves,
  `C-x C-c` quits. Saving into a directory that does not exist yet asks
  `Create <dir>? (y or n)` instead of failing.
- Starting without a file and pressing `C-x C-s` asks `Save file:` for a name;
  a leading `~` expands to `$HOME`. `ESC`/`C-g` cancels.
- `picomacs --config` prints the effective configuration as JSON and exits, so
  `picomacs --config > ~/.config/picomacs/config.json` gives an editable file.
  `--help` / `-h` and `--version` / `-V` were added; unknown options exit with
  status 2. Redirecting that output onto the config file itself (which the shell
  truncates first) no longer produces a parse warning.
- A doom-modeline-like modeline at the bottom of the screen: ` file.rs * 3:1
  40%` on the left (name, modified `*`, row:col, percentage of the buffer) and
  the detected highlight mode (`Rust`, `Python`, `Plain Text`, …) flush right.
  Messages and prompts moved to their own line under it, so a long message no
  longer hides the position. The `─` rule above the message line is gone.
- The modeline now shows an mlscroll-style scrollbar between the position and
  the percentage, e.g. ` file.rs 3:1 <12-cell bar> 40%`, sized by the visible
  rows relative to the buffer and visual only (no mouse click/drag). The
  modeline and scrollbar are coloured from the active syntax theme:
  `line_highlight` background with `foreground` text, and `background` /
  `accent` for the scrollbar track and thumb (the thumb falls back to
  `caret`, then the theme's keyword colour, when `accent` is omitted).
- `C-g` and a successful `M-w` deactivate the mark, as in Emacs, so the region
  stops being highlighted (`C-w` already dropped it); point stays where it is.
- Licensed under the Apache License, Version 2.0 (see `LICENSE`).
- A tab in the buffer is drawn as a dimmed `»` in a single cell instead of a
  blank one, so indentation written with tabs (usually by another tool) is not
  mistaken for a formatting error; the layout and cursor columns stay
  char-for-char, since a tab still occupies one cell. Turn it off with
  `"show_tabs": false` to get the old blank cell. The line-search popup uses
  the same marker.
- Unicode and Japanese text now lay out by terminal display width instead of
  treating every char as one cell: wide characters and joined graphemes are
  measured as whole clusters, wrapping moves a wide grapheme to the next row
  rather than splitting it, horizontal scrolling stays on grapheme
  boundaries, and cursor placement, vertical movement goals, search/region
  highlighting, line-search popup clipping, modeline alignment, and the
  `Save file:` prompt cursor all match what is rendered. Logical editing
  positions remain char offsets, so existing line/column semantics are
  unchanged.
- Prebuilt Linux binaries (x86_64 and aarch64, statically linked against
  musl) are attached to GitHub releases when a `v*` tag is pushed.
