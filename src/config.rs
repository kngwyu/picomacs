use serde::Deserialize;
use std::collections::HashMap;
use std::env;
use std::path::PathBuf;

/// User configuration. Missing fields keep their built-in defaults, and
/// keybindings are merged over the defaults (a user entry overrides a default
/// for the same key sequence).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub keybindings: HashMap<String, String>,
    pub wrap: bool,
    pub tab_width: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            keybindings: default_keybindings(),
            wrap: true,
            tab_width: 4,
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
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(raw) => config.merge(raw),
            Err(err) => eprintln!("picomacs: ignoring {}: {err}", path.display()),
        }
        config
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
        ("C-Space", "set-mark"),
        ("C-x C-x", "exchange-point-and-mark"),
        ("C-_", "undo"),
        ("C-x u", "undo"),
        // Search
        ("C-s", "search-forward"),
        ("C-r", "search-backward"),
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
