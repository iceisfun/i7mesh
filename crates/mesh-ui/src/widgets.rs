//! The widget registry: which named widgets were shown in the last frame, and where.
//!
//! ```ignore
//! if ui.button("Apply").tag("options.create.box.apply", "button").clicked() { ... }
//! ```
//!
//! Id scheme (stable, lower case, dot separated):
//! - `menu.<menu>`; `item.<command>` with `:<value>` when the entry fixes a parameter;
//!   `option.<command>`; `tearoff.<menu>`; `item.recent.<n>`
//! - The same with a prefix elsewhere: `palette.` (torn off), `pane.<id>.`, `context.` (short right
//!   click in a pane), `hotbox.`, `outliner.context.`; the windows are `palette.<menu>`, `context`
//!   and `hotbox`; `palette.<menu>.x` closes one
//! - `mark.<command>` with `:<value>`: the entries of a held right button; `hotbox.view.<preset>`,
//!   `hotbox.layout.<layout>`, `hotbox.recent.<n>`
//! - `tool.<name>`, `tool.layout.<layout>`, `tool.context.<action>`
//! - `shelf`, `shelf.tab.<n>`, `shelf.<n>.<m>`, `shelf.context.<action>`
//! - `outliner.<path>` and `.visible`, `.expand`, `.name` (while renaming); `.boolean` for a target of a live boolean
//!   and `.cuts` for a cutter; `panel.outliner.filter`
//! - `channel.<tx..pz>`, `channel.input.<param>`, both with `.scrub` for the label; `channel.name`;
//!   `channel.boolean.state`, `.reason`, `.cutter.<n>`, `.target.<n>` (both with `.kind`), `.cutters`, `.bake`, `.update`
//! - `pane.<id>`, `pane.<id>.menu...`, `pane.<id>.item...`, `pane.<id>.gizmo.<handle>`;
//!   `pane.<id>.target` while a command is pointed at that changes the mesh selected first; `divider.<n>`
//! - `options.<command>` and `.field.<param>` (with `.scrub`), `.create`, `.apply`, `.close`, `.reset`,
//!   `.save`, `.error`, `.working`, `.target`, `.swap`
//! - `dialog.<name>` and `.<control>`
//! - `dialog.preferences` with `.category.<page>`, `.field.<param>` (`grid.`, `obj.`, `stl.` and `scene.`
//!   before the parameters of other commands), `.default.<param>`, `.run.<command>`
//! - `dialog.shortcuts` with `.category.<menu>`; `.entry.<command>`, `.add.<command>` and
//!   `.reset.<command>`, with `:<value>` for fixed parameters; `.keys.<keys>` and `.remove.<keys>`;
//!   while a key is asked for `.capture`, `.on.<press|tap|hold>`, `.replace` and `.keep`
//! - `status.message`, `status.help`, `status.tool`, `status.selection`, `status.document`,
//!   `status.mode.<mode>`, `status.snap.<kind>`; `status.update` while there is an update;
//!   `status.work` and `status.work.cancel` while something is being computed

use egui::{Context, Id, LayerId, Pos2, Rect, Response};
use mesh_control::{ControlError, RectDto, WidgetDto};
use mesh_core::NodeId;
use mesh_scene::CommandCall;
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Default)]
struct Log {
    /// With the layer it is on. Marks that take no clicks have none.
    widgets: Vec<(WidgetDto, Option<LayerId>)>,
    help: Option<String>,
}

type Shared = Arc<Mutex<Log>>;

fn with_log<R>(ctx: &Context, f: impl FnOnce(&mut Log) -> R) -> R {
    let log: Shared = ctx.data_mut(|d| d.get_temp_mut_or_default::<Shared>(Id::unique("i7mesh widget log")).clone());
    let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
    f(&mut log)
}

/// Call at the start of every pass.
pub(crate) fn begin(ctx: &Context) {
    with_log(ctx, |l| *l = Log::default());
}

fn rect_of(w: &WidgetDto) -> Rect {
    Rect::from_min_size(egui::pos2(w.rect.x, w.rect.y), egui::vec2(w.rect.width, w.rect.height))
}

/// Everything registered in the last pass.
pub fn all(ctx: &Context) -> Vec<WidgetDto> {
    let list = with_log(ctx, |l| l.widgets.clone());
    let covers: Vec<_> = list.iter().map(|(w, layer)| cover(ctx, &list, *layer, rect_of(w).center())).collect();
    list.into_iter().zip(covers).map(|((w, _), covered_by)| WidgetDto { covered_by, ..w }).collect()
}

/// What gets a click at `at` instead of a widget on `layer`.
fn cover(ctx: &Context, list: &[(WidgetDto, Option<LayerId>)], layer: Option<LayerId>, at: Pos2) -> Option<String> {
    let top = ctx.layer_id_at(at).filter(|top| layer.is_some_and(|l| l != *top))?;
    let mut over: Vec<&WidgetDto> =
        list.iter().filter(|(w, l)| *l == Some(top) && rect_of(w).contains(at)).map(|(w, _)| w).collect();
    // The window if it has a name, else the control itself, which is drawn after what holds it.
    let named = over.iter().find(|w| w.kind == "window").copied().or_else(|| over.pop());
    Some(named.map_or_else(|| "another window".to_owned(), |w| w.id.clone()))
}

/// The point of a widget at `anchor` (parts of its width and height), or what is wrong with it.
pub(crate) fn point(ctx: &Context, id: &str, [u, v]: [f32; 2], may_be_covered: bool) -> Result<Pos2, ControlError> {
    let list = with_log(ctx, |l| l.widgets.clone());
    let found = list.iter().find(|(w, _)| w.id == id);
    let (w, layer) = found.ok_or_else(|| ControlError::new("not_found", format!("there is no widget '{id}' on screen")))?;
    let at = rect_of(w).min + rect_of(w).size() * egui::vec2(u, v);
    match cover(ctx, &list, *layer, at) {
        Some(over) if !may_be_covered => Err(ControlError::new("not_visible", format!("'{id}' is covered by {over}"))),
        _ => Ok(at),
    }
}

/// Where the windows drawn so far in this pass are.
pub(crate) fn windows(ctx: &Context) -> Vec<Rect> {
    with_log(ctx, |l| l.widgets.iter().filter(|(w, _)| w.kind == "window").map(|(w, _)| rect_of(w)).collect())
}

/// The help text of the hovered widget.
pub(crate) fn help(ctx: &Context) -> Option<String> {
    with_log(ctx, |l| l.help.clone())
}

pub(crate) fn rect_dto(r: Rect) -> RectDto {
    RectDto { x: r.min.x, y: r.min.y, width: r.width(), height: r.height() }
}

/// Registers something that is not a widget of its own, such as a pane or a manipulator handle.
pub(crate) fn mark(ctx: &Context, layer: LayerId, id: impl Into<String>, label: &str, kind: &str, rect: Rect, value: Value) {
    mark_with(ctx, Some(layer), id, label, kind, rect, None, value);
}

/// Like [`mark`]; with a reason it counts as disabled.
#[allow(clippy::too_many_arguments, reason = "the parts of a WidgetDto")]
pub(crate) fn mark_with(
    ctx: &Context,
    layer: Option<LayerId>,
    id: impl Into<String>,
    label: &str,
    kind: &str,
    rect: Rect,
    reason: Option<&str>,
    value: Value,
) {
    let w = WidgetDto {
        id: id.into(),
        label: label.into(),
        kind: kind.into(),
        rect: rect_dto(rect),
        enabled: reason.is_none(),
        reason: reason.map(str::to_owned),
        covered_by: None,
        value,
    };
    with_log(ctx, |l| l.widgets.push((w, layer)));
}

/// Registers the closing cross in the title bar of an egui window, which has no response of its own.
pub(crate) fn mark_close(ctx: &Context, layer: LayerId, window: &str, rect: Rect) {
    let at = rect.right_top() + egui::vec2(-17.0, 17.0);
    mark(ctx, layer, format!("{window}.x"), "Close", "button", Rect::from_center_size(at, egui::Vec2::splat(12.0)), Value::Null);
}

pub(crate) trait Tag: Sized {
    fn tag(self, id: impl Into<String>, label: impl Into<String>, kind: &str) -> Self {
        self.tag_with(id, label, kind, None, Value::Null)
    }
    /// `reason` says why a disabled widget is disabled.
    fn tag_with(self, id: impl Into<String>, label: impl Into<String>, kind: &str, reason: Option<&str>, value: Value) -> Self;
    /// Text for the help line while hovered.
    fn help(self, text: &str) -> Self;
}

impl Tag for Response {
    fn tag_with(self, id: impl Into<String>, label: impl Into<String>, kind: &str, reason: Option<&str>, value: Value) -> Self {
        let label = label.into();
        if kind == "field" {
            // Fields have no text of their own to be read out.
            self.ctx.accesskit_node_builder(self.id, |b| b.set_label(label.as_str()));
        }
        // Scrolled out of view counts as not shown.
        if self.interact_rect.is_positive() {
            let w = WidgetDto {
                id: id.into(),
                label,
                kind: kind.into(),
                rect: rect_dto(self.interact_rect),
                // Some disabled buttons still take clicks, to say why or to open their options.
                enabled: self.enabled() && reason.is_none(),
                reason: reason.map(str::to_owned),
                covered_by: None,
                value,
            };
            with_log(&self.ctx, |l| l.widgets.push((w, Some(self.layer_id))));
        }
        self
    }
    fn help(self, text: &str) -> Self {
        if self.contains_pointer() && !text.is_empty() {
            with_log(&self.ctx, |l| l.help = Some(text.to_owned()));
        }
        self
    }
}

/// The egui id behind a [`commit_field`], for giving it the keyboard.
pub(crate) fn field_id(id: &str) -> Id {
    Id::unique(("field", id))
}

/// Splits what is left of a window into a list on the left and the rest, and leaves room for a row of buttons below.
/// The size never depends on what is inside, so the window does not grow by itself.
pub(crate) fn split(ui: &mut egui::Ui, left: f32) -> (egui::Ui, egui::Ui) {
    let foot = ui.spacing().interact_size.y + 2.0 * ui.spacing().item_spacing.y + 16.0;
    let size = egui::vec2(ui.available_width(), (ui.available_height() - foot).max(80.0));
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let x = rect.left() + left;
    ui.painter().vline(x, rect.y_range(), ui.visuals().widgets.noninteractive.bg_stroke);
    let mut part = |name: &str, rect: egui::Rect| {
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut part = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(rect).layout(layout));
        part.shrink_clip_rect(rect);
        part
    };
    (part("left", rect.with_max_x(x - 6.0)), part("right", rect.with_min_x(x + 8.0)))
}

/// Gives the scroll bar a place of its own when there is one. The usual kind lies over the contents
/// and takes the clicks on small things at their edge.
pub(crate) fn scroll_beside(ui: &mut egui::Ui) {
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
}

/// A one-line field that is selected as a whole when it gets the keyboard, so that typing replaces
/// the old value.
pub(crate) fn value_field(ui: &mut egui::Ui, id: Id, text: &mut String, width: f32) -> Response {
    let out = egui::TextEdit::singleline(text).id(id).desired_width(width).show(ui);
    let r = out.response.response;
    if r.gained_focus() {
        let mut state = out.state;
        let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
    }
    r
}

/// A [`commit_field`] being typed into, with all that is needed to finish it from elsewhere.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FieldEdit {
    pub id: String,
    pub text: String,
    /// What the field showed when the typing began.
    pub original: String,
    /// The command for the text as it is now.
    pub call: CommandCall,
    /// The selected objects when the typing began.
    pub objects: Vec<NodeId>,
    /// The last pass that showed the field.
    pub pass: u64,
}

/// A one-line field for the value of a command. `edit` remembers the one being typed into. Returns an
/// edit that is over: on Enter, when the field loses the focus or when another one takes it. Escape
/// drops it. The caller fills in `objects`; [`Shell::value_field`](crate::Shell::value_field) does all.
pub(crate) fn commit_field(
    ui: &mut egui::Ui,
    edit: &mut Option<FieldEdit>,
    id: &str,
    label: &str,
    current: &str,
    width: f32,
    call: impl FnOnce(String) -> CommandCall,
) -> Option<FieldEdit> {
    let old = edit.take_if(|e| e.id == id);
    let mut text = old.as_ref().map_or_else(|| current.to_owned(), |e| e.text.clone());
    let r = value_field(ui, field_id(id), &mut text, width).tag_with(id, label, "field", None, Value::from(text.as_str()));
    if r.has_focus() {
        let pass = ui.ctx().cumulative_pass_nr();
        let (original, objects) = old.map_or_else(|| (current.to_owned(), Vec::new()), |e| (e.original, e.objects));
        return edit.replace(FieldEdit { id: id.to_owned(), call: call(text.clone()), text, original, objects, pass });
    }
    old.filter(|_| !ui.input(|i| i.key_pressed(egui::Key::Escape)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Key;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[derive(Default)]
    struct Form {
        edit: Option<FieldEdit>,
        committed: Vec<String>,
    }

    fn form() -> Harness<'static, Form> {
        Harness::new_ui_state(
            |ui, f: &mut Form| {
                for (id, label) in [("height", "Height"), ("width", "Width")] {
                    let call = |t| CommandCall::new(id).with("value", t);
                    let done = commit_field(ui, &mut f.edit, id, label, "20 mm", 100.0, call);
                    if let Some(e) = done.filter(|e| e.text != e.original) {
                        assert_eq!((e.call.command.as_str(), &e.call.params["value"]), (e.id.as_str(), &e.text.into()));
                        f.committed.push(format!("{} {}", e.id, e.call.params["value"].as_str().unwrap()));
                    }
                }
                ui.button("Elsewhere").on_hover_text("Takes the focus");
            },
            Form::default(),
        )
    }

    fn type_into(h: &mut Harness<'static, Form>, text: &str) {
        type_into_the(h, "Width", text);
    }
    fn type_into_the(h: &mut Harness<'static, Form>, field: &str, text: &str) {
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, field).click();
        h.run();
        h.event(egui::Event::Text(text.into()));
        h.run();
    }

    #[test]
    fn a_field_replaces_its_text_and_commits_once() {
        let mut h = form();
        type_into(&mut h, "3 cm");
        assert!(h.state().committed.is_empty(), "nothing before Enter");
        h.key_press(Key::Enter);
        h.run();
        assert_eq!(h.state().committed, ["width 3 cm"], "typing replaced the old value");

        type_into(&mut h, "4 cm");
        h.get_by_label("Elsewhere").focus();
        h.run();
        assert_eq!(h.state().committed, ["width 3 cm", "width 4 cm"], "leaving the field commits as well");
    }

    #[test]
    fn going_to_another_field_commits_in_both_directions() {
        let mut h = form();
        for (field, text) in [("Width", "1 cm"), ("Height", "2 cm"), ("Width", "3 cm")] {
            type_into_the(&mut h, field, text);
        }
        assert_eq!(h.state().committed, ["width 1 cm", "height 2 cm"]);
        h.key_press(Key::Enter);
        h.run();
        assert_eq!(h.state().committed[2..], ["width 3 cm"]);
    }

    #[test]
    fn escape_and_an_unchanged_text_commit_nothing() {
        let mut h = form();
        type_into(&mut h, "3 cm");
        h.key_press(Key::Escape);
        h.run();
        type_into(&mut h, "20 mm");
        h.key_press(Key::Enter);
        h.run();
        assert!(h.state().committed.is_empty() && h.state().edit.is_none());
    }
}
