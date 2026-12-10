use anyhow::{Context, Result};
use ropey::Rope;
use std::fs;
use std::path::{Path, PathBuf};

/// Text buffer backed by a rope.
///
/// Columns and indices in the public API are measured in `char`s (Unicode
/// scalar values), not bytes. Lines are LF-separated; CRLF input is
/// normalized to LF on load.
pub struct Buffer {
    rope: Rope,
    pub path: Option<PathBuf>,
    pub modified: bool,
    /// Bumped on every edit; the highlighter uses it to find stale caches.
    version: u64,
}

impl Buffer {
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            path: None,
            modified: false,
            version: 0,
        }
    }

    pub fn from_text(text: &str) -> Self {
        Self {
            rope: Rope::from_str(&text.replace("\r\n", "\n")),
            path: None,
            modified: false,
            version: 0,
        }
    }

    /// Load a file, or start with an empty buffer bound to a path that does
    /// not exist yet (so the first save creates it).
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            let mut buffer = Self::new();
            buffer.path = Some(path.to_path_buf());
            return Ok(buffer);
        }
        let text =
            fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
        let mut buffer = Self::from_text(&text);
        buffer.path = Some(path.to_path_buf());
        Ok(buffer)
    }

    pub fn save(&mut self) -> Result<()> {
        let path = self.path.clone().context("no file name; cannot save")?;
        fs::write(&path, self.rope.to_string())
            .with_context(|| format!("cannot write {}", path.display()))?;
        self.modified = false;
        Ok(())
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn set_text(&mut self, text: &str) {
        self.rope = Rope::from_str(text);
        self.touch();
    }

    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Number of chars in a line, excluding the trailing newline.
    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.line_count() {
            return 0;
        }
        let slice = self.rope.line(line);
        let mut len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' {
            len -= 1;
        }
        if len > 0 && slice.char(len - 1) == '\r' {
            len -= 1;
        }
        len
    }

    pub fn line_text(&self, line: usize) -> String {
        if line >= self.line_count() {
            return String::new();
        }
        let slice = self.rope.line(line);
        slice.chars().take(self.line_len(line)).collect()
    }

    /// Char index (from the start of the buffer) of `line`, `col`.
    pub fn line_char_idx(&self, line: usize, col: usize) -> usize {
        if line >= self.line_count() {
            return self.rope.len_chars();
        }
        let start = self.rope.line_to_char(line);
        start + col.min(self.line_len(line))
    }

    pub fn char_at(&self, line: usize, col: usize) -> Option<char> {
        if line >= self.line_count() || col >= self.line_len(line) {
            return None;
        }
        Some(self.rope.line(line).char(col))
    }

    pub fn insert_char(&mut self, line: usize, col: usize, c: char) {
        let idx = self.line_char_idx(line, col);
        self.rope.insert_char(idx, c);
        self.touch();
    }

    pub fn insert_str(&mut self, line: usize, col: usize, s: &str) {
        let idx = self.line_char_idx(line, col);
        self.rope.insert(idx, s);
        self.touch();
    }

    /// Remove the char before the cursor. Returns the new cursor position.
    pub fn delete_backward(&mut self, line: usize, col: usize) -> (usize, usize) {
        if col > 0 {
            let idx = self.line_char_idx(line, col);
            self.rope.remove(idx - 1..idx);
            self.touch();
            (line, col - 1)
        } else if line > 0 {
            let prev_len = self.line_len(line - 1);
            let idx = self.line_char_idx(line, 0);
            self.rope.remove(idx - 1..idx);
            self.touch();
            (line - 1, prev_len)
        } else {
            (line, col)
        }
    }

    /// Remove the char after the cursor, joining lines at end of line.
    pub fn delete_forward(&mut self, line: usize, col: usize) -> (usize, usize) {
        if col < self.line_len(line) || (col == self.line_len(line) && line + 1 < self.line_count())
        {
            let idx = self.line_char_idx(line, col);
            self.rope.remove(idx..idx + 1);
            self.touch();
        }
        (line, col)
    }

    pub fn delete_range(&mut self, start: usize, end: usize) {
        let start = start.min(self.rope.len_chars());
        let end = end.min(self.rope.len_chars());
        if end > start {
            self.rope.remove(start..end);
            self.touch();
        }
    }

    pub fn text_range(&self, start: usize, end: usize) -> String {
        let start = start.min(self.rope.len_chars());
        let end = end.min(self.rope.len_chars());
        if end <= start {
            return String::new();
        }
        self.rope.slice(start..end).to_string()
    }

    fn touch(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.modified = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_and_newline() {
        let mut buf = Buffer::from_text("hello");
        buf.insert_str(0, 5, "\nworld");
        assert_eq!(buf.line_count(), 2);
        assert_eq!(buf.line_text(0), "hello");
        assert_eq!(buf.line_text(1), "world");

        buf.insert_char(0, 5, '!');
        assert_eq!(buf.line_text(0), "hello!");
        assert!(buf.modified);
    }

    #[test]
    fn unicode_columns_are_chars() {
        let mut buf = Buffer::from_text("aéあb");
        assert_eq!(buf.line_len(0), 4);
        assert_eq!(buf.char_at(0, 1), Some('é'));
        assert_eq!(buf.char_at(0, 2), Some('あ'));
        buf.insert_char(0, 2, 'x');
        assert_eq!(buf.line_text(0), "aéxあb");
    }

    #[test]
    fn crlf_is_normalized() {
        let buf = Buffer::from_text("one\r\ntwo\r\n");
        assert_eq!(buf.line_count(), 3);
        assert_eq!(buf.line_len(0), 3);
        assert_eq!(buf.line_text(0), "one");
        assert_eq!(buf.line_text(1), "two");
        assert_eq!(buf.line_len(2), 0);
    }

    #[test]
    fn delete_backward_joins_lines() {
        let mut buf = Buffer::from_text("ab\ncd");
        assert_eq!(buf.delete_backward(1, 0), (0, 2));
        assert_eq!(buf.text(), "abcd");
    }

    #[test]
    fn delete_forward_joins_lines_at_eol() {
        let mut buf = Buffer::from_text("ab\ncd");
        assert_eq!(buf.delete_forward(0, 2), (0, 2));
        assert_eq!(buf.text(), "abcd");
        assert_eq!(buf.delete_forward(0, 0), (0, 0));
        assert_eq!(buf.text(), "bcd");
    }

    #[test]
    fn ranges_use_char_indices() {
        let mut buf = Buffer::from_text("héllo world");
        let start = buf.line_char_idx(0, 1);
        let end = buf.line_char_idx(0, 6);
        assert_eq!(buf.text_range(start, end), "éllo ");
        buf.delete_range(start, end);
        assert_eq!(buf.line_text(0), "hworld");
    }
}
