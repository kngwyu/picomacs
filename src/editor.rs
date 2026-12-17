use crate::buffer::Buffer;
use crate::config::Config;
use crate::cursor::Cursor;
use crate::keymap::{Key, Keymap};
use crate::syntax::Highlighter;
use std::path::PathBuf;

pub enum Mode {
    Normal,
    Search(Search),
    Confirm(Confirm),
    AskFilename(AskFilename),
    YankHistory(YankHistory),
}

pub struct Search {
    pub query: String,
    pub forward: bool,
    /// Where the search started; `C-g` returns here.
    pub origin: Cursor,
    pub kind: SearchKind,
    /// Every occurrence of the query in the buffer, in buffer order. Used both
    /// for highlighting and for the line list.
    pub matches: Vec<Hit>,
    /// Index into `matches` of the one the cursor sits on.
    pub selected: usize,
}

/// How matches are presented while a search is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKind {
    /// Emacs `C-s`: moves point from match to match, no list.
    Incremental,
    /// consult-line: lists matching lines, `RET` jumps to the selection.
    Lines,
}

/// A matching line: `col` is the first match on that line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub line: usize,
    pub col: usize,
}

/// A yes/no question, currently only "create the missing directories?".
pub struct Confirm {
    pub prompt: String,
    /// Directory to create before retrying the save.
    pub dir: PathBuf,
}

/// The "Save file:" prompt shown when an unnamed buffer is saved.
pub struct AskFilename {
    pub input: String,
}

/// consult-yank-pop style history picker over the kill ring. The most recent
/// entry is at the top (position 0) and the least recent at the bottom.
pub struct YankHistory {
    pub query: String,
    /// Position in the filtered, most-recent-first candidate list.
    pub selected: usize,
    /// Cursor position where the selected entry is previewed.
    insert_at: Cursor,
    /// Buffer char range currently occupied by the preview.
    preview: Option<(usize, usize)>,
    restore: YankRestore,
}

enum YankRestore {
    /// Replacing the text just inserted by `yank`; restore that text on cancel.
    Existing { text: String, end: Cursor },
    /// Opened standalone; restore the pre-picker buffer state on cancel.
    New {
        snapshot: Snapshot,
        modified: bool,
        undo: Option<Snapshot>,
    },
}

/// The most recent yank, so `M-y` immediately after `C-y` can replace it.
struct LastYank {
    origin: Cursor,
    range: (usize, usize),
    end_cursor: Cursor,
    version: u64,
}

#[derive(Clone)]
struct Snapshot {
    text: String,
    cursor: Cursor,
}

/// All mutable editor state. The event loop maps keys to [`crate::command::Command`]s,
/// commands mutate this struct, and `ui` renders it.
pub struct Editor {
    pub buffer: Buffer,
    pub cursor: Cursor,
    pub mark: Option<Cursor>,
    /// First visible visual row.
    pub scroll: usize,
    /// Text area size, refreshed on every draw.
    pub width: usize,
    pub height: usize,
    pub config: Config,
    pub keymap: Keymap,
    /// Prefix keys waiting for a complete binding (`C-x` ...).
    pub pending: Vec<Key>,
    pub mode: Mode,
    pub kill_ring: Vec<String>,
    pub message: Option<String>,
    pub should_quit: bool,
    pub highlighter: Highlighter,
    /// Pre-edit state for single-step undo.
    undo: Option<Snapshot>,
    /// Most recent `yank`, used by `consult-yank-pop` to replace its text.
    last_yank: Option<LastYank>,
    /// Preferred visual column (terminal display cells) for `C-n`/`C-p`.
    goal_col: Option<usize>,
}

impl Editor {
    pub fn new(buffer: Buffer, config: Config) -> Self {
        let keymap = Keymap::from_config(&config.keybindings);
        let highlighter = Highlighter::new(buffer.path.as_deref(), &config.theme);
        let unknown_theme = (!crate::syntax::theme_exists(&config.theme))
            .then(|| format!("Unknown theme `{}`", config.theme));
        Self {
            buffer,
            cursor: Cursor::default(),
            mark: None,
            scroll: 0,
            width: 80,
            height: 24,
            config,
            keymap,
            pending: Vec::new(),
            mode: Mode::Normal,
            kill_ring: Vec::new(),
            message: unknown_theme,
            should_quit: false,
            highlighter,
            undo: None,
            last_yank: None,
            goal_col: None,
        }
    }

    pub fn file_name(&self) -> String {
        self.buffer
            .path
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .unwrap_or_else(|| "[No Name]".to_string())
    }

    pub fn set_message(&mut self, message: String) {
        self.message = Some(message);
    }

    /// Wrap width in columns; 0 means "do not wrap".
    pub fn wrap_width(&self) -> usize {
        if self.config.wrap && self.width > 0 {
            self.width
        } else {
            0
        }
    }

    pub fn refresh_highlight(&mut self) {
        self.highlighter.refresh(&self.buffer);
    }

    pub fn ensure_cursor_visible(&mut self) {
        let width = self.wrap_width();
        let (row, _) = self.cursor.visual(&self.buffer, width);
        let height = self.height.max(1);
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + height {
            self.scroll = row + 1 - height;
        }
    }

    // ----- Editing -----

    fn snapshot(&mut self) {
        self.undo = Some(Snapshot {
            text: self.buffer.text(),
            cursor: self.cursor,
        });
        self.last_yank = None;
    }

    pub fn clear_last_yank(&mut self) {
        self.last_yank = None;
    }

    pub fn insert_char(&mut self, c: char) {
        self.snapshot();
        self.buffer
            .insert_char(self.cursor.line, self.cursor.col, c);
        self.cursor.col += 1;
        self.goal_col = None;
    }

    pub fn newline(&mut self) {
        self.snapshot();
        self.buffer
            .insert_char(self.cursor.line, self.cursor.col, '\n');
        self.cursor.line += 1;
        self.cursor.col = 0;
        self.goal_col = None;
    }

    pub fn insert_tab(&mut self) {
        let count = self.config.tab_width.max(1);
        self.snapshot();
        self.buffer
            .insert_str(self.cursor.line, self.cursor.col, &" ".repeat(count));
        self.cursor.col += count;
        self.goal_col = None;
    }

    pub fn delete_backward(&mut self) {
        self.snapshot();
        let (line, col) = self
            .buffer
            .delete_backward(self.cursor.line, self.cursor.col);
        self.cursor = Cursor::new(line, col);
        self.goal_col = None;
    }

    pub fn delete_forward(&mut self) {
        self.snapshot();
        let (line, col) = self
            .buffer
            .delete_forward(self.cursor.line, self.cursor.col);
        self.cursor = Cursor::new(line, col);
        self.goal_col = None;
    }

    /// Emacs `C-k`: kill to end of line, or the newline when already at EOL.
    pub fn kill_line(&mut self) {
        self.snapshot();
        let start = self.cursor.char_index(&self.buffer);
        let line_len = self.buffer.line_len(self.cursor.line);
        let killed = if self.cursor.col < line_len {
            let end = self.buffer.line_char_idx(self.cursor.line, line_len);
            let text = self.buffer.text_range(start, end);
            self.buffer.delete_range(start, end);
            text
        } else if self.cursor.line + 1 < self.buffer.line_count() {
            let end = self.buffer.line_char_idx(self.cursor.line + 1, 0);
            self.buffer.delete_range(start, end);
            "\n".to_string()
        } else {
            return;
        };
        self.push_kill(killed);
        self.goal_col = None;
    }

    /// Emacs `C-o`: insert a newline without moving the cursor.
    pub fn open_line(&mut self) {
        self.snapshot();
        self.buffer
            .insert_char(self.cursor.line, self.cursor.col, '\n');
    }

    pub fn kill_region(&mut self) {
        let Some(mark) = self.mark else {
            self.set_message("No mark set".to_string());
            return;
        };
        let (start, end, start_cursor) = region(&self.buffer, mark, self.cursor);
        if start == end {
            self.set_message("Empty region".to_string());
            return;
        }
        self.snapshot();
        let text = self.buffer.text_range(start, end);
        self.buffer.delete_range(start, end);
        self.cursor = start_cursor;
        self.mark = None;
        self.goal_col = None;
        self.push_kill(text);
    }

    pub fn copy_region(&mut self) {
        let Some(mark) = self.mark else {
            self.set_message("No mark set".to_string());
            return;
        };
        let (start, end, _) = region(&self.buffer, mark, self.cursor);
        if start == end {
            self.set_message("Empty region".to_string());
            return;
        }
        let text = self.buffer.text_range(start, end);
        self.push_kill(text);
        // Emacs deactivates the mark after a copy, so the region stops being
        // highlighted though the mark is still there.
        self.mark = None;
        self.set_message("Copied region".to_string());
    }

    pub fn yank(&mut self) {
        let Some(text) = self.kill_ring.last().cloned() else {
            self.last_yank = None;
            self.set_message("Kill ring is empty".to_string());
            return;
        };
        let origin = self.cursor;
        self.snapshot();
        let start = self.buffer.line_char_idx(origin.line, origin.col);
        self.buffer
            .insert_str(self.cursor.line, self.cursor.col, &text);
        let end = start + text.chars().count();
        self.cursor = advance_cursor(origin, &text);
        self.last_yank = Some(LastYank {
            origin,
            range: (start, end),
            end_cursor: self.cursor,
            version: self.buffer.version(),
        });
        self.goal_col = None;
    }

    pub fn is_yank_history(&self) -> bool {
        matches!(self.mode, Mode::YankHistory(_))
    }

    pub fn yank_history(&self) -> Option<&YankHistory> {
        match &self.mode {
            Mode::YankHistory(history) => Some(history),
            _ => None,
        }
    }

    /// Kill-ring indices matching the current query, most recent first.
    pub fn yank_candidates(&self) -> Vec<usize> {
        let query = self
            .yank_history()
            .map(|history| history.query.as_str())
            .unwrap_or("");
        (0..self.kill_ring.len())
            .rev()
            .filter(|index| yank_matches(&self.kill_ring[*index], query))
            .collect()
    }

    /// Open a consult-yank-pop style history picker. If the previous command
    /// was `yank`, its inserted text is replaced; otherwise the selected entry
    /// is previewed at point.
    pub fn start_yank_pop(&mut self) {
        if self.is_yank_history() {
            return;
        }
        if self.kill_ring.is_empty() {
            self.set_message("Kill ring is empty".to_string());
            return;
        }
        let version = self.buffer.version();
        let existing = self
            .last_yank
            .take()
            .filter(|last| last.version == version && last.end_cursor == self.cursor);
        let (insert_at, restore, preview) = match existing {
            Some(last) => {
                let text = self.buffer.text_range(last.range.0, last.range.1);
                (
                    last.origin,
                    YankRestore::Existing {
                        text,
                        end: last.end_cursor,
                    },
                    Some(last.range),
                )
            }
            None => {
                let snapshot = Snapshot {
                    text: self.buffer.text(),
                    cursor: self.cursor,
                };
                let modified = self.buffer.modified;
                let undo = self.undo.take();
                self.undo = Some(snapshot.clone());
                (
                    self.cursor,
                    YankRestore::New {
                        snapshot,
                        modified,
                        undo,
                    },
                    None,
                )
            }
        };
        self.mode = Mode::YankHistory(YankHistory {
            query: String::new(),
            selected: 0,
            insert_at,
            preview,
            restore,
        });
        self.message = None;
        self.update_yank_preview();
    }

    fn selected_yank_text(&self) -> Option<String> {
        let selected = self.yank_history()?.selected;
        let candidates = self.yank_candidates();
        let index = *candidates.get(selected)?;
        self.kill_ring.get(index).cloned()
    }

    fn update_yank_preview(&mut self) {
        let (insert_at, old_preview) = match &mut self.mode {
            Mode::YankHistory(history) => (history.insert_at, history.preview.take()),
            _ => return,
        };
        if let Some((start, end)) = old_preview {
            self.buffer.delete_range(start, end);
        }
        match self.selected_yank_text() {
            Some(text) => {
                let start = self.buffer.line_char_idx(insert_at.line, insert_at.col);
                self.buffer.insert_str(insert_at.line, insert_at.col, &text);
                let end = start + text.chars().count();
                self.cursor = advance_cursor(insert_at, &text);
                if let Mode::YankHistory(history) = &mut self.mode {
                    history.preview = Some((start, end));
                }
            }
            None => {
                self.cursor = insert_at;
                if let Mode::YankHistory(history) = &mut self.mode {
                    history.preview = None;
                }
            }
        }
        self.goal_col = None;
    }

    pub fn yank_history_input(&mut self, c: char) {
        if let Mode::YankHistory(history) = &mut self.mode {
            history.query.push(c);
            history.selected = 0;
        } else {
            return;
        }
        self.update_yank_preview();
    }

    pub fn yank_history_backspace(&mut self) {
        if let Mode::YankHistory(history) = &mut self.mode {
            history.query.pop();
            history.selected = 0;
        } else {
            return;
        }
        self.update_yank_preview();
    }

    pub fn yank_history_next(&mut self) {
        self.step_yank_history(1);
    }

    pub fn yank_history_previous(&mut self) {
        self.step_yank_history(-1);
    }

    fn step_yank_history(&mut self, step: isize) {
        let len = self.yank_candidates().len();
        if len == 0 {
            return;
        }
        if let Mode::YankHistory(history) = &mut self.mode {
            history.selected = (history.selected as isize + step).rem_euclid(len as isize) as usize;
        }
        self.update_yank_preview();
    }

    pub fn yank_history_accept(&mut self) {
        let Mode::YankHistory(history) = std::mem::replace(&mut self.mode, Mode::Normal) else {
            return;
        };
        if let Some((start, end)) = history.preview {
            self.last_yank = Some(LastYank {
                origin: history.insert_at,
                range: (start, end),
                end_cursor: self.cursor,
                version: self.buffer.version(),
            });
            self.message = None;
        } else {
            self.restore_yank_history(history);
        }
    }

    fn restore_yank_history(&mut self, history: YankHistory) {
        match history.restore {
            YankRestore::Existing { text, end } => {
                if let Some((start, end)) = history.preview {
                    self.buffer.delete_range(start, end);
                }
                let start = self
                    .buffer
                    .line_char_idx(history.insert_at.line, history.insert_at.col);
                self.buffer
                    .insert_str(history.insert_at.line, history.insert_at.col, &text);
                let end_idx = start + text.chars().count();
                self.cursor = end;
                self.last_yank = Some(LastYank {
                    origin: history.insert_at,
                    range: (start, end_idx),
                    end_cursor: end,
                    version: self.buffer.version(),
                });
            }
            YankRestore::New {
                snapshot,
                modified,
                undo,
            } => {
                self.buffer.set_text(&snapshot.text);
                self.buffer.modified = modified;
                self.cursor = snapshot.cursor;
                self.undo = undo;
                self.last_yank = None;
            }
        }
        self.goal_col = None;
    }

    fn push_kill(&mut self, text: String) {
        if !text.is_empty() {
            self.kill_ring.push(text);
            self.last_yank = None;
        }
    }

    pub fn set_mark(&mut self) {
        self.mark = Some(self.cursor);
        self.set_message("Mark set".to_string());
    }

    /// Char-index range between mark and point, so the UI can paint the
    /// active region. `None` without a mark or while the region is empty.
    pub fn region_range(&self) -> Option<(usize, usize)> {
        let mark = self.mark?;
        let (start, end, _) = region(&self.buffer, mark, self.cursor);
        (start < end).then_some((start, end))
    }

    pub fn exchange_point_and_mark(&mut self) {
        match self.mark {
            Some(mark) => {
                self.mark = Some(self.cursor);
                self.cursor = mark;
                self.goal_col = None;
            }
            None => self.set_message("No mark set".to_string()),
        }
    }

    pub fn undo(&mut self) {
        let Some(snapshot) = self.undo.take() else {
            self.set_message("Nothing to undo".to_string());
            return;
        };
        self.last_yank = None;
        self.buffer.set_text(&snapshot.text);
        self.cursor = snapshot.cursor;
        self.cursor.clamp_to_buffer(&self.buffer);
        self.goal_col = None;
        self.set_message("Undo".to_string());
    }

    /// Save. An unnamed buffer first asks for a file name; then, if the parent
    /// directories do not exist yet (e.g. `new/dir/file.txt`), it asks whether
    /// to create them.
    pub fn save(&mut self) {
        let Some(path) = self.buffer.path.clone() else {
            self.message = None;
            self.mode = Mode::AskFilename(AskFilename {
                input: String::new(),
            });
            return;
        };
        match path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() && !dir.exists() => {
                self.message = None;
                self.mode = Mode::Confirm(Confirm {
                    prompt: format!("Create {}? (y or n)", dir.display()),
                    dir: dir.to_path_buf(),
                });
            }
            _ => self.save_now(),
        }
    }

    fn save_now(&mut self) {
        match self.buffer.save() {
            Ok(()) => {
                let name = self.file_name();
                self.set_message(format!("Saved {name}"));
            }
            Err(err) => self.set_message(format!("{err:#}")),
        }
    }

    pub fn is_confirming(&self) -> bool {
        matches!(self.mode, Mode::Confirm(_))
    }

    /// Answer "yes": create the missing directory, then save.
    pub fn confirm_yes(&mut self) {
        let Mode::Confirm(confirm) = std::mem::replace(&mut self.mode, Mode::Normal) else {
            return;
        };
        if let Err(err) = std::fs::create_dir_all(&confirm.dir) {
            self.set_message(format!("Cannot create {}: {err}", confirm.dir.display()));
            return;
        }
        self.save_now();
    }

    /// Answer "no": leave the file unwritten.
    pub fn confirm_no(&mut self) {
        if self.is_confirming() {
            self.mode = Mode::Normal;
            self.set_message("Save cancelled".to_string());
        }
    }

    pub fn is_asking_filename(&self) -> bool {
        matches!(self.mode, Mode::AskFilename(_))
    }

    pub fn ask_filename_input(&mut self, c: char) {
        if let Mode::AskFilename(prompt) = &mut self.mode {
            prompt.input.push(c);
        }
    }

    pub fn ask_filename_backspace(&mut self) {
        if let Mode::AskFilename(prompt) = &mut self.mode {
            prompt.input.pop();
        }
    }

    /// Accept the typed name, bind the buffer to it, and save. This can chain
    /// into the "create directory?" question.
    pub fn ask_filename_accept(&mut self) {
        let Mode::AskFilename(prompt) = std::mem::replace(&mut self.mode, Mode::Normal) else {
            return;
        };
        let name = prompt.input.trim();
        if name.is_empty() {
            self.set_message("Save cancelled".to_string());
            return;
        }
        self.buffer.path = Some(expand_tilde(name));
        self.highlighter.set_path(self.buffer.path.as_deref());
        self.save();
    }

    // ----- Motion -----

    pub fn forward_char(&mut self) {
        self.cursor.forward_char(&self.buffer);
        self.goal_col = None;
    }

    pub fn backward_char(&mut self) {
        self.cursor.backward_char(&self.buffer);
        self.goal_col = None;
    }

    pub fn forward_word(&mut self) {
        self.cursor.forward_word(&self.buffer);
        self.goal_col = None;
    }

    pub fn backward_word(&mut self) {
        self.cursor.backward_word(&self.buffer);
        self.goal_col = None;
    }

    pub fn beginning_of_line(&mut self) {
        self.cursor.line_start();
        self.goal_col = None;
    }

    pub fn end_of_line(&mut self) {
        self.cursor.line_end(&self.buffer);
        self.goal_col = None;
    }

    pub fn next_line(&mut self) {
        self.move_vertical(true);
    }

    pub fn previous_line(&mut self) {
        self.move_vertical(false);
    }

    fn move_vertical(&mut self, down: bool) {
        let width = self.wrap_width();
        let (row, vcol) = self.cursor.visual(&self.buffer, width);
        let goal = *self.goal_col.get_or_insert(vcol);
        if !down && row == 0 {
            return;
        }
        let target = if down { row + 1 } else { row - 1 };
        self.cursor = Cursor::from_visual(&self.buffer, target, goal, width);
    }

    pub fn page_down(&mut self) {
        self.page(true);
    }

    pub fn page_up(&mut self) {
        self.page(false);
    }

    fn page(&mut self, down: bool) {
        let width = self.wrap_width();
        if self.goal_col.is_none() {
            let (_, vcol) = self.cursor.visual(&self.buffer, width);
            self.goal_col = Some(vcol);
        }
        let steps = self.height.saturating_sub(2).max(1);
        for _ in 0..steps {
            let (row, _) = self.cursor.visual(&self.buffer, width);
            self.move_vertical(down);
            let (new_row, _) = self.cursor.visual(&self.buffer, width);
            if new_row == row {
                break;
            }
        }
    }

    // ----- Search -----

    pub fn is_searching(&self) -> bool {
        matches!(self.mode, Mode::Search(_))
    }

    /// The active search, for the candidate popup.
    pub fn search(&self) -> Option<&Search> {
        match &self.mode {
            Mode::Search(search) => Some(search),
            _ => None,
        }
    }

    /// Every occurrence under the current query, for highlighting.
    pub fn search_matches(&self) -> &[Hit] {
        self.search().map(|s| s.matches.as_slice()).unwrap_or(&[])
    }

    /// Length in chars of the query, i.e. of each match.
    pub fn search_match_len(&self) -> usize {
        self.search().map(|s| s.query.chars().count()).unwrap_or(0)
    }

    /// Index of the match the cursor is on, if it is on one.
    pub fn current_match(&self) -> Option<usize> {
        let search = self.search()?;
        let hit = *search.matches.get(search.selected)?;
        let at_cursor = (hit.line, hit.col) == (self.cursor.line, self.cursor.col);
        at_cursor.then_some(search.selected)
    }

    /// Indices into `matches` of the first match on each line: the candidates
    /// a line search walks and lists.
    pub fn line_candidates(&self) -> Vec<usize> {
        let matches = self.search_matches();
        matches
            .iter()
            .enumerate()
            .filter(|(index, hit)| *index == 0 || matches[index - 1].line != hit.line)
            .map(|(index, _)| index)
            .collect()
    }

    /// Start an incremental search (`C-s` / `C-r`), or continue the active one.
    pub fn start_search(&mut self, forward: bool) {
        self.begin_search(forward, SearchKind::Incremental);
    }

    /// Start a consult-line style search (`M-s l`), which lists matching lines.
    pub fn start_line_search(&mut self, forward: bool) {
        self.begin_search(forward, SearchKind::Lines);
    }

    fn begin_search(&mut self, forward: bool, kind: SearchKind) {
        if self.is_searching() {
            self.search_repeat(forward);
            return;
        }
        let origin = self.cursor;
        self.mode = Mode::Search(Search {
            query: String::new(),
            forward,
            origin,
            kind,
            matches: Vec::new(),
            selected: 0,
        });
        self.message = None;
    }

    pub fn is_line_search(&self) -> bool {
        matches!(
            &self.mode,
            Mode::Search(Search {
                kind: SearchKind::Lines,
                ..
            })
        )
    }

    pub fn search_input(&mut self, c: char) {
        if let Mode::Search(search) = &mut self.mode {
            search.query.push(c);
        } else {
            return;
        }
        self.update_search();
    }

    pub fn search_backspace(&mut self) {
        if let Mode::Search(search) = &mut self.mode {
            search.query.pop();
        } else {
            return;
        }
        self.update_search();
    }

    /// `C-s` / `C-r` while searching: move to the next/previous match.
    pub fn search_repeat(&mut self, forward: bool) {
        match &self.mode {
            Mode::Search(search) if search.kind == SearchKind::Lines => {
                self.search_step(if forward { 1 } else { -1 });
            }
            Mode::Search(_) => self.step_isearch(forward),
            _ => {}
        }
    }

    /// Walk the line list (`C-n` / `C-p`); only meaningful for a line search.
    pub fn search_next(&mut self) {
        if self.is_line_search() {
            self.search_step(1);
        }
    }

    pub fn search_previous(&mut self) {
        if self.is_line_search() {
            self.search_step(-1);
        }
    }

    /// Re-run whichever search is active after the query changed.
    fn update_search(&mut self) {
        match &self.mode {
            Mode::Search(search) if search.kind == SearchKind::Lines => self.refresh_line_search(),
            Mode::Search(_) => self.refresh_isearch(),
            _ => {}
        }
    }

    /// Incremental search: jump to the first match at or after the origin.
    fn refresh_isearch(&mut self) {
        let (origin, forward, query) = match &self.mode {
            Mode::Search(search) => (search.origin, search.forward, search.query.clone()),
            _ => return,
        };
        let matches = collect_matches(&self.buffer, &query);
        if let Mode::Search(search) = &mut self.mode {
            search.matches = matches;
        }
        if query.is_empty() {
            self.cursor = origin;
            if let Mode::Search(search) = &mut self.mode {
                search.selected = 0;
            }
            return;
        }
        if let Some(pos) = self.find(origin, &query, forward) {
            self.cursor = pos;
            self.goal_col = None;
        }
        self.select_match_at_cursor();
    }

    /// Point `selected` at the match under the cursor, if any.
    fn select_match_at_cursor(&mut self) {
        let cursor = (self.cursor.line, self.cursor.col);
        if let Mode::Search(search) = &mut self.mode {
            if let Some(index) = search
                .matches
                .iter()
                .position(|hit| (hit.line, hit.col) == cursor)
            {
                search.selected = index;
            }
        }
    }

    /// Incremental search repeat: look for the next match after point.
    fn step_isearch(&mut self, forward: bool) {
        let query = match &self.mode {
            Mode::Search(search) => search.query.clone(),
            _ => return,
        };
        if query.is_empty() {
            return;
        }
        let mut from = self.cursor;
        if forward {
            from.forward_char(&self.buffer);
        } else {
            from.backward_char(&self.buffer);
        }
        if let Some(pos) = self.find(from, &query, forward) {
            self.cursor = pos;
            self.goal_col = None;
        }
        self.select_match_at_cursor();
    }

    pub fn search_accept(&mut self) {
        self.mode = Mode::Normal;
        self.message = None;
    }

    /// Recompute the matches for a line search and move the cursor to the
    /// candidate nearest the search origin.
    fn refresh_line_search(&mut self) {
        let (origin, query) = match &self.mode {
            Mode::Search(search) => (search.origin, search.query.clone()),
            _ => return,
        };
        let matches = collect_matches(&self.buffer, &query);
        if let Mode::Search(search) = &mut self.mode {
            search.matches = matches;
        }
        let candidates = self.line_candidates();
        let position = nearest_candidate(&candidates, self.search_matches(), origin);
        let hit = candidates
            .get(position)
            .map(|index| self.search_matches()[*index])
            .or_else(|| self.search_matches().first().copied());

        if let Mode::Search(search) = &mut self.mode {
            search.selected = candidates.get(position).copied().unwrap_or(0);
        }
        match hit {
            Some(hit) => {
                self.cursor = Cursor::new(hit.line, hit.col);
                self.goal_col = None;
            }
            None => self.cursor = origin,
        }
    }

    /// Move `selected` by `step` candidates, wrapping around, and preview the
    /// result in the buffer.
    fn search_step(&mut self, step: isize) {
        let candidates = self.line_candidates();
        if candidates.is_empty() {
            return;
        }
        let current = match &self.mode {
            Mode::Search(search) => search.selected,
            _ => return,
        };
        let position = candidates
            .iter()
            .position(|index| *index == current)
            .unwrap_or(0);
        let next = (position as isize + step).rem_euclid(candidates.len() as isize) as usize;
        let selected = candidates[next];

        if let Mode::Search(search) = &mut self.mode {
            search.forward = step > 0;
            search.selected = selected;
        }
        if let Some(hit) = self.search_matches().get(selected).copied() {
            self.cursor = Cursor::new(hit.line, hit.col);
            self.goal_col = None;
        }
    }

    /// Plain (non-regex) search over line text: the first match at or after
    /// (forward) or at or before (backward) `from`.
    fn find(&self, from: Cursor, query: &str, forward: bool) -> Option<Cursor> {
        let needle: Vec<char> = query.chars().collect();
        if needle.is_empty() {
            return None;
        }
        let len = needle.len();
        // Same smart case rule as the line list.
        let case_sensitive = query.chars().any(|c| c.is_uppercase());
        let matches_at = |hay: &[char], start: usize| {
            hay[start..start + len]
                .iter()
                .zip(&needle)
                .all(|(a, b)| a == b || (!case_sensitive && a.eq_ignore_ascii_case(b)))
        };
        let last = self.buffer.line_count().saturating_sub(1);
        if forward {
            for line in from.line..=last {
                let hay: Vec<char> = self.buffer.line_text(line).chars().collect();
                if hay.len() < len {
                    continue;
                }
                let max_start = hay.len() - len;
                let start = if line == from.line { from.col } else { 0 };
                if start > max_start {
                    // The rest of this line is too short; move on.
                    continue;
                }
                for i in start..=max_start {
                    if matches_at(&hay, i) {
                        return Some(Cursor::new(line, i));
                    }
                }
            }
        } else {
            for line in (0..=from.line.min(last)).rev() {
                let hay: Vec<char> = self.buffer.line_text(line).chars().collect();
                if hay.len() < len {
                    continue;
                }
                let max_start = hay.len() - len;
                let start = if line == from.line {
                    from.col.min(max_start)
                } else {
                    max_start
                };
                for i in (0..=start).rev() {
                    if matches_at(&hay, i) {
                        return Some(Cursor::new(line, i));
                    }
                }
            }
        }
        None
    }

    // ----- Cancelling -----

    /// `C-g`: cancel a pending key sequence, an active search, or a question.
    /// On its own (no pending sequence, no mode) it also deactivates the mark,
    /// like Emacs' `keyboard-quit`.
    pub fn cancel(&mut self) {
        let had_pending = !self.pending.is_empty();
        self.pending.clear();
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Search(search) => {
                self.cursor = search.origin;
                self.goal_col = None;
                self.message = None;
            }
            Mode::Confirm(_) | Mode::AskFilename(_) => {
                self.set_message("Save cancelled".to_string())
            }
            Mode::YankHistory(history) => {
                self.restore_yank_history(history);
                self.message = None;
            }
            Mode::Normal => {
                if !had_pending {
                    // Emacs' `keyboard-quit` also deactivates the mark, so the
                    // region is no longer highlighted.
                    self.mark = None;
                    self.set_message("Quit".to_string());
                }
            }
        }
    }
}

/// Cursor after inserting `text` at `cursor`.
fn advance_cursor(mut cursor: Cursor, text: &str) -> Cursor {
    for c in text.chars() {
        if c == '\n' {
            cursor.line += 1;
            cursor.col = 0;
        } else {
            cursor.col += 1;
        }
    }
    cursor
}

/// Smart-case substring filter for the yank history query.
fn yank_matches(text: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    if query.chars().any(char::is_uppercase) {
        text.contains(query)
    } else {
        text.to_lowercase().contains(&query.to_lowercase())
    }
}

/// Char-index range of the region plus the cursor at its start.
fn region(buf: &Buffer, mark: Cursor, point: Cursor) -> (usize, usize, Cursor) {
    let mark_idx = mark.char_index(buf);
    let point_idx = point.char_index(buf);
    if mark_idx <= point_idx {
        (mark_idx, point_idx, mark)
    } else {
        (point_idx, mark_idx, point)
    }
}

/// Every occurrence of `query`, in buffer order.
///
/// Matching is plain substring search with Emacs-style smart case: an
/// all-lowercase query ignores case, while any uppercase char makes the search
/// case-sensitive.
fn collect_matches(buffer: &Buffer, query: &str) -> Vec<Hit> {
    let needle: Vec<char> = query.chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let case_sensitive = query.chars().any(|c| c.is_uppercase());
    let mut matches = Vec::new();
    for line in 0..buffer.line_count() {
        for col in find_in_line_all(&buffer.line_text(line), &needle, case_sensitive) {
            matches.push(Hit { line, col });
        }
    }
    matches
}

/// Columns of every (non-overlapping) match of `needle` in `line`.
fn find_in_line_all(line: &str, needle: &[char], case_sensitive: bool) -> Vec<usize> {
    let hay: Vec<char> = line.chars().collect();
    if needle.is_empty() || needle.len() > hay.len() {
        return Vec::new();
    }
    let matches_at = |start: usize| {
        hay[start..start + needle.len()]
            .iter()
            .zip(needle)
            .all(|(a, b)| a == b || (!case_sensitive && a.eq_ignore_ascii_case(b)))
    };
    let mut found = Vec::new();
    let mut start = 0;
    while start + needle.len() <= hay.len() {
        if matches_at(start) {
            found.push(start);
            start += needle.len();
        } else {
            start += 1;
        }
    }
    found
}

/// Position within `candidates` (indices into `matches`) of the one to start
/// on: the first at or after `origin`, or the first candidate when the query
/// only matches earlier in the buffer.
fn nearest_candidate(candidates: &[usize], matches: &[Hit], origin: Cursor) -> usize {
    candidates
        .iter()
        .position(|index| {
            let hit = matches[*index];
            (hit.line, hit.col) >= (origin.line, origin.col)
        })
        .unwrap_or(0)
}

/// Expand a leading `~` (or `~/...`) using `$HOME`; other paths pass through.
fn expand_tilde(input: &str) -> PathBuf {
    expand_tilde_with(input, std::env::var_os("HOME").map(PathBuf::from))
}

fn expand_tilde_with(input: &str, home: Option<PathBuf>) -> PathBuf {
    let Some(rest) = input.strip_prefix('~') else {
        return PathBuf::from(input);
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        // `~user/...` is not supported; treat it literally.
        return PathBuf::from(input);
    }
    match home {
        Some(home) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(input),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        Editor::new(Buffer::from_text(text), Config::default())
    }

    #[test]
    fn unknown_theme_is_reported_on_startup() {
        let config = Config {
            theme: "no-such-theme".to_string(),
            ..Config::default()
        };
        let ed = Editor::new(Buffer::from_text("x"), config);
        assert_eq!(ed.message.as_deref(), Some("Unknown theme `no-such-theme`"));

        let ed = Editor::new(Buffer::from_text("x"), Config::default());
        assert_eq!(ed.message, None);
    }

    #[test]
    fn typing_and_undo() {
        let mut ed = editor("");
        ed.insert_char('h');
        ed.insert_char('i');
        assert_eq!(ed.buffer.text(), "hi");
        assert_eq!(ed.cursor, Cursor::new(0, 2));
        ed.undo();
        assert_eq!(ed.buffer.text(), "h");
        ed.undo();
        assert_eq!(ed.buffer.text(), "h");
    }

    #[test]
    fn newline_and_join() {
        let mut ed = editor("ab");
        ed.end_of_line();
        ed.newline();
        ed.insert_char('c');
        assert_eq!(ed.buffer.text(), "ab\nc");
        assert_eq!(ed.cursor, Cursor::new(1, 1));
        ed.delete_backward();
        ed.delete_backward();
        assert_eq!(ed.buffer.text(), "ab");
        assert_eq!(ed.cursor, Cursor::new(0, 2));
    }

    #[test]
    fn kill_line_and_yank() {
        let mut ed = editor("one two\nthree");
        ed.kill_line();
        assert_eq!(ed.buffer.text(), "\nthree");
        ed.cursor = Cursor::new(1, 5);
        ed.yank();
        assert_eq!(ed.buffer.text(), "\nthreeone two");
    }

    #[test]
    fn yank_history_lists_recent_first_and_previews_selection() {
        let mut ed = editor("");
        ed.kill_ring = vec![
            "oldest".to_string(),
            "middle".to_string(),
            "newest".to_string(),
        ];
        ed.start_yank_pop();
        assert!(ed.is_yank_history());
        assert_eq!(ed.yank_candidates(), vec![2, 1, 0]);
        assert_eq!(ed.buffer.text(), "newest");

        ed.yank_history_next();
        assert_eq!(ed.buffer.text(), "middle");
        ed.yank_history_next();
        assert_eq!(ed.buffer.text(), "oldest");
        ed.yank_history_next();
        assert_eq!(ed.buffer.text(), "newest");
        ed.yank_history_previous();
        assert_eq!(ed.buffer.text(), "oldest");

        ed.yank_history_accept();
        assert!(!ed.is_yank_history());
        assert_eq!(ed.buffer.text(), "oldest");
        assert_eq!(ed.cursor, Cursor::new(0, 6));
    }

    #[test]
    fn yank_history_filters_by_typed_query() {
        let mut ed = editor("");
        ed.kill_ring = vec![
            "alpha".to_string(),
            "beta".to_string(),
            "alphabet".to_string(),
        ];
        ed.start_yank_pop();
        assert_eq!(ed.yank_candidates(), vec![2, 1, 0]);
        ed.yank_history_input('b');
        assert_eq!(ed.yank_candidates(), vec![2, 1]);
        assert_eq!(ed.buffer.text(), "alphabet");
        ed.yank_history_input('e');
        assert_eq!(ed.yank_candidates(), vec![2, 1]);
        ed.yank_history_input('t');
        ed.yank_history_input('a');
        assert_eq!(ed.yank_candidates(), vec![1]);
        assert_eq!(ed.buffer.text(), "beta");
        ed.yank_history_input('z');
        assert!(ed.yank_candidates().is_empty());
        assert_eq!(ed.buffer.text(), "");
        ed.yank_history_backspace();
        assert_eq!(ed.yank_candidates(), vec![1]);
        assert_eq!(ed.buffer.text(), "beta");
    }

    #[test]
    fn yank_pop_replaces_the_previous_yank_and_cancel_restores_it() {
        let mut ed = editor("ab");
        ed.cursor = Cursor::new(0, 2);
        ed.kill_ring = vec!["first".to_string(), "second".to_string()];
        ed.yank();
        assert_eq!(ed.buffer.text(), "absecond");
        ed.start_yank_pop();
        assert_eq!(ed.buffer.text(), "absecond");
        ed.yank_history_next();
        assert_eq!(ed.buffer.text(), "abfirst");
        ed.cancel();
        assert!(!ed.is_yank_history());
        assert_eq!(ed.buffer.text(), "absecond");
        assert_eq!(ed.cursor, Cursor::new(0, 8));
        // C-g kept the yank committed, so undo still removes the whole yank.
        ed.undo();
        assert_eq!(ed.buffer.text(), "ab");
    }

    #[test]
    fn standalone_yank_pop_cancel_restores_buffer_and_undo() {
        let mut ed = editor("x");
        ed.cursor = Cursor::new(0, 1);
        ed.kill_ring = vec!["one".to_string()];
        // Pretend an earlier edit is available to undo; the picker must not
        // clobber it when it cancels.
        ed.undo = Some(Snapshot {
            text: "earlier".to_string(),
            cursor: Cursor::new(0, 0),
        });
        ed.buffer.modified = false;

        ed.start_yank_pop();
        assert_eq!(ed.buffer.text(), "xone");
        ed.cancel();
        assert!(!ed.is_yank_history());
        assert_eq!(ed.buffer.text(), "x");
        assert_eq!(ed.cursor, Cursor::new(0, 1));
        assert!(!ed.buffer.modified);
        assert_eq!(ed.undo.as_ref().unwrap().text, "earlier");

        // Accepting leaves the preview and makes undo return to the start.
        ed.start_yank_pop();
        ed.yank_history_accept();
        assert_eq!(ed.buffer.text(), "xone");
        assert!(ed.buffer.modified);
        ed.undo();
        assert_eq!(ed.buffer.text(), "x");
    }

    #[test]
    fn kill_and_copy_region() {
        let mut ed = editor("hello world");
        ed.cursor = Cursor::new(0, 6);
        ed.set_mark();
        ed.cursor = Cursor::new(0, 11);
        ed.copy_region();
        assert_eq!(ed.buffer.text(), "hello world");
        assert_eq!(ed.mark, None);
        ed.mark = Some(Cursor::new(0, 6));
        ed.kill_region();
        assert_eq!(ed.buffer.text(), "hello ");
        assert_eq!(ed.cursor, Cursor::new(0, 6));
        assert_eq!(ed.kill_ring.last().map(String::as_str), Some("world"));
    }

    #[test]
    fn cancel_deactivates_mark() {
        let mut ed = editor("hello world");
        ed.cursor = Cursor::new(0, 6);
        ed.set_mark();
        ed.cursor = Cursor::new(0, 11);
        assert_eq!(ed.region_range(), Some((6, 11)));
        ed.cancel();
        assert_eq!(ed.mark, None);
        assert_eq!(ed.region_range(), None);
        assert_eq!(ed.cursor, Cursor::new(0, 11));
    }

    #[test]
    fn cancel_with_pending_keeps_mark() {
        let mut ed = editor("hello world");
        ed.cursor = Cursor::new(0, 6);
        ed.set_mark();
        ed.pending.push(Key::Ctrl('x'));
        ed.cancel();
        assert_eq!(ed.mark, Some(Cursor::new(0, 6)));
    }

    #[test]
    fn search_finds_and_cancels() {
        let mut ed = editor("alpha beta\ngamma beta");
        ed.start_search(true);
        ed.search_input('b');
        ed.search_input('e');
        assert_eq!(ed.cursor, Cursor::new(0, 6));
        ed.search_repeat(true);
        assert_eq!(ed.cursor, Cursor::new(1, 6));
        ed.search_accept();
        assert!(!ed.is_searching());

        ed.cursor = Cursor::new(1, 0);
        ed.start_search(false);
        ed.search_input('a');
        ed.cancel();
        assert_eq!(ed.cursor, Cursor::new(1, 0));
        assert!(!ed.is_searching());
    }

    fn hits_of(ed: &Editor) -> Vec<(usize, usize)> {
        ed.search()
            .map(|search| {
                search
                    .matches
                    .iter()
                    .map(|hit| (hit.line, hit.col))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn selected(ed: &Editor) -> usize {
        ed.search()
            .map(|search| search.selected)
            .unwrap_or(usize::MAX)
    }

    #[test]
    fn isearch_steps_through_every_occurrence() {
        let mut ed = editor("foo foo\nfoo");
        ed.start_search(true);
        for c in "foo".chars() {
            ed.search_input(c);
        }
        assert_eq!(ed.cursor, Cursor::new(0, 0));
        ed.search_repeat(true);
        assert_eq!(ed.cursor, Cursor::new(0, 4));
        ed.search_repeat(true);
        assert_eq!(ed.cursor, Cursor::new(1, 0));
        ed.search_repeat(false);
        assert_eq!(ed.cursor, Cursor::new(0, 4));
        // An i-search never opens the candidate list, but it does record
        // every occurrence for highlighting.
        assert_eq!(ed.search_matches().len(), 3);
    }

    #[test]
    fn search_lists_one_hit_per_matching_line() {
        let mut ed = editor("alpha beta\nbeta beta\ngamma\nbeta");
        ed.start_line_search(true);
        ed.search_input('b');
        ed.search_input('e');
        ed.search_input('t');
        assert_eq!(hits_of(&ed), vec![(0, 6), (1, 0), (1, 5), (3, 0)]);
        assert_eq!(ed.line_candidates(), vec![0, 1, 3]);
        assert_eq!(selected(&ed), 0);
        // The cursor previews the selected candidate.
        assert_eq!(ed.cursor, Cursor::new(0, 6));
    }

    #[test]
    fn search_uses_smart_case() {
        let mut ed = editor("words\nWords");
        ed.start_line_search(true);
        for c in "wor".chars() {
            ed.search_input(c);
        }
        assert_eq!(hits_of(&ed), vec![(0, 0), (1, 0)]);

        ed.cancel();
        ed.start_line_search(true);
        for c in "Wor".chars() {
            ed.search_input(c);
        }
        assert_eq!(hits_of(&ed), vec![(1, 0)]);

        // i-search follows the same rule: the prefix `W` matches "Words",
        // then adding `O` makes the query case-sensitive and it stops
        // matching. Like Emacs, the failing extension leaves point alone.
        ed.cancel();
        ed.cursor = Cursor::new(0, 0);
        ed.start_search(true);
        ed.search_input('W');
        assert_eq!(ed.cursor, Cursor::new(1, 0));
        ed.search_input('O');
        assert_eq!(ed.cursor, Cursor::new(1, 0));
        ed.search_input('R');
        assert_eq!(ed.cursor, Cursor::new(1, 0));
    }

    #[test]
    fn search_starts_at_or_after_the_origin() {
        let mut ed = editor("one two\ntwo three\ntwo");
        ed.cursor = Cursor::new(1, 4);
        ed.start_line_search(true);
        for c in "two".chars() {
            ed.search_input(c);
        }
        // Matches on line 1 before point are skipped in favour of line 2.
        assert_eq!(ed.cursor, Cursor::new(2, 0));

        ed.cancel();
        assert_eq!(ed.cursor, Cursor::new(1, 4));

        // Nothing after point: wrap to the first candidate.
        ed.cursor = Cursor::new(2, 2);
        ed.start_line_search(true);
        for c in "two".chars() {
            ed.search_input(c);
        }
        assert_eq!(ed.cursor, Cursor::new(0, 4));
    }

    #[test]
    fn search_navigation_wraps_around() {
        let mut ed = editor("a1\na2\na3");
        ed.start_line_search(true);
        ed.search_input('a');
        assert_eq!((selected(&ed), ed.cursor), (0, Cursor::new(0, 0)));

        ed.search_next();
        assert_eq!((selected(&ed), ed.cursor), (1, Cursor::new(1, 0)));
        ed.search_next();
        assert_eq!((selected(&ed), ed.cursor), (2, Cursor::new(2, 0)));
        ed.search_next();
        assert_eq!((selected(&ed), ed.cursor), (0, Cursor::new(0, 0)));

        ed.search_previous();
        assert_eq!((selected(&ed), ed.cursor), (2, Cursor::new(2, 0)));
        ed.search_accept();
        assert_eq!(ed.cursor, Cursor::new(2, 0));
        assert!(!ed.is_searching());
    }

    #[test]
    fn search_without_matches_leaves_the_cursor_alone() {
        let mut ed = editor("alpha");
        ed.cursor = Cursor::new(0, 3);
        ed.start_line_search(true);
        for c in "zzz".chars() {
            ed.search_input(c);
        }
        assert!(hits_of(&ed).is_empty());
        assert_eq!(ed.cursor, Cursor::new(0, 3));
    }

    #[test]
    fn line_search_and_isearch_are_separate_kinds() {
        let mut ed = editor("a1\na2");
        ed.start_search(true);
        assert!(!ed.is_line_search());
        ed.cancel();
        ed.start_line_search(true);
        assert!(ed.is_line_search());
        // C-n only does something for a line search; C-s repeats either way.
        ed.search_input('a');
        ed.search_next();
        assert_eq!(ed.cursor, Cursor::new(1, 0));
        ed.cancel();
        ed.start_search(true);
        ed.search_input('a');
        ed.search_next();
        assert_eq!(ed.cursor, Cursor::new(0, 0));
    }

    #[test]
    fn matches_record_every_occurrence_for_highlighting() {
        let mut ed = editor("foo foo foo\nbar foo");
        ed.start_search(true);
        for c in "foo".chars() {
            ed.search_input(c);
        }
        assert_eq!(hits_of(&ed), vec![(0, 0), (0, 4), (0, 8), (1, 4)]);
        // i-search starts on the first one and marks it as current.
        assert_eq!(ed.current_match(), Some(0));
        ed.search_repeat(true);
        assert_eq!(ed.current_match(), Some(1));
        assert_eq!(ed.cursor, Cursor::new(0, 4));

        // The line list only offers the first match of each line.
        assert_eq!(ed.line_candidates(), vec![0, 3]);
    }

    #[test]
    fn matches_do_not_overlap() {
        let mut ed = editor("aaaa");
        ed.start_search(true);
        for c in "aa".chars() {
            ed.search_input(c);
        }
        assert_eq!(hits_of(&ed), vec![(0, 0), (0, 2)]);
    }

    #[test]
    fn leaving_search_clears_the_highlight_list() {
        let mut ed = editor("foo foo");
        ed.start_search(true);
        for c in "foo".chars() {
            ed.search_input(c);
        }
        assert_eq!(ed.search_matches().len(), 2);
        ed.search_accept();
        assert!(ed.search_matches().is_empty());
        assert_eq!(ed.current_match(), None);
        assert_eq!(ed.search_match_len(), 0);
    }

    #[test]
    fn vertical_movement_keeps_column() {
        let mut ed = editor("abcdef\nx\nabcdef");
        ed.cursor = Cursor::new(0, 4);
        ed.next_line();
        assert_eq!(ed.cursor, Cursor::new(1, 1));
        ed.next_line();
        assert_eq!(ed.cursor, Cursor::new(2, 4));
    }

    #[test]
    fn vertical_movement_over_soft_wraps() {
        let mut ed = editor(&format!("{}\nabcdefghijkl", "x".repeat(25)));
        ed.width = 10;
        ed.config.wrap = true;
        ed.cursor = Cursor::new(0, 12);
        ed.next_line();
        assert_eq!(ed.cursor, Cursor::new(0, 22));
        ed.next_line();
        assert_eq!(ed.cursor, Cursor::new(1, 2));
        ed.previous_line();
        assert_eq!(ed.cursor, Cursor::new(0, 22));
    }

    #[test]
    fn save_prompts_before_creating_directories() {
        let root = std::env::temp_dir().join(format!("picomacs-save-yes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("directoryA").join("directoryB").join("file.txt");

        let mut ed = editor("hi");
        ed.buffer.path = Some(path.clone());
        ed.save();
        assert!(ed.is_confirming());
        assert!(!root.exists());

        ed.confirm_yes();
        assert!(!ed.is_confirming());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi");
        assert_eq!(ed.message.as_deref(), Some("Saved file.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn declining_the_prompt_writes_nothing() {
        let root = std::env::temp_dir().join(format!("picomacs-save-no-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("missing").join("file.txt");

        let mut ed = editor("hi");
        ed.buffer.path = Some(path.clone());
        ed.save();
        assert!(ed.is_confirming());
        ed.confirm_no();

        assert!(!ed.is_confirming());
        assert!(!root.exists());
        assert!(!path.exists());
        assert_eq!(ed.message.as_deref(), Some("Save cancelled"));
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("picomacs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn type_name(ed: &mut Editor, name: &str) {
        for c in name.chars() {
            ed.ask_filename_input(c);
        }
    }

    #[test]
    fn unnamed_buffer_asks_for_a_filename() {
        let root = temp_root("ask-name");
        let path = root.join("out.md");
        let mut ed = editor("prompt");
        assert!(ed.buffer.path.is_none());

        ed.save();
        assert!(ed.is_asking_filename());
        assert!(!path.exists());

        type_name(&mut ed, path.to_str().unwrap());
        ed.ask_filename_accept();

        assert!(!ed.is_asking_filename());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "prompt");
        assert_eq!(ed.buffer.path.as_deref(), Some(path.as_path()));
        assert_eq!(ed.file_name(), "out.md");
        assert!(!ed.buffer.modified);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn filename_prompt_accepts_backspace() {
        let mut ed = editor("x");
        ed.save();
        type_name(&mut ed, "ab");
        ed.ask_filename_backspace();
        assert!(matches!(&ed.mode, Mode::AskFilename(p) if p.input == "a"));
    }

    #[test]
    fn empty_or_cancelled_filename_save_writes_nothing() {
        let mut ed = editor("x");
        ed.save();
        ed.ask_filename_accept();
        assert!(!ed.is_asking_filename());
        assert!(ed.buffer.path.is_none());
        assert_eq!(ed.message.as_deref(), Some("Save cancelled"));

        ed.save();
        ed.cancel();
        assert!(!ed.is_asking_filename());
        assert_eq!(ed.message.as_deref(), Some("Save cancelled"));
        assert!(ed.buffer.path.is_none());
    }

    #[test]
    fn save_as_into_a_missing_directory_chains_into_the_create_prompt() {
        let root = temp_root("ask-name-dir");
        let path = root.join("new").join("file.txt");
        let mut ed = editor("hi");
        ed.save();
        type_name(&mut ed, path.to_str().unwrap());
        ed.ask_filename_accept();

        assert!(ed.is_confirming());
        assert!(!root.join("new").exists());
        ed.confirm_yes();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tilde_expands_only_for_home_style_paths() {
        let home = PathBuf::from("/home/u");
        assert_eq!(
            expand_tilde_with("~/notes/a.md", Some(home.clone())),
            PathBuf::from("/home/u/notes/a.md")
        );
        assert_eq!(
            expand_tilde_with("~", Some(home.clone())),
            PathBuf::from("/home/u")
        );
        assert_eq!(
            expand_tilde_with("~user/a", Some(home.clone())),
            PathBuf::from("~user/a")
        );
        assert_eq!(
            expand_tilde_with("plain/a", Some(home.clone())),
            PathBuf::from("plain/a")
        );
        assert_eq!(expand_tilde_with("~/a", None), PathBuf::from("~/a"));
    }

    #[test]
    fn saving_into_an_existing_directory_does_not_prompt() {
        let root = std::env::temp_dir().join(format!("picomacs-save-plain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("file.txt");

        let mut ed = editor("hi");
        ed.buffer.path = Some(path.clone());
        ed.save();

        assert!(!ed.is_confirming());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hi");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vertical_movement_keeps_display_cell_goal_across_japanese() {
        let mut ed = editor("abcdef\nあいう\nabcdef");
        ed.width = 20;
        ed.config.wrap = true;
        ed.cursor = Cursor::new(0, 4);
        ed.next_line();
        // Display cell 4 is the boundary before う (logical col 2).
        assert_eq!(ed.cursor, Cursor::new(1, 2));
        ed.next_line();
        // The display-cell goal is retained rather than logical col 2.
        assert_eq!(ed.cursor, Cursor::new(2, 4));
        ed.previous_line();
        assert_eq!(ed.cursor, Cursor::new(1, 2));
        ed.previous_line();
        assert_eq!(ed.cursor, Cursor::new(0, 4));
    }

    #[test]
    fn vertical_movement_inside_wide_grapheme_chooses_valid_boundary() {
        let mut ed = editor("xx\nあいう\nxx");
        ed.width = 10;
        ed.cursor = Cursor::new(0, 1);
        ed.next_line();
        // Cell 1 falls inside あ (cells 0..2): land on its start, col 0.
        assert_eq!(ed.cursor, Cursor::new(1, 0));
        ed.next_line();
        // The display-cell goal is still 1, not the resolved col 0.
        assert_eq!(ed.cursor, Cursor::new(2, 1));
    }

    #[test]
    fn vertical_movement_over_soft_wrapped_japanese_uses_display_cells() {
        let mut ed = editor("あいう\nあいう");
        ed.width = 4;
        ed.config.wrap = true;
        ed.cursor = Cursor::new(0, 1); // row 0, cell 2
        ed.next_line();
        assert_eq!(ed.cursor, Cursor::new(0, 3)); // wrapped row 1, cell 2
        ed.next_line();
        assert_eq!(ed.cursor, Cursor::new(1, 1)); // next logical line row 0, cell 2
        ed.previous_line();
        assert_eq!(ed.cursor, Cursor::new(0, 3));
        ed.previous_line();
        assert_eq!(ed.cursor, Cursor::new(0, 1));
    }
}
