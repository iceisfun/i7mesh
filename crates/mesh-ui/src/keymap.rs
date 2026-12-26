//! Which key runs which command.
//!
//! A [`Slot`] is a key with its modifiers and the way it is used: pressed, tapped or held. Written as
//! text it reads `Ctrl+Shift+Z`, `Tap Space` or `Hold X`, in the profile, in commands and on screen.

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

    pub fn of(key: Key, m: Modifiers) -> Self {
        // See `matches` for the plus sign.
        KeyCombo { key, ctrl: m.ctrl || m.command, shift: m.shift && key != Key::Plus, alt: m.alt }
    }

    /// `Ctrl+Shift+Z`. Case matters only for the key name.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let name = parts.pop()?;
        // Letters may be written small.
        let key = Key::from_name(name).or_else(|| Key::from_name(&name.to_uppercase()).filter(|_| name.len() == 1))?;
        let mut combo = KeyCombo::new(key);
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

    /// The same press of keys, as far as [`KeyCombo::matches`] can tell.
    fn same_as(&self, o: &KeyCombo) -> bool {
        self.key == o.key && self.ctrl == o.ctrl && self.alt == o.alt && (self.shift == o.shift || self.key == Key::Plus)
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

/// How a key is used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// At the press.
    #[default]
    Press,
    /// At the release of a short press, if nothing else happened in between.
    Tap,
    /// For as long as it is down.
    Hold,
}

impl Trigger {
    pub const ALL: [Trigger; 3] = [Trigger::Press, Trigger::Tap, Trigger::Hold];

    const fn prefix(self) -> &'static str {
        match self {
            Trigger::Press => "",
            Trigger::Tap => "Tap ",
            Trigger::Hold => "Hold ",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Slot {
    pub keys: KeyCombo,
    pub on: Trigger,
}

impl Slot {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let start = |n: usize| text.get(..n).unwrap_or_default().to_ascii_lowercase();
        let (on, rest) = match (start(4).as_str(), start(5).as_str()) {
            ("tap ", _) => (Trigger::Tap, &text[4..]),
            (_, "hold ") => (Trigger::Hold, &text[5..]),
            _ => (Trigger::Press, text),
        };
        Some(Slot { keys: KeyCombo::parse(rest)?, on })
    }

    /// Both cannot be used at once. Only a tap and a hold share a key.
    pub fn clashes(&self, o: &Slot) -> bool {
        self.keys.same_as(&o.keys) && (self.on == o.on || self.on == Trigger::Press || o.on == Trigger::Press)
    }
}

impl std::fmt::Display for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", self.on.prefix(), self.keys)
    }
}

impl Serialize for Slot {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Slot {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        Slot::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("'{text}' is not a key combination")))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub keys: Slot,
    pub command: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub params: Map<String, Value>,
}

impl Binding {
    pub(crate) fn runs(&self, command: &str, params: &Map<String, Value>) -> bool {
        self.command == command && self.params == *params
    }
}

/// All keys. At most one of the bindings answers to a press of a key.
#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    pub(crate) bindings: Vec<Binding>,
}

/// The format of the `keymap` section in the profile. Version 1 was a plain list of bindings.
const VERSION: u64 = 2;
/// Names the kind of an exported file.
const FORMAT: &str = "i7mesh-keys";
pub(crate) const CLASSIC: &str = "Classic Modeling";
/// The keys that a list of version 1 held when nobody had changed it. One of these that is missing was
/// taken away by the person; any other key of the Classic profile came later and is added where it is
/// free. This is a record of the past: new keys do not go here.
const KEYS_OF_VERSION_1: &str = "Q W E R Y F A [ ] F8 Comma Period Shift+Comma Shift+Period Up Down Left Right \
    Ctrl+Z Ctrl+Shift+Z Z Shift+Z G Delete Backspace Ctrl+Delete Ctrl+D Shift+D Ctrl+G P Shift+P Ctrl+H Shift+H \
    Ctrl+Shift+H Ctrl+E Ctrl+B Insert F2 F12 Shift+I B Ctrl+N Ctrl+O Ctrl+S Ctrl+Shift+S Ctrl+Alt+S F9 F10 F11 \
    Ctrl+F9 Ctrl+F10 Ctrl+F11 4 5 6 1 2 3 Shift+F Shift+A Plus = Minus Ctrl+Shift+D";

impl Default for Keymap {
    /// The Classic Modeling profile.
    fn default() -> Self {
        let mut bindings = Vec::new();
        let mut bind = |keys: &str, command: &str, params: Value| {
            let slot = Slot::parse(keys);
            debug_assert!(slot.is_some(), "bad default key {keys}");
            if let (Some(keys), Value::Object(params)) = (slot, params) {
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
            ("Ctrl+Shift+Comma", "select.shrink_loop"),
            ("Ctrl+Shift+Period", "select.grow_loop"),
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
            ("Tap Space", "layout.toggle_maximize"),
            ("Hold Space", "window.hotbox"),
            ("Hold X", "snap.grid"),
            ("Hold C", "snap.edge"),
            ("Hold V", "snap.vertex"),
            ("Hold J", "snap.step"),
            ("Hold D", "tool.pivot_mode"),
            ("Ctrl+Comma", "window.preferences"),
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
        for (keys, step) in [("Ctrl+Plus", "larger"), ("Ctrl+Equals", "larger"), ("Ctrl+Minus", "smaller"), ("Ctrl+0", "normal")]
        {
            bind(keys, "window.ui_scale", json!({"step": step}));
        }
        bind("Ctrl+Shift+D", "window.options", json!({"command": "edit.duplicate_special"}));
        Keymap { bindings }
    }
}

impl Keymap {
    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// What this key does when used like this.
    pub fn find(&self, key: Key, m: Modifiers, on: Trigger) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.keys.on == on && b.keys.keys.matches(key, m))
    }

    /// The binding of exactly this slot.
    pub fn binding(&self, slot: &Slot) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.keys == *slot)
    }

    /// Bindings that would have to go to make room for `slot`.
    pub fn in_the_way(&self, slot: Slot) -> impl Iterator<Item = &Binding> {
        self.bindings.iter().filter(move |b| b.keys.clashes(&slot))
    }

    /// Adds a binding. A key that is in use is taken over only with `replace`; `instead_of` is a key
    /// that gives way.
    pub fn bind(&mut self, new: Binding, instead_of: Option<Slot>, replace: bool) -> Result<(), String> {
        allowed(new.keys, &new.command)?;
        let taken = |b: &&Binding| !b.runs(&new.command, &new.params) && Some(b.keys) != instead_of;
        if let Some(b) = self.in_the_way(new.keys).find(taken).filter(|_| !replace) {
            return Err(format!("{} is used by {}", b.keys, b.command));
        }
        // In the old place, so that the first key of a command stays its first.
        let at = instead_of.and_then(|k| self.bindings.iter().position(|b| b.keys == k));
        if let Some(i) = at {
            let slot = new.keys;
            self.bindings[i] = new;
            let mut n = 0;
            self.bindings.retain(|b| {
                n += 1;
                n == i + 1 || !b.keys.clashes(&slot)
            });
        } else {
            self.bindings.retain(|b| !b.keys.clashes(&new.keys));
            self.bindings.push(new);
        }
        Ok(())
    }

    pub fn unbind(&mut self, slot: &Slot) -> Option<Binding> {
        let at = self.bindings.iter().position(|b| b.keys == *slot)?;
        Some(self.bindings.remove(at))
    }

    /// The bindings of a command with exactly these fixed parameters.
    pub fn of(&self, command: &str, params: &Map<String, Value>) -> Vec<&Binding> {
        self.bindings.iter().filter(|b| b.runs(command, params)).collect()
    }

    /// Shortcuts of a command with exactly these fixed parameters, for menus and tooltips.
    pub fn shortcuts(&self, command: &str, params: &Map<String, Value>) -> Vec<String> {
        self.of(command, params).into_iter().map(|b| b.keys.to_string()).collect()
    }

    /// Whether the keys of this entry are not those of the Classic profile.
    pub fn is_changed(&self, classic: &Keymap, command: &str, params: &Map<String, Value>) -> bool {
        let slots = |k: &Keymap| {
            let mut s = k.shortcuts(command, params);
            s.sort();
            s
        };
        slots(self) != slots(classic)
    }

    /// Gives one command the keys of the Classic profile again. Those that others use by now are taken
    /// back only with `replace`.
    pub fn reset_one(&mut self, command: &str, params: &Map<String, Value>, replace: bool) -> Result<(), String> {
        let own: Vec<Binding> = Keymap::default().of(command, params).into_iter().cloned().collect();
        let mut next = self.clone();
        next.bindings.retain(|b| !b.runs(command, params));
        for b in own {
            next.bind(b, None, replace)?;
        }
        *self = next;
        Ok(())
    }

    // Files.

    /// For the profile: what differs from the Classic keys, so that a later version can add keys.
    pub(crate) fn changes(&self) -> Value {
        let classic = Keymap::default();
        let removed: Vec<Slot> = classic.bindings.iter().filter(|b| !self.bindings.contains(b)).map(|b| b.keys).collect();
        let added: Vec<&Binding> = self.bindings.iter().filter(|b| !classic.bindings.contains(b)).collect();
        json!({"version": VERSION, "base": "classic", "removed": removed, "added": added})
    }

    /// Reads [`Keymap::changes`] or the list of version 1. What cannot be used is left out and named.
    pub(crate) fn from_changes(v: &Value) -> Result<(Self, Vec<String>), String> {
        let mut bad = Vec::new();
        if let Value::Array(list) = v {
            let mut k = Keymap { bindings: Vec::new() };
            k.add_all(list, &mut bad);
            let old: Vec<Slot> = KEYS_OF_VERSION_1.split_whitespace().filter_map(Slot::parse).collect();
            for b in Keymap::default().bindings {
                if !old.contains(&b.keys) && k.in_the_way(b.keys).next().is_none() {
                    k.bindings.push(b);
                }
            }
            return Ok((k, bad));
        }
        let o = v.as_object().ok_or("this is not a key map")?;
        match o.get("version").and_then(Value::as_u64) {
            Some(VERSION) => {}
            Some(v) if v > VERSION => return Err(format!("version {v} is from a newer program")),
            _ => return Err("the version is missing".into()),
        }
        let mut k = Keymap::default();
        for slot in list_of(o, "removed", &mut bad) {
            match slot.as_str().and_then(Slot::parse) {
                Some(s) => drop(k.unbind(&s)),
                None => bad.push(format!("{slot} is not a key combination")),
            }
        }
        k.add_all(list_of(o, "added", &mut bad), &mut bad);
        Ok((k, bad))
    }

    fn add_all(&mut self, list: &[Value], bad: &mut Vec<String>) {
        for v in list {
            let done = serde_json::from_value::<Binding>(v.clone()).map_err(|e| e.to_string()).and_then(|b| {
                let what = format!("{} for {}", b.keys, b.command);
                self.bind(b, None, true).map_err(|e| format!("{what}: {e}"))
            });
            bad.extend(done.err());
        }
    }

    /// A complete key map as a file of its own.
    pub fn export(&self) -> Value {
        json!({"format": FORMAT, "version": VERSION, "based_on": CLASSIC, "bindings": self.bindings})
    }

    /// Reads [`Keymap::export`]. Entries that cannot be used, also because `check` refuses what they run,
    /// are left out and named; with none left, or a file of another kind, it is an error.
    pub fn import(text: &str, check: impl Fn(&Binding) -> Result<(), String>) -> Result<(Self, Vec<String>), String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("this is not a key file: {e}"))?;
        if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
            return Err("this is not a key file of i7mesh".into());
        }
        if let Some(n) = v.get("version").and_then(Value::as_u64).filter(|n| *n > VERSION) {
            return Err(format!("the key file has version {n}, which is newer than this program"));
        }
        let list = v.get("bindings").and_then(Value::as_array).ok_or("the key file has no list of bindings")?;
        let (mut k, mut bad) = (Keymap { bindings: Vec::new() }, Vec::new());
        for v in list {
            let done = serde_json::from_value::<Binding>(v.clone()).map_err(|e| e.to_string()).and_then(|b| {
                let keys = b.keys;
                check(&b).map_err(|e| format!("{keys}: {e}"))?;
                // Two entries for one key are a mistake in the file; the first one counts.
                k.bind(b, None, false)
            });
            bad.extend(done.err());
        }
        if k.bindings.is_empty() {
            return Err(bad
                .into_iter()
                .next()
                .map_or("the key file is empty".into(), |b| format!("nothing in it can be used: {b}")));
        }
        Ok((k, bad))
    }
}

fn list_of<'a>(o: &'a Map<String, Value>, name: &str, bad: &mut Vec<String>) -> &'a [Value] {
    match o.get(name) {
        Some(Value::Array(a)) => a,
        None => &[],
        Some(_) => {
            bad.push(format!("'{name}' is not a list"));
            &[]
        }
    }
}

/// A help text with the keys that do the same. Keys are never written into the text itself, because
/// they can be changed.
pub(crate) fn with_keys(help: &str, keys: &[String]) -> String {
    if keys.is_empty() { help.to_owned() } else { format!("{help} ({})", keys.join(", ")) }
}

/// What a held key can do: something that ends when the key goes up.
pub(crate) fn can_be_held(command: &str) -> bool {
    matches!(command, "window.hotbox" | "tool.pivot_mode" | "tool.select" | "tool.move" | "tool.rotate" | "tool.scale")
        || command.starts_with("snap.")
}

/// Keys that only change what others do. A real keyboard reports them as keys of their own.
pub(crate) fn is_modifier(key: Key) -> bool {
    use Key::{AltLeft, AltRight, CapsLock, ControlLeft, ControlRight, Fn, NumLock, ScrollLock};
    use Key::{ShiftLeft, ShiftRight, SuperLeft, SuperRight};
    matches!(key, ShiftLeft | ShiftRight | ControlLeft | ControlRight | AltLeft | AltRight | SuperLeft | SuperRight)
        || matches!(key, CapsLock | NumLock | ScrollLock | Fn)
}

/// Keys with a fixed meaning cannot be bound, and only some commands can be held.
pub(crate) fn allowed(slot: Slot, command: &str) -> Result<(), String> {
    let KeyCombo { key, ctrl, shift: _, alt } = slot.keys;
    if is_modifier(key) {
        return Err(format!("{} does nothing by itself.", key.name()));
    }
    let moves_focus = key == Key::Tab && !ctrl && !alt;
    if moves_focus || matches!(key, Key::Escape | Key::Enter) {
        return Err(format!("{} has a fixed meaning.", key.name()));
    }
    // The window system turns these into requests to the clipboard before the program sees a key.
    let clipboard = ctrl && !alt && !slot.keys.shift;
    if clipboard && key == Key::V || matches!(key, Key::Copy | Key::Cut | Key::Paste) {
        return Err(format!("{} belongs to the clipboard.", slot.keys));
    }
    if clipboard && matches!(key, Key::C | Key::X) && slot.on != Trigger::Press {
        return Err(format!("{} can only be pressed, not tapped or held.", slot.keys));
    }
    if slot.on == Trigger::Hold && !can_be_held(command) {
        return Err("This command happens at once; only snapping, the pivot, the hotbox and the tools can be held.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(t: &str) -> Slot {
        Slot::parse(t).unwrap()
    }
    fn new(t: &str, c: &str) -> Binding {
        Binding { keys: slot(t), command: c.into(), params: Map::new() }
    }

    #[test]
    fn binding_asks_before_taking_a_key_over() {
        let mut k = Keymap::default();
        assert!(k.bind(new("Q", "create.box"), None, false).unwrap_err().contains("tool.select"));
        k.bind(new("Q", "create.box"), None, true).unwrap();
        assert_eq!(k.binding(&slot("Q")).unwrap().command, "create.box");
        assert!(k.shortcuts("tool.select", &Map::new()).is_empty());
        let count = k.bindings.len();
        k.bind(new("Ctrl+K", "tool.move"), Some(slot("W")), false).unwrap();
        assert_eq!((k.bindings.len(), k.shortcuts("tool.move", &Map::new())), (count, vec!["Ctrl+K".to_owned()]));
        for fixed in [
            "Tab",
            "Shift+Tab",
            "Escape",
            "Shift+Enter",
            "Ctrl+V",
            "Hold Ctrl+C",
            "Hold K",
            "ControlLeft",
            "Ctrl+ShiftRight",
            "Tap AltLeft",
            "SuperLeft",
            "CapsLock",
            "NumLock",
        ] {
            assert!(k.bind(new(fixed, "create.box"), None, true).is_err(), "{fixed}");
        }
        for free in ["Shift+X", "Shift+Space", "Ctrl+Tab", "Ctrl+C", "Tap K"] {
            k.bind(new(free, "create.box"), None, false).unwrap();
        }
        assert!(k.unbind(&slot("Shift+X")).is_some() && k.unbind(&slot("Shift+X")).is_none());
    }

    #[test]
    fn a_tap_and_a_hold_share_a_key_but_not_with_a_press() {
        let mut k = Keymap::default();
        k.bind(new("Tap X", "create.box"), None, false).unwrap();
        assert!(k.bind(new("X", "create.box"), None, false).unwrap_err().contains("Hold X"));
        k.bind(new("X", "create.cone"), None, true).unwrap();
        let left: Vec<_> = k.bindings.iter().filter(|b| b.keys.keys == slot("X").keys).map(|b| b.command.as_str()).collect();
        assert_eq!(left, ["create.cone"], "it took over both");
        k.bind(new("Hold X", "snap.grid"), None, true).unwrap();
        assert!(k.binding(&slot("X")).is_none());
        // Changing the way a key is used does not collide with itself.
        k.bind(new("Tap X", "snap.grid"), Some(slot("Hold X")), false).unwrap();
        assert_eq!(k.shortcuts("snap.grid", &Map::new()), ["Tap X"]);
    }

    #[test]
    fn one_command_goes_back_to_its_keys() {
        let mut k = Keymap::default();
        let none = Map::new();
        k.bind(new("W", "create.box"), None, true).unwrap();
        k.bind(new("Ctrl+K", "tool.move"), None, false).unwrap();
        let before = k.clone();
        assert!(k.reset_one("tool.move", &none, false).unwrap_err().contains("create.box"));
        assert_eq!(k, before, "refused as a whole");
        k.reset_one("tool.move", &none, true).unwrap();
        assert_eq!((k.shortcuts("tool.move", &none), k.shortcuts("create.box", &none)), (vec!["W".to_owned()], vec![]));
        assert!(!k.is_changed(&Keymap::default(), "tool.move", &none));
        k.unbind(&slot("Ctrl+Z")).unwrap();
        assert!(k.is_changed(&Keymap::default(), "edit.undo", &none));
        k.reset_one("edit.undo", &none, false).unwrap();
        assert_eq!(k.changes(), Keymap::default().changes());
    }

    #[test]
    fn default_bindings_are_allowed_and_do_not_conflict() {
        let k = Keymap::default();
        for (i, a) in k.bindings.iter().enumerate() {
            assert_eq!(allowed(a.keys, &a.command), Ok(()), "{}", a.keys);
            assert!(k.bindings[..i].iter().all(|b| !b.keys.clashes(&a.keys)), "{} is bound twice", a.keys);
        }
    }

    #[test]
    fn the_profile_holds_only_the_changes() {
        let mut k = Keymap::default();
        assert_eq!((k.changes()["removed"].clone(), k.changes()["added"].clone()), (json!([]), json!([])));
        k.unbind(&slot("Hold J")).unwrap();
        k.bind(new("Ctrl+K", "create.box"), None, false).unwrap();
        k.bind(new("W", "create.cone"), None, true).unwrap();
        let v = k.changes();
        assert_eq!((v["removed"].as_array().unwrap().len(), v["added"].as_array().unwrap().len()), (2, 2), "{v}");
        let (back, bad) = Keymap::from_changes(&v).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(back.changes(), v);
        assert_eq!(back.binding(&slot("W")).unwrap().command, "create.cone");
        assert!(back.binding(&slot("Hold J")).is_none());
    }

    #[test]
    fn an_old_list_keeps_its_changes_and_gets_the_held_keys() {
        // As version 1 wrote it: Ctrl+K added, W and Ctrl+Comma for something else, nothing about held keys.
        let v = json!([
            {"keys": "Q", "command": "tool.select"},
            {"keys": "Ctrl+K", "command": "create.box"},
            {"keys": "Ctrl+Comma", "command": "create.cone"},
            {"keys": "F9", "command": "select.mode", "params": {"mode": "vertex"}},
        ]);
        let (k, bad) = Keymap::from_changes(&v).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(k.shortcuts("create.box", &Map::new()), ["Ctrl+K"]);
        assert_eq!(k.shortcuts("window.hotbox", &Map::new()), ["Hold Space"]);
        assert_eq!(k.shortcuts("snap.grid", &Map::new()), ["Hold X"]);
        assert!(k.shortcuts("tool.move", &Map::new()).is_empty(), "removed keys stay removed");
        assert_eq!(k.binding(&slot("Ctrl+Comma")).unwrap().command, "create.cone");
        assert_eq!(k.shortcuts("select.grow_loop", &Map::new()), ["Ctrl+Shift+Period"]);
    }

    #[test]
    fn an_untouched_old_list_becomes_the_keys_of_today() {
        let old: Vec<Slot> = KEYS_OF_VERSION_1.split_whitespace().map(slot).collect();
        let mut list = Keymap::default().bindings;
        assert!(old.iter().all(|s| list.iter().any(|b| b.keys == *s)));
        list.retain(|b| old.contains(&b.keys));
        let (k, bad) = Keymap::from_changes(&json!(list)).unwrap();
        assert!(bad.is_empty() && k.changes() == Keymap::default().changes(), "{bad:?} {}", k.changes());
    }

    #[test]
    fn damaged_entries_are_named_and_the_rest_is_used() {
        let v = json!({"version": 2, "removed": ["Q", 7], "added": [
            {"keys": "Ctrl+Nope", "command": "create.box"}, {"command": "create.box"}, 5,
            {"keys": "Escape", "command": "create.box"}, {"keys": "Ctrl+K", "command": "from.the.future"},
        ]});
        let (k, bad) = Keymap::from_changes(&v).unwrap();
        assert_eq!(bad.len(), 5, "{bad:?}");
        assert!(k.binding(&slot("Q")).is_none());
        assert_eq!(k.binding(&slot("Ctrl+K")).unwrap().command, "from.the.future");
        for wrong in [json!(5), json!({}), json!({"version": 3}), json!({"version": "2"})] {
            assert!(Keymap::from_changes(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_key_file_goes_out_and_comes_back() {
        let mut k = Keymap::default();
        k.bind(new("Tap K", "create.box"), None, false).unwrap();
        let text = k.export().to_string();
        let all = |_: &Binding| Ok(());
        assert_eq!(Keymap::import(&text, all).unwrap(), (k, Vec::new()));
        for wrong in ["", "{", "[]", "{}", r#"{"format": "i7mesh-keys", "version": 9, "bindings": []}"#] {
            assert!(Keymap::import(wrong, all).is_err(), "{wrong}");
        }
        let twice = json!({"format": FORMAT, "version": 2, "bindings": [new("K", "create.box"), new("K", "create.cone")]});
        let (k, bad) = Keymap::import(&twice.to_string(), all).unwrap();
        assert_eq!((k.bindings.len(), bad.len()), (1, 1));
        // What cannot run does not take the key from what can.
        let no_box = |b: &Binding| if b.command == "create.box" { Err("no box".into()) } else { Ok(()) };
        let (k, bad) = Keymap::import(&twice.to_string(), no_box).unwrap();
        assert_eq!((k.bindings[0].command.as_str(), bad), ("create.cone", vec!["K: no box".to_owned()]));
    }

    #[test]
    fn modifiers_match_exactly() {
        let k = Keymap::default();
        let run = |key, m| k.find(key, m, Trigger::Press).map(|b| b.command.as_str());
        assert_eq!(run(Key::Z, Modifiers::CTRL), Some("edit.undo"));
        assert_eq!(run(Key::Z, Modifiers::CTRL | Modifiers::SHIFT), Some("edit.redo"));
        assert_eq!(run(Key::W, Modifiers::ALT), None);
        assert_eq!(run(Key::Plus, Modifiers::SHIFT), Some("tool.handle_size"));
        assert_eq!(run(Key::Space, Modifiers::NONE), None);
        assert_eq!(k.find(Key::Space, Modifiers::NONE, Trigger::Hold).unwrap().command, "window.hotbox");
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
            for on in Trigger::ALL {
                let k = Slot { keys: KeyCombo { shift: true, ..KeyCombo::new(*key) }, on };
                assert_eq!(Slot::parse(&k.to_string()), Some(k), "{key:?}");
            }
        }
        assert_eq!((Slot::parse("ctrl+k"), Slot::parse("hold x")), (Some(slot("Ctrl+K")), Some(slot("Hold X"))));
        assert_eq!((Slot::parse(""), Slot::parse("Hold"), Slot::parse("Ctrl+"), Slot::parse("ö")), (None, None, None, None));
    }
}
