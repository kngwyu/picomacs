# picomacs

Tiny, simple, TUI text editor made for editing prompts.

## Why another code editor?

Because I wanted one for editing prompts in [pi](https://pi.dev/).

I'm an Emacs user, but I don't want to launch Emacs everytime because it has many lisp files to load. I also don't want to use Emacs daemon mode because it does not simply fit my workflow. So, I want something as lightweight as [nano](https://www.nano-editor.org/) editor, but follows Emacs key binds.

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
