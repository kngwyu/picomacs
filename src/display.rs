use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// A grapheme cluster within a logical line, with its logical char range and
/// terminal display cells.
///
/// `start`/`end` are char offsets (the unit used by `Buffer`, `Cursor`, search
/// hits and regions). `cell`/`width` are terminal cells (the unit used by the
/// renderer and cursor placement).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grapheme {
    pub start: usize,
    pub end: usize,
    pub cell: usize,
    pub width: usize,
}

/// Display width of one grapheme cluster. Tabs are one cell by design: the
/// editor lays out a tab as a single marker/blank cell rather than a tab stop.
pub fn grapheme_width(grapheme: &str) -> usize {
    if grapheme == "\t" {
        1
    } else {
        UnicodeWidthStr::width(grapheme)
    }
}

/// Split `text` into grapheme clusters with logical char and display-cell
/// positions. Measuring whole clusters keeps combining marks, variation
/// selectors and joined emoji together.
pub fn graphemes(text: &str) -> Vec<Grapheme> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut cell = 0usize;
    for cluster in text.graphemes(true) {
        let chars = cluster.chars().count();
        let width = grapheme_width(cluster);
        out.push(Grapheme {
            start,
            end: start + chars,
            cell,
            width,
        });
        start += chars;
        cell += width;
    }
    out
}

/// Terminal display width of `text` in cells.
pub fn display_width(text: &str) -> usize {
    graphemes(text).last().map_or(0, |g| g.cell + g.width)
}

/// Display-cell column of logical char column `col`. A column inside a
/// multi-char grapheme maps to the grapheme's starting cell; columns past the
/// end clamp to the line width.
pub fn char_to_cell(text: &str, col: usize) -> usize {
    for g in graphemes(text) {
        if col < g.start {
            return g.cell;
        }
        if col >= g.end {
            continue;
        }
        // At the grapheme start or inside it: neither splits the grapheme
        // visually, so both sit before its first cell.
        return g.cell;
    }
    display_width(text)
}

/// Logical char column at display cell `cell`, choosing a grapheme boundary.
/// A cell inside a wide grapheme maps to the grapheme's start.
pub fn cell_to_char(text: &str, cell: usize) -> usize {
    if cell == 0 {
        return 0;
    }
    if cell >= display_width(text) {
        return text.chars().count();
    }
    for g in graphemes(text) {
        if cell <= g.cell || cell < g.cell + g.width {
            return g.start;
        }
    }
    text.chars().count()
}

/// Smallest grapheme boundary cell at or after `cell` (clamped to the line
/// width). Used to snap a scroll offset so slices never cut a grapheme.
pub fn snap_cell_ceil(text: &str, cell: usize) -> usize {
    if cell == 0 {
        return 0;
    }
    for g in graphemes(text) {
        if g.cell >= cell {
            return g.cell;
        }
        let end = g.cell + g.width;
        if end >= cell {
            return end;
        }
    }
    display_width(text)
}

/// Visual row ranges as logical char ranges `(start, end)`. `width == 0`
/// means no wrapping (one row for the whole line). A grapheme that does not
/// fit the remaining cells moves whole to the next row. An exactly full last
/// row gets a trailing empty row so a cursor at EOL has a place to sit.
pub fn wrap_ranges(text: &str, width: usize) -> Vec<(usize, usize)> {
    let len = text.chars().count();
    let gs = graphemes(text);
    if width == 0 {
        return vec![(0, len)];
    }
    if gs.is_empty() {
        return vec![(0, 0)];
    }

    let mut rows = Vec::new();
    let mut row_start = 0usize;
    let mut row_width = 0usize;
    for g in &gs {
        if row_width > 0 && row_width + g.width > width {
            rows.push((row_start, g.start));
            row_start = g.start;
            row_width = 0;
        }
        row_width += g.width;
    }
    rows.push((row_start, len));
    if row_width == width {
        rows.push((len, len));
    }
    rows
}

/// Number of visual rows a logical line occupies at `width` cells.
pub fn wrapped_rows(text: &str, width: usize) -> usize {
    wrap_ranges(text, width).len()
}

/// Map a logical char column within one line to `(row_offset, cell)`, where
/// `cell` is relative to the start of that visual row.
pub fn char_to_visual_in_line(text: &str, col: usize, width: usize) -> (usize, usize) {
    let len = text.chars().count();
    let col = col.min(len);
    if width == 0 {
        return (0, char_to_cell(text, col));
    }
    let rows = wrap_ranges(text, width);
    let last = rows.len().saturating_sub(1);
    for (index, &(start, end)) in rows.iter().enumerate() {
        if col >= start && (col < end || (index == last && col <= end)) {
            let cell = char_to_cell(text, col).saturating_sub(char_to_cell(text, start));
            return (index, cell);
        }
    }
    let (start, _) = rows[last];
    (
        last,
        char_to_cell(text, col).saturating_sub(char_to_cell(text, start)),
    )
}

/// Inverse of [`char_to_visual_in_line`]: map a row offset and relative cell
/// to a logical char column. Cells inside a wide grapheme resolve to its
/// start; cells past the row's rendered content clamp to the row end.
pub fn visual_to_char_in_line(text: &str, row_offset: usize, cell: usize, width: usize) -> usize {
    if width == 0 {
        return cell_to_char(text, cell);
    }
    let rows = wrap_ranges(text, width);
    let last = rows.len().saturating_sub(1);
    let (start, end) = rows.get(row_offset).copied().unwrap_or(rows[last]);
    if start == end {
        return start;
    }
    let start_cell = char_to_cell(text, start);
    let row_end_cell = char_to_cell(text, end);
    let target = start_cell.saturating_add(cell);
    if target >= row_end_cell {
        return end;
    }
    for g in graphemes(text) {
        if g.end <= start {
            continue;
        }
        if g.start >= end {
            break;
        }
        if target < g.cell + g.width {
            return g.start;
        }
    }
    end
}

/// Char range `(start, end)` for taking at most `max_cells` display cells
/// starting at logical char column `start_col`. `start_col` is snapped back
/// to a grapheme boundary if it falls inside a cluster; the end never splits
/// a grapheme.
pub fn slice_cells(text: &str, start_col: usize, max_cells: usize) -> (usize, usize) {
    let len = text.chars().count();
    let gs = graphemes(text);
    let mut start = start_col.min(len);
    for g in &gs {
        if g.start >= start {
            break;
        }
        if start < g.end {
            start = g.start;
            break;
        }
    }
    let mut used = 0usize;
    let mut end = start;
    for g in &gs {
        if g.end <= start {
            continue;
        }
        if used + g.width > max_cells {
            break;
        }
        used += g.width;
        end = g.end;
    }
    (start, end)
}

/// Shorten `text` to at most `width` cells, keeping its start and ending with
/// `…` when clipped. Graphemes are never split.
pub fn truncate_head(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return "…".to_string();
    }
    let budget = width - 1;
    let mut out = String::new();
    let mut used = 0;
    for g in text.graphemes(true) {
        let w = grapheme_width(g);
        if used + w > budget {
            break;
        }
        out.push_str(g);
        used += w;
    }
    out.push('…');
    out
}

/// Shorten `text` to at most `width` cells, keeping its end and starting with
/// `…` when clipped. Graphemes are never split.
pub fn truncate_tail(text: &str, width: usize) -> String {
    if display_width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return "…".to_string();
    }
    let budget = width - 1;
    let mut used = 0;
    let mut kept = Vec::new();
    for g in text.graphemes(true).rev() {
        let w = grapheme_width(g);
        if used + w > budget {
            break;
        }
        used += w;
        kept.push(g);
    }
    let mut out = String::from("…");
    for g in kept.into_iter().rev() {
        out.push_str(g);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_widths_are_measured_in_cells() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("あいう"), 6);
        assert_eq!(display_width("aあb"), 4);
        assert_eq!(char_to_cell("aあb", 0), 0);
        assert_eq!(char_to_cell("aあb", 1), 1);
        assert_eq!(char_to_cell("aあb", 2), 3);
        assert_eq!(char_to_cell("aあb", 3), 4);
        assert_eq!(cell_to_char("aあb", 3), 2);
        // Inside the wide grapheme chooses its start boundary.
        assert_eq!(cell_to_char("aあb", 2), 1);
        assert_eq!(snap_cell_ceil("aあb", 2), 3);
    }

    #[test]
    fn combining_and_joined_emoji_are_single_graphemes() {
        let combining = "e\u{301}x";
        assert_eq!(graphemes(combining).len(), 2);
        assert_eq!(display_width(combining), 2);
        assert_eq!(char_to_cell(combining, 1), 0);
        assert_eq!(char_to_cell(combining, 2), 1);

        let family = "👨\u{200d}👩\u{200d}👧\u{200d}👦";
        assert_eq!(graphemes(family).len(), 1);
        assert_eq!(display_width(family), 2);
        assert_eq!(char_to_cell(family, family.chars().count()), 2);
        assert_eq!(slice_cells(family, 0, 1), (0, 0));
        assert_eq!(slice_cells(family, 0, 2), (0, family.chars().count()));
        assert_eq!(truncate_head(family, 2), family);
    }

    #[test]
    fn wrapping_does_not_split_wide_graphemes() {
        let rows = wrap_ranges("aあ", 2);
        assert_eq!(rows, vec![(0, 1), (1, 2), (2, 2)]);
        assert_eq!(char_to_visual_in_line("aあ", 0, 2), (0, 0));
        assert_eq!(char_to_visual_in_line("aあ", 1, 2), (1, 0));
        assert_eq!(char_to_visual_in_line("aあ", 2, 2), (2, 0));
        assert_eq!(visual_to_char_in_line("aあ", 0, 1, 2), 1);
        assert_eq!(visual_to_char_in_line("aあ", 1, 1, 2), 1);

        let rows = wrap_ranges("あいう", 4);
        assert_eq!(rows, vec![(0, 2), (2, 3)]);
        assert_eq!(char_to_visual_in_line("あいう", 1, 4), (0, 2));
        assert_eq!(char_to_visual_in_line("あいう", 2, 4), (1, 0));
        assert_eq!(visual_to_char_in_line("あいう", 0, 1, 4), 0);
        assert_eq!(visual_to_char_in_line("あいう", 1, 2, 4), 3);
    }

    #[test]
    fn truncation_uses_display_cells() {
        assert_eq!(truncate_head("abcdefgh", 4), "abc…");
        assert_eq!(truncate_tail("abcdefgh", 4), "…fgh");
        assert_eq!(truncate_head("あいうえお", 6), "あい…");
        assert_eq!(truncate_head("あいうえお", 4), "あ…");
        assert_eq!(truncate_head("あ", 2), "あ");
        assert_eq!(truncate_tail("あいうえお", 6), "…えお");
        assert_eq!(truncate_tail("あいうえお", 4), "…お");
        assert_eq!(truncate_head("あい", 1), "…");
        assert_eq!(truncate_head("あい", 0), "");
    }
}
