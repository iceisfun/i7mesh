//! The scene as a tree: select, rename, hide, reorder and parent.

use crate::buttons::icon_button;
use crate::relations::{Relations, kind_id};
use crate::viewport::op_of;
use crate::widgets::{Tag, field_id};
use crate::{Shell, icons, theme};
use egui::{Align2, FontId, PointerButton, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui};
use mesh_core::NodeId;
use mesh_scene::{CommandCall, Document, Payload, SelectionItem, Targets};
use serde_json::{Map, Value};
use std::collections::HashSet;

const ROW: f32 = 20.0;
const INDENT: f32 = 14.0;
const MARK: f32 = 18.0;

#[derive(Debug, Default)]
pub(crate) struct Outliner {
    collapsed: HashSet<NodeId>,
    filter: String,
    /// The row whose name is a text field.
    renaming: Option<NodeId>,
    /// The row under the button that went down, while it is dragged.
    drag: Option<NodeId>,
}

struct Row {
    id: NodeId,
    depth: usize,
    name: String,
    path: String,
    visible: bool,
    shown: bool,
    locked: bool,
    selected: bool,
    parent_of: usize,
    open: bool,
    icon: &'static str,
    marks: Vec<Mark>,
}

/// A sign at the right end of a row, for the part of an object in a live boolean.
struct Mark {
    /// The last part of the widget id.
    id: &'static str,
    icon: String,
    /// As the protocol names it: the state of a target, what a cutter does.
    value: &'static str,
    text: String,
}

fn marks(doc: &Document, live: &Relations, n: NodeId) -> Vec<Mark> {
    let mut out = Vec::new();
    if let (Some(t), Some(text)) = (live.targets.get(&n), live.target_text(doc, n)) {
        out.push(Mark { id: "boolean", icon: "boolean.target".into(), value: t.state_id(), text });
    }
    if let (Some(cuts), Some(text)) = (live.cuts.get(&n), live.cutter_text(doc, n)) {
        let kind = cuts.first().map_or("", |c| kind_id(c.kind));
        out.push(Mark { id: "cuts", icon: format!("mesh.boolean_{kind}"), value: kind, text });
    }
    out
}

/// Where a dragged row would land.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drop {
    Into(NodeId),
    Before(NodeId),
    After(NodeId),
    /// The end of the top level.
    End,
}

impl Outliner {
    /// The visible rows: without the children of closed ones, or what the filter finds with its parents.
    fn rows(&self, shell: &Shell) -> Vec<Row> {
        let engine = shell.engine();
        let doc = engine.document();
        let filter = self.filter.trim().to_lowercase();
        let found: Option<HashSet<NodeId>> = (!filter.is_empty()).then(|| {
            let hits = doc.nodes().filter(|n| n.name.to_lowercase().contains(&filter)).map(|n| n.id);
            hits.flat_map(|n| doc.ancestors(n).into_iter().chain([n])).collect()
        });
        let live = Relations::of(doc);
        let mut rows = Vec::new();
        // Everything deeper than this is below a closed row.
        let mut closed: Option<usize> = None;
        for (depth, n) in doc.walk() {
            if closed.is_some_and(|c| depth > c) {
                continue;
            }
            closed = None;
            if found.as_ref().is_some_and(|f| !f.contains(&n.id)) {
                continue;
            }
            let open = found.is_some() || !self.collapsed.contains(&n.id);
            if !open {
                closed = Some(depth);
            }
            rows.push(Row {
                id: n.id,
                depth,
                name: n.name.clone(),
                path: doc.path(n.id),
                visible: n.visible,
                shown: doc.is_shown(n.id),
                locked: n.locked,
                selected: engine.selection().objects().contains(&n.id),
                parent_of: n.children.len(),
                open,
                icon: match n.payload {
                    Payload::Group => "node.group",
                    Payload::Mesh { .. } => "node.mesh",
                    Payload::Datum => "node.datum",
                },
                marks: marks(doc, &live, n.id),
            });
        }
        rows
    }

    pub fn expand_all(&mut self, doc: &Document, open: bool) {
        self.collapsed.clear();
        if !open {
            self.collapsed.extend(doc.nodes().filter(|n| !n.children.is_empty()).map(|n| n.id));
        }
    }

    /// Turns the name of a row into a text field.
    pub fn rename(&mut self, doc: &Document, node: NodeId) {
        for a in doc.ancestors(node) {
            self.collapsed.remove(&a);
        }
        self.filter.clear();
        self.renaming = Some(node);
    }

    /// Whether this is the id of the field that is open for a new name.
    pub fn is_renaming(&self, doc: &Document, field: &str) -> bool {
        self.renaming.is_some_and(|n| doc.node(n).is_some() && name_field(&doc.path(n)) == field)
    }

    pub fn end_rename(&mut self) {
        self.renaming = None;
    }

    /// Stops a drag. False when there is none.
    pub fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

pub(crate) fn show(shell: &mut Shell, ui: &mut Ui) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.strong("Outliner");
        let r = ui.add(TextEdit::singleline(&mut shell.outliner.filter).hint_text("Filter").desired_width(f32::INFINITY));
        r.tag_with("panel.outliner.filter", "Filter", "field", None, Value::from(shell.outliner.filter.as_str()))
            .help("Show only names that contain this");
    });
    ui.separator();
    let state = std::mem::take(&mut shell.outliner);
    let rows = state.rows(shell);
    shell.outliner = state;
    if rows.is_empty() {
        let filtered = !shell.outliner.filter.trim().is_empty();
        ui.weak(if filtered { "Nothing has such a name." } else { "The scene is empty. Create something from the menu." });
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let area = ui.available_rect_before_wrap();
    let mut target = None;
    ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, rows.len(), |ui, range| {
        for row in &rows[range] {
            if let Some(d) = show_row(shell, ui, row) {
                target = Some(d);
            }
        }
    });
    let pointer = ui.input(|i| i.pointer.latest_pos());
    if target.is_none() && pointer.is_some_and(|p| area.contains(p)) {
        target = Some(Drop::End);
    }
    finish_drag(shell, ui, target);
}

/// Returns where a dragged row would land if it is over this one.
fn show_row(shell: &mut Shell, ui: &mut Ui, row: &Row) -> Option<Drop> {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), Sense::hover());
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(row.id));
    ui.set_clip_rect(ui.clip_rect().intersect(rect));
    ui.spacing_mut().item_spacing.x = 2.0;
    let mut target = None;
    ui.horizontal_centered(|ui| {
        let eye = icon_button(ui, if row.visible { "eye.open" } else { "eye.shut" }, 16.0, row.visible);
        let eye = eye.tag_with(format!("outliner.{}.visible", row.path), "Visible", "checkbox", None, row.visible.into());
        if eye.help(if row.visible { "Hide" } else { "Show" }).clicked() {
            let call = CommandCall::new("edit.set_visible").with("visible", !row.visible).on(Targets::nodes([row.id]));
            shell.dispatch(&call).ok();
        }
        ui.add_space(row.depth as f32 * INDENT);
        if row.parent_of > 0 {
            let r = icon_button(ui, if row.open { "open" } else { "closed" }, 13.0, true);
            let r = r.tag_with(format!("outliner.{}.expand", row.path), "Expand", "checkbox", None, row.open.into());
            if r.help("Show or hide the children").clicked() && !shell.outliner.collapsed.remove(&row.id) {
                shell.outliner.collapsed.insert(row.id);
            }
        } else {
            ui.add_space(15.0);
        }
        if shell.outliner.renaming == Some(row.id) {
            rename_field(shell, ui, row);
        } else {
            target = name(shell, ui, row);
        }
    });
    target
}

fn name(shell: &mut Shell, ui: &mut Ui, row: &Row) -> Option<Drop> {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, row.selected, &row.name));
    let painter = ui.painter();
    if row.selected {
        painter.rect_filled(rect, 2.0, theme::of(ui.ctx()).accent_fill);
    } else if r.hovered() {
        painter.rect_filled(rect, 2.0, ui.visuals().faint_bg_color.gamma_multiply(1.4));
    }
    let color = match (row.shown, row.selected) {
        (false, _) => ui.visuals().weak_text_color().gamma_multiply(0.75),
        (true, true) => ui.visuals().strong_text_color(),
        (true, false) => ui.visuals().text_color(),
    };
    let icon = Rect::from_min_size(rect.min + egui::vec2(3.0, 3.0), egui::Vec2::splat(ROW - 6.0));
    icons::paint(painter, icon, row.icon, color);
    let mut text = row.name.clone();
    if !row.open {
        text = format!("{text}  ({})", row.parent_of);
    }
    let at = rect.left_center() + egui::vec2(ROW + 2.0, 0.0);
    // The marks have a column of their own at the right edge, and long names end before it.
    let room = rect.with_max_x(rect.right() - row.marks.len() as f32 * MARK);
    let painter = &painter.with_clip_rect(painter.clip_rect().intersect(room));
    let drawn = painter.text(at, Align2::LEFT_CENTER, text, FontId::proportional(13.0), color);
    if row.locked {
        let lock = Rect::from_min_size(drawn.right_top() + egui::vec2(5.0, 1.0), egui::Vec2::splat(12.0));
        icons::paint(painter, lock, "lock", color.gamma_multiply(0.8));
    }
    let r = r
        .tag_with(format!("outliner.{}", row.path), &row.name, "row", None, row.selected.into())
        .help("Click selects, double click renames, dragging moves it to another place or parent");

    show_marks(ui, rect, row, color);

    if r.drag_started_by(PointerButton::Primary) || r.drag_started_by(PointerButton::Middle) {
        shell.outliner.drag = Some(row.id);
    }
    let clicks = crate::buttons::clicks(&r);
    if clicks == 2 {
        shell.outliner.renaming = Some(row.id);
    } else if clicks > 0 {
        shell.select(&[SelectionItem::object(row.id)], op_of(ui.input(|i| i.modifiers)));
    } else if r.secondary_clicked() && !row.selected {
        shell.select(&[SelectionItem::object(row.id)], mesh_scene::SelectOp::Replace);
    }
    r.context_menu(|ui| {
        crate::menu_bar::entries(shell, ui, &crate::menus::OUTLINER_CONTEXT, "outliner.context.", &Map::new());
    });

    shell.outliner.drag?;
    let pointer = ui.input(|i| i.pointer.latest_pos()).filter(|p| rect.y_range().contains(p.y) && ui.clip_rect().contains(*p))?;
    let part = (pointer.y - rect.top()) / ROW;
    let drop = match part {
        ..0.28 => Drop::Before(row.id),
        // Below an open parent comes its first child, so "after" would look wrong there.
        0.72.. if row.parent_of == 0 || !row.open => Drop::After(row.id),
        _ => Drop::Into(row.id),
    };
    let painter = ui.painter();
    let line = Stroke::new(2.0, theme::of(ui.ctx()).accent);
    match drop {
        Drop::Before(_) => painter.hline(rect.x_range(), rect.top() + 1.0, line),
        Drop::After(_) => painter.hline(rect.x_range(), rect.bottom() - 1.0, line),
        _ => painter.rect_stroke(rect, 2.0, line, egui::StrokeKind::Inside),
    };
    Some(drop)
}

fn show_marks(ui: &mut Ui, row: Rect, of: &Row, color: egui::Color32) {
    for (i, m) in of.marks.iter().rev().enumerate() {
        let right = row.right() - i as f32 * MARK - 3.0;
        let at = Rect::from_center_size(egui::pos2(right - MARK / 2.0 + 1.5, row.center().y), egui::Vec2::splat(MARK - 5.0));
        let color = match m.value {
            "failed" => theme::of(ui.ctx()).error,
            "working" => theme::of(ui.ctx()).accent,
            _ => color.gamma_multiply(0.85),
        };
        icons::paint(ui.painter(), at, &m.icon, color);
        // It takes no clicks: they are for the row.
        let r = ui.interact(at.expand(2.0), ui.scope_id().with(("mark", m.id)), Sense::hover());
        r.tag_with(format!("outliner.{}.{}", of.path, m.id), &m.text, "label", None, m.value.into())
            .help(&m.text)
            .on_hover_text(&m.text);
    }
}

fn name_field(path: &str) -> String {
    format!("outliner.{path}.name")
}

fn rename_field(shell: &mut Shell, ui: &mut Ui, row: &Row) {
    let id = name_field(&row.path);
    let open = |shell: &Shell| shell.field_edit.as_ref().is_some_and(|e| e.id == id);
    let started = open(shell);
    if !started {
        ui.memory_mut(|m| m.request_focus(field_id(&id)));
    }
    let width = ui.available_width() - 8.0;
    let rename = |name: String| CommandCall::new("edit.rename").with("name", name).on(Targets::nodes([row.id]));
    shell.value_field(ui, &id, "Name", &row.name, width, rename);
    if started && !open(shell) {
        shell.outliner.renaming = None;
    }
}

fn finish_drag(shell: &mut Shell, ui: &Ui, target: Option<Drop>) {
    let Some(dragged) = shell.outliner.drag else { return };
    if ui.input(|i| i.pointer.any_down()) {
        ui.set_cursor_icon(if target.is_some() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::NoDrop });
        return;
    }
    shell.outliner.drag = None;
    let Some(target) = target else { return };
    let doc = shell.engine().document();
    if doc.node(dragged).is_none() {
        return shell.warn("What was dragged is no longer in the scene");
    }
    let selection = shell.engine().selection();
    // Dragging one of several selected rows moves them all.
    let moving = if selection.objects().contains(&dragged) { selection.top_objects(doc) } else { vec![dragged] };
    let parent_of = |n: NodeId| doc.node(n).and_then(|n| n.parent);
    let place = |n: NodeId, after: usize| {
        let list = doc.siblings(n);
        let at = list.iter().position(|s| *s == n).unwrap_or(0) + after;
        // The index counts without the rows that are on the move.
        (parent_of(n), Some(at - list[..at].iter().filter(|s| moving.contains(s)).count()))
    };
    let (parent, index) = match target {
        Drop::Into(n) | Drop::Before(n) | Drop::After(n) if moving.contains(&n) => return,
        Drop::Into(n) => (Some(n), None),
        Drop::Before(n) => place(n, 0),
        Drop::After(n) => place(n, 1),
        Drop::End => (None, None),
    };
    let mut call = CommandCall::new("edit.place").on(Targets::nodes(moving));
    if let Some(p) = parent {
        call = call.with("parent", p.to_string());
    }
    if let Some(i) = index {
        call = call.with("index", i);
    }
    if shell.dispatch(&call).is_ok()
        && let Drop::Into(n) = target
    {
        shell.outliner.collapsed.remove(&n);
    }
}
