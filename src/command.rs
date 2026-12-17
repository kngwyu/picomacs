use crate::editor::Editor;

/// Commands that keys can be bound to in `config.json`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    ForwardChar,
    BackwardChar,
    NextLine,
    PreviousLine,
    BeginningOfLine,
    EndOfLine,
    ForwardWord,
    BackwardWord,
    PageDown,
    PageUp,
    DeleteForward,
    DeleteBackward,
    KillLine,
    OpenLine,
    KillRegion,
    CopyRegion,
    Yank,
    YankPop,
    SetMark,
    ExchangePointAndMark,
    Undo,
    SearchForward,
    SearchBackward,
    SearchLines,
    SaveBuffer,
    Quit,
    Cancel,
    Newline,
    InsertTab,
}

impl Command {
    /// Map a command name (the value side of the keybinding config) to a command.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "forward-char" => Self::ForwardChar,
            "backward-char" => Self::BackwardChar,
            "next-line" => Self::NextLine,
            "previous-line" => Self::PreviousLine,
            "beginning-of-line" => Self::BeginningOfLine,
            "end-of-line" => Self::EndOfLine,
            "forward-word" => Self::ForwardWord,
            "backward-word" => Self::BackwardWord,
            "page-down" => Self::PageDown,
            "page-up" => Self::PageUp,
            "delete-forward" => Self::DeleteForward,
            "delete-backward" => Self::DeleteBackward,
            "kill-line" => Self::KillLine,
            "open-line" => Self::OpenLine,
            "kill-region" => Self::KillRegion,
            "copy-region" => Self::CopyRegion,
            "yank" => Self::Yank,
            "consult-yank-pop" | "yank-pop" => Self::YankPop,
            "set-mark" => Self::SetMark,
            "exchange-point-and-mark" => Self::ExchangePointAndMark,
            "undo" => Self::Undo,
            "search-forward" => Self::SearchForward,
            "search-backward" => Self::SearchBackward,
            "search-lines" => Self::SearchLines,
            "save-buffer" => Self::SaveBuffer,
            "quit" => Self::Quit,
            "cancel" => Self::Cancel,
            "newline" => Self::Newline,
            "insert-tab" => Self::InsertTab,
            _ => return None,
        })
    }

    pub fn execute(self, ed: &mut Editor) {
        if !matches!(self, Self::Yank | Self::YankPop) {
            ed.clear_last_yank();
        }
        match self {
            Self::ForwardChar => ed.forward_char(),
            Self::BackwardChar => ed.backward_char(),
            Self::NextLine => ed.next_line(),
            Self::PreviousLine => ed.previous_line(),
            Self::BeginningOfLine => ed.beginning_of_line(),
            Self::EndOfLine => ed.end_of_line(),
            Self::ForwardWord => ed.forward_word(),
            Self::BackwardWord => ed.backward_word(),
            Self::PageDown => ed.page_down(),
            Self::PageUp => ed.page_up(),
            Self::DeleteForward => ed.delete_forward(),
            Self::DeleteBackward => ed.delete_backward(),
            Self::KillLine => ed.kill_line(),
            Self::OpenLine => ed.open_line(),
            Self::KillRegion => ed.kill_region(),
            Self::CopyRegion => ed.copy_region(),
            Self::Yank => ed.yank(),
            Self::YankPop => ed.start_yank_pop(),
            Self::SetMark => ed.set_mark(),
            Self::ExchangePointAndMark => ed.exchange_point_and_mark(),
            Self::Undo => ed.undo(),
            Self::SearchForward => ed.start_search(true),
            Self::SearchBackward => ed.start_search(false),
            Self::SearchLines => ed.start_line_search(true),
            Self::SaveBuffer => ed.save(),
            Self::Quit => ed.should_quit = true,
            Self::Cancel => ed.cancel(),
            Self::Newline => ed.newline(),
            Self::InsertTab => ed.insert_tab(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Buffer;
    use crate::config::Config;

    #[test]
    fn default_bindings_use_known_commands() {
        for command in Config::default().keybindings.values() {
            assert!(Command::from_name(command).is_some(), "{command}");
        }
        assert!(Command::from_name("save-buffer").is_some());
        assert_eq!(Command::from_name("nope"), None);
    }

    #[test]
    fn shipped_example_bindings_are_valid() {
        let raw: serde_json::Value =
            serde_json::from_str(include_str!("../config/default.json")).unwrap();
        for (keys, command) in raw["keybindings"].as_object().unwrap() {
            assert!(
                crate::keymap::parse_sequence(keys).is_some(),
                "bad key: {keys}"
            );
            let name = command.as_str().unwrap();
            assert!(Command::from_name(name).is_some(), "bad command: {name}");
        }
    }

    #[test]
    fn quit_sets_flag() {
        let mut ed = Editor::new(Buffer::from_text(""), Config::default());
        Command::Quit.execute(&mut ed);
        assert!(ed.should_quit);
    }
}
