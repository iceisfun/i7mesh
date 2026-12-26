//! The settings window behind an option square, generated from the command's parameter table.
//!
//! Opening shows a preview of commands that can preview, and changes nothing. Create commits once
//! and closes, Apply commits once and stays, Close drops the preview. After an Apply the preview
//! stays off until a value changes, so the result is not covered by a second copy of itself.
//! The command works on the selection as it is at the moment, so picking something else while the
//! window is open moves the preview there.

use crate::Shell;
use crate::scrub::{self, ScrubStep};
use crate::theme;
use crate::widgets::{Tag, field_id, value_field};
use egui::{ComboBox, Context, Ui, Window};
use mesh_core::units::format_number;
use mesh_scene::{CommandCall, CommandError, CommandSpec, Needs, ParamDefault, ParamKind, ParamSpec, SessionKind};
use serde_json::{Map, Value};

pub(crate) struct OptionBox {
    pub command: &'static str,
    /// What the fields show, by parameter name.
    fields: Map<String, Value>,
    /// The first problem with the values.
    error: Option<String>,
    preview: Preview,
    /// Shown before; a name that has to be typed has the keyboard from the first frame on.
    shown: bool,
    asks: bool,
    /// Something was entered. Until then a missing value is no mistake.
    touched: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preview {
    /// Start or restart it in the next frame.
    Wanted,
    Running,
    /// Set aside for a drag in a pane, which previews itself.
    Waiting,
    Off,
}

impl OptionBox {
    pub fn new(shell: &Shell, spec: &CommandSpec) -> Self {
        let mut b = OptionBox {
            command: spec.id,
            fields: Map::new(),
            error: None,
            preview: Preview::Wanted,
            shown: false,
            asks: first_to_type(spec).is_some(),
            touched: false,
        };
        b.fill(shell, spec, true);
        b
    }

    /// Sets the fields from the saved options or the factory defaults.
    fn fill(&mut self, shell: &Shell, spec: &CommandSpec, saved: bool) {
        let unit = shell.engine().document().display_unit;
        let saved = shell.engine().options.get(spec.id).filter(|_| saved);
        for p in shown(spec) {
            let v = saved.and_then(|m| m.get(p.name)).cloned().or_else(|| p.default.to_json());
            self.fields.insert(p.name.to_owned(), to_field(p, v.unwrap_or_default(), unit));
        }
    }

    /// The fields as call parameters. Empty text of an optional parameter leaves it out.
    fn params(&self) -> Map<String, Value> {
        self.fields.iter().filter(|(_, v)| !v.is_null() && v.as_str() != Some("")).map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// It opened with the keyboard in a field, and nothing has been entered yet.
    pub(crate) fn awaits_name(&self) -> bool {
        self.asks && !self.touched
    }

    /// A value is missing that only the user can give.
    fn incomplete(&self, spec: &CommandSpec) -> bool {
        let given = self.params();
        shown(spec).any(|p| p.default == ParamDefault::Required && !given.contains_key(p.name))
    }
}

/// The first text that the command cannot do without.
fn first_to_type(spec: &CommandSpec) -> Option<&'static str> {
    shown(spec).find(|p| p.default == ParamDefault::Required && p.kind == ParamKind::Text).map(|p| p.name)
}

fn shown(spec: &CommandSpec) -> impl Iterator<Item = &'static ParamSpec> {
    spec.params.iter().filter(|p| p.option || p.default == ParamDefault::Required)
}

/// Lengths and angles are edited as text in display units.
fn to_field(p: &ParamSpec, v: Value, unit: mesh_core::LengthUnit) -> Value {
    let text = |v: &Value, length: bool| match v.as_f64() {
        Some(x) if length => Value::from(unit.format(x)),
        Some(x) => Value::from(format_number(x)),
        None => v.clone(),
    };
    let length = matches!(p.kind, ParamKind::Length | ParamKind::Point);
    match (p.kind, &v) {
        (ParamKind::Point | ParamKind::Vector | ParamKind::Angles, Value::Array(a)) => {
            a.iter().map(|x| text(x, length)).collect()
        }
        (ParamKind::Point | ParamKind::Vector | ParamKind::Angles, _) => vec![Value::from("0"); 3].into(),
        (ParamKind::Length | ParamKind::Angle | ParamKind::Number | ParamKind::Integer, _) => text(&v, length),
        (ParamKind::Text | ParamKind::Json, Value::Null) => Value::from(""),
        _ => v,
    }
}

pub(crate) fn show(shell: &mut Shell, ctx: &Context) {
    let mut boxes = std::mem::take(&mut shell.option_boxes);
    boxes.retain_mut(|b| window(shell, ctx, b));
    // Boxes opened while drawing were pushed onto the emptied list.
    boxes.append(&mut shell.option_boxes);
    shell.option_boxes = boxes;
}

/// Returns false when the window should close.
fn window(shell: &mut Shell, ctx: &Context, b: &mut OptionBox) -> bool {
    let Some(spec) = shell.registry().get(b.command).copied() else { return false };
    refresh_preview(shell, &spec, b);
    let mut keep = true;
    let mut open = true;
    let id = format!("options.{}", spec.id);
    let creates = spec.id.starts_with("create.");
    let is_settings = spec.label.ends_with("Settings") || spec.label.ends_with("Preferences");
    let title = if is_settings || !spec.has_options() { spec.label.to_owned() } else { format!("{} Options", spec.label) };
    let rows = shown(&spec).count() as f32;
    let at = free_corner(shell, ctx, egui::vec2(345.0, 135.0 + 24.0 * rows));
    let out =
        Window::new(title).id(egui::Id::unique(&id)).open(&mut open).collapsible(false).resizable(false).default_pos(at).show(
            ctx,
            |ui| {
                let mut changed = false;
                let mut focus = (!std::mem::replace(&mut b.shown, true)).then(|| first_to_type(&spec)).flatten();
                egui::Grid::new("fields").num_columns(2).show(ui, |ui| {
                    for p in shown(&spec) {
                        changed |= label(shell, ui, &format!("{id}.field.{}", p.name), p, &mut b.fields);
                        let v = b.fields.entry(p.name).or_insert(Value::Null);
                        changed |= field(ui, &format!("{id}.field.{}", p.name), p, v, focus.take_if(|f| *f == p.name).is_some());
                        ui.end_row();
                    }
                });
                if changed {
                    b.touched = true;
                    b.preview = Preview::Wanted;
                    refresh_preview(shell, &spec, b);
                }
                let availability = shell.availability(spec.id, &b.params());
                let problem = b.error.clone().or(availability.reason);
                match &problem {
                    Some(_) if !b.touched && b.incomplete(&spec) => ui.label(spec.help),
                    Some(why) => ui.colored_label(theme::ERROR, why.as_str()).tag(format!("{id}.error"), why.as_str(), "label"),
                    None => ui.label(spec.help),
                };
                if let Some(text) = targets(shell, &spec) {
                    ui.weak(&text).tag(format!("{id}.target"), &text, "label");
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let button = |ui: &mut Ui, name: &str, text: &str, reason: Option<&str>| {
                        let r = ui.add_enabled(reason.is_none(), egui::Button::new(text));
                        r.tag_with(format!("{id}.{name}"), text, "button", reason, Value::Null).clicked()
                    };
                    let why = problem.as_deref();
                    if button(ui, "create", if creates { "Create" } else { "OK" }, why) {
                        keep = !commit(shell, &spec, b);
                    }
                    if button(ui, "apply", "Apply", why) {
                        commit(shell, &spec, b);
                    }
                    if button(ui, "close", "Close", None) {
                        keep = false;
                    }
                    if spec.has_options() {
                        if button(ui, "reset", "Reset", None) {
                            b.fill(shell, &spec, false);
                            b.preview = Preview::Wanted;
                        }
                        if button(ui, "save", "Save Settings", why) {
                            save(shell, &spec, b);
                        }
                    }
                });
            },
        );
    if let Some(r) = out {
        crate::widgets::mark(ctx, r.response.layer_id, id, spec.label, "window", r.response.rect, Value::Null);
    }
    if !(keep && open) {
        b.discard(shell);
        return false;
    }
    true
}

/// Where a new window of about this size hides the least: in the corner of the panes that keeps the
/// active pane, with its preview, and the windows already open in view.
fn free_corner(shell: &Shell, ctx: &Context, size: egui::Vec2) -> egui::Pos2 {
    let panes = &shell.workspace;
    let area = panes.panes().iter().filter_map(|p| p.rect).reduce(egui::Rect::union).unwrap_or(ctx.content_rect()).shrink(8.0);
    let mut keep: Vec<egui::Rect> = panes.pane(panes.active).rect.into_iter().collect();
    keep.extend(crate::widgets::windows(ctx));
    let (right, bottom) = (area.right() - size.x, area.bottom() - size.y);
    let corners = [
        egui::pos2(area.left(), area.top() + 18.0),
        egui::pos2(area.left(), bottom),
        egui::pos2(right, area.top() + 18.0),
        egui::pos2(right, bottom),
    ];
    let hidden = |at: &egui::Pos2| -> f32 {
        let own = egui::Rect::from_min_size(*at, size);
        keep.iter().map(|r| own.intersect(*r)).filter(|r| r.is_positive()).map(|r| r.area()).sum()
    };
    corners.into_iter().min_by(|a, b| hidden(a).total_cmp(&hidden(b))).unwrap_or(area.min)
}

fn call(spec: &CommandSpec, b: &OptionBox) -> CommandCall {
    CommandCall { params: b.params(), ..CommandCall::new(spec.id) }
}

fn refresh_preview(shell: &mut Shell, spec: &CommandSpec, b: &mut OptionBox) {
    let ours = shell.engine().session().is_some_and(|s| s.kind() == SessionKind::Draft && s.call().command == spec.id);
    let dragging = shell.engine().session().is_some_and(|s| s.kind() == SessionKind::Drag);
    match b.preview {
        Preview::Running if dragging => b.preview = Preview::Waiting,
        // Another option box took over the preview.
        Preview::Running if !ours => b.preview = Preview::Off,
        Preview::Waiting if !dragging => b.preview = Preview::Wanted,
        _ => {}
    }
    if b.preview == Preview::Wanted {
        let call = call(spec, b);
        let words = |e: CommandError| e.in_words(spec.params).to_string();
        b.error = shell.engine().resolve(spec, &call).err().map(words);
        let started = if ours {
            shell.engine_mut().update_session(call.params).map_err(words)
        } else {
            shell.engine_mut().begin_session(SessionKind::Draft, call).map_err(words)
        };
        let running = shell.engine().session().is_some_and(|s| s.kind() == SessionKind::Draft && s.call().command == spec.id);
        b.preview = if running { Preview::Running } else { Preview::Off };
        if running && b.error.is_none() {
            b.error = started.err();
        }
    }
    if b.preview == Preview::Running {
        let error = shell.engine().session().and_then(|s| s.error()).cloned();
        b.error = error.map(|e| e.in_words(spec.params).to_string());
    }
}

/// One undo entry; the settings become the saved options.
fn commit(shell: &mut Shell, spec: &CommandSpec, b: &mut OptionBox) -> bool {
    let done = if b.preview == Preview::Running {
        let r = shell.engine_mut().commit_session();
        shell.report(&r);
        r.is_ok()
    } else {
        shell.dispatch(&call(spec, b)).is_ok()
    };
    if done {
        save(shell, spec, b);
        b.preview = Preview::Off;
    }
    done
}

fn save(shell: &mut Shell, spec: &CommandSpec, b: &OptionBox) {
    if let Ok(p) = shell.engine().resolve(spec, &call(spec, b)) {
        shell.engine_mut().options.save(spec.id, spec.params, &p);
    }
}

/// The name of a field. Numbers change when it is dragged. Returns whether the value changed.
fn label(shell: &mut Shell, ui: &mut Ui, id: &str, p: &ParamSpec, fields: &mut Map<String, Value>) -> bool {
    let unit = shell.engine().document().display_unit;
    let number = matches!(p.kind, ParamKind::Length | ParamKind::Angle | ParamKind::Number | ParamKind::Integer);
    let now = fields.get(p.name).filter(|_| number).and_then(|v| p.canonical(v, unit).ok()).and_then(|v| v.as_f64());
    let Some(now) = now.or(shell.scrub.as_ref().map(|s| s.base).filter(|_| number)) else {
        ui.label(p.label).help(p.help);
        return false;
    };
    let text = egui::RichText::new(p.label);
    let (_, step) = scrub::label(ui, &mut shell.scrub, &shell.prefs, id, text, p.help, now);
    let Some(ScrubStep::Move { travel, base }) = step else { return false };
    let v = (base + scrub::change(p.kind, unit, travel)).clamp(p.min.unwrap_or(f64::MIN), p.max.unwrap_or(f64::MAX));
    let v = to_field(p, v.into(), unit);
    fields.insert(p.name.to_owned(), v.clone()) != Some(v)
}

/// What the command will work on: what the preview does, or the selection.
fn targets(shell: &Shell, spec: &CommandSpec) -> Option<String> {
    if spec.needs == Needs::Nothing {
        return None;
    }
    let engine = shell.engine();
    let previewed = engine.session().filter(|s| s.call().command == spec.id).map(|s| s.base());
    let state = previewed.unwrap_or(engine.committed());
    let sel = &state.selection;
    let name = |n: &mesh_core::NodeId| state.doc.node(*n).map_or("?", |n| n.name.as_str()).to_owned();
    let mut names: Vec<_> = sel.objects().iter().take(3).map(name).collect();
    if sel.objects().len() > 3 {
        names.push(format!("{} more", sel.objects().len() - 3));
    }
    if names.is_empty() {
        return Some("Works on: nothing selected".into());
    }
    let what = sel.mode.component().map_or(String::new(), |k| format!("{} of ", k.count_label(sel.components().len())));
    Some(format!("Works on: {what}{}", names.join(", ")))
}

/// A choice in words. Unit symbols are written as they are.
pub(crate) fn choice_label(p: &ParamSpec, value: &str) -> String {
    if p.name == "unit" { value.to_owned() } else { crate::menus::title_case(value) }
}

/// One editor. Returns whether the value changed.
fn field(ui: &mut Ui, id: &str, p: &ParamSpec, v: &mut Value, focus: bool) -> bool {
    let text_field = |ui: &mut Ui, id: &str, v: &mut Value, width: f32| {
        let mut text = v.as_str().map_or_else(|| if v.is_null() { String::new() } else { v.to_string() }, str::to_owned);
        let r = value_field(ui, field_id(id), &mut text, width);
        let r = r.tag_with(id, p.label, "field", None, Value::from(text.as_str())).help(p.help);
        if focus {
            r.request_focus();
        }
        if r.changed() {
            *v = Value::from(text);
        }
        r.changed()
    };
    match p.kind {
        ParamKind::Bool => {
            let mut on = v.as_bool().unwrap_or(false);
            let r = ui.checkbox(&mut on, "").tag_with(id, p.label, "checkbox", None, on.into()).help(p.help);
            *v = on.into();
            r.changed()
        }
        ParamKind::Choice(of) => {
            let old = v.as_str().unwrap_or_default().to_owned();
            let mut now = old.clone();
            let r = ComboBox::from_id_salt(id).selected_text(choice_label(p, &now)).show_ui(ui, |ui| {
                for c in of {
                    let text = choice_label(p, c);
                    ui.selectable_value(&mut now, (*c).to_owned(), &text).tag(format!("{id}:{c}"), &text, "button");
                }
            });
            r.response.tag_with(id, p.label, "menu", None, Value::from(now.as_str())).help(p.help);
            *v = Value::from(now.as_str());
            now != old
        }
        ParamKind::Point | ParamKind::Vector | ParamKind::Angles => {
            let mut changed = false;
            ui.horizontal(|ui| {
                for (axis, item) in ["x", "y", "z"].iter().zip(v.as_array_mut().into_iter().flatten()) {
                    changed |= text_field(ui, &format!("{id}.{axis}"), item, 64.0);
                }
            });
            changed
        }
        _ => text_field(ui, id, v, 130.0),
    }
}

impl Shell {
    /// Opens the option box of a command, or does nothing when it is open already.
    pub(crate) fn open_options(&mut self, command: &str) {
        let Some(spec) = self.registry().get(command).copied() else { return };
        if !self.option_boxes.iter().any(|b| b.command == spec.id) {
            let b = OptionBox::new(self, &spec);
            self.option_boxes.push(b);
        }
    }
}

impl OptionBox {
    /// Drops the preview when the window goes away.
    pub(crate) fn discard(&self, shell: &mut Shell) {
        if self.preview == Preview::Running && shell.engine().session().is_some_and(|s| s.kind() == SessionKind::Draft) {
            shell.engine_mut().cancel_session();
        }
    }
}
