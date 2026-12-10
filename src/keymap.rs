use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;

/// A normalized key press. Only the modifiers picomacs cares about are
/// modelled; shift is folded into the character by the terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Alt(char),
    CtrlAlt(char),
    Enter,
    Tab,
    Backspace,
    Esc,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

impl Key {
    pub fn notation(self) -> String {
        match self {
            Key::Char(' ') => "SPC".to_string(),
            Key::Char(c) => c.to_string(),
            Key::Ctrl(' ') => "C-Space".to_string(),
            Key::Ctrl(c) => format!("C-{c}"),
            Key::Alt(c) => format!("M-{c}"),
            Key::CtrlAlt(c) => format!("C-M-{c}"),
            Key::Enter => "RET".to_string(),
            Key::Tab => "TAB".to_string(),
            Key::Backspace => "DEL".to_string(),
            Key::Esc => "ESC".to_string(),
            Key::Delete => "DELETE".to_string(),
            Key::Up => "UP".to_string(),
            Key::Down => "DOWN".to_string(),
            Key::Left => "LEFT".to_string(),
            Key::Right => "RIGHT".to_string(),
            Key::Home => "HOME".to_string(),
            Key::End => "END".to_string(),
            Key::PageUp => "PGUP".to_string(),
            Key::PageDown => "PGDN".to_string(),
        }
    }
}

/// Parse a single key token such as `C-x`, `M-f`, `C-Space`, `DEL`, `RET`,
/// or a bare character.
pub fn parse_key(token: &str) -> Option<Key> {
    let mut rest = token;
    let mut ctrl = false;
    let mut alt = false;
    loop {
        if let Some(stripped) = rest.strip_prefix("C-") {
            ctrl = true;
            rest = stripped;
        } else if let Some(stripped) = rest.strip_prefix("M-") {
            alt = true;
            rest = stripped;
        } else {
            break;
        }
    }
    if rest.is_empty() {
        return None;
    }

    let chars: Vec<char> = rest.chars().collect();
    if chars.len() == 1 {
        let c = chars[0];
        return Some(match (ctrl, alt) {
            (true, true) => Key::CtrlAlt(c),
            (true, false) => Key::Ctrl(c),
            (false, true) => Key::Alt(c),
            (false, false) => Key::Char(c),
        });
    }

    let named = rest.to_ascii_uppercase();
    if named == "SPACE" || named == "SPC" {
        return Some(match (ctrl, alt) {
            (true, true) => Key::CtrlAlt(' '),
            (true, false) => Key::Ctrl(' '),
            (false, true) => Key::Alt(' '),
            (false, false) => Key::Char(' '),
        });
    }
    if ctrl || alt {
        return None;
    }
    Some(match named.as_str() {
        "DEL" | "BS" | "BACKSPACE" => Key::Backspace,
        "DELETE" => Key::Delete,
        "RET" | "ENTER" => Key::Enter,
        "TAB" => Key::Tab,
        "ESC" => Key::Esc,
        "UP" => Key::Up,
        "DOWN" => Key::Down,
        "LEFT" => Key::Left,
        "RIGHT" => Key::Right,
        "HOME" => Key::Home,
        "END" => Key::End,
        "PGUP" | "PAGEUP" => Key::PageUp,
        "PGDN" | "PAGEDOWN" => Key::PageDown,
        _ => return None,
    })
}

/// Parse a whitespace-separated key sequence such as `C-x C-s`.
pub fn parse_sequence(notation: &str) -> Option<Vec<Key>> {
    let keys: Option<Vec<Key>> = notation.split_whitespace().map(parse_key).collect();
    let keys = keys?;
    if keys.is_empty() {
        None
    } else {
        Some(keys)
    }
}

/// Convert a crossterm key event into a [`Key`].
pub fn from_event(event: &KeyEvent) -> Option<Key> {
    let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
    let alt = event.modifiers.contains(KeyModifiers::ALT);
    let ch = match event.code {
        KeyCode::Char(c) => {
            if ctrl && c == '@' {
                // Ctrl+Space arrives either as NUL (`@` in some terminals)
                // or as a control-modified space.
                ' '
            } else if ctrl && c == '7' {
                // crossterm decodes 0x1f as Ctrl+7, but terminals send that
                // byte for C-_ / C-/.
                '_'
            } else {
                c
            }
        }
        KeyCode::Enter => return Some(Key::Enter),
        KeyCode::Tab => return Some(Key::Tab),
        KeyCode::Backspace => return Some(Key::Backspace),
        KeyCode::Esc => return Some(Key::Esc),
        KeyCode::Delete => return Some(Key::Delete),
        KeyCode::Up => return Some(Key::Up),
        KeyCode::Down => return Some(Key::Down),
        KeyCode::Left => return Some(Key::Left),
        KeyCode::Right => return Some(Key::Right),
        KeyCode::Home => return Some(Key::Home),
        KeyCode::End => return Some(Key::End),
        KeyCode::PageUp => return Some(Key::PageUp),
        KeyCode::PageDown => return Some(Key::PageDown),
        _ => return None,
    };
    Some(match (ctrl, alt) {
        (true, true) => Key::CtrlAlt(ch),
        (true, false) => Key::Ctrl(ch),
        (false, true) => Key::Alt(ch),
        (false, false) => Key::Char(ch),
    })
}

pub enum Resolution {
    /// No binding starts with the pending keys.
    None,
    /// The pending keys are a prefix of one or more bindings; wait for more.
    Prefix,
    /// A complete binding matched; the payload is the command name.
    Matched(String),
}

pub struct Keymap {
    bindings: Vec<(Vec<Key>, String)>,
}

impl Keymap {
    pub fn from_config(bindings: &HashMap<String, String>) -> Self {
        let mut parsed: Vec<(Vec<Key>, String)> = bindings
            .iter()
            .filter_map(|(notation, command)| {
                parse_sequence(notation).map(|keys| (keys, command.clone()))
            })
            .collect();
        // Longest first so `resolve` can prefer sequences deterministically.
        parsed.sort_by_key(|binding| std::cmp::Reverse(binding.0.len()));
        Self { bindings: parsed }
    }

    pub fn resolve(&self, pending: &[Key]) -> Resolution {
        let mut matched: Option<&str> = None;
        let mut is_prefix = false;
        for (sequence, command) in &self.bindings {
            if sequence.len() < pending.len() || sequence[..pending.len()] != *pending {
                continue;
            }
            if sequence.len() == pending.len() {
                matched = Some(command);
            } else {
                is_prefix = true;
            }
        }
        // Like Emacs, keep waiting while the pending keys could still grow
        // into a longer binding.
        if is_prefix {
            Resolution::Prefix
        } else if let Some(command) = matched {
            Resolution::Matched(command.to_string())
        } else {
            Resolution::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_notations() {
        assert_eq!(parse_key("a"), Some(Key::Char('a')));
        assert_eq!(parse_key("C-x"), Some(Key::Ctrl('x')));
        assert_eq!(parse_key("M-f"), Some(Key::Alt('f')));
        assert_eq!(parse_key("C-Space"), Some(Key::Ctrl(' ')));
        assert_eq!(parse_key("SPC"), Some(Key::Char(' ')));
        assert_eq!(parse_key("DEL"), Some(Key::Backspace));
        assert_eq!(parse_key("BACKSPACE"), Some(Key::Backspace));
        assert_eq!(parse_key("RET"), Some(Key::Enter));
        assert_eq!(parse_key("ret"), Some(Key::Enter));
        assert_eq!(parse_key("C-_"), Some(Key::Ctrl('_')));
        assert_eq!(parse_key("M-Space"), Some(Key::Alt(' ')));
        assert_eq!(parse_key(""), None);
        assert_eq!(parse_key("C-"), None);
        assert_eq!(parse_key("NOPE"), None);
    }

    #[test]
    fn parses_sequences() {
        assert_eq!(
            parse_sequence("C-x C-s"),
            Some(vec![Key::Ctrl('x'), Key::Ctrl('s')])
        );
        assert_eq!(parse_sequence("  C-f  "), Some(vec![Key::Ctrl('f')]));
        assert_eq!(parse_sequence(""), None);
    }

    #[test]
    fn converts_key_events() {
        let event = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL);
        assert_eq!(from_event(&event), Some(Key::Ctrl('x')));
        let event = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::ALT);
        assert_eq!(from_event(&event), Some(Key::Alt('f')));
        let event = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL);
        assert_eq!(from_event(&event), Some(Key::Ctrl(' ')));
        let event = KeyEvent::new(KeyCode::Char('@'), KeyModifiers::CONTROL);
        assert_eq!(from_event(&event), Some(Key::Ctrl(' ')));
        // 0x1f (C-_ / C-/) is decoded by crossterm as Ctrl+7.
        let event = KeyEvent::new(KeyCode::Char('7'), KeyModifiers::CONTROL);
        assert_eq!(from_event(&event), Some(Key::Ctrl('_')));
        let event = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE);
        assert_eq!(from_event(&event), Some(Key::Char('a')));
        let event = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(from_event(&event), Some(Key::Backspace));
    }

    #[test]
    fn resolves_prefixes_and_matches() {
        let map = Keymap::from_config(&HashMap::from([
            ("C-f".to_string(), "forward-char".to_string()),
            ("C-x C-s".to_string(), "save-buffer".to_string()),
            ("C-x C-c".to_string(), "quit".to_string()),
            ("C-x u".to_string(), "undo".to_string()),
        ]));
        assert!(matches!(map.resolve(&[Key::Ctrl('x')]), Resolution::Prefix));
        assert!(matches!(
            map.resolve(&[Key::Ctrl('x'), Key::Ctrl('s')]),
            Resolution::Matched(c) if c == "save-buffer"
        ));
        assert!(matches!(
            map.resolve(&[Key::Ctrl('f')]),
            Resolution::Matched(c) if c == "forward-char"
        ));
        assert!(matches!(map.resolve(&[Key::Ctrl('z')]), Resolution::None));
        assert!(matches!(
            map.resolve(&[Key::Ctrl('x'), Key::Ctrl('z')]),
            Resolution::None
        ));
    }
}
