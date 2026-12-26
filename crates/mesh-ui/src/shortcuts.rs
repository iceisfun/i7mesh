//! The key reference: find, change and remove shortcuts.

use crate::prefs::HELD_KEYS;
use crate::widgets::Tag;
use crate::{Binding, KeyCombo, Shell, theme};
use egui::{Button, Context, Grid, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui, Window};
use mesh_scene::CommandCall;
use serde_json::{Map, Value};

#[derive(Debug, Default)]
pub(crate) struct Shortcuts {
    filter: String,
    /// Also list commands without a key.
    all: bool,
    capture: Option<Capture>,
}

/// Waiting for the new key of a command.
#[derive(Debug)]
struct Capture {
    command: String,
    params: Map<String, Value>,
    /// The key it replaces.
    old: Option<KeyCombo>,
    /// Pressed, but used by something else.
    taken: Option<KeyCombo>,
    /// Why the last key is not possible.
    problem: Option<String>,
}

/// Input that is not in the key map.
const FIXED: &[(&str, &str)] = &[
    ("Space tap", "Maximize the pane under the pointer, or restore the panes"),
    ("Space hold", "Hotbox"),
    ("Escape", "Cancel the drag, close the menu or the last window"),
    ("Left", "Pick, or drag a handle; Shift toggles, Ctrl removes, Ctrl+Shift adds"),
    ("Right click", "List of pick modes and actions"),
    ("Right hold", "Marking menu: pick modes; Shift edits, Ctrl changes the selection"),
    ("Alt+Left", "Orbit"),
    ("Alt+Middle", "Pan"),
    ("Alt+Right", "Zoom"),
    ("Wheel", "Zoom at the pointer"),
    ("Middle drag", "On a menu item: put it on the shelf"),
];

fn title(shell: &Shell, command: &str, params: &Map<String, Value>) -> String {
    let label = shell.registry().get(command).map_or(command, |s| s.label);
    let values: Vec<_> = params.values().map(|v| v.as_str().map_or_else(|| v.to_string(), |s| s.replace('_', " "))).collect();
    if values.is_empty() { label.to_owned() } else { format!("{label}: {}", values.join(", ")) }
}

/// The part before the dot, for reading.
fn group(command: &str) -> String {
    let word = command.split('.').next().unwrap_or_default().replace('_', " ");
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

pub(crate) fn show(shell: &mut Shell, ctx: &Context) {
    let Some(mut state) = shell.shortcuts.take() else { return };
    let (mut open, mut close) = (true, false);
    let mut choice = None;
    let r = Window::new("Keyboard Shortcuts")
        .id(egui::Id::unique("dialog.shortcuts"))
        .open(&mut open)
        .collapsible(false)
        .default_size([520.0, 520.0])
        .default_pos(ctx.content_rect().center() - egui::vec2(350.0, 290.0))
        .show(ctx, |ui| choice = contents(shell, ui, &mut state, &mut close));
    if let Some(r) = r {
        crate::widgets::mark(
            ctx,
            r.response.layer_id,
            "dialog.shortcuts",
            "Keyboard Shortcuts",
            "window",
            r.response.rect,
            Value::Null,
        );
    }
    if open && !close {
        shell.shortcuts = Some(state);
        if let Some(keys) = choice {
            shell.finish_capture(keys);
        }
    }
}

/// What to do about a key that is taken: use it anyway, or `None` to keep it.
type Choice = Option<Option<KeyCombo>>;

fn contents(shell: &mut Shell, ui: &mut Ui, state: &mut Shortcuts, close: &mut bool) -> Choice {
    ui.horizontal(|ui| {
        let r = ui.add(TextEdit::singleline(&mut state.filter).hint_text("Search commands and keys").desired_width(240.0));
        r.tag_with("dialog.shortcuts.filter", "Search", "field", None, state.filter.as_str().into());
        ui.checkbox(&mut state.all, "Also without a key").tag_with(
            "dialog.shortcuts.all",
            "Also without a key",
            "checkbox",
            None,
            state.all.into(),
        );
    });
    let choice = state.capture.as_ref().and_then(|c| capture_line(shell, ui, c));
    ui.separator();
    // Bound entries by group, then the rest.
    let mut rows: Vec<Binding> = shell.keymap().bindings.clone();
    let mut unbound: Vec<(String, Map<String, Value>)> = Vec::new();
    if state.all {
        let bound = |id: &str| rows.iter().any(|b| b.command == id);
        unbound.extend(shell.registry().iter().filter(|s| !bound(s.id)).map(|s| (s.id.to_owned(), Map::new())));
    }
    rows.sort_by_key(|b| group(&b.command));
    let filter = state.filter.trim().to_lowercase();
    let wanted = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
    let foot = 34.0;
    ScrollArea::vertical().max_height(ui.available_height().max(260.0) - foot).auto_shrink(false).show(ui, |ui| {
        Grid::new("shortcuts").num_columns(4).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            let mut last = String::new();
            let bound = rows.iter().map(|b| (Some(b.keys), &b.command, &b.params));
            for (keys, command, params) in bound.chain(unbound.iter().map(|(c, p)| (None, c, p))) {
                let name = title(shell, command, params);
                let text = keys.map_or(String::new(), |k| k.to_string());
                if !wanted(&format!("{} {name} {text}", group(command))) {
                    continue;
                }
                let g = group(command);
                ui.weak(if g == last { "" } else { &g });
                last = g;
                // A command may have several keys, a key has one command.
                let at = if text.is_empty() { command } else { &text };
                ui.monospace(&text).tag_with(format!("dialog.shortcuts.keys.{at}"), &name, "label", None, text.as_str().into());
                ui.label(&name);
                ui.horizontal(|ui| {
                    let r = ui.add(Button::new(if keys.is_some() { "Change" } else { "Assign" }).small());
                    if r.tag(format!("dialog.shortcuts.change.{at}"), format!("Change {name}"), "button").clicked() {
                        state.capture = Some(Capture::new(command, params.clone(), keys));
                    }
                    if let Some(k) = keys {
                        let r = ui.add(Button::new("Remove").small());
                        if r.tag(format!("dialog.shortcuts.remove.{text}"), format!("Remove {text}"), "button").clicked() {
                            shell.dispatch(&CommandCall::new("keys.unbind").with("keys", k.to_string())).ok();
                        }
                    }
                });
                ui.end_row();
            }
            let held = HELD_KEYS.iter().map(|(k, _, what)| (format!("{} hold", k.name()), (*what).to_owned()));
            let fixed = FIXED.iter().map(|(k, what)| ((*k).to_owned(), (*what).to_owned()));
            for (i, (keys, what)) in held.chain(fixed).filter(|(k, w)| wanted(&format!("{k} {w}"))).enumerate() {
                ui.weak(if i == 0 { "Always" } else { "" });
                ui.monospace(keys);
                ui.label(what);
                ui.end_row();
            }
        });
    });
    ui.separator();
    ui.horizontal(|ui| {
        *close = ui.button("Close").tag("dialog.shortcuts.close", "Close", "button").clicked();
        let r = ui.button("Reset All").tag("dialog.shortcuts.reset", "Reset All", "button");
        if r.help("Back to the keys of the Classic Modeling profile").clicked() {
            shell.dispatch(&CommandCall::new("keys.reset")).ok();
        }
    });
    choice
}

fn capture_line(shell: &Shell, ui: &mut Ui, c: &Capture) -> Choice {
    let name = title(shell, &c.command, &c.params);
    let mut decision = None;
    ui.horizontal(|ui| {
        let text = match (&c.taken, &c.problem) {
            (Some(k), _) => {
                let user = shell.keymap().binding(k).map(|b| title(shell, &b.command, &b.params)).unwrap_or_default();
                format!("{k} runs {user} now.")
            }
            (None, Some(p)) => format!("{p} Press another key for {name}."),
            (None, None) => format!("Press the key for {name}, or Escape."),
        };
        ui.label(RichText::new(&text).color(theme::ACCENT)).tag("dialog.shortcuts.capture", &text, "label");
        if let Some(k) = c.taken {
            if ui.button("Replace").tag("dialog.shortcuts.replace", "Replace", "button").clicked() {
                decision = Some(Some(k));
            }
            if ui.button("Keep").tag("dialog.shortcuts.keep", "Keep", "button").clicked() {
                decision = Some(None);
            }
        }
    });
    decision
}

impl Capture {
    fn new(command: &str, params: Map<String, Value>, old: Option<KeyCombo>) -> Self {
        Capture { command: command.to_owned(), params, old, taken: None, problem: None }
    }

    fn call(&self, keys: KeyCombo) -> CommandCall {
        let mut call = CommandCall::new("keys.bind").with("keys", keys.to_string()).with("command", self.command.as_str());
        if !self.params.is_empty() {
            call = call.with("params", Value::Object(self.params.clone()));
        }
        if let Some(old) = self.old {
            call = call.with("instead_of", old.to_string());
        }
        call.with("replace", true)
    }
}

impl Shell {
    pub(crate) fn open_shortcuts(&mut self) {
        self.shortcuts.get_or_insert_default();
    }

    /// Opens the reference and waits for a key for the command.
    pub(crate) fn capture_shortcut(&mut self, command: &str, params: Map<String, Value>, old: Option<KeyCombo>) {
        let s = self.shortcuts.get_or_insert_default();
        s.capture = Some(Capture::new(command, params, old));
    }

    /// While a key is being asked for, it goes there and nowhere else. False when none is.
    pub(crate) fn feed_capture(&mut self, key: Key, m: Modifiers) -> bool {
        let Some(c) = self.shortcuts.as_mut().and_then(|s| s.capture.as_mut()) else { return false };
        let keys = KeyCombo { key, ctrl: m.ctrl || m.command, shift: m.shift, alt: m.alt };
        c.problem = None;
        c.taken = None;
        if key == Key::Escape {
            self.shortcuts.get_or_insert_default().capture = None;
        } else if let Err(e) = crate::keymap::allowed(keys) {
            c.problem = Some(e);
        } else if self.keymap().binding(&keys).is_some() {
            if let Some(c) = self.shortcuts.as_mut().and_then(|s| s.capture.as_mut()) {
                c.taken = Some(keys);
            }
        } else {
            self.finish_capture(Some(keys));
        }
        true
    }

    /// Binds the key, or keeps everything as it is.
    pub(crate) fn finish_capture(&mut self, keys: Option<KeyCombo>) {
        let Some(c) = self.shortcuts.as_mut().and_then(|s| s.capture.take()) else { return };
        if let Some(k) = keys {
            self.dispatch(&c.call(k)).ok();
        }
    }
}
