mod buffer;
mod command;
mod config;
mod cursor;
mod editor;
mod keymap;
mod syntax;
mod ui;

use anyhow::Result;
use command::Command;
use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use editor::Editor;
use keymap::{Key, Resolution};
use std::path::PathBuf;

fn main() -> Result<()> {
    let path = std::env::args().nth(1).map(PathBuf::from);
    let config = config::Config::load();
    let buffer = match &path {
        Some(path) => buffer::Buffer::load(path)?,
        None => buffer::Buffer::new(),
    };
    let mut editor = Editor::new(buffer, config);
    run(&mut editor)
}

fn run(editor: &mut Editor) -> Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, editor);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, editor: &mut Editor) -> Result<()> {
    loop {
        terminal.draw(|frame| ui::draw(frame, editor))?;
        if editor.should_quit {
            break;
        }
        if let Event::Key(key) = event::read()? {
            if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                handle_key(editor, key);
            }
        }
    }
    Ok(())
}

/// Feed one key press through the keymap and execute the resulting command.
/// Unbound printable keys self-insert, which keeps the editor modeless.
fn handle_key(editor: &mut Editor, event: KeyEvent) {
    editor.message = None;
    let Some(key) = keymap::from_event(&event) else {
        return;
    };
    // C-g always cancels, even mid-sequence or while searching.
    if key == Key::Ctrl('g') {
        editor.cancel();
        return;
    }

    if editor.is_searching() {
        match key {
            Key::Char(c) => editor.search_input(c),
            Key::Backspace => editor.search_backspace(),
            Key::Enter | Key::Esc => editor.search_accept(),
            Key::Ctrl('s') => editor.search_repeat(true),
            Key::Ctrl('r') => editor.search_repeat(false),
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
    use crossterm::event::{KeyCode, KeyModifiers};

    fn press(editor: &mut Editor, code: KeyCode, modifiers: KeyModifiers) {
        handle_key(editor, KeyEvent::new(code, modifiers));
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
}
