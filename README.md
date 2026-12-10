# picomacs

Tiny, simple, TUI text editor made for editing prompts.

## Why another code editor?

Because I wanted one for editing prompts in [pi](https://pi.dev/).

[Emacs](https://www.gnu.org/software/emacs/) is a great text editor and I'm using it every day. However, I don't want to launch Emacs for editing pi's prompt (I mean, it launches `$EDITOR` by Ctrl+G if you don't know it) because it takes time. It has many lisp files to load. I also don't want to use Emacs daemon mode because it does not simply fit my workflow. So, I want something as lightweight as [nano](https://www.nano-editor.org/) editor, but knows more Emacs-like key binds.

## Usage

```
picomacs
```
or
```
picomacs <filename>
```

Note that file browsing (by Ctrl+F) is not supported.

## Change Key Binds and Themes

Run
```
picomacs --config > ~/.config/picomacs/config.json
```

and edit it.

You can check available themes in [two-face](https://docs.rs/two-face/latest/two_face/#themes) library.

## License

Apache 2.0
