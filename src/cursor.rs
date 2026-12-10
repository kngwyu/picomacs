use crate::buffer::Buffer;

/// Logical cursor position: `line` is a logical line, `col` a char offset
/// within it (valid range `0..=line_len`, so the cursor can sit at EOL).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    pub line: usize,
    pub col: usize,
}

/// Number of visual rows a logical line occupies when soft-wrapped at
/// `width` columns. `width == 0` means wrapping is off.
///
/// A line of exactly `width` chars gets a second (empty) row so the cursor
/// can sit at the end of the line without leaving the layout.
pub fn wrapped_rows(line_len: usize, width: usize) -> usize {
    match width {
        0 => 1,
        width => line_len / width + 1,
    }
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

    /// Absolute visual (row, column) for a given wrap width.
    pub fn visual(&self, buf: &Buffer, width: usize) -> (usize, usize) {
        let mut row = 0;
        for line in 0..self.line.min(buf.line_count()) {
            row += wrapped_rows(buf.line_len(line), width);
        }
        match width {
            0 => (row, self.col),
            width => (row + self.col / width, self.col % width),
        }
    }

    /// Inverse of [`Cursor::visual`]. Rows past the end clamp to the last
    /// line's end.
    pub fn from_visual(buf: &Buffer, row: usize, vcol: usize, width: usize) -> Self {
        let mut acc = 0;
        for line in 0..buf.line_count() {
            let rows = wrapped_rows(buf.line_len(line), width);
            if row < acc + rows {
                let offset = row - acc;
                let col = if width == 0 {
                    vcol
                } else {
                    offset * width + vcol
                };
                return Self {
                    line,
                    col: col.min(buf.line_len(line)),
                };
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
        assert_eq!(wrapped_rows(0, 10), 1);
        assert_eq!(wrapped_rows(10, 10), 2);
        assert_eq!(wrapped_rows(9, 10), 1);
        assert_eq!(wrapped_rows(25, 10), 3);
        assert_eq!(wrapped_rows(25, 0), 1);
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
}
