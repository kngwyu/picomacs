# picomacs

[![CI](https://github.com/kngwyu/picomacs/actions/workflows/ci.yml/badge.svg)](https://github.com/kngwyu/picomacs/actions/workflows/ci.yml)

Tiny, simple, TUI text editor made for editing prompts.

## Why another code editor?

Because I wanted one for editing prompts in [pi](https://pi.dev/).

[Emacs](https://www.gnu.org/software/emacs/) is a great text editor and I'm using it every day. However, I don't want to launch Emacs for editing pi's prompt (I mean, it launches `$EDITOR` by Ctrl+G if you don't know it) because it takes time to load many lisp files. I also don't want to use Emacs daemon mode because it does not simply fit my workflow. So, I want something as lightweight as [pico](https://en.wikipedia.org/wiki/Pico_(text_editor)) or [nano](https://www.nano-editor.org/), but knows more Emacs-like key binds.

## Usage

```
picomacs
```
or
```
picomacs <filename>
```

## Restriction

- It is designed to edit **a file**. Thus, file browsing (by C-x-F) is not supported.
- Programmable extension is not supported. It has just a json config.

## Change Key Binds and Themes

Run
```
picomacs --config > ~/.config/picomacs/config.json
```

and edit it by picomacs or any other text editor.

You can check available themes in [two-face](https://docs.rs/two-face/latest/two_face/#themes) library.

## Install

Linux binaries are on Github releases. For example you can install aarch64 binary into `~/.local/bin` by:
```
mkdir -p ~/.local/bin
curl -fsSL https://github.com/kngwyu/picomacs/releases/latest/download/picomacs-aarch64-unknown-linux-musl.tar.gz \
  | tar xzf - -C ~/.local/bin picomacs
```

On other platforms, you can build it using cargo:
```
cargo install --git https://github.com/kngwyu/picomacs.git
```

## License

Apache 2.0
