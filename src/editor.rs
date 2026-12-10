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
}

pub struct Search {
    pub query: String,
    pub forward: bool,
    /// Where the search started; `C-g` returns here.
    pub origin: Cursor,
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
    /// Preferred visual column for `C-n`/`C-p`.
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
        self.set_message("Copied region".to_string());
    }

    pub fn yank(&mut self) {
        let Some(text) = self.kill_ring.last().cloned() else {
            self.set_message("Kill ring is empty".to_string());
            return;
        };
        self.snapshot();
        self.buffer
            .insert_str(self.cursor.line, self.cursor.col, &text);
        for c in text.chars() {
            if c == '\n' {
                self.cursor.line += 1;
                self.cursor.col = 0;
            } else {
                self.cursor.col += 1;
            }
        }
        self.goal_col = None;
    }

    fn push_kill(&mut self, text: String) {
        if !text.is_empty() {
            self.kill_ring.push(text);
        }
    }

    pub fn set_mark(&mut self) {
        self.mark = Some(self.cursor);
        self.set_message("Mark set".to_string());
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

    pub fn start_search(&mut self, forward: bool) {
        if self.is_searching() {
            self.search_repeat(forward);
            return;
        }
        self.mode = Mode::Search(Search {
            query: String::new(),
            forward,
            origin: self.cursor,
        });
        self.message = None;
    }

    pub fn search_input(&mut self, c: char) {
        let (origin, forward, query) = match &mut self.mode {
            Mode::Search(search) => {
                search.query.push(c);
                (search.origin, search.forward, search.query.clone())
            }
            Mode::Normal | Mode::Confirm(_) | Mode::AskFilename(_) => return,
        };
        self.apply_search(origin, &query, forward);
    }

    pub fn search_backspace(&mut self) {
        let (origin, forward, query) = match &mut self.mode {
            Mode::Search(search) => {
                search.query.pop();
                (search.origin, search.forward, search.query.clone())
            }
            Mode::Normal | Mode::Confirm(_) | Mode::AskFilename(_) => return,
        };
        self.apply_search(origin, &query, forward);
    }

    pub fn search_repeat(&mut self, forward: bool) {
        let query = match &mut self.mode {
            Mode::Search(search) => {
                search.forward = forward;
                search.query.clone()
            }
            Mode::Normal | Mode::Confirm(_) | Mode::AskFilename(_) => return,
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
        match self.find(from, &query, forward) {
            Some(pos) => {
                self.cursor = pos;
                self.goal_col = None;
            }
            None => self.set_message("Search failed".to_string()),
        }
    }

    pub fn search_accept(&mut self) {
        self.mode = Mode::Normal;
        self.message = None;
    }

    fn apply_search(&mut self, origin: Cursor, query: &str, forward: bool) {
        if query.is_empty() {
            self.cursor = origin;
            return;
        }
        match self.find(origin, query, forward) {
            Some(pos) => {
                self.cursor = pos;
                self.goal_col = None;
                self.message = None;
            }
            None => {
                self.cursor = origin;
                self.set_message("Search failed".to_string());
            }
        }
    }

    /// Plain (non-regex) search over line text. `from` is inclusive.
    fn find(&self, from: Cursor, query: &str, forward: bool) -> Option<Cursor> {
        let needle: Vec<char> = query.chars().collect();
        if needle.is_empty() {
            return None;
        }
        let len = needle.len();
        let last = self.buffer.line_count().saturating_sub(1);
        if forward {
            for line in from.line..=last {
                let hay: Vec<char> = self.buffer.line_text(line).chars().collect();
                if hay.len() < len {
                    continue;
                }
                let max_start = hay.len() - len;
                let start = if line == from.line {
                    from.col.min(max_start)
                } else {
                    0
                };
                for i in start..=max_start {
                    if hay[i..i + len] == needle[..] {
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
                    if hay[i..i + len] == needle[..] {
                        return Some(Cursor::new(line, i));
                    }
                }
            }
        }
        None
    }

    // ----- Cancelling -----

    /// `C-g`: cancel a pending key sequence, an active search, or a question.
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
            Mode::Normal => {
                if !had_pending {
                    self.set_message("Quit".to_string());
                }
            }
        }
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
    fn kill_and_copy_region() {
        let mut ed = editor("hello world");
        ed.cursor = Cursor::new(0, 6);
        ed.set_mark();
        ed.cursor = Cursor::new(0, 11);
        ed.copy_region();
        assert_eq!(ed.buffer.text(), "hello world");
        ed.kill_region();
        assert_eq!(ed.buffer.text(), "hello ");
        assert_eq!(ed.cursor, Cursor::new(0, 6));
        assert_eq!(ed.kill_ring.last().map(String::as_str), Some("world"));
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
}
