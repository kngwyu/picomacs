use crate::buffer::Buffer;
use ratatui::style::{Color, Style};
use std::path::Path;
use syntect::easy::HighlightLines;
use syntect::highlighting::{
    Color as SynColor, Highlighter as SynHighlighter, Style as SynStyle, Theme,
};
use syntect::parsing::Scope;
use syntect::parsing::{SyntaxReference, SyntaxSet};
use two_face::theme::{extra as extra_themes, LazyThemeSet};

/// Per-line syntax highlighting.
///
/// Highlighting is stateful in syntect, so the whole buffer is re-highlighted
/// whenever its version changes. Prompt-sized files make this cheap, and it
/// keeps the cache trivially consistent.
pub struct Highlighter {
    syntax_set: SyntaxSet,
    theme: Theme,
    /// Lookup candidates (extension then file name, both lowercased) used to
    /// pick a syntax definition.
    tokens: Vec<String>,
    cached_version: Option<u64>,
    lines: Vec<Vec<(Style, String)>>,
}

/// UI colours drawn from the active syntax theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeColors {
    pub foreground: Color,
    pub background: Color,
    pub line_highlight: Color,
    pub accent: Color,
}

impl Highlighter {
    /// `theme` is a name from [`theme_names`]; an unknown name falls back to
    /// [`DEFAULT_THEME`].
    pub fn new(path: Option<&Path>, theme: &str) -> Self {
        // `two-face` bundles bat's syntax set, which is syntect's default set
        // plus the common definitions it lacks (TOML, TypeScript, Dockerfile,
        // Nix, ...). The `syntect-fancy` feature keeps the pure-Rust regex
        // engine; the handful of oniguruma-only grammars are left out.
        let syntax_set = two_face::syntax::extra_newlines();
        let mut highlighter = Self {
            syntax_set,
            theme: resolve_theme(theme),
            tokens: Vec::new(),
            cached_version: None,
            lines: Vec::new(),
        };
        highlighter.set_path(path);
        highlighter
    }

    /// Point the highlighter at a new file, e.g. after `save` asked for a
    /// name. Forces a refresh so the new extension is picked up.
    pub fn set_path(&mut self, path: Option<&Path>) {
        self.tokens = lookup_tokens(path);
        self.cached_version = None;
    }

    /// Re-highlight the buffer if it changed since the last call.
    pub fn refresh(&mut self, buffer: &Buffer) {
        if self.cached_version == Some(buffer.version()) {
            return;
        }
        let syntax = pick_syntax(&self.syntax_set, &self.tokens);
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        self.lines.clear();
        for line in buffer.rope().lines() {
            let text = line.to_string();
            let mut spans = Vec::new();
            if let Ok(ranges) = highlighter.highlight_line(&text, &self.syntax_set) {
                for (style, piece) in ranges {
                    let piece = piece.strip_suffix('\n').unwrap_or(piece);
                    let piece = piece.strip_suffix('\r').unwrap_or(piece);
                    if !piece.is_empty() {
                        spans.push((to_style(style), piece.to_string()));
                    }
                }
            }
            self.lines.push(spans);
        }
        self.cached_version = Some(buffer.version());
    }

    /// Styled spans for a logical line (empty if out of range).
    pub fn line(&self, line: usize) -> &[(Style, String)] {
        self.lines.get(line).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Name of the syntax definition the buffer is highlighted with, e.g.
    /// `Rust` or `Plain Text`. Shown on the modeline as the major mode.
    pub fn syntax_name(&self) -> &str {
        &pick_syntax(&self.syntax_set, &self.tokens).name
    }

    /// Colours from the active theme for the modeline and its scrollbar.
    pub fn colors(&self) -> ThemeColors {
        let settings = &self.theme.settings;
        let background = settings.background.unwrap_or(SynColor {
            r: 0,
            g: 0,
            b: 0,
            a: 255,
        });
        let foreground = settings.foreground.unwrap_or(SynColor {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        });
        let accent = settings
            .accent
            .or(settings.caret)
            .unwrap_or_else(|| keyword_color(&self.theme));
        ThemeColors {
            foreground: to_color(foreground),
            background: to_color(background),
            line_highlight: to_color(settings.line_highlight.unwrap_or(background)),
            accent: to_color(accent),
        }
    }
}

/// Syntax definition for `tokens`: the first one whose extension or file name
/// matches, or plain text.
fn pick_syntax<'a>(syntax_set: &'a SyntaxSet, tokens: &[String]) -> &'a SyntaxReference {
    tokens
        .iter()
        .find_map(|token| syntax_set.find_syntax_by_extension(token))
        .unwrap_or_else(|| syntax_set.find_syntax_plain_text())
}

/// Theme used when the configured theme is missing or unknown.
pub const DEFAULT_THEME: &str = "base16-ocean.dark";

/// All embedded theme names, sorted; these are the values the `theme` config
/// option accepts.
pub fn theme_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = themes().theme_names().collect();
    names.sort_unstable();
    names
}

/// Whether `name` selects a theme (case-insensitively).
pub fn theme_exists(name: &str) -> bool {
    themes().get(name).is_some()
        || themes()
            .theme_names()
            .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

fn resolve_theme(name: &str) -> Theme {
    let themes = themes();
    let exact = themes.get(name);
    let found = exact.or_else(|| {
        let lowered = name.to_lowercase();
        themes
            .theme_names()
            .find(|candidate| candidate.to_lowercase() == lowered)
            .and_then(|candidate| themes.get(candidate))
    });
    found
        .or_else(|| themes.get(DEFAULT_THEME))
        .cloned()
        .unwrap_or_default()
}

/// Theme set from `two-face`: `themes.bin` is embedded, and each theme is
/// deserialized the first time it is asked for.
fn themes() -> &'static LazyThemeSet {
    static THEMES: std::sync::OnceLock<LazyThemeSet> = std::sync::OnceLock::new();
    THEMES.get_or_init(|| LazyThemeSet::from(extra_themes()))
}

/// Keywords to try when picking a syntax: the extension first, then the whole
/// file name, which is how definition files such as `Dockerfile` or `Makefile`
/// are matched. Both are lowercased because syntect's table is mixed-case.
fn lookup_tokens(path: Option<&Path>) -> Vec<String> {
    let Some(path) = path else {
        return Vec::new();
    };
    let mut tokens = Vec::new();
    for candidate in [path.extension(), path.file_name()] {
        if let Some(text) = candidate.and_then(|value| value.to_str()) {
            let lower = text.to_ascii_lowercase();
            tokens.push(lower.clone());
            if lower != text {
                tokens.push(text.to_string());
            }
        }
    }
    tokens.dedup();
    tokens
}

fn to_color(color: SynColor) -> Color {
    Color::Rgb(color.r, color.g, color.b)
}

/// Foreground colour the theme gives to keywords, used as the last fallback
/// for the modeline scrollbar thumb. `keyword.control` matches both a plain
/// `keyword` rule and more specific keyword rules.
fn keyword_color(theme: &Theme) -> SynColor {
    let stack: Vec<Scope> = Scope::new("keyword.control").into_iter().collect();
    SynHighlighter::new(theme)
        .style_for_stack(&stack)
        .foreground
}

fn to_style(style: SynStyle) -> Style {
    Style::default().fg(to_color(style.foreground))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_and_caches() {
        let buffer = Buffer::from_text("fn main() {\n    let x = 1;\n}\n");
        let mut highlighter = Highlighter::new(Some(Path::new("sample.rs")), DEFAULT_THEME);
        highlighter.refresh(&buffer);
        assert_eq!(highlighter.lines.len(), buffer.line_count());
        assert!(!highlighter.line(0).is_empty());
        // Second refresh with an unchanged buffer reuses the cache.
        highlighter.refresh(&buffer);
        assert_eq!(highlighter.lines.len(), buffer.line_count());
    }

    fn colors(name: &str, text: &str) -> Vec<Style> {
        let buffer = Buffer::from_text(text);
        let mut highlighter = Highlighter::new(Some(Path::new(name)), DEFAULT_THEME);
        highlighter.refresh(&buffer);
        let mut found: Vec<Style> = highlighter
            .lines
            .iter()
            .flatten()
            .map(|(style, _)| *style)
            .collect();
        found.dedup();
        found
    }

    fn highlights(name: &str, text: &str) -> bool {
        colors(name, text).len() > 1
    }

    #[test]
    fn common_formats_are_highlighted() {
        // One line per format; each must produce more than the base colour.
        let cases = [
            ("a.toml", "key = \"value\"\nnumber = 42\n"),
            ("Cargo.toml", "[package]\nname = \"x\"\n"),
            ("a.rs", "fn main() {}\n"),
            ("a.py", "def f():\n    return 1\n"),
            ("a.json", "{\"a\": 1}\n"),
            ("a.yaml", "key: value\n"),
            ("a.md", "# Title\n\nSome *text*.\n"),
            ("a.sh", "echo \"hi\"\n"),
            ("a.ts", "const x: number = 1;\n"),
            ("a.tsx", "const x = <div/>;\n"),
            ("a.js", "const x = 1;\n"),
            ("a.html", "<p>hi</p>\n"),
            ("a.css", "a { color: red; }\n"),
            ("a.go", "func main() {}\n"),
            ("a.c", "int main(void) { return 0; }\n"),
            ("a.sql", "SELECT * FROM t;\n"),
            ("Dockerfile", "FROM rust:1\nRUN cargo build\n"),
            ("Makefile", "all:\n\tcargo build\n"),
        ];
        for (name, text) in cases {
            assert!(highlights(name, text), "{name} was not highlighted");
        }
    }

    #[test]
    fn unknown_extension_falls_back_to_plain_text() {
        assert!(!highlights("a.unknown-ext", "hello\n"));
        assert_eq!(
            Highlighter::new(Some(Path::new("a.unknown-ext")), DEFAULT_THEME).syntax_name(),
            "Plain Text"
        );
    }

    #[test]
    fn syntax_name_matches_the_file() {
        let name = |path: &str| {
            Highlighter::new(Some(Path::new(path)), DEFAULT_THEME)
                .syntax_name()
                .to_string()
        };
        assert_eq!(name("a.rs"), "Rust");
        assert_eq!(name("a.py"), "Python");
        assert_eq!(name("a.el"), "Lisp");
        assert_eq!(name("a.toml"), "TOML");
        assert_eq!(name("Dockerfile"), "Dockerfile");
        assert_eq!(name("a.txt"), "Plain Text");
        assert_eq!(name("a.unknown-ext"), "Plain Text");
        assert_eq!(
            Highlighter::new(None, DEFAULT_THEME).syntax_name(),
            "Plain Text"
        );
    }

    fn palette(theme: &str) -> Vec<(u8, u8, u8)> {
        let buffer = Buffer::from_text("fn main() { let x = \"s\"; } \n");
        let mut highlighter = Highlighter::new(Some(Path::new("a.rs")), theme);
        highlighter.refresh(&buffer);
        let mut colors: Vec<(u8, u8, u8)> = highlighter
            .lines
            .iter()
            .flatten()
            .map(|(style, _)| match style.fg {
                Some(Color::Rgb(r, g, b)) => (r, g, b),
                _ => (0, 0, 0),
            })
            .collect();
        colors.sort_unstable();
        colors.dedup();
        colors
    }

    #[test]
    fn themes_are_selectable_and_change_colours() {
        let names = theme_names();
        assert!(names.len() > 20, "{:?}", names.len());
        assert!(names.contains(&DEFAULT_THEME));
        assert!(theme_exists(DEFAULT_THEME));
        assert!(theme_exists("nord"), "lookup ignores case");
        assert!(!theme_exists("no-such-theme"));

        let ocean = palette("base16-ocean.dark");
        let light = palette("OneHalfLight");
        assert_ne!(ocean, light);
        // The light theme is readable on a white background.
        assert!(light.iter().all(|(r, g, b)| {
            let lum = 0.2126 * *r as f32 + 0.7152 * *g as f32 + 0.0722 * *b as f32;
            lum < 160.0
        }));
    }

    #[test]
    fn unknown_theme_falls_back_to_the_default() {
        assert_eq!(palette("no-such-theme"), palette(DEFAULT_THEME));
    }

    #[test]
    fn modeline_colors_come_from_the_theme_settings() {
        let highlighter = Highlighter::new(None, DEFAULT_THEME);
        let colors = highlighter.colors();
        let settings = &resolve_theme(DEFAULT_THEME).settings;
        let background = settings.background.unwrap();
        let foreground = settings.foreground.unwrap();
        assert_eq!(colors.foreground, to_color(foreground));
        assert_eq!(colors.background, to_color(background));
        assert_eq!(
            colors.line_highlight,
            to_color(settings.line_highlight.unwrap_or(background))
        );
        let keyword = {
            let stack: Vec<Scope> = Scope::new("keyword.control").into_iter().collect();
            SynHighlighter::new(&resolve_theme(DEFAULT_THEME))
                .style_for_stack(&stack)
                .foreground
        };
        assert_eq!(
            colors.accent,
            to_color(settings.accent.or(settings.caret).unwrap_or(keyword))
        );
    }

    #[test]
    fn plain_text_fallback() {
        let buffer = Buffer::from_text("just words\n");
        let mut highlighter = Highlighter::new(None, DEFAULT_THEME);
        highlighter.refresh(&buffer);
        let text: String = highlighter
            .line(0)
            .iter()
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(text, "just words");
    }
}
