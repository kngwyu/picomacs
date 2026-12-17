use crate::display;
use crate::editor::{Editor, Hit, Mode, SearchKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

/// Draw the text area, cursor, and the modeline plus message line at the
/// bottom.
pub fn draw(frame: &mut Frame, ed: &mut Editor) {
    ed.refresh_highlight();

    let area = frame.area();
    ed.width = area.width as usize;
    if area.height < 2 || area.width == 0 {
        return;
    }

    // Candidate lists (search lines or yank history) take rows from the text
    // area rather than covering it, so the cursor stays visible above them.
    let popup_height = popup_height(ed).min(area.height.saturating_sub(3) as usize);
    let [text_area, popup_area, modeline_area, message_area] = Layout::vertical([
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
    // cursor so long lines stay usable. Scrolling is in display cells and
    // snapped to a grapheme boundary so slices and cursor placement agree.
    let hscroll = if wrap == 0 {
        let width = text_area.width as usize;
        let text = ed.buffer.line_text(ed.cursor.line);
        let cursor_cell = display::char_to_cell(&text, ed.cursor.col);
        let raw = if cursor_cell >= width {
            cursor_cell + 1 - width.max(1)
        } else {
            0
        };
        display::snap_cell_ceil(&text, raw)
    } else {
        0
    };

    let lines = visible_lines(ed, wrap, hscroll);
    frame.render_widget(Paragraph::new(lines), text_area);

    if popup_height > 0 {
        let popup = if ed.is_yank_history() {
            yank_history_popup(ed, popup_area.width as usize, popup_height)
        } else {
            search_popup(ed, popup_area.width as usize, popup_height)
        };
        frame.render_widget(Paragraph::new(popup), popup_area);
    }

    // The modeline carries the buffer name, point and the major mode; the
    // message line under it carries prompts and messages.
    frame.render_widget(
        Paragraph::new(modeline_line(ed)).style(modeline_style(ed)),
        modeline_area,
    );
    let (message, prompt_cursor) = message_line(ed);
    frame.render_widget(Paragraph::new(message), message_area);

    // A prompt takes the cursor in the message line; otherwise it marks the
    // buffer position.
    match prompt_cursor {
        Some(offset) => {
            let x = message_area.x + offset.min(ed.width.saturating_sub(1)) as u16;
            frame.set_cursor_position((x, message_area.y));
        }
        None => {
            let (row, col) = ed.cursor.visual(&ed.buffer, wrap);
            let y = text_area.y + row.saturating_sub(ed.scroll) as u16;
            let x = text_area.x
                + col
                    .saturating_sub(hscroll)
                    .min(text_area.width.saturating_sub(1) as usize) as u16;
            frame.set_cursor_position((x, y.min(message_area.y.saturating_sub(1))));
        }
    }
}

fn visible_lines(ed: &Editor, wrap: usize, hscroll: usize) -> Vec<Line<'static>> {
    let marks = search_marks(ed);
    let region = ed.region_range();
    let show_tabs = ed.config.show_tabs;
    let height = ed.height;
    let line_count = ed.buffer.line_count();
    let mut out: Vec<Line<'static>> = Vec::new();

    // Locate the logical line and intra-line row that `scroll` points at.
    let mut acc = 0;
    let mut start_line = 0;
    let mut skip = 0;
    for line in 0..line_count {
        let text = ed.buffer.line_text(line);
        let rows = display::wrapped_rows(&text, wrap);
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
            wrap_spans(&plain, wrap, hscroll, &ranges, current, region, show_tabs)
        } else {
            wrap_spans(styles, wrap, hscroll, &ranges, current, region, show_tabs)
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
    show_tabs: bool,
) -> Vec<Vec<Span<'static>>> {
    let mut chars: Vec<(char, Style)> = Vec::new();
    let mut col = 0;
    for (style, text) in spans {
        for c in text.chars() {
            let style = match_style_at(ranges, current, region, col).unwrap_or(*style);
            chars.push(display_char(c, style, show_tabs));
            col += 1;
        }
    }

    let line_text: String = chars.iter().map(|(c, _)| *c).collect();
    let mut rows: Vec<Vec<(char, Style)>> = Vec::new();
    if wrap == 0 {
        let start_cell = display::snap_cell_ceil(&line_text, hscroll);
        let start_col = display::cell_to_char(&line_text, start_cell);
        rows.push(chars[chars.len().min(start_col)..].to_vec());
    } else {
        for (start, end) in display::wrap_ranges(&line_text, wrap) {
            let start = start.min(chars.len());
            let end = end.min(chars.len());
            rows.push(chars[start..end].to_vec());
        }
    }
    rows.into_iter().map(spans_from_chars).collect()
}

/// One cell of text: a tab never widens, because the layout and cursor math
/// count one cell per char. With `show_tabs` it is drawn as `»` and dimmed so
/// the marker is distinguishable from a `»` that is really in the text.
fn display_char(c: char, style: Style, show_tabs: bool) -> (char, Style) {
    if c != '\t' {
        return (c, style);
    }
    if show_tabs {
        ('»', style.add_modifier(Modifier::DIM))
    } else {
        (' ', style)
    }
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

/// The modeline uses the theme's `line_highlight` background and `foreground`
/// text colour.
fn modeline_style(ed: &Editor) -> Style {
    let colors = ed.highlighter.colors();
    Style::default()
        .fg(colors.foreground)
        .bg(colors.line_highlight)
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

/// Most yank-history rows shown at once; the list scrolls beyond that.
const MAX_YANK_ROWS: usize = 10;

fn yank_history_popup_height(ed: &Editor) -> usize {
    if ed.is_yank_history() {
        ed.yank_candidates().len().min(MAX_YANK_ROWS)
    } else {
        0
    }
}

fn popup_height(ed: &Editor) -> usize {
    if ed.is_yank_history() {
        yank_history_popup_height(ed)
    } else {
        search_popup_height(ed)
    }
}

/// One row per yank-history entry, most recent at the top and least recent at
/// the bottom. Newlines are shown as `↵` so each entry fits on one row.
fn yank_history_popup(ed: &Editor, width: usize, height: usize) -> Vec<Line<'static>> {
    let Some(history) = ed.yank_history() else {
        return Vec::new();
    };
    let candidates = ed.yank_candidates();
    if candidates.is_empty() || height == 0 {
        return Vec::new();
    }
    let selected = history.selected.min(candidates.len() - 1);
    let first = if selected < height {
        0
    } else {
        selected + 1 - height
    };
    let gutter = candidates.len().to_string().len().max(3);
    // `{:>gutter} │ ` uses `gutter + 3` columns.
    let text_width = width.saturating_sub(gutter + 3);
    candidates
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(position, index)| {
            yank_history_row(
                &ed.kill_ring[*index],
                text_width,
                gutter,
                position + 1,
                position == selected,
                ed.config.show_tabs,
            )
        })
        .collect()
}

fn yank_history_row(
    text: &str,
    width: usize,
    gutter: usize,
    rank: usize,
    selected: bool,
    show_tabs: bool,
) -> Line<'static> {
    let row_style = if selected {
        Style::default().bg(Color::DarkGray)
    } else {
        Style::default()
    };
    let mut shown = String::new();
    for c in text.chars() {
        match c {
            '\n' => shown.push('↵'),
            '\r' => {}
            '\t' if show_tabs => shown.push('»'),
            '\t' => shown.push(' '),
            c if c.is_control() => shown.push(' '),
            c => shown.push(c),
        }
    }
    let shown = fit_popup_text(&shown, width);
    Line::from(vec![
        Span::styled(format!("{:>gutter$} │ ", rank, gutter = gutter), row_style),
        Span::styled(shown, row_style),
    ])
}

/// Shorten a single popup line to `width` cells on a grapheme boundary,
/// marking the clipped end with `…`.
fn fit_popup_text(text: &str, width: usize) -> String {
    if display::display_width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let (start, end) = display::slice_cells(text, 0, width - 1);
    let mut out: String = text.chars().skip(start).take(end - start).collect();
    out.push('…');
    out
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
            popup_row(
                ed,
                search.matches[*index],
                marks,
                text_width,
                gutter,
                position == selected,
                ed.config.show_tabs,
            )
        })
        .collect()
}

fn popup_row(
    ed: &Editor,
    hit: Hit,
    marks: Option<Marks>,
    text_width: usize,
    gutter: usize,
    selected: bool,
    show_tabs: bool,
) -> Line<'static> {
    let ranges = marks
        .map(|marks| marks.ranges_on(hit.line))
        .unwrap_or_default();
    let current = marks.and_then(|marks| marks.current_on(hit.line));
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

    // Window the line in display cells so the match stays visible. `…` marks
    // each clipped side and costs one cell; slices stop on grapheme
    // boundaries so wide characters are never split.
    let line_text: String = chars.iter().map(|(c, _)| *c).collect();
    let line_len = chars.len();
    let match_end = (hit.col + ed.search_match_len()).min(line_len);
    let match_end_cell = display::char_to_cell(&line_text, match_end);
    let total_cells = display::display_width(&line_text);
    let (offset, end, clip_left, clip_right) = match (total_cells > text_width, text_width) {
        (false, _) => (0, line_len, false, false),
        (true, 0) => (0, 0, false, false),
        (true, 1) => (0, 0, false, true),
        (true, width) if match_end_cell < width => {
            let (_, end) = display::slice_cells(&line_text, 0, width - 1);
            (0, end, false, true)
        }
        (true, width) => {
            let avail = width - 1;
            let start_cell =
                display::snap_cell_ceil(&line_text, match_end_cell.saturating_sub(avail));
            if start_cell + avail >= total_cells {
                (
                    display::cell_to_char(&line_text, start_cell),
                    line_len,
                    true,
                    false,
                )
            } else {
                let capacity = width - 2;
                let start_cell =
                    display::snap_cell_ceil(&line_text, match_end_cell.saturating_sub(capacity));
                let start_col = display::cell_to_char(&line_text, start_cell);
                let (start, end) = display::slice_cells(&line_text, start_col, capacity);
                (start, end, true, true)
            }
        }
    };
    if clip_left {
        spans.push(Span::styled("…", row_style));
    }
    let mut run = String::new();
    let mut run_style: Option<Style> = None;
    for (index, (c, style)) in chars.iter().enumerate().take(end).skip(offset) {
        // A match keeps its own background, so it stays visible on the
        // selected row; other characters take the row's background.
        let style = match match_style_at(&ranges, current, None, index) {
            Some(match_style) => match_style,
            None if selected => Style::default()
                .fg(style.fg.unwrap_or(Color::Reset))
                .patch(row_style),
            None => *style,
        };
        let (c, style) = display_char(*c, style, show_tabs);
        match run_style {
            Some(current) if current == style => run.push(c),
            Some(current) => {
                spans.push(Span::styled(std::mem::take(&mut run), current));
                run.push(c);
                run_style = Some(style);
            }
            None => {
                run.push(c);
                run_style = Some(style);
            }
        }
    }
    if let Some(style) = run_style {
        spans.push(Span::styled(run, style));
    }
    if clip_right {
        spans.push(Span::styled("…", row_style));
    }
    Line::from(spans)
}

/// Width of the modeline scrollbar in cells (mlscroll's default).
const MLSCROLL_WIDTH: usize = 12;

/// A modeline segment and the style it should be drawn with.
struct Segment {
    text: String,
    style: Style,
}

/// The modeline scrollbar (mlscroll's terminal layout): three background
/// bands for the rows above, visible in the window, and below. The track uses
/// the terminal's own background and the thumb an ANSI palette colour, like
/// mlscroll's terminal UI. It is purely visual: no mouse handling.
fn scrollbar_parts(ed: &Editor) -> (usize, usize, usize) {
    let wrap = ed.wrap_width();
    let total: usize = (0..ed.buffer.line_count())
        .map(|line| display::wrapped_rows(&ed.buffer.line_text(line), wrap))
        .sum();
    let total = total.max(1);
    let above = ed.scroll.min(total);
    let visible = ed.height.min(total - above);
    let below = total - above - visible;
    let width = MLSCROLL_WIDTH;

    let current = ((width as f64 * visible as f64 / total as f64).round() as usize).clamp(1, width);
    let outside = above + below;
    let left = if outside == 0 {
        0
    } else {
        (((width - current) as f64 * above as f64 / outside as f64).round() as usize)
            .min(width - current)
    };
    let right = width - current - left;
    (left, current, right)
}

/// The modeline scrollbar uses the theme's `background` for its track and
/// `accent` for its thumb.
fn scrollbar_track_style(colors: crate::syntax::ThemeColors) -> Style {
    Style::default().fg(colors.background).bg(colors.background)
}

fn scrollbar_thumb_style(colors: crate::syntax::ThemeColors) -> Style {
    Style::default().fg(colors.accent).bg(colors.accent)
}

/// Shorten styled segments to `width` cells, keeping their start and marking
/// the clipped end with `…` on a grapheme boundary.
fn fit_head_segments(segments: Vec<Segment>, width: usize) -> Vec<Segment> {
    let total: usize = segments
        .iter()
        .map(|segment| display::display_width(&segment.text))
        .sum();
    if total <= width {
        return segments;
    }
    if width == 0 {
        return Vec::new();
    }
    let limit = width - 1;
    let mut out = Vec::new();
    let mut used = 0;
    for segment in segments {
        let segment_width = display::display_width(&segment.text);
        if used + segment_width <= limit {
            if !segment.text.is_empty() {
                out.push(segment);
            }
            used += segment_width;
        } else {
            let remaining = limit - used;
            if remaining > 0 {
                let (start, end) = display::slice_cells(&segment.text, 0, remaining);
                let text: String = segment.text.chars().skip(start).take(end - start).collect();
                if !text.is_empty() {
                    out.push(Segment {
                        text,
                        style: segment.style,
                    });
                }
            }
            break;
        }
    }
    out.push(Segment {
        text: "…".to_string(),
        style: Style::default(),
    });
    out
}

/// The modeline: ` file row:col <scrollbar> percent%` on the left, the
/// detected syntax ("major mode") flush right, e.g.
/// `doom-modeline-core.el 1344:15 <bar> 72% Elisp`.
/// On terminals too narrow for both, the left part is shortened first.
fn modeline_line(ed: &Editor) -> Line<'static> {
    let mut prefix = format!(" {}", ed.file_name());
    if ed.buffer.modified {
        prefix.push_str(" *");
    }
    prefix.push_str(&format!(" {}:{} ", ed.cursor.line + 1, ed.cursor.col + 1,));
    let (left, current, right) = scrollbar_parts(ed);
    let colors = ed.highlighter.colors();
    let mut segments = vec![
        Segment {
            text: prefix,
            style: Style::default(),
        },
        Segment {
            text: " ".repeat(left),
            style: scrollbar_track_style(colors),
        },
        Segment {
            text: " ".repeat(current),
            style: scrollbar_thumb_style(colors),
        },
        Segment {
            text: " ".repeat(right),
            style: scrollbar_track_style(colors),
        },
        Segment {
            text: format!(" {}%", percent_of_buffer(ed)),
            style: Style::default(),
        },
    ];
    let right = format!("{} ", ed.highlighter.syntax_name());

    let width = ed.width.max(1);
    let right_len = display::display_width(&right);
    let left_width: usize = segments
        .iter()
        .map(|segment| display::display_width(&segment.text))
        .sum();
    if right_len >= width {
        segments.clear();
    } else if left_width > width - right_len {
        segments = fit_head_segments(segments, width - right_len);
    }
    let left_width: usize = segments
        .iter()
        .map(|segment| display::display_width(&segment.text))
        .sum();
    let padding = width.saturating_sub(left_width + right_len);

    let mut spans: Vec<Span<'static>> = segments
        .into_iter()
        .map(|segment| Span::styled(segment.text, segment.style))
        .collect();
    spans.push(Span::raw(" ".repeat(padding)));
    spans.push(Span::raw(right));
    Line::from(spans)
}

/// Percentage of the buffer above point, by line: `0%` on the first line and
/// `100%` on the last one, like Emacs' `%p`.
fn percent_of_buffer(ed: &Editor) -> usize {
    let lines = ed.buffer.line_count();
    if lines <= 1 {
        return 100;
    }
    ed.cursor.line * 100 / (lines - 1)
}

/// The message line: the active prompt, the last message, or the keys of a
/// pending sequence. Also returns the column the terminal cursor should blink
/// at while a prompt is waiting for typed input.
fn message_line(ed: &Editor) -> (Line<'static>, Option<usize>) {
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
        Mode::YankHistory(history) => {
            prompt_cursor = true;
            let candidates = ed.yank_candidates();
            let counter = if candidates.is_empty() {
                " [no match]".to_string()
            } else {
                let current = history.selected.min(candidates.len() - 1);
                format!(" [{}/{}]", current + 1, candidates.len())
            };
            format!("Yank: {}{counter}", history.query)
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
    // A leading space keeps the message off the terminal edge, and the width
    // is capped so a long question keeps its answer hint at the end.
    let mode = fit_tail(&mode, ed.width.saturating_sub(1));
    let cursor = prompt_cursor.then(|| 1 + display::display_width(&mode));
    (Line::from(Span::raw(format!(" {mode}"))), cursor)
}

/// Label in front of a typed file name in the message line.
const FILENAME_PROMPT: &str = "Save file: ";

/// Shorten `text` to `width` cells, keeping the end. Questions such as
/// `Create a/b? (y or n)` stay usable because their answer hint is at the end.
fn fit_tail(text: &str, width: usize) -> String {
    display::truncate_tail(text, width)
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
            true,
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
            true,
        );
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn empty_line_has_one_row() {
        assert_eq!(wrap_spans(&[], 10, 0, &[], None, None, true).len(), 1);
    }

    #[test]
    fn a_tab_keeps_one_cell_and_shows_a_marker() {
        let line = [(Style::default(), "\t\tx\t".to_string())];
        let rows = wrap_spans(&line, 0, 0, &[], None, None, true);
        let text: String = rows[0].iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(text, "»»x»");
        // Three tabs and one char, so wrapping at 4 keeps a single row.
        assert_eq!(wrap_spans(&line, 4, 0, &[], None, None, true).len(), 2);
    }

    #[test]
    fn a_tab_is_blank_without_show_tabs() {
        let line = [(Style::default(), "\tx".to_string())];
        let rows = wrap_spans(&line, 0, 0, &[], None, None, false);
        let text: String = rows[0].iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(text, " x");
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
    fn a_tab_is_drawn_as_one_marked_cell() {
        let mut ed = Editor::new(Buffer::from_text("\t\"id\": 1\n"), Config::default());
        let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
        // One past the tab: the marker must not shift the following text.
        ed.cursor = Cursor::new(0, 1);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        let text: String = (0..6)
            .map(|x| cell(&terminal, x, 0).symbol().to_string())
            .collect();
        assert_eq!(text, "»\"id\":");
        assert_eq!(terminal.get_cursor_position().unwrap(), (1, 0).into());
    }

    #[test]
    fn confirm_prompt_is_visible_in_the_message_line() {
        let mut ed = Editor::new(Buffer::from_text("hi"), Config::default());
        ed.width = 80;
        ed.buffer.path = Some(std::path::PathBuf::from("a/b/file.txt"));
        ed.save();
        assert!(ed.is_confirming());
        let message = message_line(&ed).0.to_string();
        assert!(message.contains("Create a/b? (y or n)"), "{message}");
        // The modeline keeps showing the position while the question is open.
        let modeline = modeline_line(&ed).to_string();
        assert!(modeline.contains("1:1"), "{modeline}");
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
    fn yank_history_popup_lists_recent_entries_from_top_to_bottom() {
        let mut ed = Editor::new(Buffer::from_text("body\n"), Config::default());
        ed.kill_ring = vec![
            "oldest".to_string(),
            "middle".to_string(),
            "newest".to_string(),
        ];
        ed.start_yank_pop();
        let message = message_line(&ed).0.to_string();
        assert!(message.contains("Yank: "), "{message}");
        assert!(message.contains("[1/3]"), "{message}");

        let mut terminal = Terminal::new(TestBackend::new(30, 8)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        // 8 rows: 3 text + 3 history rows + modeline + message line.
        assert_eq!(ed.height, 3);
        let screen: Vec<String> = (0..8).map(|y| row_text(&terminal, y, 30)).collect();
        assert!(screen[3].contains("newest"), "{:?}", screen[3]);
        assert!(screen[4].contains("middle"), "{:?}", screen[4]);
        assert!(screen[5].contains("oldest"), "{:?}", screen[5]);
        // Top (most recent) row is selected by default.
        assert_eq!(cell(&terminal, 0, 3).bg, Color::DarkGray);
        assert_ne!(cell(&terminal, 0, 4).bg, Color::DarkGray);
        assert!(screen[7].contains("Yank:"), "{:?}", screen[7]);
        assert!(screen[7].contains("[1/3]"), "{:?}", screen[7]);

        // Moving down selects the next older entry and previews it.
        ed.yank_history_next();
        assert!(
            ed.buffer.text().starts_with("middle"),
            "{}",
            ed.buffer.text()
        );
        let rows = yank_history_popup(&ed, 30, MAX_YANK_ROWS);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].to_string(), "  1 │ newest");
        assert_eq!(rows[1].to_string(), "  2 │ middle");
        assert_eq!(rows[2].to_string(), "  3 │ oldest");
    }

    #[test]
    fn yank_history_popup_shows_newlines_inline_and_filter_no_match() {
        let mut ed = Editor::new(Buffer::from_text(""), Config::default());
        ed.kill_ring = vec!["first line\nsecond line".to_string()];
        ed.start_yank_pop();
        let rows = yank_history_popup(&ed, 24, MAX_YANK_ROWS);
        let text = rows[0].to_string();
        assert!(text.contains("first line↵second"), "{text}");
        ed.yank_history_input('z');
        assert!(ed.yank_candidates().is_empty());
        assert!(yank_history_popup(&ed, 24, MAX_YANK_ROWS).is_empty());
        let message = message_line(&ed).0.to_string();
        assert!(message.contains("Yank: z [no match]"), "{message}");
    }

    #[test]
    fn search_popup_lists_candidates_and_shrinks_the_text_area() {
        let mut ed = search_editor();
        assert_eq!(search_popup_height(&ed), 2);

        let backend = TestBackend::new(46, 8);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        // 8 rows: 4 text + 2 candidates + rule + status.
        assert_eq!(ed.height, 4);

        let screen: Vec<String> = (0..8)
            .map(|y| {
                (0..46)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect();
        assert!(screen[4].contains("needle here"), "{:?}", screen[4]);
        assert!(screen[5].contains("needle again"), "{:?}", screen[5]);
        // Row 6 is the modeline, row 7 the message line.
        assert!(screen[6].contains("[No Name]"), "{:?}", screen[6]);
        assert!(screen[6].contains('%'), "{:?}", screen[6]);
        assert!(screen[6].ends_with("Plain Text "), "{:?}", screen[6]);
        assert!(screen[7].contains("Line search: needle"), "{:?}", screen[7]);
        // The selected candidate row is marked with a background.
        let selected_cell = terminal.backend().buffer()[(0, 4)].clone();
        assert_eq!(selected_cell.bg, Color::DarkGray);
        // The modeline uses the theme's line_highlight/foreground colours.
        let colors = ed.highlighter.colors();
        let modeline_cell = terminal.backend().buffer()[(0, 6)].clone();
        assert_eq!(modeline_cell.bg, colors.line_highlight);
        assert_eq!(modeline_cell.fg, colors.foreground);
        // The message line under it keeps the terminal's own colours.
        let message_cell = terminal.backend().buffer()[(0, 7)].clone();
        assert_eq!(message_cell.bg, Color::Reset);
        assert_eq!(message_cell.fg, Color::Reset);
    }

    fn cell(terminal: &Terminal<TestBackend>, x: u16, y: u16) -> ratatui::buffer::Cell {
        terminal.backend().buffer()[(x, y)].clone()
    }

    fn row_text(terminal: &Terminal<TestBackend>, y: u16, width: u16) -> String {
        (0..width)
            .map(|x| terminal.backend().buffer()[(x, y)].symbol().to_string())
            .collect()
    }

    #[test]
    fn modeline_shows_name_position_percentage_and_mode() {
        let mut ed = Editor::new(Buffer::from_text("a\nb\nc\nd\ne\n"), Config::default());
        ed.buffer.path = Some(std::path::PathBuf::from("dir/file.rs"));
        ed.highlighter.set_path(ed.buffer.path.as_deref());
        ed.cursor = Cursor::new(2, 0);
        let mut terminal = Terminal::new(TestBackend::new(40, 8)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        // 8 rows: text, modeline, message line.
        let modeline = row_text(&terminal, 6, 40);
        // The scrollbar sits between the position and the percentage.
        assert!(modeline.starts_with(" file.rs 3:1 "), "{modeline}");
        assert!(modeline.contains("              40%"), "{modeline}");
        // The mode name is flush right, with no padding after it.
        assert!(modeline.ends_with("Rust "), "{modeline}");
        assert_eq!(modeline.chars().count(), 40, "{modeline}");
        // The whole buffer is visible, so the 12-cell bar is entirely thumb.
        let colors = ed.highlighter.colors();
        let bar_start = " file.rs 3:1 ".len();
        for x in bar_start..bar_start + MLSCROLL_WIDTH {
            let bar_cell = cell(&terminal, x as u16, 6);
            assert_eq!(bar_cell.symbol(), " ");
            assert_eq!(bar_cell.bg, colors.accent, "x={x}");
        }
        // The text around it uses the modeline background and foreground.
        let text_cell = cell(&terminal, 0, 6);
        assert_eq!(text_cell.bg, colors.line_highlight);
        assert_eq!(text_cell.fg, colors.foreground);
        // The message line below keeps the terminal's own colours.
        let message = cell(&terminal, 0, 7);
        assert_eq!(message.bg, Color::Reset);
        assert_eq!(message.fg, Color::Reset);
        assert_eq!(message.symbol(), " ");
    }

    #[test]
    fn scrollbar_bands_show_rows_above_visible_and_below() {
        let lines: String = (0..20).map(|i| format!("line {i}\n")).collect();
        let mut ed = Editor::new(Buffer::from_text(&lines), Config::default());
        ed.width = 80;
        // Trailing newline gives 21 logical lines; 20 short ones plus an empty.
        assert_eq!(ed.buffer.line_count(), 21);
        ed.height = 5;
        ed.scroll = 0;
        let (left, current, right) = scrollbar_parts(&ed);
        assert_eq!(
            current,
            ((MLSCROLL_WIDTH as f64 * 5.0 / 21.0).round()) as usize
        );
        assert_eq!(left, 0);
        assert_eq!(left + current + right, MLSCROLL_WIDTH);

        // In the middle the remaining width is split by rows above/below.
        ed.scroll = 8;
        let (left, current, right) = scrollbar_parts(&ed);
        assert_eq!(left + current + right, MLSCROLL_WIDTH);
        assert!(left > 0 && right > 0, "{left} {current} {right}");

        // At the bottom all of the track is above the thumb.
        ed.scroll = 16;
        let (left, current, right) = scrollbar_parts(&ed);
        assert_eq!(
            current,
            ((MLSCROLL_WIDTH as f64 * 5.0 / 21.0).round()) as usize
        );
        assert_eq!(right, 0);
        assert_eq!(left + current, MLSCROLL_WIDTH);

        // Whole buffer visible: the thumb fills the bar.
        ed.height = 30;
        ed.scroll = 0;
        assert_eq!(scrollbar_parts(&ed), (0, MLSCROLL_WIDTH, 0));

        // Tiny windows still keep at least one cell of thumb.
        let lines: String = (0..1000).map(|i| format!("line {i}\n")).collect();
        let mut ed = Editor::new(Buffer::from_text(&lines), Config::default());
        ed.width = 80;
        ed.height = 1;
        ed.scroll = 500;
        let (left, current, right) = scrollbar_parts(&ed);
        assert_eq!(current, 1);
        assert_eq!(left + current + right, MLSCROLL_WIDTH);
    }

    #[test]
    fn modeline_scrollbar_uses_track_and_thumb_styles() {
        let lines: String = (0..30).map(|i| format!("line {i}\n")).collect();
        let mut ed = Editor::new(Buffer::from_text(&lines), Config::default());
        ed.buffer.path = Some(std::path::PathBuf::from("x.rs"));
        ed.highlighter.set_path(ed.buffer.path.as_deref());
        ed.width = 60;
        ed.height = 5;
        ed.scroll = 10;
        ed.cursor = Cursor::new(10, 0);

        let mut terminal = Terminal::new(TestBackend::new(60, 8)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        // Draw refreshes the text-area height and cursor visibility.
        let (left, current, right) = scrollbar_parts(&ed);
        assert_eq!(left + current + right, MLSCROLL_WIDTH);
        assert!(left > 0 && right > 0, "{left} {current} {right}");
        let colors = ed.highlighter.colors();
        let bar_start = " x.rs 11:1 ".len();
        for x in bar_start..bar_start + left {
            let track = cell(&terminal, x as u16, 6);
            assert_eq!(track.bg, colors.background, "left track x={x}");
        }
        for x in bar_start + left..bar_start + left + current {
            let thumb = cell(&terminal, x as u16, 6);
            assert_eq!(thumb.bg, colors.accent, "thumb x={x}");
        }
        for x in bar_start + left + current..bar_start + MLSCROLL_WIDTH {
            let track = cell(&terminal, x as u16, 6);
            assert_eq!(track.bg, colors.background, "right track x={x}");
        }
        // Percentage follows the bar.
        let modeline = modeline_line(&ed).to_string();
        let after_bar = bar_start + MLSCROLL_WIDTH;
        let expected = format!(" {}%", percent_of_buffer(&ed));
        assert!(modeline[after_bar..].starts_with(&expected), "{modeline:?}");
    }

    #[test]
    fn modeline_percentage_spans_the_buffer() {
        let mut ed = Editor::new(Buffer::from_text("a\nb\nc\nd\ne\n"), Config::default());
        ed.width = 60;
        // `a\nb\nc\nd\ne\n` has a sixth, empty line after the last newline.
        assert_eq!(ed.buffer.line_count(), 6);
        assert_eq!(percent_of_buffer(&ed), 0);
        ed.cursor = Cursor::new(5, 0);
        assert_eq!(percent_of_buffer(&ed), 100);
        ed.cursor = Cursor::new(1, 0);
        assert_eq!(percent_of_buffer(&ed), 20);
        // A buffer whose trailing newline leaves nothing after it.
        let ed = Editor::new(Buffer::from_text("only"), Config::default());
        assert_eq!(percent_of_buffer(&ed), 100);
    }

    #[test]
    fn modeline_marks_a_modified_buffer() {
        let mut ed = Editor::new(Buffer::from_text("ab"), Config::default());
        ed.buffer.path = Some(std::path::PathBuf::from("x.py"));
        ed.highlighter.set_path(ed.buffer.path.as_deref());
        ed.width = 60;
        assert!(!modeline_line(&ed).to_string().contains('*'));
        ed.buffer.modified = true;
        let modeline = modeline_line(&ed).to_string();
        assert!(modeline.starts_with(" x.py * 1:1"), "{modeline}");
    }

    #[test]
    fn narrow_modeline_shortens_the_name_first() {
        let mut ed = Editor::new(Buffer::from_text("a\nb\n"), Config::default());
        ed.buffer.path = Some(std::path::PathBuf::from("a-very-long-file-name.rs"));
        ed.highlighter.set_path(ed.buffer.path.as_deref());
        ed.width = 16;
        let modeline = modeline_line(&ed).to_string();
        assert_eq!(modeline.chars().count(), 16, "{modeline}");
        assert!(modeline.ends_with("Rust "), "{modeline}");
        assert!(modeline.contains('…'), "{modeline}");

        // When not even the mode name fits, the left side is dropped and the
        // terminal clips the rest.
        ed.buffer.path = Some(std::path::PathBuf::from("a.rs"));
        ed.highlighter.set_path(ed.buffer.path.as_deref());
        ed.width = 4;
        assert_eq!(modeline_line(&ed).to_string(), "Rust ");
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
        let message = message_line(&ed).0.to_string();
        assert!(message.contains("I-search: needle"), "{message}");
        assert!(!message.contains("[1/2]"), "{message}");
    }

    #[test]
    fn search_without_matches_says_so_and_shows_no_popup() {
        let mut ed = Editor::new(Buffer::from_text("alpha\n"), Config::default());
        ed.start_line_search(true);
        for c in "zzz".chars() {
            ed.search_input(c);
        }
        assert_eq!(search_popup_height(&ed), 0);
        let message = message_line(&ed).0.to_string();
        assert!(message.contains("Line search: zzz [no match]"), "{message}");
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

        let (line, cursor) = message_line(&ed);
        let text = line.to_string();
        assert!(text.contains("Save file: ab"), "{text}");
        let cursor = cursor.expect("prompt cursor");
        assert_eq!(
            cursor,
            text.find("Save file: ab").unwrap() + "Save file: ab".len()
        );

        // Rendered through ratatui the cursor lands on the message row.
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
        let message = message_line(&ed).0.to_string();
        assert!(message.contains("(y or n)"), "{message}");
        assert_eq!(message.chars().count(), 40, "{message}");
    }

    #[test]
    fn japanese_cursor_matches_wide_cells_before_and_after_point() {
        let mut ed = Editor::new(Buffer::from_text("aあb\n"), Config::default());
        let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();

        // Point after あ: logical col 2, display cell 3.
        ed.cursor = Cursor::new(0, 2);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(terminal.get_cursor_position().unwrap(), (3, 0).into());
        assert_eq!(cell(&terminal, 0, 0).symbol(), "a");
        assert_eq!(cell(&terminal, 1, 0).symbol(), "あ");
        assert_eq!(cell(&terminal, 3, 0).symbol(), "b");

        // Point before あ.
        ed.cursor = Cursor::new(0, 1);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(terminal.get_cursor_position().unwrap(), (1, 0).into());

        // Point after b at EOL.
        ed.cursor = Cursor::new(0, 3);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(terminal.get_cursor_position().unwrap(), (4, 0).into());
    }

    #[test]
    fn japanese_text_wraps_between_graphemes_with_correct_cursor_rows() {
        let mut ed = Editor::new(Buffer::from_text("aあb\n"), Config::default());
        let mut terminal = Terminal::new(TestBackend::new(2, 6)).unwrap();

        // Width 2: rows are "a", "あ", "b".
        ed.cursor = Cursor::new(0, 1);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(cell(&terminal, 0, 0).symbol(), "a");
        assert_eq!(cell(&terminal, 0, 1).symbol(), "あ");
        assert_eq!(cell(&terminal, 0, 2).symbol(), "b");
        assert_eq!(terminal.get_cursor_position().unwrap(), (0, 1).into());

        ed.cursor = Cursor::new(0, 2);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(terminal.get_cursor_position().unwrap(), (0, 2).into());

        ed.cursor = Cursor::new(0, 3);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(terminal.get_cursor_position().unwrap(), (1, 2).into());
    }

    #[test]
    fn no_wrap_hscrolls_in_cells_and_snaps_to_grapheme_boundaries() {
        let config = Config {
            wrap: false,
            ..Config::default()
        };
        let mut ed = Editor::new(Buffer::from_text("あいうえお\n"), config);
        let mut terminal = Terminal::new(TestBackend::new(4, 4)).unwrap();

        // Point before お: cell 8. Raw hscroll 5 falls inside う, so it snaps
        // to cell 6 (start of え), slicing at char 3.
        ed.cursor = Cursor::new(0, 4);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(cell(&terminal, 0, 0).symbol(), "え");
        assert_eq!(cell(&terminal, 2, 0).symbol(), "お");
        assert_eq!(terminal.get_cursor_position().unwrap(), (2, 0).into());

        // Point at EOL: cell 10, raw hscroll 7 snaps to 8 (start of お).
        ed.cursor = Cursor::new(0, 5);
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(cell(&terminal, 0, 0).symbol(), "お");
        assert_eq!(terminal.get_cursor_position().unwrap(), (2, 0).into());
    }

    #[test]
    fn japanese_search_highlights_matches_by_logical_columns() {
        let mut ed = Editor::new(Buffer::from_text("あいう あいう\n"), Config::default());
        ed.start_search(true);
        for c in "あい".chars() {
            ed.search_input(c);
        }
        let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        // Current match あい at cells 0 and 2.
        assert_eq!(cell(&terminal, 0, 0).symbol(), "あ");
        assert_eq!(cell(&terminal, 2, 0).symbol(), "い");
        for x in [0, 2] {
            assert_eq!(cell(&terminal, x, 0).bg, Color::Indexed(11), "x={x}");
        }
        // Other occurrence at cells 7 and 9.
        for x in [7, 9] {
            assert_eq!(cell(&terminal, x, 0).bg, Color::Indexed(3), "x={x}");
        }
        // う is not part of a match.
        assert_ne!(cell(&terminal, 4, 0).bg, Color::Indexed(3));
        assert_ne!(cell(&terminal, 4, 0).bg, Color::Indexed(11));
    }

    #[test]
    fn japanese_region_covers_whole_wide_characters() {
        let mut ed = Editor::new(Buffer::from_text("aあb\n"), Config::default());
        ed.cursor = Cursor::new(0, 1);
        ed.set_mark();
        ed.cursor = Cursor::new(0, 2);
        assert_eq!(ed.region_range(), Some((1, 2)));

        let mut terminal = Terminal::new(TestBackend::new(20, 4)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        let selected = cell(&terminal, 1, 0);
        assert_eq!(selected.symbol(), "あ");
        assert_eq!(selected.bg, Color::Indexed(24));
        assert_ne!(cell(&terminal, 0, 0).bg, Color::Indexed(24));
        assert_ne!(cell(&terminal, 3, 0).bg, Color::Indexed(24));
    }

    #[test]
    fn clipped_japanese_search_popup_keeps_whole_graphemes_and_match() {
        let line = format!("{}検索{}", "あ".repeat(30), "あ".repeat(10));
        let mut ed = Editor::new(Buffer::from_text(&format!("{line}\n")), Config::default());
        ed.start_line_search(true);
        for c in "検索".chars() {
            ed.search_input(c);
        }
        let mut terminal = Terminal::new(TestBackend::new(20, 6)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        // Popup row 3: gutter `  1 │ ` (6 cells) + left `…` + 4あ + 検索 + `…`.
        assert_eq!(cell(&terminal, 6, 3).symbol(), "…");
        assert_eq!(cell(&terminal, 7, 3).symbol(), "あ");
        assert_eq!(cell(&terminal, 9, 3).symbol(), "あ");
        assert_eq!(cell(&terminal, 15, 3).symbol(), "検");
        assert_eq!(cell(&terminal, 17, 3).symbol(), "索");
        assert_eq!(cell(&terminal, 19, 3).symbol(), "…");
        assert_eq!(cell(&terminal, 15, 3).bg, Color::Indexed(11));
        assert_eq!(cell(&terminal, 17, 3).bg, Color::Indexed(11));

        // The row itself fits the popup width in display cells.
        let rows = search_popup(&ed, 20, 1);
        assert_eq!(display::display_width(&rows[0].to_string()), 20);
    }

    #[test]
    fn japanese_modeline_aligns_mode_by_display_width() {
        let mut ed = Editor::new(Buffer::from_text("a\n"), Config::default());
        ed.buffer.path = Some(std::path::PathBuf::from("日本語.txt"));
        ed.highlighter.set_path(ed.buffer.path.as_deref());
        let mut terminal = Terminal::new(TestBackend::new(40, 4)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();

        let modeline = modeline_line(&ed).to_string();
        assert!(modeline.starts_with(" 日本語.txt 1:1 "), "{modeline}");
        assert_eq!(cell(&terminal, 1, 2).symbol(), "日");
        assert_eq!(cell(&terminal, 29, 2).symbol(), "P");
        assert_eq!(cell(&terminal, 39, 2).symbol(), " ");
        assert_eq!(display::display_width(&modeline), 40);

        // Narrow modeline truncates on grapheme boundaries and still fits.
        ed.width = 19;
        let narrow = modeline_line(&ed).to_string();
        assert_eq!(display::display_width(&narrow), 19, "{narrow}");
        assert!(narrow.contains('…'), "{narrow}");
        let mut terminal = Terminal::new(TestBackend::new(19, 4)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        assert_eq!(cell(&terminal, 0, 2).symbol(), " ");
        assert_eq!(cell(&terminal, 1, 2).symbol(), "日");
        assert_eq!(cell(&terminal, 3, 2).symbol(), "本");
        assert_eq!(cell(&terminal, 5, 2).symbol(), "語");
        assert_eq!(cell(&terminal, 7, 2).symbol(), "…");
        assert_eq!(cell(&terminal, 8, 2).symbol(), "P");
    }

    #[test]
    fn japanese_filename_prompt_places_cursor_by_display_width() {
        let mut ed = Editor::new(Buffer::from_text("hi"), Config::default());
        ed.width = 60;
        ed.save();
        assert!(ed.is_asking_filename());
        ed.ask_filename_input('日');
        ed.ask_filename_input('本');

        let (line, cursor) = message_line(&ed);
        let text = line.to_string();
        assert!(text.contains("Save file: 日本"), "{text}");
        let cursor = cursor.expect("prompt cursor");
        assert_eq!(cursor, 1 + display::display_width("Save file: 日本"));

        let mut terminal = Terminal::new(TestBackend::new(60, 4)).unwrap();
        terminal.draw(|frame| draw(frame, &mut ed)).unwrap();
        let position = terminal.get_cursor_position().unwrap();
        assert_eq!(position.y, 3);
        assert_eq!(position.x as usize, cursor);
    }

    #[test]
    fn narrow_japanese_message_and_popup_do_not_overflow() {
        let mut ed = Editor::new(Buffer::from_text("hi"), Config::default());
        ed.width = 14;
        ed.buffer.path = Some(std::path::PathBuf::from(
            "日本語の/とても長いディレクトリ/file.txt",
        ));
        ed.save();
        assert!(ed.is_confirming());
        let (line, _) = message_line(&ed);
        let text = line.to_string();
        assert!(text.contains("(y or n)"), "{text}");
        assert!(display::display_width(&text) <= 14, "{text}");

        // A popup text area too narrow even for one wide char still fits.
        let line = format!("{}needle", "あ".repeat(20));
        let mut ed = Editor::new(Buffer::from_text(&format!("{line}\n")), Config::default());
        ed.start_line_search(true);
        for c in "needle".chars() {
            ed.search_input(c);
        }
        let rows = search_popup(&ed, 8, 1);
        assert!(
            display::display_width(&rows[0].to_string()) <= 8,
            "{rows:?}"
        );
    }
}
