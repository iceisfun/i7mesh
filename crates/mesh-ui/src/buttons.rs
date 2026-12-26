use crate::widgets::Tag;
use crate::{Shell, icons, theme};
use egui::{Align2, Button, FontId, Rect, Response, Sense, StrokeKind, Ui, Vec2};
use mesh_scene::{CommandCall, SelectMode};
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

/// A button that runs a command: shelf, toolbox and status line. The caller may add a context menu.
pub(crate) fn command_button(
    shell: &mut Shell,
    ui: &mut Ui,
    id: &str,
    face: Face<'_>,
    call: &CommandCall,
    size: Vec2,
) -> Response {
    let call = &shell.suited(call.clone());
    let (label, help) = match shell.registry().get(&call.command) {
        Some(s) => (s.label, s.help),
        None => (call.command.as_str(), "This command is not installed"),
    };
    let availability = shell.availability(&call.command, &call.params);
    let checked = shell.is_checked(call);
    let reason = availability.reason.as_deref();
    let keys = shell.keymap().shortcuts(&call.command, &call.params);
    let on = checked == Some(true);
    let r = match face {
        Face::Text(text) => {
            let button = Button::new(text).wrap_mode(egui::TextWrapMode::Extend).selected(on).min_size(size);
            ui.add_enabled(availability.enabled, button)
        }
        Face::Icon(icon) => drawn(ui, availability.enabled, on, size, icon, ""),
        Face::IconAndText(icon, text) => drawn(ui, availability.enabled, on, size, icon, text),
    };
    let r = r
        .tag_with(id, label, "button", reason, checked.map_or(Value::Null, Into::into))
        .help(&reason.map_or_else(|| help.to_owned(), |why| format!("{label}: {why}")));
    let tip = if keys.is_empty() { format!("{label}\n{help}") } else { format!("{label} ({})\n{help}", keys.join(", ")) };
    let r = r.on_hover_text(tip).on_disabled_hover_text(format!("{label}\n{}", reason.unwrap_or_default()));
    if r.clicked() {
        shell.dispatch(call).ok();
    }
    r
}

fn drawn(ui: &mut Ui, enabled: bool, on: bool, size: Vec2, icon: &str, text: &str) -> Response {
    let has_icon = icons::exists(icon);
    // As one widget and not in a child area, which would not go to the next row when this one is full.
    ui.add_enabled(enabled, |ui: &mut Ui| {
        let font = FontId::proportional(if has_icon { 10.5 } else { 12.5 });
        let wide = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), theme::ACCENT).size().x + 8.0;
        let (rect, r) = ui.allocate_exact_size(egui::vec2(size.x.max(wide), size.y), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, text));
        let look = ui.style().interact_selectable(&r, on);
        if on || r.hovered() || r.is_pointer_button_down_on() {
            ui.painter().rect(rect, look.corner_radius, look.weak_bg_fill, look.bg_stroke, StrokeKind::Inside);
        }
        let color = if enabled { look.fg_stroke.color } else { look.fg_stroke.color.gamma_multiply(0.42) };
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
    })
}

/// A small button that is only an icon and runs no command by itself.
pub(crate) fn icon_button(ui: &mut Ui, icon: &str, size: f32, strong: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let look = ui.style().interact(&r);
    let color = look.fg_stroke.color.gamma_multiply(if strong || r.hovered() { 1.0 } else { 0.5 });
    icons::paint(ui.painter(), rect.shrink(1.5), icon, color);
    r
}
