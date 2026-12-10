use crate::cursor::wrapped_rows;
use crate::editor::{Editor, Mode};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

/// Draw the text area, cursor, and status bar.
pub fn draw(frame: &mut Frame, ed: &mut Editor) {
    ed.refresh_highlight();

    let area = frame.area();
    ed.width = area.width as usize;
    let text_height = area.height.saturating_sub(1) as usize;
    ed.height = text_height;
    if text_height == 0 || area.width == 0 {
        return;
    }

    let [text_area, status_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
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

    let (status, prompt_cursor) = status_line(ed);
    frame.render_widget(
        Paragraph::new(status).style(Style::default().bg(Color::DarkGray).fg(Color::White)),
        status_area,
    );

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
        let rows = if styles.is_empty() && ed.buffer.line_len(line) > 0 {
            // Highlighter fallback: never hide text.
            let plain = [(Style::default(), ed.buffer.line_text(line))];
            wrap_spans(&plain, wrap, hscroll)
        } else {
            wrap_spans(styles, wrap, hscroll)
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

/// Slice styled spans into visual rows of `wrap` columns. `wrap == 0` keeps a
/// single row (horizontal scrolling via `hscroll` instead).
fn wrap_spans(spans: &[(Style, String)], wrap: usize, hscroll: usize) -> Vec<Vec<Span<'static>>> {
    let mut chars: Vec<(char, Style)> = Vec::new();
    for (style, text) in spans {
        for c in text.chars() {
            // Tabs occupy one cell so layout and cursor math agree.
            let c = if c == '\t' { ' ' } else { c };
            chars.push((c, *style));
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
            format!("I-search{direction}: {}", search.query)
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
        let rows = wrap_spans(&[(Style::default(), "0123456789".to_string())], 10, 0);
        assert_eq!(rows.len(), 2);
        assert!(rows[1].is_empty());
    }

    #[test]
    fn wraps_partial_last_row() {
        let rows = wrap_spans(&[(Style::default(), "0123456789abc".to_string())], 10, 0);
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn empty_line_has_one_row() {
        assert_eq!(wrap_spans(&[], 10, 0).len(), 1);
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
        assert_eq!(ed.height, 4);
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
