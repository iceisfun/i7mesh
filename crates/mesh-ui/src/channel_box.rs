//! Numbers of the active object. Typing and scrubbing apply to every selected object, so `+=5 mm`
//! moves them all by the same amount.

use crate::option_box::choice_label;
use crate::scrub::{self, ScrubStep};
use crate::widgets::Tag;
use crate::{Shell, theme};
use egui::{Align, CollapsingHeader, ComboBox, Grid, Layout, RichText, ScrollArea, Ui};
use mesh_core::units::format_number;
use mesh_core::{LengthUnit, Transform};
use mesh_scene::{CommandCall, Node, ParamKind, ParamSpec, SelectMode};
use serde_json::{Value, json};

const FIELD: f32 = 104.0;
const LABEL: f32 = 118.0;
/// Room for both columns, the mark of mixed values and the scroll bar.
pub(crate) const WIDTH: f32 = 270.0;

pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    ui.add_space(4.0);
    ui.strong("Channels");
    ui.separator();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let engine = shell.engine();
        let doc = engine.document();
        let objects = engine.selection().objects();
        let Some(node) = engine.selection().active_object().and_then(|n| doc.node(n)).cloned() else {
            ui.weak("Select an object to see its channels.");
            history(shell, ui);
            return;
        };
        let others = objects.len() - 1;
        let transforms: Vec<Transform> = objects.iter().filter_map(|n| doc.node(*n)).map(|n| n.transform).collect();
        let source = doc.shape_of(node.id).and_then(|s| s.source);
        let width = ui.available_width() - 14.0;
        let rename = |name: String| CommandCall::new("edit.rename").with("name", name);
        shell.value_field(ui, "channel.name", "Name", &node.name, width, rename);
        if others > 0 {
            ui.weak(format!("and {others} more; typing changes all of them"));
        }
        ui.add_space(2.0);
        channels(shell, ui, &node, &transforms);
        if let Some(source) = source {
            section(ui, "Inputs", true, |ui| inputs(shell, ui, &json!(source)));
        }
        section(ui, "Object", false, |ui| facts(shell, ui, &node));
        history(shell, ui);
    });
}

fn section(ui: &mut Ui, name: &str, open: bool, contents: impl FnOnce(&mut Ui)) {
    ui.add_space(2.0);
    let r = CollapsingHeader::new(RichText::new(name).strong()).default_open(open).show_unindented(ui, contents);
    let id = format!("channel.section.{}", name.to_lowercase());
    r.header_response.tag_with(id, name, "button", None, (r.openness > 0.5).into());
}

/// Contents of the label column. Its width is fixed, or the panel would grow with every longer label.
fn right_aligned<R>(ui: &mut Ui, contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let size = egui::vec2(LABEL, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_width(LABEL);
        contents(ui)
    })
}

/// Channel id, label, kind and the value in metres, degrees or as it is.
fn rows(t: &Transform) -> [(&'static str, &'static str, ParamKind, f64); 15] {
    use ParamKind::{Angle, Length, Number};
    [
        ("tx", "Translate X", Length, t.translation.x),
        ("ty", "Translate Y", Length, t.translation.y),
        ("tz", "Translate Z", Length, t.translation.z),
        ("rx", "Rotate X", Angle, t.rotation.x.to_degrees()),
        ("ry", "Rotate Y", Angle, t.rotation.y.to_degrees()),
        ("rz", "Rotate Z", Angle, t.rotation.z.to_degrees()),
        ("sx", "Scale X", Number, t.scale.x),
        ("sy", "Scale Y", Number, t.scale.y),
        ("sz", "Scale Z", Number, t.scale.z),
        ("hxy", "Shear XY", Number, t.shear.x),
        ("hxz", "Shear XZ", Number, t.shear.y),
        ("hyz", "Shear YZ", Number, t.shear.z),
        ("px", "Pivot X", Length, t.pivot.x),
        ("py", "Pivot Y", Length, t.pivot.y),
        ("pz", "Pivot Z", Length, t.pivot.z),
    ]
}

fn format(kind: ParamKind, unit: LengthUnit, v: f64) -> String {
    if kind == ParamKind::Length { unit.format(v) } else { format_number(v) }
}

fn channels(shell: &mut Shell, ui: &mut Ui, node: &Node, all: &[Transform]) {
    let unit = shell.engine().document().display_unit;
    let of_all: Vec<_> = all.iter().map(rows).collect();
    Grid::new("channels").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
        for (i, (id, label, kind, v)) in rows(&node.transform).into_iter().enumerate() {
            let text = format(kind, unit, v);
            let mixed = of_all.iter().any(|r| format(kind, unit, r[i].3) != text);
            let id = format!("channel.{id}");
            let group = i / 3;
            let axis = if group == 3 { None } else { Some(theme::of(ui.ctx()).axes[i % 3]) };
            let call = |value: String| {
                CommandCall::new("transform.edit_channel").with("channel", id["channel.".len()..].to_owned()).with("value", value)
            };
            match drag_label(shell, ui, &id, label, axis, v) {
                Some(ScrubStep::Move { travel, .. }) if shell.field_edit.is_none() => {
                    let d = scrub::change(kind, unit, travel);
                    // Written in metres: the text form is short of digits.
                    let suffix = if kind == ParamKind::Length { " m" } else { "" };
                    shell.drag_command(call(format!("+={d:.12}{suffix}")));
                }
                Some(ScrubStep::End) => shell.end_drag(),
                _ => {}
            }
            ui.horizontal(|ui| {
                shell.value_field(ui, &id, label, &text, FIELD, call);
                if mixed {
                    let r = ui.label(RichText::new("~").color(theme::of(ui.ctx()).accent));
                    let r = r.tag(format!("{id}.mixed"), "Values differ", "label");
                    r.help("The selected objects differ here; the field shows the last one. Type += to change all by an amount");
                }
            });
            ui.end_row();
        }
        for (id, label, command, param, value) in [
            ("visible", "Visible", "edit.set_visible", "visible", node.visible),
            ("locked", "Locked", "edit.set_locked", "locked", node.locked),
        ] {
            right_aligned(ui, |ui| ui.label(label));
            let mut on = value;
            if ui.checkbox(&mut on, "").tag_with(format!("channel.{id}"), label, "checkbox", None, value.into()).clicked() {
                shell.dispatch(&CommandCall::new(command).with(param, on)).ok();
            }
            ui.end_row();
        }
    });
}

/// A label for scrubbing, right-aligned, with the colour of its axis.
fn drag_label(
    shell: &mut Shell,
    ui: &mut Ui,
    id: &str,
    text: &str,
    color: Option<egui::Color32>,
    base: f64,
) -> Option<ScrubStep> {
    right_aligned(ui, |ui| {
        let (bar, _) = ui.allocate_exact_size(egui::vec2(3.0, 14.0), egui::Sense::hover());
        if let Some(c) = color {
            ui.painter().rect_filled(bar, 1.0, c);
        }
        let help = "Drag sideways to change it; Shift is faster, Ctrl finer. The field takes units and +=, -=, *=, /=";
        scrub::label(ui, &mut shell.scrub, &shell.prefs, id, RichText::new(text), help, base).1
    })
    .inner
}

/// The creation parameters, while the mesh still follows them.
fn inputs(shell: &mut Shell, ui: &mut Ui, source: &Value) {
    let word = source.get("kind").and_then(Value::as_str).unwrap_or_default();
    let Some(spec) = shell.registry().get(&format!("create.{word}")).copied() else { return };
    let set = |p: &ParamSpec, v: Value| CommandCall::new("shape.set_param").with("param", p.name).with("value", v);
    Grid::new("inputs").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
        for p in spec.params {
            let Some(v) = source.get(p.name) else { continue };
            let id = format!("channel.input.{}", p.name);
            if let (ParamKind::Choice(of), Some(now)) = (p.kind, v.as_str()) {
                right_aligned(ui, |ui| ui.label(p.label));
                let r = ComboBox::from_id_salt(&id).width(FIELD - 8.0).selected_text(choice_label(p, now)).show_ui(ui, |ui| {
                    for c in of {
                        let text = choice_label(p, c);
                        let r = ui.selectable_label(*c == now, &text).tag(format!("{id}:{c}"), &text, "button");
                        if r.clicked() && *c != now {
                            shell.dispatch(&set(p, (*c).into())).ok();
                        }
                    }
                });
                r.response.tag_with(&id, p.label, "menu", None, now.into()).help(p.help);
            } else {
                number_input(shell, ui, &id, p, v, &set);
            }
            ui.end_row();
        }
    });
}

fn number_input(
    shell: &mut Shell,
    ui: &mut Ui,
    id: &str,
    p: &ParamSpec,
    v: &Value,
    set: &dyn Fn(&ParamSpec, Value) -> CommandCall,
) {
    let unit = shell.engine().document().display_unit;
    match drag_label(shell, ui, id, p.label, None, v.as_f64().unwrap_or(0.0)) {
        Some(ScrubStep::Move { travel, base }) if shell.field_edit.is_none() && v.is_number() => {
            let x = (base + scrub::change(p.kind, unit, travel)).clamp(p.min.unwrap_or(f64::MIN), p.max.unwrap_or(f64::MAX));
            let x = if p.kind == ParamKind::Integer { json!(x.round() as i64) } else { json!(x) };
            shell.drag_command(set(p, x));
        }
        Some(ScrubStep::End) => shell.end_drag(),
        _ => {}
    }
    let text = match v.as_f64() {
        Some(x) => format(p.kind, unit, x),
        None => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
    };
    shell.value_field(ui, id, p.label, &text, FIELD, |text| set(p, text.into()));
}

/// Read-only: what the object is and where it ended up.
fn facts(shell: &Shell, ui: &mut Ui, node: &Node) {
    let doc = shell.engine().document();
    let unit = doc.display_unit;
    let mut lines: Vec<(&str, String)> = Vec::new();
    let pivot = doc.world_pivot(node.id);
    lines.push(("World pivot", pivot.to_array().map(|v| unit.format_value(v)).join(", ")));
    let b = doc.world_bounds(node.id);
    if !b.is_empty() {
        lines.push(("World size", (b.max - b.min).to_array().map(|v| unit.format_value(v)).join(" x ")));
    }
    if let Some(shape) = doc.shape_of(node.id) {
        let m = &shape.mesh;
        lines.push(("Vertices", m.vertices().len().to_string()));
        lines.push(("Edges", m.edges().len().to_string()));
        lines.push(("Faces", m.faces().len().to_string()));
        let users = doc.users_of(shape.id).count();
        if users > 1 {
            lines.push(("Shape", format!("shared by {users} objects")));
        }
    }
    Grid::new("facts").num_columns(2).spacing([8.0, 3.0]).show(ui, |ui| {
        for (label, text) in lines {
            right_aligned(ui, |ui| ui.weak(label));
            let id = format!("channel.fact.{}", label.to_lowercase().replace(' ', "_"));
            ui.label(&text).tag_with(id, label, "label", None, text.as_str().into());
            ui.end_row();
        }
    });
    if shell.engine().selection().mode != SelectMode::Object {
        ui.weak("The channels belong to the object, not to the picked components.");
    }
}

/// The last changes, newest first. Undone ones are dimmed.
fn history(shell: &Shell, ui: &mut Ui) {
    let list = shell.engine().history();
    if list.is_empty() {
        return;
    }
    section(ui, "History", false, |ui| {
        for (i, h) in list.iter().rev().take(20).enumerate() {
            let text = RichText::new(&h.label);
            let r = ui.label(if h.applied { text } else { text.weak() });
            r.tag_with(format!("channel.history.{i}"), &h.label, "label", None, h.applied.into());
        }
    });
}
