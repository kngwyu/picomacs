use crate::cursor::wrapped_rows;
use crate::editor::{Editor, Hit, Mode, SearchKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

/// Draw the text area, cursor, and status bar.
pub fn draw(frame: &mut Frame, ed: &mut Editor) {
    ed.refresh_highlight();

    let area = frame.area();
    ed.width = area.width as usize;
    if area.height < 2 || area.width == 0 {
        return;
    }

    // The search candidate list takes rows from the text area rather than
    // covering it, so the cursor stays visible above the popup.
    let popup_height = search_popup_height(ed).min(area.height.saturating_sub(3) as usize);
    let [text_area, popup_area, rule_area, status_area] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(popup_height as u16),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    ed.height = text_area.height as usize;
    ed.ensure_cursor_visible();

    let wrap = ed.wrap_width();
    // Wrapping is on by default; without it, scroll horizontally to the
    // cursor so long lines stay usable.
    let hscroll = if wrap == 0 {
        let width = text_area.width as usize;
        if ed.cursor.col >= width {
            ed.cursor.col + 1 - width
        } else {
            0
        }
    } else {
        0
    };

    let lines = visible_lines(ed, wrap, hscroll);
    frame.render_widget(Paragraph::new(lines), text_area);

    if popup_height > 0 {
        frame.render_widget(
            Paragraph::new(search_popup(ed, popup_area.width as usize, popup_height)),
            popup_area,
        );
    }

    // A dim rule separates the buffer from the message line, so the line is
    // easy to find even when the terminal theme has a low-contrast palette.
    frame.render_widget(
        Paragraph::new("─".repeat(area.width as usize)).style(Style::default().fg(Color::DarkGray)),
        rule_area,
    );

    let (status, prompt_cursor) = status_line(ed);
    frame.render_widget(Paragraph::new(status).style(status_style()), status_area);

    // A prompt takes the cursor in the status bar; otherwise it marks the
    // buffer position.
    match prompt_cursor {
        Some(offset) => {
            let x = status_area.x + offset.min(ed.width.saturating_sub(1)) as u16;
            frame.set_cursor_position((x, status_area.y));
        }
        None => {
            let (row, col) = ed.cursor.visual(&ed.buffer, wrap);
            let y = text_area.y + row.saturating_sub(ed.scroll) as u16;
            let x = text_area.x + col.saturating_sub(hscroll) as u16;
            frame.set_cursor_position((x, y.min(status_area.y.saturating_sub(1))));
        }
    }
}

fn visible_lines(ed: &Editor, wrap: usize, hscroll: usize) -> Vec<Line<'static>> {
    let marks = search_marks(ed);
    let region = ed.region_range();
    let height = ed.height;
    let line_count = ed.buffer.line_count();
    let mut out: Vec<Line<'static>> = Vec::new();

    // Locate the logical line and intra-line row that `scroll` points at.
    let mut acc = 0;
    let mut start_line = 0;
    let mut skip = 0;
    for line in 0..line_count {
        let rows = wrapped_rows(ed.buffer.line_len(line), wrap);
        if acc + rows > ed.scroll {
            start_line = line;
            skip = ed.scroll - acc;
            break;
        }
        acc += rows;
    }

    'outer: for line in start_line..line_count {
        let styles = ed.highlighter.line(line);
        let ranges = marks.map(|marks| marks.ranges_on(line)).unwrap_or_default();
        let current = marks.and_then(|marks| marks.current_on(line));
        let region = region_on(ed, region, line);
        let rows = if styles.is_empty() && ed.buffer.line_len(line) > 0 {
            // Highlighter fallback: never hide text.
            let plain = [(Style::default(), ed.buffer.line_text(line))];
            wrap_spans(&plain, wrap, hscroll, &ranges, current, region)
        } else {
            wrap_spans(styles, wrap, hscroll, &ranges, current, region)
        };
        for (row_index, row) in rows.into_iter().enumerate() {
            if line == start_line && row_index < skip {
                continue;
            }
            out.push(Line::from(row));
            if out.len() >= height {
                break 'outer;
            }
        }
    }
    while out.len() < height {
        out.push(Line::default());
    }
    out
}

/// Column range of the region on `line`, clipped to the line's own chars so
/// the newline that ends a selected line is not painted.
fn region_on(ed: &Editor, region: Option<(usize, usize)>, line: usize) -> Option<(usize, usize)> {
    let (start, end) = region?;
    let line_start = ed.buffer.line_char_idx(line, 0);
    let line_end = line_start + ed.buffer.line_len(line);
    let from = start.max(line_start);
    let to = end.min(line_end);
    if from >= to {
        return None;
    }
    Some((from - line_start, to - line_start))
}

/// Slice styled spans into visual rows of `wrap` columns. `wrap == 0` keeps a
/// single row (horizontal scrolling via `hscroll` instead).
fn wrap_spans(
    spans: &[(Style, String)],
    wrap: usize,
    hscroll: usize,
    ranges: &[(usize, usize)],
    current: Option<(usize, usize)>,
    region: Option<(usize, usize)>,
) -> Vec<Vec<Span<'static>>> {
    let mut chars: Vec<(char, Style)> = Vec::new();
    let mut col = 0;
    for (style, text) in spans {
        for c in text.chars() {
            // Tabs occupy one cell so layout and cursor math agree.
            let c = if c == '\t' { ' ' } else { c };
            let style = match_style_at(ranges, current, region, col).unwrap_or(*style);
            chars.push((c, style));
            col += 1;
        }
    }

    let mut rows: Vec<Vec<(char, Style)>> = Vec::new();
    if wrap == 0 {
        rows.push(chars[chars.len().min(hscroll)..].to_vec());
    } else {
        for chunk in chars.chunks(wrap) {
            rows.push(chunk.to_vec());
        }
        // Match `wrapped_rows`: a full row is followed by an empty one so the
        // cursor can sit at the end of the line.
        if rows.is_empty() || chars.len().is_multiple_of(wrap) {
            rows.push(Vec::new());
        }
    }
    rows.into_iter().map(spans_from_chars).collect()
}

/// Style for column `col`, if it falls inside a search match or the region.
/// A search match wins over the region.
fn match_style_at(
    ranges: &[(usize, usize)],
    current: Option<(usize, usize)>,
    region: Option<(usize, usize)>,
    col: usize,
) -> Option<Style> {
    if let Some((start, end)) = current {
        if col >= start && col < end {
            return Some(current_match_style());
        }
    }
    if ranges
        .iter()
        .any(|(start, end)| col >= *start && col < *end)
    {
        return Some(match_style());
    }
    let (start, end) = region?;
    (col >= start && col < end).then(region_style)
}

fn spans_from_chars(chars: Vec<(char, Style)>) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut current = String::new();
    let mut current_style = Style::default();
    let mut started = false;
    for (c, style) in chars {
        if !started {
            started = true;
            current_style = style;
            current.push(c);
        } else if style == current_style {
            current.push(c);
        } else {
            spans.push(Span::styled(std::mem::take(&mut current), current_style));
            current_style = style;
            current.push(c);
        }
    }
    if started {
        spans.push(Span::styled(current, current_style));
    }
    spans
}

/// The message line is drawn in the terminal's inverted colours, which keeps
/// it readable on both light and dark themes (a fixed background does not).
fn status_style() -> Style {
    Style::default().add_modifier(Modifier::REVERSED)
}

/// Where the search matches are, so both the buffer and the candidate list can
/// paint them.
#[derive(Clone, Copy)]
struct Marks<'a> {
    matches: &'a [Hit],
    /// Match length in chars.
    len: usize,
    /// The match the cursor is on, painted more strongly.
    current: Option<Hit>,
}

impl Marks<'_> {
    /// Column ranges of the matches on `line`.
    fn ranges_on(&self, line: usize) -> Vec<(usize, usize)> {
        self.matches
            .iter()
            .filter(|hit| hit.line == line)
            .map(|hit| (hit.col, hit.col + self.len))
            .collect()
    }

    fn current_on(&self, line: usize) -> Option<(usize, usize)> {
        self.current
            .filter(|hit| hit.line == line)
            .map(|hit| (hit.col, hit.col + self.len))
    }
}

fn search_marks(ed: &Editor) -> Option<Marks<'_>> {
    let len = ed.search_match_len();
    if !ed.is_searching() || len == 0 {
        return None;
    }
    let matches = ed.search_matches();
    if matches.is_empty() {
        return None;
    }
    Some(Marks {
        matches,
        len,
        current: ed.current_match().map(|index| matches[index]),
    })
}

/// All occurrences other than the one under the cursor.
fn match_style() -> Style {
    Style::default().fg(Color::Black).bg(Color::Indexed(3))
}

/// The occurrence under the cursor, which is also where the cursor sits.
fn current_match_style() -> Style {
    Style::default()
        .fg(Color::Black)
        .bg(Color::Indexed(11))
        .add_modifier(Modifier::BOLD)
}

/// The active region gets a background of its own that stands out from both
/// light and dark terminal backgrounds, with a fixed light foreground so the
/// text stays readable whatever the syntax colours are.
fn region_style() -> Style {
    Style::default()
        .fg(Color::Indexed(231))
        .bg(Color::Indexed(24))
}

/// Most candidates shown at once; the list scrolls beyond that.
const MAX_SEARCH_ROWS: usize = 10;

/// Rows the candidate list wants; zero when no search is active.
fn search_popup_height(ed: &Editor) -> usize {
    match ed.search() {
        // Only a line search has a candidate list; `C-s` stays i-search.
        Some(search) if search.kind == SearchKind::Lines => {
            ed.line_candidates().len().min(MAX_SEARCH_ROWS)
        }
        _ => 0,
    }
}

/// One row per visible candidate: a line number, then the line text windowed
/// so the match stays in view, with the match and the selection highlighted.
fn search_popup(ed: &Editor, width: usize, height: usize) -> Vec<Line<'static>> {
    let Some(search) = ed.search() else {
        return Vec::new();
    };
    let candidates = ed.line_candidates();
    let selected = candidates
        .iter()
        .position(|index| *index == search.selected)
        .unwrap_or(0);
    // Keep the selection inside the visible window.
    let first = if selected < height {
        0
    } else {
        selected + 1 - height
    };
    let gutter = ed.buffer.line_count().to_string().len().max(3);
    // `{:>gutter} │ ` uses `gutter + 3` columns.
    let text_width = width.saturating_sub(gutter + 3);
    let marks = search_marks(ed);

    candidates
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(position, index)| {
            let hit = search.matches[*index];
            let is_selected = position == selected;
            let ranges = marks
                .map(|marks| marks.ranges_on(hit.line))
                .unwrap_or_default();
            let current = marks.and_then(|marks| marks.current_on(hit.line));
            popup_row(ed, hit, &ranges, current, text_width, gutter, is_selected)
        })
        .collect()
}

fn popup_row(
    ed: &Editor,
    hit: Hit,
    ranges: &[(usize, usize)],
    current: Option<(usize, usize)>,
    text_width: usize,
    gutter: usize,
    selected: bool,
) -> Line<'static> {
    let row_style = if selected {
        Style::default().bg(Color::DarkGray)
    } else {
        Style::default()
    };
    let mut spans = vec![Span::styled(
        format!("{:>gutter$} │ ", hit.line + 1, gutter = gutter),
        row_style,
    )];

    // Styled chars for the line, from the highlighter when it has them.
    let mut chars: Vec<(char, Style)> = ed
        .highlighter
        .line(hit.line)
        .iter()
        .flat_map(|(style, text)| text.chars().map(|c| (c, *style)))
        .collect();
    if chars.is_empty() && ed.buffer.line_len(hit.line) > 0 {
        chars = ed
            .buffer
            .line_text(hit.line)
            .chars()
            .map(|c| (c, Style::default()))
            .collect();
    }

    // Window the line so the match stays visible. `…` marks each clipped
    // side and costs one column, so the available room shrinks with it.
    let line_len = chars.len();
    let match_end = hit.col + ed.search_match_len();
    let mut room = text_width;
    let clip_left = text_width > 0 && match_end > text_width;
    if clip_left {
        room = room.saturating_sub(1);
    }
    if room < line_len {
        room = room.saturating_sub(1);
    }
    let offset = if clip_left {
        match_end.saturating_sub(room).min(line_len)
    } else {
        0
    };
    let end = (offset + room).min(line_len);
    let truncate = end < line_len;
    if clip_left {
        spans.push(Span::styled("…", row_style));
    }
    let mut run = String::new();
    let mut run_style: Option<Style> = None;
    for (index, (c, style)) in chars.iter().enumerate().take(end).skip(offset) {
        // A match keeps its own background, so it stays visible on the
        // selected row; other characters take the row's background.
        let style = match match_style_at(ranges, current, None, index) {
            Some(match_style) => match_style,
            None if selected => Style::default()
                .fg(style.fg.unwrap_or(Color::Reset))
                .patch(row_style),
            None => *style,
        };
        match run_style {
            Some(current) if current == style => run.push(*c),
            Some(current) => {
                spans.push(Span::styled(std::mem::take(&mut run), current));
                run.push(*c);
                run_style = Some(style);
            }
            None => {
                run.push(*c);
                run_style = Some(style);
            }
        }
    }
    if let Some(style) = run_style {
        spans.push(Span::styled(run, style));
    }
    if truncate {
        spans.push(Span::styled("…", row_style));
    }
    Line::from(spans)
}

/// Build the status bar text plus, when a prompt is waiting for typed input,
/// the column the terminal cursor should blink at.
fn status_line(ed: &Editor) -> (Line<'static>, Option<usize>) {
    let mut left = format!(" {}", ed.file_name());
    if ed.buffer.modified {
        left.push_str(" --modified--");
    }
    let mut prompt_cursor = false;
    let mode = match &ed.mode {
        Mode::Search(search) => {
            let direction = if search.forward { "" } else { " backward" };
            match search.kind {
                SearchKind::Incremental => format!("I-search{direction}: {}", search.query),
                SearchKind::Lines => {
                    let candidates = ed.line_candidates();
                    let counter = if search.query.is_empty() {
                        String::new()
                    } else if candidates.is_empty() {
                        " [no match]".to_string()
                    } else {
                        let current = candidates
                            .iter()
                            .position(|index| *index == search.selected)
                            .unwrap_or(0);
                        format!(" [{}/{}]", current + 1, candidates.len())
                    };
                    format!("Line search{direction}: {}{counter}", search.query)
                }
            }
        }
        Mode::Confirm(confirm) => confirm.prompt.clone(),
        Mode::AskFilename(prompt) => {
            prompt_cursor = true;
            format!("{FILENAME_PROMPT}{}", prompt.input)
        }
        Mode::Normal => {
            if let Some(message) = &ed.message {
                message.clone()
            } else if !ed.pending.is_empty() {
                ed.pending
                    .iter()
                    .map(|key| key.notation())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                String::new()
            }
        }
    };
    let right = format!("{}:{} ", ed.cursor.line + 1, ed.cursor.col + 1);
    // Leave one column between the message and the cursor position so the two
    // never run together on narrow terminals.
    let room = ed
        .width
        .saturating_sub(left.chars().count() + right.chars().count() + 1);
    let mode = fit_tail(&mode, room);
    let cursor = prompt_cursor.then(|| left.chars().count() + 1 + mode.chars().count());
    let padding = room.saturating_sub(mode.chars().count());
    let text = format!("{left} {mode}{}{right}", " ".repeat(padding));
    (Line::from(Span::raw(text)), cursor)
}

/// Label in front of a typed file name in the status bar.
const FILENAME_PROMPT: &str = "Save file: ";

/// Shorten `text` to `width` cells, keeping the end. Questions such as
/// `Create a/b? (y or n)` stay usable because their answer hint is at the end.
fn fit_tail(text: &str, width: usize) -> String {
    let len = text.chars().count();
    if len <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    if width == 1 {
        return "…".to_string();
    }
    let tail: String = text.chars().skip(len + 1 - width).collect();
    format!("…{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_evenly_sized_lines_with_trailing_row() {
        let rows = wrap_spans(
            &[(Style::default(), "0123456789".to_string())],
            10,
            0,
            &[],
            None,
            None,
        );
        assert_eq!(rows.len(), 2);
        assert!(rows[1].is_empty());
    }

    #[test]
    fn wraps_partial_last_row() {
        let rows = wrap_spans(
            &[(Style::default(), "0123456789abc".to_string())],
            10,
            0,
            &[],
            None,
            None,
        );
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn empty_line_has_one_row() {
        assert_eq!(wrap_spans(&[], 10, 0, &[], None, None).len(), 1);
    }

    #[test]
    fn fit_tail_keeps_the_end_of_long_messages() {
        assert_eq!(fit_tail("short", 10), "short");
        assert_eq!(fit_tail("abcdefgh", 8), "abcdefgh");
        assert_eq!(fit_tail("abcdefghij", 4), "…hij");
        assert_eq!(fit_tail("abc", 1), "…");
        assert_eq!(fit_tail("abc", 0), "");
    }
}

#[cfg(test)]
mod render_tests {
    use super::*;
    use crate::buffer::Buffer;
    use crate::config::Config;
    use crate::cursor::Cursor;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn renders_wrapped_text_without_panicking() {
        let mut ed = Editor::new(
            Buffer::from_text("fn main() {\n    println!(\"hi\");\n}\n"),
            Config::default(),
        );
        let mut terminal = Terminal::new(TestBackend::new(12, 5)).unwrap();
        ed.cursor = Cursor::new(1, 17);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(ed.width, 12);
        // 5 rows: text + rule + status leaves 3 for the buffer.
        assert_eq!(ed.height, 3);
        // The cursor row must be visible inside the text area.
        let (row, _) = ed.cursor.visual(&ed.buffer, ed.wrap_width());
        assert!(row >= ed.scroll && row < ed.scroll + ed.height);
    }

    #[test]
    fn renders_without_wrapping() {
        let config = Config {
            wrap: false,
            ..Config::default()
        };
        let mut ed = Editor::new(Buffer::from_text(&"x".repeat(40)), config);
        let mut terminal = Terminal::new(TestBackend::new(10, 3)).unwrap();
        ed.cursor = Cursor::new(0, 39);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
    }

    #[test]
    fn confirm_prompt_is_visible_in_the_status_bar() {
        let mut ed = Editor::new(Buffer::from_text("hi"), Config::default());
        ed.width = 80;
        ed.buffer.path = Some(std::path::PathBuf::from("a/b/file.txt"));
        ed.save();
        assert!(ed.is_confirming());
        let status = status_line(&ed).0.to_string();
        assert!(status.contains("Create a/b? (y or n)"), "{status}");
        assert!(status.ends_with("1:1 "), "{status}");
    }

    fn search_editor() -> Editor {
        let mut ed = Editor::new(
            Buffer::from_text("first line\nneedle here\nthird\nneedle again\n"),
            Config::default(),
        );
        ed.start_line_search(true);
        for c in "needle".chars() {
            ed.search_input(c);
        }
        ed
    }

    #[test]
    fn search_popup_lists_candidates_and_shrinks_the_text_area() {
        let mut ed = search_editor();
        assert_eq!(search_popup_height(&ed), 2);

        let backend = TestBackend::new(40, 8);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        // 8 rows: 4 text + 2 candidates + rule + status.
        assert_eq!(ed.height, 4);

        let screen: Vec<String> = (0..8)
            .map(|y| {
                (0..40)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect();
        assert!(screen[4].contains("needle here"), "{:?}", screen[4]);
        assert!(screen[5].contains("needle again"), "{:?}", screen[5]);
        assert!(screen[6].starts_with('─'), "{:?}", screen[6]);
        assert!(screen[7].contains("[1/2]"), "{:?}", screen[7]);
        assert!(screen[7].contains("Line search: needle"), "{:?}", screen[7]);
        // The selected candidate row is marked with a background.
        let selected_cell = terminal.backend().buffer()[(0, 4)].clone();
        assert_eq!(selected_cell.bg, Color::DarkGray);
        // The message line is drawn with the terminal's inverted colours.
        let status_cell = terminal.backend().buffer()[(0, 7)].clone();
        assert!(status_cell
            .modifier
            .contains(ratatui::style::Modifier::REVERSED));
    }

    fn cell(terminal: &Terminal<TestBackend>, x: u16, y: u16) -> ratatui::buffer::Cell {
        terminal.backend().buffer()[(x, y)].clone()
    }

    #[test]
    fn isearch_highlights_every_match_in_the_buffer() {
        let mut ed = Editor::new(
            Buffer::from_text("foo foo foo\nbar foo\n"),
            Config::default(),
        );
        ed.start_search(true);
        for c in "foo".chars() {
            ed.search_input(c);
        }
        let mut terminal = Terminal::new(TestBackend::new(24, 6)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        // Cursor is on the first match: bright background, bold.
        for x in 0..3 {
            let cell = cell(&terminal, x, 0);
            assert_eq!(cell.bg, Color::Indexed(11), "x={x}");
            assert!(cell.modifier.contains(Modifier::BOLD), "x={x}");
        }
        // Space is not part of a match.
        assert_ne!(cell(&terminal, 3, 0).bg, Color::Indexed(11));
        // The other two on line 0 and the one on line 1 are dimmer highlights.
        for x in [4, 5, 6, 8, 9, 10] {
            assert_eq!(cell(&terminal, x, 0).bg, Color::Indexed(3), "x={x}");
        }
        for x in 4..7 {
            assert_eq!(cell(&terminal, x, 1).bg, Color::Indexed(3), "x={x}");
        }
    }

    #[test]
    fn line_search_popup_paints_all_matches_on_a_row() {
        let mut ed = Editor::new(
            Buffer::from_text("foo foo foo\nsecond\n"),
            Config::default(),
        );
        ed.start_line_search(true);
        for c in "foo".chars() {
            ed.search_input(c);
        }
        let mut terminal = Terminal::new(TestBackend::new(24, 6)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        // 6 rows: 3 text, 1 popup row, the rule, the status line.
        let row = 3;
        // The gutter is `{:>3} │ `, i.e. six columns.
        let text_start = 6;
        for offset in [0, 4, 8] {
            let cell = cell(&terminal, text_start + offset, row);
            let expected = if offset == 0 {
                Color::Indexed(11)
            } else {
                Color::Indexed(3)
            };
            assert_eq!(cell.bg, expected, "offset={offset}");
        }
    }

    #[test]
    fn no_highlight_without_a_search() {
        let mut ed = Editor::new(Buffer::from_text("foo foo\n"), Config::default());
        assert!(search_marks(&ed).is_none());
        let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        for x in 0..3 {
            assert_eq!(cell(&terminal, x, 0).bg, Color::Reset);
        }
    }

    #[test]
    fn the_region_is_painted_across_lines_but_not_the_newline() {
        let mut ed = Editor::new(
            Buffer::from_text("alpha beta\ngamma delta\nepsilon\n"),
            Config::default(),
        );
        ed.cursor = Cursor::new(0, 6);
        ed.set_mark();
        ed.cursor = Cursor::new(1, 5);
        assert_eq!(ed.region_range(), Some((6, 16)));

        let mut terminal = Terminal::new(TestBackend::new(24, 6)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        let region_cell = cell(&terminal, 6, 0);
        assert_eq!(region_cell.bg, Color::Indexed(24));
        assert_eq!(region_cell.fg, Color::Indexed(231));
        // The line's trailing newline column stays unselected.
        assert_ne!(cell(&terminal, 10, 0).bg, Color::Indexed(24));
        // Before the mark nothing changes.
        for x in 0..6 {
            assert_ne!(cell(&terminal, x, 0).bg, Color::Indexed(24), "x={x}");
        }
        // Line 1 is selected up to the cursor and no further.
        for x in 0..5 {
            assert_eq!(cell(&terminal, x, 1).bg, Color::Indexed(24), "x={x}");
        }
        for x in 5..11 {
            assert_ne!(cell(&terminal, x, 1).bg, Color::Indexed(24), "x={x}");
        }
        // The line after the region is untouched.
        assert_ne!(cell(&terminal, 0, 2).bg, Color::Indexed(24));

        // An empty region and no mark paint nothing, as before.
        ed.cursor = ed.mark.unwrap();
        assert_eq!(ed.region_range(), None);
        ed.mark = None;
        assert_eq!(ed.region_range(), None);
    }

    #[test]
    fn isearch_shows_no_candidate_list() {
        let mut ed = Editor::new(
            Buffer::from_text("needle here\nneedle again\n"),
            Config::default(),
        );
        ed.start_search(true);
        for c in "needle".chars() {
            ed.search_input(c);
        }
        assert_eq!(search_popup_height(&ed), 0);
        let status = status_line(&ed).0.to_string();
        assert!(status.contains("I-search: needle"), "{status}");
        assert!(!status.contains("[1/2]"), "{status}");
    }

    #[test]
    fn search_without_matches_says_so_and_shows_no_popup() {
        let mut ed = Editor::new(Buffer::from_text("alpha\n"), Config::default());
        ed.start_line_search(true);
        for c in "zzz".chars() {
            ed.search_input(c);
        }
        assert_eq!(search_popup_height(&ed), 0);
        let status = status_line(&ed).0.to_string();
        assert!(status.contains("Line search: zzz [no match]"), "{status}");
    }

    #[test]
    fn search_popup_scrolls_to_keep_the_selection_visible() {
        let lines: String = (0..15).map(|i| format!("needle {}\n", i)).collect();
        let mut ed = Editor::new(Buffer::from_text(&lines), Config::default());
        ed.start_line_search(true);
        for c in "needle".chars() {
            ed.search_input(c);
        }
        for _ in 0..12 {
            ed.search_next();
        }
        assert_eq!(ed.search().unwrap().selected, 12);

        let mut terminal = Terminal::new(TestBackend::new(40, 20)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        let rows = search_popup(&ed, 40, MAX_SEARCH_ROWS);
        assert_eq!(rows.len(), MAX_SEARCH_ROWS);
        let numbered: Vec<String> = rows.iter().map(|row| row.to_string()).collect();
        // The selected row (13th candidate) is in the window, the first is not.
        assert!(
            numbered.iter().any(|row| row.contains("needle 12")),
            "{numbered:?}"
        );
        assert!(
            !numbered.iter().any(|row| row.contains("needle 0\n")),
            "{numbered:?}"
        );
    }

    #[test]
    fn long_lines_are_windowed_around_the_match() {
        let line = format!("{}needle tail", "x".repeat(60));
        let mut ed = Editor::new(Buffer::from_text(&format!("{line}\n")), Config::default());
        ed.start_line_search(true);
        for c in "needle".chars() {
            ed.search_input(c);
        }
        let rows = search_popup(&ed, 30, 1);
        let text = rows[0].to_string();
        assert!(text.contains("needle"), "{text}");
        assert!(text.contains('…'), "{text}");
    }

    #[test]
    fn filename_prompt_shows_input_and_puts_the_cursor_at_its_end() {
        let mut ed = Editor::new(Buffer::from_text("hi"), Config::default());
        ed.width = 60;
        ed.save();
        assert!(ed.is_asking_filename());
        ed.ask_filename_input('a');
        ed.ask_filename_input('b');

        let (line, cursor) = status_line(&ed);
        let text = line.to_string();
        assert!(text.contains("Save file: ab"), "{text}");
        let cursor = cursor.expect("prompt cursor");
        assert_eq!(
            cursor,
            text.find("Save file: ab").unwrap() + "Save file: ab".len()
        );

        // Rendered through ratatui the cursor lands on the status row.
        let backend = TestBackend::new(60, 4);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        let position = terminal.get_cursor_position().unwrap();
        assert_eq!(position.y, 3);
        assert_eq!(position.x as usize, cursor as u16 as usize);
    }

    #[test]
    fn long_confirm_prompt_keeps_the_answer_hint() {
        let mut ed = Editor::new(Buffer::from_text("hi"), Config::default());
        ed.width = 40;
        ed.buffer.path = Some(std::path::PathBuf::from(
            "very/long/directory/name/here/file.txt",
        ));
        ed.save();
        let status = status_line(&ed).0.to_string();
        assert!(status.contains("(y or n)"), "{status}");
        assert_eq!(status.chars().count(), 40, "{status}");
    }
}
