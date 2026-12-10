# Changelog

## 0.1.0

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
- JSON keybinding configuration at `$XDG_CONFIG_HOME/picomacs/config.json`
  (defaults merged with the user file), including multi-key sequences such as
  `C-x C-s`.
- Motion: `C-f` `C-b` `C-n` `C-p` `C-a` `C-e` `M-f` `M-b` `C-v` `M-v` plus
  arrow/Home/End/PageUp/PageDown keys.
- Editing: `C-d`, `DEL`/`C-h`, `C-k`, `C-o`, `C-w`, `M-w`, `C-y`, mark with
  `C-Space` and `C-x C-x`, single-step undo via `C-_` or `C-x u`.
- Incremental forward/backward search with `C-s`/`C-r`; `C-g` cancels.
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
- Status bar shows file name, modified flag, messages, search prompt, and
  line:column.
- Licensed under the Apache License, Version 2.0 (see `LICENSE`).
