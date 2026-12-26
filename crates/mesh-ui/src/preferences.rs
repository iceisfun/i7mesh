//! The Preferences window. Every field runs a command as soon as it changes: there is no OK button,
//! and nothing here that a script could not do.

use crate::Shell;
use crate::option_box::{choice_label, to_field};
use crate::prefs::{self, Chord, Prefs, color_text, parse_color};
use crate::scrub::{self, ScrubStep};
use crate::widgets::Tag;
use egui::{Button, ComboBox, Context, PointerButton, RichText, ScrollArea, TextEdit, Ui, Window};
use mesh_core::LengthUnit;
use mesh_scene::{CommandCall, ParamKind, ParamSpec, Params};
use serde_json::{Map, Value};

/// The ids of the pages, in the order of the window.
pub(crate) const PAGES: &[&str] =
    &["interface", "viewport", "navigation", "manipulators", "selection", "units", "files", "export"];
const LABELS: &[&str] = &[
    "Interface",
    "Viewport and Grid",
    "Navigation and Mouse",
    "Manipulators and Snapping",
    "Selection",
    "Units",
    "Files and Recovery",
    "Export",
];

#[derive(Clone, Copy)]
enum Item {
    Head(&'static str),
    /// A parameter of `preferences.set`.
    Pref(&'static str),
    /// The saved option of another command.
    Option(&'static str, &'static str),
    /// The unit of the open scene.
    SceneUnit,
    /// A button that runs a command.
    Run(&'static str, &'static str),
    Note(&'static str),
}
use Item::{Head, Note, Option as Opt, Pref, Run, SceneUnit};

const GRID: &str = "display.grid";
const OBJ: &str = "file.export_obj";
const STL: &str = "file.export_stl";

fn items(page: &str) -> &'static [Item] {
    match page {
        "interface" => &[
            Pref("ui_scale"),
            Pref("theme"),
            Pref("accent"),
            Head("Timing"),
            Pref("double_click_time"),
            Pref("tooltip_delay"),
            Pref("hotbox_delay"),
            Pref("marking_delay"),
            Pref("scrub_speed"),
            Head("Updates"),
            Pref("check_updates"),
            Head("More"),
            Run("window.shortcuts", "Hotkey Editor..."),
            Run("shelf.reset", "Reset Shelves"),
        ],
        "viewport" => &[
            Head("Colors"),
            Pref("background_color"),
            Pref("grid_color"),
            Pref("wire_color"),
            Pref("selection_color"),
            Pref("hover_color"),
            Head("Grid"),
            Opt(GRID, "extent"),
            Opt(GRID, "major_every"),
            Opt(GRID, "subdivisions"),
            Opt(GRID, "show_axes"),
            Opt(GRID, "show_minor"),
            Opt(GRID, "show_labels"),
        ],
        "navigation" => &[
            Pref("navigation"),
            Pref("orbit_drag"),
            Pref("pan_drag"),
            Pref("zoom_drag"),
            Pref("orbit_speed"),
            Pref("zoom_speed"),
            Head("Wheel"),
            Pref("wheel_reversed"),
            Pref("zoom_to_pointer"),
            Note("The left button picks and the right one opens the marking menu; with Alt they are free for the camera."),
        ],
        "manipulators" => &[
            Pref("handle_size"),
            Pref("handle_reach"),
            Head("Snapping"),
            Pref("snap_follows_grid"),
            Pref("snap_step"),
            Pref("rotate_step"),
            Pref("scale_step"),
            Pref("snap_reach"),
        ],
        "selection" => &[Pref("pick_reach"), Pref("marquee_encloses"), Pref("hover_highlight"), Pref("double_click_extends")],
        "units" => &[SceneUnit, Pref("new_scene_unit"), Note("Changing the unit changes how sizes are written, not the sizes.")],
        "files" => &[
            Pref("open_last"),
            Pref("recent_limit"),
            Run("file.clear_recent", "Clear Recent Files"),
            Head("Recovery"),
            Pref("autosave_minutes"),
            Run("file.recover", "Recover Unsaved Work..."),
        ],
        "export" => &[
            Head("OBJ"),
            Opt(OBJ, "unit"),
            Opt(OBJ, "up"),
            Opt(OBJ, "selected_only"),
            Head("STL"),
            Opt(STL, "unit"),
            Opt(STL, "up"),
            Opt(STL, "selected_only"),
            Opt(STL, "ascii"),
        ],
        _ => &[],
    }
}

/// The window while it is open.
#[derive(Debug)]
pub(crate) struct Preferences {
    page: &'static str,
    filter: String,
    /// Bring it before the other windows.
    raise: bool,
    /// Puts back the number that is being dragged.
    scrubbed: Option<CommandCall>,
}

/// One value on a page: where it lives and what it is now.
struct Field {
    id: String,
    spec: ParamSpec,
    label: String,
    value: Value,
    command: &'static str,
}

impl Field {
    fn set(&self, v: impl Into<Value>) -> CommandCall {
        let v = v.into();
        match self.command {
            prefs::COMMAND | GRID | "document.set_unit" => CommandCall::new(self.command).with(self.spec.name, v),
            other => {
                let params = Value::Object(Map::from_iter([(self.spec.name.to_owned(), v)]));
                CommandCall::new("options.set").with("command", other).with("params", params)
            }
        }
    }
    fn is_changed(&self) -> bool {
        self.command != "document.set_unit" && self.spec.default.to_json().is_some_and(|d| d != self.value)
    }
}

fn field_of(shell: &Shell, item: Item) -> Option<Field> {
    let (command, name) = match item {
        Pref(name) => (prefs::COMMAND, name),
        Opt(command, name) => (command, name),
        SceneUnit => ("document.set_unit", "unit"),
        Head(_) | Run(..) | Note(_) => return None,
    };
    let spec = *shell.registry().get(command)?.params.iter().find(|p| p.name == name)?;
    let value = match item {
        SceneUnit => shell.engine().document().display_unit.symbol().into(),
        Pref(_) => shell.prefs.params().0.remove(name)?,
        _ => shell.saved_values(command).remove(name)?,
    };
    let short = match command {
        GRID => "grid.",
        OBJ => "obj.",
        STL => "stl.",
        "document.set_unit" => "scene.",
        _ => "",
    };
    let label = if matches!(item, SceneUnit) { "Unit of this scene".to_owned() } else { spec.label.to_owned() };
    Some(Field { id: format!("dialog.preferences.field.{short}{name}"), spec, label, value, command })
}

pub(crate) fn show(shell: &mut Shell, ctx: &Context) {
    let Some(mut state) = shell.preferences.take() else { return };
    let (mut open, mut close) = (true, false);
    let screen = ctx.content_rect();
    let size = egui::vec2(620.0, 440.0).min(screen.size() - egui::vec2(24.0, 60.0));
    let r = Window::new("Preferences")
        .id(egui::Id::unique("dialog.preferences"))
        .open(&mut open)
        .collapsible(false)
        .default_size(size)
        .max_size(screen.size() - egui::vec2(16.0, 40.0))
        .default_pos(screen.center() - size * 0.5 - egui::vec2(0.0, 20.0))
        .show(ctx, |ui| contents(shell, ui, &mut state, &mut close));
    if let Some(r) = r {
        let r = r.response;
        if std::mem::take(&mut state.raise) {
            ctx.move_to_top(r.layer_id);
        }
        crate::widgets::mark(ctx, r.layer_id, "dialog.preferences", "Preferences", "window", r.rect, state.page.into());
    }
    if shell.scrub.is_none()
        && let Some(call) = state.scrubbed.take()
    {
        // Escape ended the drag.
        shell.dispatch(&call).ok();
    }
    // A button in the window may have opened it again on another page.
    if open && !close && shell.preferences.is_none() {
        shell.preferences = Some(state);
    }
}

fn contents(shell: &mut Shell, ui: &mut Ui, state: &mut Preferences, close: &mut bool) {
    ui.horizontal(|ui| {
        let r = ui.add(TextEdit::singleline(&mut state.filter).hint_text("Search all pages").desired_width(200.0));
        r.tag_with("dialog.preferences.filter", "Search", "field", None, state.filter.as_str().into());
    });
    ui.separator();
    let filter = state.filter.trim().to_lowercase();
    let (mut left, mut right) = crate::widgets::split(ui, 175.0);
    ScrollArea::vertical().id_salt("preference pages").show(&mut left, |ui| {
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for (page, label) in PAGES.iter().zip(LABELS) {
                let on = filter.is_empty() && state.page == *page;
                let r = ui.selectable_label(on, *label);
                let r = r.tag_with(format!("dialog.preferences.category.{page}"), *label, "button", None, on.into());
                if r.clicked() {
                    state.page = page;
                    state.filter.clear();
                }
            }
        });
    });
    crate::widgets::scroll_beside(&mut right);
    let area = ScrollArea::both().id_salt(("preferences", state.page, filter.is_empty()));
    area.auto_shrink(false).show(&mut right, |ui| {
        if filter.is_empty() {
            page(shell, ui, state, state.page, "");
        } else {
            let mut found = false;
            for p in PAGES {
                found |= page(shell, ui, state, p, &filter);
            }
            if !found {
                ui.weak("Nothing is called that.");
            }
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        *close = ui.button("Close").tag("dialog.preferences.close", "Close", "button").clicked();
        let r = ui.button("Reset Page").tag("dialog.preferences.reset", "Reset Page", "button");
        if r.help("Bring back the values this page came with").clicked() {
            shell.dispatch(&CommandCall::new("preferences.reset").with("page", state.page)).ok();
        }
        let r = ui.button("Reset All").tag("dialog.preferences.reset_all", "Reset All", "button");
        if r.help("Bring back all preferences; keys and shelves stay").clicked() {
            shell.dispatch(&CommandCall::new("preferences.reset")).ok();
        }
        ui.weak("Changes apply at once and are kept.");
    });
}

/// The page, or what of it matches the filter. False when nothing does.
fn page(shell: &mut Shell, ui: &mut Ui, state: &mut Preferences, page: &str, filter: &str) -> bool {
    let title = PAGES.iter().position(|p| *p == page).map_or("", |i| LABELS[i]);
    let whole = filter.is_empty() || title.to_lowercase().contains(filter);
    let mut head = "";
    let wanted: Vec<(Item, Option<Field>)> = items(page)
        .iter()
        .filter_map(|i| {
            if let Head(h) = i {
                head = h;
            }
            let f = field_of(shell, *i);
            let text = match (i, &f) {
                (_, Some(f)) => format!("{} {} {head}", f.label, f.spec.help),
                (Run(_, label), _) => (*label).to_owned(),
                _ => String::new(),
            };
            (whole || text.to_lowercase().contains(filter) && !text.is_empty()).then_some((*i, f))
        })
        .collect();
    if wanted.is_empty() {
        return false;
    }
    ui.heading(title);
    for (item, field) in wanted {
        match item {
            Head(h) => {
                ui.add_space(6.0);
                ui.label(RichText::new(h).strong());
            }
            Note(n) => {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(n).weak()).wrap());
            }
            Run(command, label) => drop(ui.horizontal(|ui| {
                ui.add_space(NAMES);
                run_button(shell, ui, command, label);
            })),
            _ => {
                if let Some(f) = field {
                    ui.horizontal(|ui| show_field(shell, ui, state, &f));
                }
            }
        }
    }
    ui.add_space(6.0);
    true
}

fn run_button(shell: &mut Shell, ui: &mut Ui, command: &str, label: &str) {
    let a = shell.availability(command, &Map::new());
    let r = ui.add_enabled(a.enabled, Button::new(label));
    let id = format!("dialog.preferences.run.{command}");
    let help = shell.registry().get(command).map_or("", |s| s.help);
    if r.tag_with(id, label, "button", a.reason.as_deref(), Value::Null).help(help).clicked() {
        shell.dispatch(&CommandCall::new(command)).ok();
    }
}

/// The width of the names, and of the values beside them.
const NAMES: f32 = 190.0;
const VALUES: f32 = 160.0;

fn show_field(shell: &mut Shell, ui: &mut Ui, state: &mut Preferences, f: &Field) {
    let left = ui.cursor().left();
    let go_to = |ui: &mut Ui, x: f32| ui.add_space((left + x - ui.cursor().left()).max(0.0));
    name(shell, ui, state, f);
    go_to(ui, NAMES);
    let help = f.spec.help;
    match f.spec.kind {
        ParamKind::Bool => {
            let mut on = f.value.as_bool().unwrap_or(false);
            let r = ui.checkbox(&mut on, "").tag_with(&f.id, &f.label, "checkbox", None, on.into()).help(help);
            if r.changed() {
                shell.dispatch(&f.set(on)).ok();
            }
        }
        ParamKind::Choice(of) => {
            let now = f.value.as_str().unwrap_or_default();
            let of: Vec<_> = of.iter().map(|c| ((*c).to_owned(), choice_text(f, c))).collect();
            if let Some(new) = combo(ui, f, now, &choice_text(f, now), &of) {
                shell.dispatch(&f.set(new)).ok();
            }
        }
        ParamKind::Text if f.spec.name.ends_with("_drag") => chord(shell, ui, f),
        ParamKind::Text => {
            let text = f.value.as_str().unwrap_or_default();
            let color = parse_color(text).unwrap_or_default();
            let mut rgb = [color.r(), color.g(), color.b()];
            let r = ui.color_edit_button_srgb(&mut rgb);
            let r = r.tag_with(format!("{}.swatch", f.id), &f.label, "button", None, text.into()).help(help);
            if r.changed() {
                let [r, g, b] = rgb;
                shell.dispatch(&f.set(color_text(egui::Color32::from_rgb(r, g, b)))).ok();
            }
            shell.value_field(ui, &f.id, &f.label, text, 70.0, |t| f.set(t));
        }
        _ => {
            let unit = shell.engine().document().display_unit;
            let text = to_field(&f.spec, f.value.clone(), unit);
            shell.value_field(ui, &f.id, &f.label, text.as_str().unwrap_or_default(), 90.0, |t| f.set(t));
        }
    }
    if f.is_changed()
        && let Some(default) = f.spec.default.to_json()
    {
        go_to(ui, NAMES + VALUES);
        let id = f.id.replace(".field.", ".default.");
        let r = ui.add(Button::new("Default").small()).tag(id, format!("{} as it came", f.label), "button");
        if r.help("Back to the value the program came with").clicked() {
            let call = if f.spec.name.ends_with("_drag") { chord_call(shell, f, default) } else { f.set(default) };
            shell.dispatch(&call).ok();
        }
    }
}

fn choice_text(f: &Field, c: &str) -> String {
    match (f.spec.name, c) {
        ("new_scene_unit", c) => c.to_owned(),
        ("navigation", "alt") => "Alt and a button".into(),
        ("navigation", "alt_or_middle") => "Alt, or the middle button".into(),
        ("navigation", "custom") => "As set below".into(),
        ("up", c) => c.to_uppercase(),
        _ => choice_label(&f.spec, c),
    }
}

fn combo(ui: &mut Ui, f: &Field, now: &str, text: &str, of: &[(String, String)]) -> Option<String> {
    let mut new = None;
    let r = ComboBox::from_id_salt(&f.id).selected_text(text).width(150.0).show_ui(ui, |ui| {
        for (value, text) in of {
            let r = ui.selectable_label(value == now, text).tag(format!("{}:{value}", f.id), text, "button");
            if r.clicked() {
                new = Some(value.clone());
            }
        }
    });
    r.response.tag_with(&f.id, &f.label, "menu", None, Value::from(now)).help(f.spec.help);
    new
}

/// The label of a field; numbers change when it is dragged.
fn name(shell: &mut Shell, ui: &mut Ui, state: &mut Preferences, f: &Field) {
    let number = matches!(f.spec.kind, ParamKind::Length | ParamKind::Angle | ParamKind::Number | ParamKind::Integer);
    // The interface would change its size under the pointer.
    let Some(now) = f.value.as_f64().filter(|_| number && f.spec.name != "ui_scale") else {
        ui.label(&f.label).help(f.spec.help);
        return;
    };
    let text = RichText::new(&f.label);
    let (_, step) = scrub::label(ui, &mut shell.scrub, &shell.prefs, &f.id, text, f.spec.help, now);
    match step {
        Some(ScrubStep::Move { travel, base }) => {
            let unit = shell.engine().document().display_unit;
            let v = base + scrub::change(f.spec.kind, unit, travel);
            let v = v.clamp(f.spec.min.unwrap_or(f64::MIN), f.spec.max.unwrap_or(f64::MAX));
            let of = |v: f64| if f.spec.kind == ParamKind::Integer { Value::from(v.round() as i64) } else { v.into() };
            state.scrubbed.get_or_insert_with(|| f.set(of(base)));
            shell.dispatch(&f.set(of(v))).ok();
        }
        Some(ScrubStep::End) => state.scrubbed = None,
        None => {}
    }
}

/// Sets a camera drag. One that is taken changes places with the other.
fn chord_call(shell: &Shell, f: &Field, new: Value) -> CommandCall {
    let all = shell.prefs.params();
    let taken = |other: &&str| *other != f.spec.name && all.get(other) == Some(&new);
    let other = ["orbit_drag", "pan_drag", "zoom_drag"].into_iter().find(taken);
    let call = f.set(new);
    if let Some(other) = other { call.with(other, f.value.clone()) } else { call }
}

/// Which buttons and keys move the camera. Choosing one makes the drags custom.
fn chord(shell: &mut Shell, ui: &mut Ui, f: &Field) {
    let now = f.value.as_str().unwrap_or_default();
    let mut of = Vec::new();
    for button in [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary] {
        for bits in 0..8 {
            let c = Chord { alt: bits & 1 == 0, shift: bits & 2 != 0, ctrl: bits & 4 != 0, ..Chord::new(button) };
            if c.allowed().is_ok() {
                of.push((c.to_string(), c.to_string()));
            }
        }
    }
    let Some(new) = combo(ui, f, now, now, &of) else { return };
    shell.dispatch(&chord_call(shell, f, new.into()).with("navigation", "custom")).ok();
}

impl Shell {
    /// Opens the window, on a page when one is named.
    pub(crate) fn open_preferences(&mut self, page: Option<&str>) {
        let page = page.and_then(|p| PAGES.iter().find(|x| **x == p)).copied();
        let page = page.or(self.preferences.as_ref().map(|p| p.page)).unwrap_or(PAGES[0]);
        self.preferences = Some(Preferences { page, filter: String::new(), raise: true, scrubbed: None });
    }

    pub(crate) fn reset_preferences(&mut self, page: Option<&str>) {
        let of = |p: &str| items(p).iter().copied();
        let pages = PAGES.iter().filter(|p| page.is_none_or(|x| x == **p)).flat_map(|p| of(p));
        let mut new = self.prefs.changed();
        for item in pages.collect::<Vec<_>>() {
            match item {
                Pref(name) => drop(new.0.remove(name)),
                Opt(command, name) => {
                    let mut saved = self.engine().options.get(command).cloned().unwrap_or_default();
                    saved.remove(name);
                    self.engine_mut().options.put(command, saved);
                }
                _ => {}
            }
        }
        // Missing values are the factory's, not the saved ones.
        let resolved = Params::resolve(prefs::PARAMS, &new.0, None, LengthUnit::default());
        self.set_prefs(resolved.and_then(|p| Prefs::read(&p)).unwrap_or_default());
        self.apply_grid_options();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preference_is_on_one_page() {
        let shell = Shell::default();
        let mut seen = Vec::new();
        assert_eq!(PAGES.len(), LABELS.len());
        for item in PAGES.iter().flat_map(|p| items(p)) {
            match item {
                Head(_) | Note(_) => {}
                Run(c, _) => assert!(shell.registry().get(c).is_some(), "{c}"),
                i => {
                    let f = field_of(&shell, *i).expect("a field of a known command");
                    assert!(!seen.contains(&f.id), "{} twice", f.id);
                    seen.push(f.id);
                }
            }
        }
        for p in prefs::PARAMS {
            assert!(seen.contains(&format!("dialog.preferences.field.{}", p.name)), "{} is on no page", p.name);
        }
        for (command, short) in [(GRID, "grid"), (OBJ, "obj"), (STL, "stl")] {
            for p in shell.registry().get(command).unwrap().params.iter().filter(|p| p.option) {
                assert!(seen.contains(&format!("dialog.preferences.field.{short}.{}", p.name)), "{command} {}", p.name);
            }
        }
    }
}
