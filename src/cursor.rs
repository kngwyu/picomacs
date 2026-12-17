use crate::buffer::Buffer;
use crate::display;

/// Logical cursor position: `line` is a logical line, `col` a char offset
/// within it (valid range `0..=line_len`, so the cursor can sit at EOL).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    pub line: usize,
    pub col: usize,
}

impl Cursor {
    pub fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }

    pub fn char_index(&self, buf: &Buffer) -> usize {
        buf.line_char_idx(self.line, self.col)
    }

    pub fn clamp_to_buffer(&mut self, buf: &Buffer) {
        self.line = self.line.min(buf.line_count().saturating_sub(1));
        self.col = self.col.min(buf.line_len(self.line));
    }

    pub fn line_start(&mut self) {
        self.col = 0;
    }

    pub fn line_end(&mut self, buf: &Buffer) {
        self.col = buf.line_len(self.line);
    }

    pub fn forward_char(&mut self, buf: &Buffer) {
        if self.col < buf.line_len(self.line) {
            self.col += 1;
        } else if self.line + 1 < buf.line_count() {
            self.line += 1;
            self.col = 0;
        }
    }

    pub fn backward_char(&mut self, buf: &Buffer) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.line > 0 {
            self.line -= 1;
            self.col = buf.line_len(self.line);
        }
    }

    /// Move to the end of the current or next word (Emacs `M-f`).
    pub fn forward_word(&mut self, buf: &Buffer) {
        let in_word = self.char_at_or_newline(buf).map(is_word).unwrap_or(false);
        if !in_word {
            while let Some(c) = self.char_at_or_newline(buf) {
                if is_word(c) {
                    break;
                }
                self.forward_char(buf);
            }
        }
        while let Some(c) = self.char_at_or_newline(buf) {
            if !is_word(c) {
                break;
            }
            self.forward_char(buf);
        }
    }

    /// Move to the start of the previous word (Emacs `M-b`).
    pub fn backward_word(&mut self, buf: &Buffer) {
        while let Some(c) = self.char_before(buf) {
            if is_word(c) {
                break;
            }
            self.backward_char(buf);
        }
        while let Some(c) = self.char_before(buf) {
            if !is_word(c) {
                break;
            }
            self.backward_char(buf);
        }
    }

    /// Absolute visual `(row, cell)` for a given wrap width. `cell` is a
    /// terminal display-cell column, not a logical char column.
    pub fn visual(&self, buf: &Buffer, width: usize) -> (usize, usize) {
        let mut row = 0;
        for line in 0..self.line.min(buf.line_count()) {
            row += display::wrapped_rows(&buf.line_text(line), width);
        }
        if self.line >= buf.line_count() {
            return (row, 0);
        }
        let text = buf.line_text(self.line);
        let (line_row, cell) = display::char_to_visual_in_line(&text, self.col, width);
        (row + line_row, cell)
    }

    /// Inverse of [`Cursor::visual`]. `vcol` is a display-cell column; cells
    /// inside a wide grapheme resolve to a valid grapheme boundary. Rows past
    /// the end clamp to the last line's end.
    pub fn from_visual(buf: &Buffer, row: usize, vcol: usize, width: usize) -> Self {
        let mut acc = 0;
        for line in 0..buf.line_count() {
            let text = buf.line_text(line);
            let rows = display::wrapped_rows(&text, width);
            if row < acc + rows {
                let offset = row - acc;
                let col = display::visual_to_char_in_line(&text, offset, vcol, width);
                return Self { line, col };
            }
            acc += rows;
        }
        let last = buf.line_count().saturating_sub(1);
        Self {
            line: last,
            col: buf.line_len(last),
        }
    }

    /// Char at the cursor, treating the line break as `'\n'`.
    fn char_at_or_newline(&self, buf: &Buffer) -> Option<char> {
        if self.col < buf.line_len(self.line) {
            buf.char_at(self.line, self.col)
        } else if self.line + 1 < buf.line_count() {
            Some('\n')
        } else {
            None
        }
    }

    fn char_before(&self, buf: &Buffer) -> Option<char> {
        if self.col > 0 {
            buf.char_at(self.line, self.col - 1)
        } else if self.line > 0 {
            Some('\n')
        } else {
            None
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_movement_crosses_lines() {
        let buf = Buffer::from_text("ab\ncd");
        let mut cur = Cursor::new(0, 1);
        cur.forward_char(&buf);
        assert_eq!(cur, Cursor::new(0, 2));
        cur.forward_char(&buf);
        assert_eq!(cur, Cursor::new(1, 0));
        cur.backward_char(&buf);
        assert_eq!(cur, Cursor::new(0, 2));
        cur.line_start();
        assert_eq!(cur, Cursor::new(0, 0));
        cur.backward_char(&buf);
        assert_eq!(cur, Cursor::new(0, 0));
        cur.line_end(&buf);
        assert_eq!(cur, Cursor::new(0, 2));
    }

    #[test]
    fn word_movement() {
        let buf = Buffer::from_text("hello big_world 42\nnext one");
        let mut cur = Cursor::new(0, 0);
        cur.forward_word(&buf);
        assert_eq!(cur, Cursor::new(0, 5));
        cur.forward_word(&buf);
        assert_eq!(cur, Cursor::new(0, 15));
        cur.forward_word(&buf);
        assert_eq!(cur, Cursor::new(0, 18));
        cur.forward_word(&buf);
        assert_eq!(cur, Cursor::new(1, 4));
        cur.backward_word(&buf);
        assert_eq!(cur, Cursor::new(1, 0));
        cur.backward_word(&buf);
        assert_eq!(cur, Cursor::new(0, 16));
        cur.backward_word(&buf);
        assert_eq!(cur, Cursor::new(0, 6));
        cur.backward_word(&buf);
        assert_eq!(cur, Cursor::new(0, 0));
    }

    #[test]
    fn wrap_row_counts() {
        assert_eq!(display::wrapped_rows("", 10), 1);
        assert_eq!(display::wrapped_rows(&"x".repeat(10), 10), 2);
        assert_eq!(display::wrapped_rows(&"x".repeat(9), 10), 1);
        assert_eq!(display::wrapped_rows(&"x".repeat(25), 10), 3);
        assert_eq!(display::wrapped_rows(&"x".repeat(25), 0), 1);
    }

    #[test]
    fn visual_round_trip() {
        let buf = Buffer::from_text(&"x".repeat(25));
        assert_eq!(Cursor::new(0, 12).visual(&buf, 10), (1, 2));
        assert_eq!(Cursor::from_visual(&buf, 1, 2, 10), Cursor::new(0, 12));
        assert_eq!(Cursor::new(0, 25).visual(&buf, 10), (2, 5));
        assert_eq!(Cursor::from_visual(&buf, 2, 5, 10), Cursor::new(0, 25));
        assert_eq!(Cursor::new(0, 20).visual(&buf, 10), (2, 0));
        assert_eq!(Cursor::from_visual(&buf, 2, 0, 10), Cursor::new(0, 20));
    }

    #[test]
    fn visual_map_accounts_for_earlier_lines() {
        let buf = Buffer::from_text("abcdefghijklmnopqrstuvwxy\nab");
        assert_eq!(Cursor::new(1, 2).visual(&buf, 10), (3, 2));
        assert_eq!(Cursor::from_visual(&buf, 3, 2, 10), Cursor::new(1, 2));
        // Short lines clamp the recovered column.
        assert_eq!(Cursor::from_visual(&buf, 4, 9, 10), Cursor::new(1, 2));
        // Past the buffer end clamps to the last line end.
        assert_eq!(Cursor::from_visual(&buf, 99, 0, 10), Cursor::new(1, 2));
    }

    #[test]
    fn visual_mapping_without_wrap_is_one_row_per_line() {
        let buf = Buffer::from_text("abc\ndefgh");
        assert_eq!(Cursor::new(1, 3).visual(&buf, 0), (1, 3));
        assert_eq!(Cursor::from_visual(&buf, 1, 3, 0), Cursor::new(1, 3));
        assert_eq!(Cursor::from_visual(&buf, 5, 0, 0), Cursor::new(1, 5));
    }

    #[test]
    fn wide_chars_use_display_cell_columns() {
        let buf = Buffer::from_text("aあb");
        assert_eq!(Cursor::new(0, 2).visual(&buf, 0), (0, 3));
        assert_eq!(Cursor::new(0, 2).visual(&buf, 20), (0, 3));
        assert_eq!(Cursor::from_visual(&buf, 0, 3, 0), Cursor::new(0, 2));
        // A cell inside あ resolves to a grapheme boundary, not its middle.
        assert_eq!(Cursor::from_visual(&buf, 0, 2, 0), Cursor::new(0, 1));
        // No-wrap horizontal mapping stays in display cells.
        assert_eq!(Cursor::new(0, 3).visual(&buf, 0), (0, 4));
    }

    #[test]
    fn wide_chars_wrap_without_splitting() {
        let buf = Buffer::from_text("aあ");
        assert_eq!(display::wrapped_rows("aあ", 2), 3);
        assert_eq!(Cursor::new(0, 0).visual(&buf, 2), (0, 0));
        assert_eq!(Cursor::new(0, 1).visual(&buf, 2), (1, 0));
        assert_eq!(Cursor::new(0, 2).visual(&buf, 2), (2, 0));
        assert_eq!(Cursor::from_visual(&buf, 1, 0, 2), Cursor::new(0, 1));
        assert_eq!(Cursor::from_visual(&buf, 2, 0, 2), Cursor::new(0, 2));

        let buf = Buffer::from_text("あいう");
        assert_eq!(display::wrapped_rows("あいう", 4), 2);
        assert_eq!(Cursor::new(0, 1).visual(&buf, 4), (0, 2));
        assert_eq!(Cursor::new(0, 2).visual(&buf, 4), (1, 0));
        assert_eq!(Cursor::new(0, 3).visual(&buf, 4), (1, 2));
        assert_eq!(Cursor::from_visual(&buf, 1, 2, 4), Cursor::new(0, 3));
        // Target cell inside う clamps to its starting boundary.
        assert_eq!(Cursor::from_visual(&buf, 1, 1, 4), Cursor::new(0, 2));
    }

    #[test]
    fn exact_width_rows_keep_the_eol_row() {
        let buf = Buffer::from_text("ああ");
        // Cells: 2 + 2 = 4, exactly filling the width.
        assert_eq!(display::wrapped_rows("ああ", 4), 2);
        assert_eq!(Cursor::new(0, 2).visual(&buf, 4), (1, 0));
        assert_eq!(Cursor::from_visual(&buf, 1, 0, 4), Cursor::new(0, 2));
        assert_eq!(Cursor::new(0, 1).visual(&buf, 4), (0, 2));
        assert_eq!(Cursor::from_visual(&buf, 0, 0, 4), Cursor::new(0, 0));
    }

    #[test]
    fn visual_round_trip_over_unicode_lines() {
        let buf = Buffer::from_text("aあb\nあいうえお");
        for &width in &[0, 2, 3, 4, 10] {
            for line in 0..buf.line_count() {
                for col in 0..=buf.line_len(line) {
                    let cursor = Cursor::new(line, col);
                    let (row, cell) = cursor.visual(&buf, width);
                    let back = Cursor::from_visual(&buf, row, cell, width);
                    assert_eq!(back, cursor, "width={width} cursor={cursor:?}");
                }
            }
        }
    }

    #[test]
    fn combining_and_emoji_graphemes_stay_whole() {
        let combining = Buffer::from_text("e\u{301}x");
        assert_eq!(display::wrapped_rows(&combining.line_text(0), 1), 3);
        assert_eq!(Cursor::new(0, 2).visual(&combining, 0), (0, 1));
        assert_eq!(Cursor::from_visual(&combining, 0, 1, 0), Cursor::new(0, 2));
        // Inside the base+combining grapheme stays at its cell.
        assert_eq!(Cursor::new(0, 1).visual(&combining, 0), (0, 0));

        let family = "👨\u{200d}👩\u{200d}👧\u{200d}👦";
        let buf = Buffer::from_text(family);
        let len = family.chars().count();
        assert_eq!(display::wrapped_rows(family, 2), 2);
        assert_eq!(Cursor::new(0, len).visual(&buf, 0), (0, 2));
        assert_eq!(Cursor::new(0, len).visual(&buf, 2), (1, 0));
        assert_eq!(Cursor::from_visual(&buf, 0, 2, 0), Cursor::new(0, len));
        assert_eq!(Cursor::from_visual(&buf, 1, 0, 2), Cursor::new(0, len));
    }
}
