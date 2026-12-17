mod buffer;
mod command;
mod config;
mod cursor;
mod display;
mod editor;
mod keymap;
mod syntax;
mod ui;

use anyhow::{bail, Result};
use command::Command;
use crossterm::event::{
    self, Event, KeyCode, KeyEventKind, KeyModifiers, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use editor::Editor;
use keymap::{Key, Resolution};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

/// How long to wait for the key after `ESC` before treating it as Escape.
const ESC_META_TIMEOUT: Duration = Duration::from_millis(60);

const USAGE: &str = "\
picomacs - tiny TUI editor for editing prompts

Usage:
  picomacs [FILE]

Options:
      --config    print the effective configuration as JSON and exit
      --keys      show how the terminal reports each key press, then exit
      --themes    list the highlighting themes and exit
  -h, --help      show this help and exit
  -V, --version   show the version and exit";

/// What the command line asked for.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Edit(Option<PathBuf>),
    PrintConfig,
    ListThemes,
    InspectKeys,
    Help,
    Version,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Action> {
    let mut path = None;
    for arg in args {
        match arg.as_str() {
            "--config" => return Ok(Action::PrintConfig),
            "--themes" => return Ok(Action::ListThemes),
            "--keys" => return Ok(Action::InspectKeys),
            "-h" | "--help" => return Ok(Action::Help),
            "-V" | "--version" => return Ok(Action::Version),
            other if other.starts_with('-') && other != "-" => {
                bail!("unknown option `{other}`")
            }
            other => {
                if path.is_some() {
                    bail!("only one file can be opened");
                }
                path = Some(PathBuf::from(other));
            }
        }
    }
    Ok(Action::Edit(path))
}

fn main() -> Result<()> {
    let action = match parse_args(std::env::args().skip(1)) {
        Ok(action) => action,
        Err(err) => {
            eprintln!("picomacs: {err}");
            eprintln!("Try `picomacs --help` for more information.");
            std::process::exit(2);
        }
    };
    let path = match action {
        Action::Edit(path) => path,
        Action::PrintConfig => {
            // Written before the terminal is set up so this works in a pipe.
            print!("{}", config::Config::load().to_json());
            return Ok(());
        }
        Action::InspectKeys => return inspect_keys(),
        Action::ListThemes => {
            for name in syntax::theme_names() {
                println!("{}", name);
            }
            return Ok(());
        }
        Action::Help => {
            println!("{USAGE}");
            return Ok(());
        }
        Action::Version => {
            println!("picomacs {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
    };

    let config = config::Config::load();
    let buffer = match &path {
        Some(path) => buffer::Buffer::load(path)?,
        None => buffer::Buffer::new(),
    };
    let mut editor = Editor::new(buffer, config);
    run(&mut editor)
}

/// `--keys`: print how the terminal reports each key press. Useful for
/// finding out what a Meta key (e.g. the right Command key) actually sends
/// after the terminal or OS has remapped it.
fn inspect_keys() -> Result<()> {
    let config = config::Config::load();
    crossterm::terminal::enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    let _ = write!(
        stdout,
        "picomacs --keys: press keys to see how this terminal reports them.\r\n\
         Ctrl+C quits. meta_esc = {}, meta_super = {}, meta_option = {}\r\n\r\n",
        config.meta_esc, config.meta_super, config.meta_option
    );
    let _ = stdout.flush();

    loop {
        let Ok(Event::Key(event)) = event::read() else {
            continue;
        };
        if !matches!(event.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            continue;
        }
        if event.code == KeyCode::Char('c') && event.modifiers.contains(KeyModifiers::CONTROL) {
            break;
        }
        let raw = keymap::describe_event(&event);
        let key = keymap::from_event(&event, config.meta_super, config.meta_option);
        // Show the ESC-prefix reading too, when it applies.
        if key == Some(Key::Esc) && config.meta_esc && event::poll(ESC_META_TIMEOUT)? {
            if let Ok(Event::Key(next)) = event::read() {
                let next_key = keymap::from_event(&next, config.meta_super, config.meta_option);
                let _ = write!(
                    stdout,
                    "{raw} + {:<16} -> {}\r\n",
                    keymap::describe_event(&next),
                    keymap::combine_esc(next_key).notation()
                );
                let _ = stdout.flush();
                continue;
            }
        }
        let notation = key
            .map(|key| key.notation())
            .unwrap_or_else(|| "(ignored)".to_string());
        let _ = write!(stdout, "{raw:<28} -> {notation}\r\n");
        let _ = stdout.flush();
    }

    crossterm::terminal::disable_raw_mode()?;
    Ok(())
}

fn run(editor: &mut Editor) -> Result<()> {
    let mut terminal = ratatui::init();
    // Ask the terminal to report modifiers such as Super (Command) and to
    // disambiguate Escape. Terminals without the kitty keyboard protocol
    // ignore this, hence the opt-in config flag.
    let meta_super = editor.config.meta_super;
    if meta_super {
        push_keyboard_protocol();
    }
    let result = event_loop(&mut terminal, editor);
    if meta_super {
        pop_keyboard_protocol();
    }
    ratatui::restore();
    result
}

fn push_keyboard_protocol() {
    let mut stdout = std::io::stdout();
    let _ = crossterm::execute!(
        stdout,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let _ = stdout.flush();
}

fn pop_keyboard_protocol() {
    let mut stdout = std::io::stdout();
    let _ = crossterm::execute!(stdout, PopKeyboardEnhancementFlags);
    let _ = stdout.flush();
}

/// Block until a key press arrives, in picomacs' own [`Key`] terms.
fn read_key(config: &config::Config) -> Result<Option<Key>> {
    loop {
        let Event::Key(event) = event::read()? else {
            continue;
        };
        if matches!(event.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return Ok(keymap::from_event(
                &event,
                config.meta_super,
                config.meta_option,
            ));
        }
    }
}

/// `ESC x` means `M-x` when `meta_esc` is set: wait a moment for the second
/// key, since terminals without the kitty protocol spell Meta that way.
fn read_key_with_meta(editor: &Editor) -> Result<Option<Key>> {
    let Some(key) = read_key(&editor.config)? else {
        return Ok(None);
    };
    if key != Key::Esc || !editor.config.meta_esc {
        return Ok(Some(key));
    }
    let followed = if event::poll(ESC_META_TIMEOUT)? {
        read_key(&editor.config)?
    } else {
        None
    };
    Ok(Some(keymap::combine_esc(followed)))
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, editor: &mut Editor) -> Result<()> {
    loop {
        terminal.draw(|frame| ui::draw(frame, editor))?;
        if editor.should_quit {
            break;
        }
        if let Some(key) = read_key_with_meta(editor)? {
            handle_key(editor, key);
        }
    }
    Ok(())
}

/// Feed one key press through the keymap and execute the resulting command.
/// Unbound printable keys self-insert, which keeps the editor modeless.
fn handle_key(editor: &mut Editor, key: Key) {
    editor.message = None;
    // C-g always cancels, even mid-sequence or while searching.
    if key == Key::Ctrl('g') {
        editor.cancel();
        return;
    }

    if editor.is_asking_filename() {
        match key {
            Key::Char(c) if !c.is_control() => editor.ask_filename_input(c),
            Key::Backspace => editor.ask_filename_backspace(),
            Key::Enter => editor.ask_filename_accept(),
            Key::Esc => editor.cancel(),
            _ => {}
        }
        return;
    }

    if editor.is_confirming() {
        match key {
            Key::Char('y') | Key::Char('Y') => editor.confirm_yes(),
            Key::Char('n') | Key::Char('N') | Key::Esc => editor.confirm_no(),
            _ => {}
        }
        return;
    }

    if editor.is_yank_history() {
        match key {
            Key::Char(c) if !c.is_control() => editor.yank_history_input(c),
            Key::Backspace => editor.yank_history_backspace(),
            Key::Enter => editor.yank_history_accept(),
            Key::Esc => editor.cancel(),
            Key::Ctrl('n') | Key::Down => editor.yank_history_next(),
            Key::Ctrl('p') | Key::Up => editor.yank_history_previous(),
            _ => {}
        }
        return;
    }

    if editor.is_searching() {
        match key {
            Key::Char(c) => editor.search_input(c),
            Key::Backspace => editor.search_backspace(),
            Key::Enter | Key::Esc => editor.search_accept(),
            // `C-s`/`C-r` repeat the search (occurrence by occurrence while
            // i-searching, line by line in a line search); `C-n`/`C-p` walk
            // the candidate list of a line search.
            Key::Ctrl('s') => editor.search_repeat(true),
            Key::Ctrl('r') => editor.search_repeat(false),
            Key::Ctrl('n') | Key::Down => editor.search_next(),
            Key::Ctrl('p') | Key::Up => editor.search_previous(),
            _ => {}
        }
        return;
    }

    editor.pending.push(key);
    match editor.keymap.resolve(&editor.pending) {
        Resolution::Prefix => {}
        Resolution::Matched(name) => {
            editor.pending.clear();
            match Command::from_name(&name) {
                Some(command) => command.execute(editor),
                None => editor.set_message(format!("Unknown command: {name}")),
            }
        }
        Resolution::None => {
            // Only a key pressed on its own may self-insert; an unfinished
            // sequence such as `C-x z` is simply aborted.
            let alone = editor.pending.len() == 1;
            let key = editor.pending.pop().expect("pending is non-empty");
            editor.pending.clear();
            if !alone {
                return;
            }
            match key {
                Key::Char(c) if !c.is_control() => editor.insert_char(c),
                Key::Tab => editor.insert_tab(),
                Key::Enter => editor.newline(),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use crate::config::Config;
    use crate::cursor::Cursor;
    use crossterm::event::KeyEvent;

    fn press(editor: &mut Editor, code: KeyCode, modifiers: KeyModifiers) {
        let key = keymap::from_event(&KeyEvent::new(code, modifiers), false, false)
            .expect("mappable key");
        handle_key(editor, key);
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_command_line_actions() {
        assert_eq!(parse_args(args(&[])).unwrap(), Action::Edit(None));
        assert_eq!(
            parse_args(args(&["notes.md"])).unwrap(),
            Action::Edit(Some(PathBuf::from("notes.md")))
        );
        assert_eq!(
            parse_args(args(&["--config"])).unwrap(),
            Action::PrintConfig
        );
        assert_eq!(parse_args(args(&["--themes"])).unwrap(), Action::ListThemes);
        assert_eq!(parse_args(args(&["-h"])).unwrap(), Action::Help);
        assert_eq!(parse_args(args(&["--version"])).unwrap(), Action::Version);
        assert!(parse_args(args(&["--nope"])).is_err());
        assert!(parse_args(args(&["a.md", "b.md"])).is_err());
    }

    #[test]
    fn ctrl_underscore_undoes_last_edit() {
        let mut editor = Editor::new(Buffer::from_text("abc"), Config::default());
        editor.cursor = Cursor::new(0, 3);
        press(&mut editor, KeyCode::Char('Z'), KeyModifiers::NONE);
        assert_eq!(editor.buffer.text(), "abcZ");
        // Terminals send C-_ as 0x1f, which crossterm reports as Ctrl+7.
        press(&mut editor, KeyCode::Char('7'), KeyModifiers::CONTROL);
        assert_eq!(editor.buffer.text(), "abc");
        press(&mut editor, KeyCode::Char('Q'), KeyModifiers::NONE);
        assert_eq!(editor.buffer.text(), "abcQ");
    }

    #[test]
    fn meta_y_opens_kill_history_and_enter_yanks_selection() {
        let mut editor = Editor::new(Buffer::from_text(""), Config::default());
        editor.kill_ring = vec!["one".to_string(), "two".to_string()];
        press(&mut editor, KeyCode::Char('y'), KeyModifiers::CONTROL);
        assert_eq!(editor.buffer.text(), "two");
        press(&mut editor, KeyCode::Char('y'), KeyModifiers::ALT);
        assert!(editor.is_yank_history());
        press(&mut editor, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(editor.buffer.text(), "one");
        press(&mut editor, KeyCode::Enter, KeyModifiers::NONE);
        assert!(!editor.is_yank_history());
        assert_eq!(editor.buffer.text(), "one");
    }

    #[test]
    fn unbound_key_after_prefix_does_not_insert() {
        let mut editor = Editor::new(Buffer::from_text("x"), Config::default());
        editor.cursor = Cursor::new(0, 1);
        press(&mut editor, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut editor, KeyCode::Char('z'), KeyModifiers::CONTROL);
        assert_eq!(editor.buffer.text(), "x");
        assert!(editor.pending.is_empty());
    }

    #[test]
    fn search_cancel_restores_cursor() {
        let mut editor = Editor::new(Buffer::from_text("abc abc"), Config::default());
        let start = editor.cursor;
        press(&mut editor, KeyCode::Char('s'), KeyModifiers::CONTROL);
        press(&mut editor, KeyCode::Char('b'), KeyModifiers::NONE);
        press(&mut editor, KeyCode::Char('c'), KeyModifiers::NONE);
        assert_ne!(editor.cursor, start);
        press(&mut editor, KeyCode::Char('g'), KeyModifiers::CONTROL);
        assert_eq!(editor.cursor, start);
        assert_eq!(editor.buffer.text(), "abc abc");
    }

    /// Open a buffer bound to `dirA/dirB/file.txt` under a fresh temp root,
    /// save it, and return the root along with the editor awaiting an answer.
    fn save_into_missing_dirs(name: &str) -> (PathBuf, Editor) {
        let root = std::env::temp_dir().join(format!("picomacs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut editor = Editor::new(Buffer::from_text("prompt"), Config::default());
        editor.buffer.path = Some(root.join("directoryA/directoryB/file.txt"));
        press(&mut editor, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut editor, KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert!(editor.is_confirming());
        assert!(!root.exists());
        (root, editor)
    }

    #[test]
    fn yes_creates_directories_and_saves() {
        let (root, mut editor) = save_into_missing_dirs("yes");
        press(&mut editor, KeyCode::Char('y'), KeyModifiers::NONE);
        assert!(!editor.is_confirming());
        let path = root.join("directoryA/directoryB/file.txt");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "prompt");
        assert_eq!(editor.message.as_deref(), Some("Saved file.txt"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn saving_without_a_filename_asks_for_one() {
        let root = std::env::temp_dir().join(format!("picomacs-name-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("prompt.md");

        let mut editor = Editor::new(Buffer::from_text("write me"), Config::default());
        press(&mut editor, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut editor, KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert!(editor.is_asking_filename());

        for c in path.to_str().unwrap().chars() {
            press(&mut editor, KeyCode::Char(c), KeyModifiers::NONE);
        }
        // Typing the name must not touch the buffer.
        assert_eq!(editor.buffer.text(), "write me");

        press(&mut editor, KeyCode::Enter, KeyModifiers::NONE);
        assert!(!editor.is_asking_filename());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "write me");
        assert_eq!(editor.buffer.path.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn filename_prompt_can_be_cancelled_with_escape() {
        let mut editor = Editor::new(Buffer::from_text("x"), Config::default());
        press(&mut editor, KeyCode::Char('x'), KeyModifiers::CONTROL);
        press(&mut editor, KeyCode::Char('s'), KeyModifiers::CONTROL);
        assert!(editor.is_asking_filename());
        press(&mut editor, KeyCode::Esc, KeyModifiers::NONE);
        assert!(!editor.is_asking_filename());
        assert!(editor.buffer.path.is_none());
        assert_eq!(editor.buffer.text(), "x");
    }

    #[test]
    fn other_keys_are_ignored_while_confirming() {
        let (root, mut editor) = save_into_missing_dirs("ignore");
        press(&mut editor, KeyCode::Char('z'), KeyModifiers::NONE);
        assert!(editor.is_confirming());
        assert_eq!(editor.buffer.text(), "prompt");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn no_and_ctrl_g_cancel_the_save() {
        let (root, mut editor) = save_into_missing_dirs("no");
        press(&mut editor, KeyCode::Char('n'), KeyModifiers::NONE);
        assert!(!editor.is_confirming());
        assert!(!root.exists());

        let (root, mut editor) = save_into_missing_dirs("cancel");
        press(&mut editor, KeyCode::Char('g'), KeyModifiers::CONTROL);
        assert!(!editor.is_confirming());
        assert!(!root.exists());
    }
}
