//! Shows in the panes which mesh is the target of a command for which the order of selection matters.
//!
//! Otherwise the panes emphasize the object selected last, which is the one that menus and the channel box
//! work from. A boolean changes the one selected first. While such a command is pointed at, or its option box is
//! open, that one is emphasized instead and has a label.

use crate::option_box::target_of;
use crate::{PaneId, Shell, theme, widgets};
use egui::{Align2, Color32, FontId, Rect, Ui};
use mesh_core::NodeId;
use mesh_scene::{SelectMode, SelectOp, Selection, SelectionItem};
use mesh_view::View;
use serde_json::Value;

#[derive(Default)]
pub(crate) struct Order {
    /// The target to show in this frame.
    shown: Option<NodeId>,
    /// Found while the widgets of this frame are drawn, some of them after the panes.
    next: Option<NodeId>,
}

impl Shell {
    /// Call when the pointer is on something that runs or explains this command.
    pub(crate) fn points_at(&mut self, command: &str) {
        self.order.next = target_of(self, command).or(self.order.next);
    }

    /// At the start of a frame.
    pub(crate) fn begin_order(&mut self) {
        self.order.shown = self.found_target();
        self.order.next = None;
    }

    fn found_target(&self) -> Option<NodeId> {
        self.order.next.or_else(|| self.option_boxes.iter().rev().find_map(|b| target_of(self, b.command)))
    }

    /// At the end of a frame, when it is known what is pointed at.
    pub(crate) fn end_order(&self, ctx: &egui::Context) {
        if self.found_target() != self.order.shown {
            ctx.request_repaint();
        }
    }

    /// The target, if it is to be shown now.
    pub(crate) fn shown_target(&self) -> Option<NodeId> {
        let doc = self.engine().document();
        self.order.shown.filter(|n| doc.mesh_of(*n).is_some() && doc.is_shown(*n))
    }

    /// The selection as the panes draw it: with the target in the place of the active object.
    pub(crate) fn drawn_selection(&self) -> Selection {
        let mut s = self.engine().selection().clone();
        if let Some(n) = self.shown_target().filter(|n| s.mode == SelectMode::Object && s.objects().contains(n)) {
            s.apply(SelectOp::Remove, [SelectionItem::object(n)]);
            s.apply(SelectOp::Add, [SelectionItem::object(n)]);
        }
        s
    }
}

/// The word at the target, inside the pane.
pub(crate) fn label(shell: &Shell, ui: &Ui, id: PaneId, view: &View, body: Rect) {
    let Some(n) = shell.shown_target() else { return };
    let doc = shell.engine().document();
    let on_screen = doc.world_bounds(n).corners().into_iter().filter_map(|c| view.project(c)).map(|p| p.pos);
    let points = on_screen.map(|p| body.min + egui::vec2(p.x as f32, p.y as f32));
    let around = points.fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(p, p)));
    if !around.is_finite() || !around.intersects(body) {
        return;
    }
    let painter = ui.painter_at(body);
    let colors = theme::of(ui.ctx());
    let name = doc.node(n).map_or("", |n| n.name.as_str());
    let text = painter.layout_no_wrap(format!("Target: {name}"), FontId::proportional(12.0), Color32::PLACEHOLDER);
    let size = text.size() + egui::vec2(10.0, 4.0);
    // Above the mesh, as far as there is room.
    let inside = body.shrink(4.0);
    let top = inside.top().max(around.top() - size.y - 4.0).min(inside.bottom() - size.y);
    let left = (around.center().x - size.x / 2.0).min(inside.right() - size.x).max(inside.left());
    let rect = Rect::from_min_size(egui::pos2(left, top), size);
    let visuals = ui.visuals();
    painter.rect_filled(rect, 3.0, visuals.window_fill);
    painter.rect_stroke(rect, 3.0, egui::Stroke::new(1.0, colors.accent), egui::StrokeKind::Inside);
    painter.galley(Align2::CENTER_CENTER.anchor_size(rect.center(), text.size()).min, text, visuals.strong_text_color());
    widgets::mark(ui.ctx(), ui.layer_id(), format!("pane.{}.target", id.id()), "Target", "label", rect, Value::from(name));
}
