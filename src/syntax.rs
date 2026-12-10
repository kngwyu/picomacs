use crate::buffer::Buffer;
use ratatui::style::{Color, Style};
use std::path::Path;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Style as SynStyle, Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

/// Per-line syntax highlighting.
///
/// Highlighting is stateful in syntect, so the whole buffer is re-highlighted
/// whenever its version changes. Prompt-sized files make this cheap, and it
/// keeps the cache trivially consistent.
pub struct Highlighter {
    syntax_set: SyntaxSet,
    theme: Theme,
    extension: Option<String>,
    cached_version: Option<u64>,
    lines: Vec<Vec<(Style, String)>>,
}

impl Highlighter {
    pub fn new(path: Option<&Path>) -> Self {
        let syntax_set = SyntaxSet::load_defaults_newlines();
        let theme_set = ThemeSet::load_defaults();
        let theme = theme_set
            .themes
            .get("base16-ocean.dark")
            .cloned()
            .or_else(|| theme_set.themes.values().next().cloned())
            .expect("syntect ships default themes");
        let mut highlighter = Self {
            syntax_set,
            theme,
            extension: None,
            cached_version: None,
            lines: Vec::new(),
        };
        highlighter.set_path(path);
        highlighter
    }

    /// Point the highlighter at a new file, e.g. after `save` asked for a
    /// name. Forces a refresh so the new extension is picked up.
    pub fn set_path(&mut self, path: Option<&Path>) {
        self.extension = path
            .and_then(|p| p.extension())
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase());
        self.cached_version = None;
    }

    /// Re-highlight the buffer if it changed since the last call.
    pub fn refresh(&mut self, buffer: &Buffer) {
        if self.cached_version == Some(buffer.version()) {
            return;
        }
        let syntax = self
            .extension
            .as_deref()
            .and_then(|ext| self.syntax_set.find_syntax_by_extension(ext))
            .unwrap_or_else(|| self.syntax_set.find_syntax_plain_text());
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
}

fn to_style(style: SynStyle) -> Style {
    Style::default().fg(Color::Rgb(
        style.foreground.r,
        style.foreground.g,
        style.foreground.b,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_and_caches() {
        let buffer = Buffer::from_text("fn main() {\n    let x = 1;\n}\n");
        let mut highlighter = Highlighter::new(Some(Path::new("sample.rs")));
        highlighter.refresh(&buffer);
        assert_eq!(highlighter.lines.len(), buffer.line_count());
        assert!(!highlighter.line(0).is_empty());
        // Second refresh with an unchanged buffer reuses the cache.
        highlighter.refresh(&buffer);
        assert_eq!(highlighter.lines.len(), buffer.line_count());
    }

    #[test]
    fn plain_text_fallback() {
        let buffer = Buffer::from_text("just words\n");
        let mut highlighter = Highlighter::new(None);
        highlighter.refresh(&buffer);
        let text: String = highlighter
            .line(0)
            .iter()
            .map(|(_, s)| s.as_str())
            .collect();
        assert_eq!(text, "just words");
    }
}
