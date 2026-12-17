use serde::Deserialize;
use std::collections::HashMap;
use std::env;
use std::path::{Path, PathBuf};

/// User configuration. Missing fields keep their built-in defaults, and
/// keybindings are merged over the defaults (a user entry overrides a default
/// for the same key sequence).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub keybindings: HashMap<String, String>,
    pub wrap: bool,
    pub tab_width: usize,
    /// Draw a tab as `»` instead of a blank cell, so indentation made with
    /// tabs is not mistaken for a formatting error.
    pub show_tabs: bool,
    /// Syntax highlighting theme name, as listed by `picomacs --themes`.
    pub theme: String,
    /// Treat a lone `ESC` followed by a key as the Meta modifier.
    pub meta_esc: bool,
    /// Treat the Super (Command on macOS) modifier as Meta and ask the
    /// terminal for the kitty keyboard protocol so it reports it at all.
    pub meta_super: bool,
    /// Treat the characters the macOS US layout produces with Option (where
    /// the terminal has no "Option as Meta") as Meta: `Option+s`, which
    /// arrives as `ß`, runs `M-s`. Those symbols cannot be typed while this
    /// is on.
    pub meta_option: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            keybindings: default_keybindings(),
            wrap: true,
            tab_width: 4,
            show_tabs: true,
            theme: crate::syntax::DEFAULT_THEME.to_string(),
            meta_esc: true,
            meta_super: false,
            meta_option: true,
        }
    }
}

impl Config {
    /// Load `$XDG_CONFIG_HOME/picomacs/config.json` (falling back to
    /// `~/.config/picomacs/config.json`). A missing or invalid file yields
    /// the built-in defaults.
    pub fn load() -> Self {
        let mut config = Self::default();
        let Some(path) = config_path() else {
            return config;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            return config;
        };
        config.apply(&text, &path);
        config
    }

    /// Merge the contents of a config file over the defaults. A blank file is
    /// ignored silently: `picomacs --config > ~/.config/picomacs/config.json`
    /// truncates the file before picomacs starts, so that is a normal state.
    fn apply(&mut self, text: &str, path: &Path) {
        if text.trim().is_empty() {
            return;
        }
        match serde_json::from_str::<serde_json::Value>(text) {
            Ok(raw) => self.merge(raw),
            Err(err) => eprintln!("picomacs: ignoring {}: {err}", path.display()),
        }
    }

    /// The effective configuration as JSON, suitable for
    /// `picomacs --config > ~/.config/picomacs/config.json`.
    ///
    /// The documentation block and field order come from the shipped
    /// `config/default.json`; the values are the ones actually in use, so the
    /// output reflects a user file that was merged in.
    pub fn to_json(&self) -> String {
        let mut doc: serde_json::Value =
            serde_json::from_str(include_str!("../config/default.json"))
                .unwrap_or_else(|_| serde_json::json!({}));
        let keybindings: std::collections::BTreeMap<&str, &str> = self
            .keybindings
            .iter()
            .map(|(keys, command)| (keys.as_str(), command.as_str()))
            .collect();
        let Some(fields) = doc.as_object_mut() else {
            return String::new();
        };
        fields.insert("wrap".to_string(), serde_json::json!(self.wrap));
        fields.insert("tab_width".to_string(), serde_json::json!(self.tab_width));
        fields.insert("show_tabs".to_string(), serde_json::json!(self.show_tabs));
        fields.insert("theme".to_string(), serde_json::json!(self.theme));
        fields.insert("meta_esc".to_string(), serde_json::json!(self.meta_esc));
        fields.insert("meta_super".to_string(), serde_json::json!(self.meta_super));
        fields.insert(
            "meta_option".to_string(),
            serde_json::json!(self.meta_option),
        );
        fields.insert(
            "keybindings".to_string(),
            serde_json::to_value(keybindings).unwrap_or_default(),
        );
        let mut text = serde_json::to_string_pretty(&doc).unwrap_or_default();
        text.push('\n');
        text
    }

    fn merge(&mut self, raw: serde_json::Value) {
        if let Some(map) = raw.get("keybindings").and_then(|v| v.as_object()) {
            for (keys, command) in map {
                if let Some(command) = command.as_str() {
                    if command.is_empty() {
                        self.keybindings.remove(keys);
                    } else {
                        self.keybindings.insert(keys.clone(), command.to_string());
                    }
                }
            }
        }
        if let Some(wrap) = raw.get("wrap").and_then(|v| v.as_bool()) {
            self.wrap = wrap;
        }
        if let Some(tab_width) = raw.get("tab_width").and_then(|v| v.as_u64()) {
            self.tab_width = tab_width as usize;
        }
        if let Some(flag) = raw.get("show_tabs").and_then(|v| v.as_bool()) {
            self.show_tabs = flag;
        }
        if let Some(theme) = raw.get("theme").and_then(|v| v.as_str()) {
            self.theme = theme.to_string();
        }
        if let Some(flag) = raw.get("meta_esc").and_then(|v| v.as_bool()) {
            self.meta_esc = flag;
        }
        if let Some(flag) = raw.get("meta_super").and_then(|v| v.as_bool()) {
            self.meta_super = flag;
        }
        if let Some(flag) = raw.get("meta_option").and_then(|v| v.as_bool()) {
            self.meta_option = flag;
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("picomacs").join("config.json"));
        }
    }
    env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/picomacs/config.json"))
}

/// Emacs-flavoured defaults. These are also documented in
/// `config/default.json`.
pub fn default_keybindings() -> HashMap<String, String> {
    let pairs = [
        // Motion
        ("C-f", "forward-char"),
        ("C-b", "backward-char"),
        ("C-n", "next-line"),
        ("C-p", "previous-line"),
        ("C-a", "beginning-of-line"),
        ("C-e", "end-of-line"),
        ("M-f", "forward-word"),
        ("M-b", "backward-word"),
        ("C-v", "page-down"),
        ("M-v", "page-up"),
        // Edit
        ("C-d", "delete-forward"),
        ("DEL", "delete-backward"),
        ("C-h", "delete-backward"),
        ("C-k", "kill-line"),
        ("C-o", "open-line"),
        ("C-w", "kill-region"),
        ("M-w", "copy-region"),
        ("C-y", "yank"),
        ("M-y", "consult-yank-pop"),
        ("C-Space", "set-mark"),
        ("C-x C-x", "exchange-point-and-mark"),
        ("C-_", "undo"),
        ("C-x u", "undo"),
        // Search
        ("C-s", "search-forward"),
        ("C-r", "search-backward"),
        ("M-s l", "search-lines"),
        ("M-s o", "search-lines"),
        // File and session
        ("C-x C-s", "save-buffer"),
        ("C-x C-c", "quit"),
        ("C-g", "cancel"),
        // Text input
        ("RET", "newline"),
        ("TAB", "insert-tab"),
        // Common terminal keys keep working too
        ("UP", "previous-line"),
        ("DOWN", "next-line"),
        ("LEFT", "backward-char"),
        ("RIGHT", "forward-char"),
        ("HOME", "beginning-of-line"),
        ("END", "end-of-line"),
        ("PGUP", "page-up"),
        ("PGDN", "page-down"),
        ("BACKSPACE", "delete-backward"),
    ];
    pairs
        .iter()
        .map(|(keys, command)| (keys.to_string(), command.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_cover_essential_bindings() {
        let bindings = default_keybindings();
        assert_eq!(
            bindings.get("C-f").map(String::as_str),
            Some("forward-char")
        );
        assert_eq!(
            bindings.get("C-x C-s").map(String::as_str),
            Some("save-buffer")
        );
        assert_eq!(
            bindings.get("C-Space").map(String::as_str),
            Some("set-mark")
        );
        assert_eq!(
            bindings.get("M-s l").map(String::as_str),
            Some("search-lines")
        );
    }

    #[test]
    fn to_json_round_trips_through_a_config_file() {
        let config = Config::default();
        let text = config.to_json();
        assert!(text.ends_with('\n'));
        assert!(text.contains("picomacs --config"), "documentation is kept");

        let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(raw["wrap"], serde_json::json!(true));
        assert_eq!(raw["tab_width"], serde_json::json!(4));
        assert_eq!(raw["show_tabs"], serde_json::json!(true));
        assert_eq!(raw["theme"], serde_json::json!("base16-ocean.dark"));
        assert_eq!(raw["meta_option"], serde_json::json!(true));
        assert_eq!(
            raw["keybindings"],
            serde_json::to_value(&config.keybindings).unwrap()
        );

        let mut reloaded = Config::default();
        reloaded.merge(raw);
        assert_eq!(reloaded.keybindings, config.keybindings);
        assert_eq!(reloaded.wrap, config.wrap);
        assert_eq!(reloaded.tab_width, config.tab_width);
        assert_eq!(reloaded.show_tabs, config.show_tabs);
        assert_eq!(reloaded.theme, config.theme);
    }

    #[test]
    fn to_json_shows_merged_user_settings() {
        let mut config = Config::default();
        config.merge(serde_json::json!({
            "wrap": false,
            "tab_width": 8,
            "keybindings": { "C-q": "quit", "C-f": "" }
        }));
        let raw: serde_json::Value = serde_json::from_str(&config.to_json()).unwrap();
        assert_eq!(raw["wrap"], serde_json::json!(false));
        assert_eq!(raw["tab_width"], serde_json::json!(8));
        assert_eq!(raw["keybindings"]["C-q"], serde_json::json!("quit"));
        assert!(raw["keybindings"].get("C-f").is_none());
        // Untouched defaults survive.
        assert_eq!(
            raw["keybindings"]["C-b"],
            serde_json::json!("backward-char")
        );
    }

    #[test]
    fn blank_config_file_is_ignored() {
        // What `picomacs --config > <config>` leaves behind while it runs.
        let mut config = Config::default();
        config.apply("  \n\n", Path::new("/tmp/empty.json"));
        assert_eq!(config.keybindings, Config::default().keybindings);
        config.apply("", Path::new("/tmp/empty.json"));
        assert!(config.wrap);
    }

    #[test]
    fn theme_can_be_configured() {
        let mut config = Config::default();
        assert_eq!(config.theme, "base16-ocean.dark");
        config.merge(serde_json::json!({ "theme": "Nord" }));
        assert_eq!(config.theme, "Nord");
        let raw: serde_json::Value = serde_json::from_str(&config.to_json()).unwrap();
        assert_eq!(raw["theme"], serde_json::json!("Nord"));
    }

    #[test]
    fn meta_options_can_be_configured() {
        let mut config = Config::default();
        assert!(config.meta_esc);
        assert!(!config.meta_super);
        assert!(config.meta_option);
        config.merge(serde_json::json!({
            "meta_esc": false,
            "meta_super": true,
            "meta_option": false
        }));
        assert!(!config.meta_esc);
        assert!(config.meta_super);
        assert!(!config.meta_option);
        let raw: serde_json::Value = serde_json::from_str(&config.to_json()).unwrap();
        assert_eq!(raw["meta_esc"], serde_json::json!(false));
        assert_eq!(raw["meta_super"], serde_json::json!(true));
        assert_eq!(raw["meta_option"], serde_json::json!(false));
    }

    #[test]
    fn tab_markers_can_be_turned_off() {
        let mut config = Config::default();
        assert!(config.show_tabs);
        config.merge(serde_json::json!({ "show_tabs": false }));
        assert!(!config.show_tabs);
        let raw: serde_json::Value = serde_json::from_str(&config.to_json()).unwrap();
        assert_eq!(raw["show_tabs"], serde_json::json!(false));
    }

    #[test]
    fn merge_can_remove_a_binding() {
        let mut config = Config::default();
        config.merge(serde_json::json!({ "keybindings": { "C-f": "" } }));
        assert!(!config.keybindings.contains_key("C-f"));
    }

    #[test]
    fn shipped_example_matches_defaults() {
        let raw: serde_json::Value =
            serde_json::from_str(include_str!("../config/default.json")).unwrap();
        let defaults = Config::default();
        assert_eq!(raw["wrap"], serde_json::json!(defaults.wrap));
        assert_eq!(raw["tab_width"], serde_json::json!(defaults.tab_width));
        assert_eq!(raw["show_tabs"], serde_json::json!(defaults.show_tabs));
        assert_eq!(raw["theme"], serde_json::json!(defaults.theme));
        assert_eq!(raw["meta_esc"], serde_json::json!(defaults.meta_esc));
        assert_eq!(raw["meta_super"], serde_json::json!(defaults.meta_super));
        assert_eq!(raw["meta_option"], serde_json::json!(defaults.meta_option));
        assert_eq!(
            raw["keybindings"],
            serde_json::to_value(&defaults.keybindings).unwrap()
        );
    }

    #[test]
    fn merge_overrides_and_keeps_defaults() {
        let mut config = Config::default();
        let raw = serde_json::json!({
            "wrap": false,
            "tab_width": 2,
            "keybindings": { "C-f": "previous-line", "C-q": "quit" }
        });
        config.merge(raw);
        assert!(!config.wrap);
        assert_eq!(config.tab_width, 2);
        assert_eq!(
            config.keybindings.get("C-f").map(String::as_str),
            Some("previous-line")
        );
        assert_eq!(
            config.keybindings.get("C-q").map(String::as_str),
            Some("quit")
        );
        // untouched default
        assert_eq!(
            config.keybindings.get("C-b").map(String::as_str),
            Some("backward-char")
        );
    }
}
