use egui::{Key, Modifiers};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl KeyCombo {
    pub const fn new(key: Key) -> Self {
        KeyCombo { key, ctrl: false, shift: false, alt: false }
    }

    /// `Ctrl+Shift+Z`. Case matters only for the key name.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let mut combo = KeyCombo::new(Key::from_name(parts.pop()?)?);
        for p in parts {
            match p.to_ascii_lowercase().as_str() {
                "ctrl" => combo.ctrl = true,
                "shift" => combo.shift = true,
                "alt" => combo.alt = true,
                _ => return None,
            }
        }
        Some(combo)
    }

    pub fn matches(&self, key: Key, m: Modifiers) -> bool {
        // On most keyboards the plus sign needs Shift, so Shift says nothing there.
        let shift = self.shift == m.shift || key == Key::Plus;
        self.key == key && self.ctrl == (m.ctrl || m.command) && shift && self.alt == m.alt
    }
}

impl std::fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                f.write_str(name)?;
            }
        }
        // As printed on the cap, unless that is only a speck in a menu. Not the plus sign, which
        // separates the parts.
        f.write_str(match self.key {
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            Key::Equals => "=",
            Key::Slash => "/",
            Key::Backslash => "\\",
            Key::ArrowUp => "Up",
            Key::ArrowDown => "Down",
            Key::ArrowLeft => "Left",
            Key::ArrowRight => "Right",
            other => other.name(),
        })
    }
}

impl Serialize for KeyCombo {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for KeyCombo {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        KeyCombo::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("'{text}' is not a key combination")))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub keys: KeyCombo,
    pub command: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

/// Key presses that run commands. Taps and holds of Space, held Alt and the like are handled by the
/// input router, not here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Keymap {
    pub bindings: Vec<Binding>,
}

impl Default for Keymap {
    /// The Classic Modeling profile.
    fn default() -> Self {
        let mut bindings = Vec::new();
        let mut bind = |keys: &str, command: &str, params: Value| {
            let combo = KeyCombo::parse(keys);
            debug_assert!(combo.is_some(), "bad default key {keys}");
            if let (Some(keys), Value::Object(params)) = (combo, params) {
                bindings.push(Binding { keys, command: command.to_owned(), params });
            }
        };
        for (keys, command) in [
            ("Q", "tool.select"),
            ("W", "tool.move"),
            ("E", "tool.rotate"),
            ("R", "tool.scale"),
            ("Y", "tool.last"),
            ("F", "view.frame_selection"),
            ("A", "view.frame_all"),
            ("OpenBracket", "view.previous_camera"),
            ("CloseBracket", "view.next_camera"),
            ("F8", "select.toggle_mode"),
            ("Comma", "select.shrink"),
            ("Period", "select.grow"),
            ("Shift+Comma", "select.shrink"),
            ("Shift+Period", "select.grow"),
            ("ArrowUp", "select.walk_up"),
            ("ArrowDown", "select.walk_down"),
            ("ArrowLeft", "select.walk_previous"),
            ("ArrowRight", "select.walk_next"),
            ("Ctrl+Z", "edit.undo"),
            ("Ctrl+Shift+Z", "edit.redo"),
            ("Z", "edit.undo"),
            ("Shift+Z", "edit.redo"),
            ("G", "edit.repeat_last"),
            ("Delete", "edit.delete"),
            ("Backspace", "edit.delete"),
            ("Ctrl+Delete", "edit_mesh.dissolve"),
            ("Ctrl+D", "edit.duplicate"),
            ("Shift+D", "edit.repeat_duplicate"),
            ("Ctrl+G", "edit.group"),
            ("P", "edit.parent"),
            ("Shift+P", "edit.unparent"),
            ("Ctrl+H", "edit.hide"),
            ("Shift+H", "edit.show"),
            ("Ctrl+Shift+H", "edit.show_last_hidden"),
            ("Ctrl+E", "edit_mesh.extrude"),
            ("Ctrl+B", "edit_mesh.bevel"),
            ("Insert", "tool.pivot_mode"),
            ("F2", "outliner.rename"),
            ("F12", "select.uv_mode"),
            ("Shift+I", "view.isolate"),
            ("B", "tool.soft_select"),
            ("Ctrl+N", "file.new"),
            ("Ctrl+O", "file.open"),
            ("Ctrl+S", "file.save"),
            ("Ctrl+Shift+S", "file.save_as"),
            ("Ctrl+Alt+S", "project.save_to_server"),
        ] {
            bind(keys, command, json!({}));
        }
        for (keys, mode) in [("F9", "vertex"), ("F10", "edge"), ("F11", "face")] {
            bind(keys, "select.mode", json!({"mode": mode}));
        }
        for (keys, to) in [("Ctrl+F9", "vertex"), ("Ctrl+F10", "edge"), ("Ctrl+F11", "face")] {
            bind(keys, "select.convert", json!({"to": to}));
        }
        for (keys, mode) in [("4", "wireframe"), ("5", "solid"), ("6", "textured")] {
            bind(keys, "view.shading", json!({"mode": mode}));
        }
        for (keys, level) in [("1", "off"), ("2", "cage_and_smooth"), ("3", "smooth")] {
            bind(keys, "view.smooth_preview", json!({"level": level}));
        }
        for (keys, all) in [("Shift+F", "view.frame_selection"), ("Shift+A", "view.frame_all")] {
            bind(keys, all, json!({"all_panes": true}));
        }
        bind("Plus", "tool.handle_size", json!({"factor": 1.2}));
        bind("Equals", "tool.handle_size", json!({"factor": 1.2}));
        bind("Minus", "tool.handle_size", json!({"factor": 1.0 / 1.2}));
        bind("Ctrl+Shift+D", "window.options", json!({"command": "edit.duplicate_special"}));
        Keymap { bindings }
    }
}

impl Keymap {
    pub fn find(&self, key: Key, modifiers: Modifiers) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.keys.matches(key, modifiers))
    }

    pub fn binding(&self, keys: &KeyCombo) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.keys == *keys)
    }

    /// Adds a binding. A key that is in use is taken over only with `replace`; `instead_of` is a key
    /// that gives way.
    pub fn bind(&mut self, new: Binding, instead_of: Option<KeyCombo>, replace: bool) -> Result<(), String> {
        allowed(new.keys)?;
        if let Some(b) = self.binding(&new.keys).filter(|b| !replace && (b.command != new.command || b.params != new.params)) {
            return Err(format!("{} is used by {}", new.keys, b.command));
        }
        self.bindings.retain(|b| b.keys != new.keys);
        // In the old place, so that the reference keeps its order.
        match instead_of.and_then(|k| self.bindings.iter().position(|b| b.keys == k)) {
            Some(i) => self.bindings[i] = new,
            None => self.bindings.push(new),
        }
        Ok(())
    }

    pub fn unbind(&mut self, keys: &KeyCombo) -> Option<Binding> {
        let at = self.bindings.iter().position(|b| b.keys == *keys)?;
        Some(self.bindings.remove(at))
    }

    /// Shortcuts of a command with exactly these fixed parameters, for menus and tooltips.
    pub fn shortcuts(&self, command: &str, params: &Map<String, Value>) -> Vec<String> {
        self.bindings.iter().filter(|b| b.command == command && b.params == *params).map(|b| b.keys.to_string()).collect()
    }
}

/// Keys with a fixed meaning cannot be bound.
pub(crate) fn allowed(keys: KeyCombo) -> Result<(), String> {
    let plain = !keys.ctrl && !keys.shift && !keys.alt;
    if matches!(keys.key, Key::Escape | Key::Space | Key::Tab | Key::Enter) {
        return Err(format!("{} has a fixed meaning.", keys.key.name()));
    }
    match crate::prefs::HELD_KEYS.iter().find(|(k, ..)| plain && *k == keys.key) {
        Some((_, _, what)) => Err(format!("{keys} is held down for something: {}.", what.to_lowercase())),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_asks_before_taking_a_key_over() {
        let mut k = Keymap::default();
        let combo = |t: &str| KeyCombo::parse(t).unwrap();
        let new = |t: &str, c: &str| Binding { keys: combo(t), command: c.into(), params: Map::new() };
        assert!(k.bind(new("Q", "create.box"), None, false).unwrap_err().contains("tool.select"));
        k.bind(new("Q", "create.box"), None, true).unwrap();
        assert_eq!(k.binding(&combo("Q")).unwrap().command, "create.box");
        assert!(k.shortcuts("tool.select", &Map::new()).is_empty());
        let count = k.bindings.len();
        k.bind(new("Ctrl+K", "tool.move"), Some(combo("W")), false).unwrap();
        assert_eq!((k.bindings.len(), k.shortcuts("tool.move", &Map::new())), (count, vec!["Ctrl+K".to_owned()]));
        for fixed in ["Space", "Escape", "X", "Shift+Space"] {
            assert!(k.bind(new(fixed, "create.box"), None, true).is_err(), "{fixed}");
        }
        k.bind(new("Shift+X", "create.box"), None, false).unwrap();
        assert!(k.unbind(&combo("Shift+X")).is_some() && k.unbind(&combo("Shift+X")).is_none());
    }

    #[test]
    fn default_bindings_are_allowed() {
        for b in Keymap::default().bindings {
            assert_eq!(allowed(b.keys), Ok(()), "{}", b.keys);
        }
    }

    #[test]
    fn default_bindings_do_not_conflict_and_round_trip() {
        let k = Keymap::default();
        for (i, a) in k.bindings.iter().enumerate() {
            assert!(k.bindings[..i].iter().all(|b| b.keys != a.keys), "{} is bound twice", a.keys);
        }
        let text = serde_json::to_string(&k).unwrap();
        assert_eq!(serde_json::from_str::<Keymap>(&text).unwrap(), k);
    }

    #[test]
    fn modifiers_match_exactly() {
        let k = Keymap::default();
        let run = |key, m| k.find(key, m).map(|b| b.command.as_str());
        assert_eq!(run(Key::Z, Modifiers::CTRL), Some("edit.undo"));
        assert_eq!(run(Key::Z, Modifiers::CTRL | Modifiers::SHIFT), Some("edit.redo"));
        assert_eq!(run(Key::W, Modifiers::ALT), None);
        assert_eq!(run(Key::Plus, Modifiers::SHIFT), Some("tool.handle_size"));
    }

    #[test]
    fn combinations_read_like_the_key_caps() {
        for (key, text) in [
            (Key::Comma, "Ctrl+Comma"),
            (Key::OpenBracket, "Ctrl+["),
            (Key::Backslash, "Ctrl+\\"),
            (Key::ArrowUp, "Ctrl+Up"),
            (Key::Plus, "Ctrl+Plus"),
        ] {
            assert_eq!(KeyCombo { ctrl: true, ..KeyCombo::new(key) }.to_string(), text);
        }
        for key in Key::ALL {
            let k = KeyCombo { shift: true, ..KeyCombo::new(*key) };
            assert_eq!(KeyCombo::parse(&k.to_string()), Some(k), "{key:?}");
        }
    }
}
