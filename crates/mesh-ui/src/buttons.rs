use crate::keymap::with_keys;
use crate::widgets::Tag;
use crate::{Shell, icons, theme};
use egui::{Align2, Button, FontId, Rect, Response, Sense, StrokeKind, Ui, Vec2};
use mesh_scene::{CommandCall, JobId, SelectMode, WorkEvent};
use serde_json::Value;

impl Shell {
    /// Extruding is one thing to the hand, but edges have a command of their own. The key and the
    /// button for it take whichever fits the selection.
    pub(crate) fn suited(&self, mut call: CommandCall) -> CommandCall {
        let edges = self.engine().selection().mode == SelectMode::Edge;
        if edges && call.command == "edit_mesh.extrude" && call.params.is_empty() {
            call.command = "edit_mesh.extrude_edges".into();
        }
        call
    }
}

/// How a [`command_button`] looks.
pub(crate) enum Face<'a> {
    Text(&'a str),
    /// An icon, with the text next to nothing: it is in the tooltip.
    Icon(&'a str),
    /// An icon above a short text. Without such an icon the text stands alone.
    IconAndText(&'a str, &'a str),
}

/// An edit made by the click on a button.
pub(crate) struct ButtonEdit {
    id: String,
    /// The state after it.
    revision: u64,
    /// It is not done yet.
    job: Option<JobId>,
    /// The time of the click.
    time: f64,
}

/// A button that runs a command: shelf, toolbox and status line. The caller may add a context menu.
///
/// With `opens`, a double click opens the option box, also while the command cannot run. A button of a
/// command that runs has done so at the first click; that edit is taken back.
pub(crate) fn command_button(
    shell: &mut Shell,
    ui: &mut Ui,
    id: &str,
    face: Face<'_>,
    call: &CommandCall,
    size: Vec2,
    opens: bool,
) -> Response {
    let call = &shell.suited(call.clone());
    let spec = shell.registry().get(&call.command).copied();
    let (label, help) = match &spec {
        Some(s) => (s.label, s.help),
        None => (call.command.as_str(), "This command is not installed"),
    };
    let availability = shell.availability(&call.command, &call.params);
    let checked = shell.is_checked(call);
    let reason = availability.reason.as_deref();
    let keys = shell.keymap().shortcuts(&call.command, &call.params);
    let on = checked == Some(true);
    // One that has no options and runs is simply run again.
    let opens = opens && spec.is_some_and(|s| reason.is_some() || s.has_options() || has_page(s.id));
    let r = match face {
        Face::Text(text) => {
            let button = Button::new(text).wrap_mode(egui::TextWrapMode::Extend).selected(on).min_size(size);
            ui.add_enabled(availability.enabled, button)
        }
        Face::Icon(icon) => drawn(ui, availability.enabled, on, size, icon, "", label),
        Face::IconAndText(icon, text) => drawn(ui, availability.enabled, on, size, icon, text, label),
    };
    let more = if opens { "\nDouble click for the options" } else { "" };
    let r = r
        .tag_with(id, label, "button", reason, checked.map_or(Value::Null, Into::into))
        .help(&reason.map_or_else(|| with_keys(help, &keys), |why| format!("{label}: {why}")));
    let title = with_keys(label, &keys);
    let r = match reason {
        Some(why) => {
            let tip = format!("{title}\n{help}\nNot now: {why}{more}");
            r.on_hover_text(&tip).on_disabled_hover_text(tip)
        }
        None => r.on_hover_text(format!("{title}\n{}{more}", shell.help_with_order(&call.command, help))),
    };
    if r.contains_pointer() {
        shell.points_at(&call.command);
    }
    let now = ui.input(|i| i.time);
    let clicks = clicks(&r);
    if opens && clicks == 2 {
        let first = shell.button_edit.take().filter(|e| e.id == id && now - e.time <= shell.prefs.double_click_time);
        let last = |e: ButtonEdit| match e.job {
            Some(_) => e.job == shell.engine().pending(),
            None => e.revision == shell.engine().revision(),
        };
        if first.is_some_and(last) {
            shell.dispatch(&CommandCall::new("edit.undo")).ok();
        }
        shell.open_options_of(&call.command);
    } else if clicks > 0 && !(opens && clicks > 2) {
        // Only the click right before a double click can be taken back, not an earlier edit.
        shell.button_edit = None;
        match reason {
            Some(why) => shell.warn(format!("{label}: {why}")),
            None => {
                let (before, waiting) = (shell.engine().committed().doc.clone(), shell.engine().pending());
                shell.run_or_ask(call);
                let engine = shell.engine();
                let job = engine.pending().filter(|j| waiting != Some(*j));
                let edited = job.is_some() || engine.undo_restores(&before);
                let revision = engine.revision();
                shell.button_edit = edited.then(|| ButtonEdit { id: id.to_owned(), revision, job, time: now });
            }
        }
    }
    r
}

/// 1 for a click on this control in this frame, 2 for the second one of a double click, and so on.
/// egui counts by time first and looks at the place of the last two clicks only: a quick click
/// elsewhere before a double click makes that a triple one.
pub(crate) fn clicks(r: &Response) -> u32 {
    if !r.clicked() {
        return 0;
    }
    let key = egui::Id::unique("clicks on one control");
    let quick = r.double_clicked() || r.triple_clicked();
    r.ctx.data_mut(|d| {
        let last: (egui::Id, u32) = d.get_temp(key).unwrap_or((key, 0));
        let n = if quick && last.0 == r.id { last.1 + 1 } else { 1 };
        d.insert_temp(key, (r.id, n));
        n
    })
}

/// The manipulator tools have their settings in the preferences.
fn has_page(command: &str) -> bool {
    matches!(command, "tool.select" | "tool.move" | "tool.rotate" | "tool.scale")
}

impl Shell {
    /// What a button has started is done now.
    pub(crate) fn job_ended(&mut self, e: &WorkEvent) {
        let Some(edit) = self.button_edit.take_if(|b| b.job == Some(e.id)) else { return };
        if e.result.as_ref().is_ok_and(|o| o.changed) {
            self.button_edit = Some(ButtonEdit { job: None, revision: self.engine().revision(), ..edit });
        }
    }

    /// Where the settings of a button are: its option box, or a page of the preferences.
    pub(crate) fn open_options_of(&mut self, command: &str) {
        let page = match command {
            "tool.select" => "selection",
            c if has_page(c) => "manipulators",
            _ => return self.open_options(command),
        };
        self.open_preferences(Some(page));
    }
}

/// Takes clicks also when it is disabled, so that it can say why.
fn drawn(ui: &mut Ui, enabled: bool, on: bool, size: Vec2, icon: &str, text: &str, name: &str) -> Response {
    let has_icon = icons::exists(icon);
    let font = FontId::proportional(if has_icon { 10.5 } else { 12.5 });
    let wide = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), theme::of(ui.ctx()).accent).size().x + 8.0;
    let (rect, r) = ui.allocate_exact_size(egui::vec2(size.x.max(wide), size.y), Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, if text.is_empty() { name } else { text }));
    let look = ui.style().interact_selectable(&r, on);
    if on || r.has_focus() || enabled && (r.hovered() || r.is_pointer_button_down_on()) {
        ui.painter().rect(rect, look.corner_radius, look.weak_bg_fill, look.bg_stroke, StrokeKind::Inside);
    }
    let color = if enabled { look.fg_stroke.color } else { ui.visuals().text_color().gamma_multiply(0.42) };
    if !has_icon {
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, color);
    } else if text.is_empty() {
        icons::paint(ui.painter(), rect.shrink(4.0), icon, color);
    } else {
        let (picture, words) = rect.split_top_bottom_at_y(rect.bottom() - 14.0);
        icons::paint(ui.painter(), Rect::from_min_max(picture.min + egui::vec2(3.0, 4.0), picture.max), icon, color);
        ui.painter().text(words.center(), Align2::CENTER_CENTER, text, font, color);
    }
    r
}

/// A small button that is only an icon and runs no command by itself.
pub(crate) fn icon_button(ui: &mut Ui, icon: &str, size: f32, strong: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let look = ui.style().interact(&r);
    let color = look.fg_stroke.color.gamma_multiply(if strong || r.hovered() { 1.0 } else { 0.5 });
    icons::paint(ui.painter(), rect.shrink(1.5), icon, color);
    r
}
