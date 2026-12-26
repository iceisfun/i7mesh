//! Radial menus on the right button: hold, move towards an entry, release.
//!
//! The direction counts from the press, so a practiced stroke works before the menu is drawn. A
//! release near the start cancels once the menu is up; a short click opens the labeled list.

use crate::menus::{CONTEXT_COMPONENT, CONTEXT_OBJECT, Entry, Item};
use crate::{PaneId, Shell, theme};
use egui::{Color32, Context, FontId, Id, LayerId, Order, Popup, PopupCloseBehavior, Pos2, Rect, Stroke, Vec2};
use mesh_core::NodeId;
use mesh_scene::SelectMode;
use mesh_view::View;
use serde_json::Map;

/// Closer to the start than this is no direction.
pub(crate) const DEAD_ZONE: f32 = 18.0;
const RADIUS: Vec2 = egui::vec2(118.0, 84.0);

/// Clockwise from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
}

impl Dir {
    const ALL: [Dir; 8] = [Dir::N, Dir::NE, Dir::E, Dir::SE, Dir::S, Dir::SW, Dir::W, Dir::NW];

    /// The sector a stroke points into, `None` inside the dead zone.
    pub fn of(stroke: Vec2) -> Option<Dir> {
        if stroke.length() < DEAD_ZONE {
            return None;
        }
        let turn = stroke.x.atan2(-stroke.y).rem_euclid(std::f32::consts::TAU);
        Some(Dir::ALL[(turn / std::f32::consts::FRAC_PI_4).round() as usize % 8])
    }

    fn vector(self) -> Vec2 {
        let turn = self as usize as f32 * std::f32::consts::FRAC_PI_4;
        egui::vec2(turn.sin(), -turn.cos())
    }
}

#[derive(Debug)]
pub(crate) struct Radial {
    pub label: &'static str,
    pub slots: &'static [(Dir, Entry)],
}

const fn mode(label: &'static str, value: &'static str) -> Entry {
    Entry::With { command: "select.mode", label, param: "mode", value }
}
const fn convert(label: &'static str, value: &'static str) -> Entry {
    Entry::With { command: "select.convert", label, param: "to", value }
}

/// What to pick: the plain right button.
static MODES: Radial = Radial {
    label: "Pick",
    slots: &[
        (Dir::N, mode("Edge", "edge")),
        (Dir::NE, mode("Object", "object")),
        (Dir::E, Entry::Run("select.uv_mode")),
        (Dir::SE, Entry::Run("select.shell")),
        (Dir::S, mode("Face", "face")),
        (Dir::W, mode("Vertex", "vertex")),
    ],
};

/// With Ctrl: change what is selected.
static SELECTION: Radial = Radial {
    label: "Selection",
    slots: &[
        (Dir::N, convert("To Edges", "edge")),
        (Dir::NE, Entry::Run("select.edge_ring")),
        (Dir::E, Entry::Run("select.edge_loop")),
        (Dir::SE, Entry::Run("select.perimeter")),
        (Dir::S, convert("To Faces", "face")),
        (Dir::SW, Entry::Run("select.shrink")),
        (Dir::W, convert("To Vertices", "vertex")),
        (Dir::NW, Entry::Run("select.grow")),
    ],
};

// With Shift: edit what is selected.
static EDIT_OBJECT: Radial = Radial {
    label: "Object",
    slots: &[
        (Dir::N, Entry::Run("modify.center_pivot")),
        (Dir::NE, Entry::Run("modify.freeze")),
        (Dir::E, Entry::Run("mesh.mirror")),
        (Dir::SE, Entry::Run("mesh.separate")),
        (Dir::S, Entry::Run("edit.delete")),
        (Dir::SW, Entry::Run("mesh.combine")),
        (Dir::W, Entry::Run("edit.duplicate")),
        (Dir::NW, Entry::Run("edit.group")),
    ],
};
static EDIT_VERTEX: Radial = Radial {
    label: "Vertices",
    slots: &[
        (Dir::N, Entry::Run("edit_mesh.merge")),
        (Dir::E, Entry::Run("edit_mesh.bevel")),
        (Dir::S, Entry::Run("edit_mesh.dissolve")),
        (Dir::SW, Entry::Run("edit_mesh.merge_to")),
        (Dir::W, Entry::Run("edit_mesh.connect")),
    ],
};
static EDIT_EDGE: Radial = Radial {
    label: "Edges",
    slots: &[
        (Dir::N, Entry::Run("edit_mesh.extrude_edges")),
        (Dir::NE, Entry::Run("edit_mesh.insert_loop")),
        (Dir::E, Entry::Run("edit_mesh.bevel")),
        (Dir::SE, Entry::Run("edit_mesh.harden")),
        (Dir::S, Entry::Run("edit_mesh.dissolve")),
        (Dir::SW, Entry::Run("edit_mesh.soften")),
        (Dir::W, Entry::Run("edit_mesh.connect")),
        (Dir::NW, Entry::Run("edit_mesh.bridge")),
    ],
};
static EDIT_FACE: Radial = Radial {
    label: "Faces",
    slots: &[
        (Dir::N, Entry::Run("edit_mesh.extrude")),
        (Dir::NE, Entry::Run("edit_mesh.poke")),
        (Dir::E, Entry::Run("edit_mesh.inset")),
        (Dir::SE, Entry::Run("edit_mesh.extract")),
        (Dir::S, Entry::Run("edit.delete")),
        (Dir::SW, Entry::Run("edit_mesh.detach")),
        (Dir::W, Entry::Run("mesh.triangulate")),
        (Dir::NW, Entry::Run("mesh.quadrangulate")),
    ],
};

pub(crate) fn menu_for(m: egui::Modifiers, mode: SelectMode) -> &'static Radial {
    if m.ctrl || m.command {
        &SELECTION
    } else if m.shift {
        match mode {
            SelectMode::Object => &EDIT_OBJECT,
            SelectMode::Vertex => &EDIT_VERTEX,
            SelectMode::Edge => &EDIT_EDGE,
            SelectMode::Face => &EDIT_FACE,
        }
    } else {
        &MODES
    }
}

/// A right button that is down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mark {
    pub menu: &'static Radial,
    /// Time of the press.
    pub since: f64,
    /// The object under the press.
    pub node: Option<NodeId>,
}

impl Mark {
    pub fn begin(shell: &Shell, view: &View, at: mesh_core::DVec2, m: egui::Modifiers, time: f64) -> Self {
        Mark { menu: menu_for(m, shell.engine().selection().mode), since: time, node: shell.object_at(view, at) }
    }

    pub fn shown(&self, shell: &Shell, time: f64) -> bool {
        time - self.since >= shell.prefs.marking_delay
    }

    fn slot(&self, stroke: Vec2) -> Option<&'static Entry> {
        let dir = Dir::of(stroke)?;
        self.menu.slots.iter().find(|(d, _)| *d == dir).map(|(_, e)| e)
    }

    /// The button went up at the end of `stroke`.
    pub fn release(self, shell: &mut Shell, pane: PaneId, at: Pos2, stroke: Vec2, travel: f32, time: f64) {
        if stroke.length() < DEAD_ZONE {
            if travel < DEAD_ZONE && !self.shown(shell, time) {
                shell.adopt(self.node);
                shell.context = Some(ContextList { at, pane });
            }
            return;
        }
        let Some(item) = self.slot(stroke).and_then(|e| e.item(shell, &Map::new())) else { return };
        // The mesh under the press becomes the one to work on, also when it was not selected.
        if self.menu.label == MODES.label {
            shell.adopt(self.node);
        }
        // Asked again: adopting may have changed the answer.
        match shell.availability(&item.call.command, &item.call.params).reason {
            Some(why) => shell.warn(why),
            None => item.run(shell),
        }
    }
}

/// The labeled list, until something is chosen or a click lands elsewhere.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ContextList {
    pub at: Pos2,
    pub pane: PaneId,
}

impl Shell {
    /// Selects the object unless it is being worked on already.
    fn adopt(&mut self, node: Option<NodeId>) {
        let Some(node) = node.filter(|n| !self.engine().selection().objects().contains(n)) else { return };
        self.select(&[mesh_scene::SelectionItem::object(node)], mesh_scene::SelectOp::Replace);
    }
}

pub(crate) fn show_context_list(shell: &mut Shell, ctx: &Context) {
    let Some(list) = shell.context else { return };
    let mut open = true;
    let menu = if shell.engine().selection().mode == SelectMode::Object { &CONTEXT_OBJECT } else { &CONTEXT_COMPONENT };
    let id = Id::unique("context list");
    let r = Popup::new(id, ctx.clone(), list.at, LayerId::new(Order::Foreground, id))
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(egui::containers::menu::menu_style)
        .close_behavior(PopupCloseBehavior::CloseOnClick)
        .open_bool(&mut open)
        .show(|ui| {
            let extra = Map::new();
            crate::menu_bar::entries(shell, ui, menu, "context.", &extra);
        });
    if let Some(r) = r {
        crate::widgets::mark(ctx, r.response.layer_id, "context", menu.label, "window", r.response.rect, list.pane.id().into());
    }
    if !open {
        shell.context = None;
    }
}

/// Draws the menu of a held right button. `start` is the press, `now` the pointer.
pub(crate) fn draw(shell: &Shell, ctx: &Context, mark: Mark, start: Pos2, now: Pos2) {
    let time = ctx.input(|i| i.time);
    if !mark.shown(shell, time) {
        ctx.request_repaint_after_secs((mark.since + shell.prefs.marking_delay - time).max(0.0) as f32 + 0.001);
        return;
    }
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("marking menu")));
    // The whole menu stays inside the window; directions still count from the press.
    let room = ctx.content_rect().shrink2(RADIUS + egui::vec2(60.0, 20.0));
    let centre = if room.is_positive() { start.clamp(room.min, room.max) } else { start };
    let hot = Dir::of(now - start);
    let grey = Color32::from_gray(170);
    painter.circle(centre, 5.0, theme::BAR, Stroke::new(1.5, grey));
    // On a ground of its own: the text is lost on a shaded face.
    let title = painter.layout_no_wrap(mark.menu.label.to_owned(), FontId::proportional(11.0), grey);
    let ground = Rect::from_center_size(centre + egui::vec2(0.0, 19.0), title.size() + egui::vec2(8.0, 2.0));
    painter.rect_filled(ground, 3.0, theme::BAR);
    painter.galley(ground.center() - title.size() * 0.5, title, grey);
    if hot.is_some() {
        painter.line_segment([centre, centre + (now - start)], Stroke::new(2.0, theme::ACCENT));
    }
    for (dir, entry) in mark.menu.slots {
        let Some(item) = entry.item(shell, &Map::new()) else { continue };
        let at = centre + dir.vector() * RADIUS;
        let rect = label(&painter, at, &item, hot == Some(*dir));
        let reason = item.reason.as_deref();
        crate::widgets::mark_with(
            ctx,
            None,
            format!("mark.{}", item.key),
            &item.label,
            "button",
            rect,
            reason,
            item.checked.into(),
        );
    }
}

fn label(painter: &egui::Painter, at: Pos2, item: &Item, hot: bool) -> Rect {
    let enabled = item.reason.is_none();
    let color = match (enabled, hot) {
        (false, _) => Color32::from_gray(120),
        (true, true) => Color32::WHITE,
        (true, false) => Color32::from_gray(225),
    };
    let text = painter.layout_no_wrap(item.label.clone(), FontId::proportional(13.0), color);
    let rect = Rect::from_center_size(at, text.size() + egui::vec2(20.0, 10.0));
    let fill = if hot && enabled { theme::ACCENT_FILL } else { theme::BAR };
    let line = if item.checked == Some(true) || hot && enabled { theme::ACCENT } else { Color32::from_gray(90) };
    painter.rect(rect, 4.0, fill, Stroke::new(1.0, line), egui::StrokeKind::Inside);
    painter.galley(rect.center() - text.size() * 0.5, text, color);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strokes_point_into_stable_sectors() {
        assert_eq!(Dir::of(egui::vec2(3.0, 3.0)), None);
        for d in Dir::ALL {
            assert_eq!(Dir::of(d.vector() * 50.0), Some(d));
            // 20 degrees to either side is still the same sector.
            for turn in [-20.0_f32, 20.0] {
                let r = egui::emath::Rot2::from_angle(turn.to_radians());
                assert_eq!(Dir::of(r * (d.vector() * 50.0)), Some(d));
            }
        }
    }

    #[test]
    fn edit_menus_offer_only_what_works_on_the_picked_kind() {
        let shell = Shell::default();
        for (mode, menu) in [(SelectMode::Vertex, &EDIT_VERTEX), (SelectMode::Edge, &EDIT_EDGE), (SelectMode::Face, &EDIT_FACE)] {
            for (_, entry) in menu.slots {
                let command = entry.item(&shell, &Map::new()).unwrap().call.command;
                if let mesh_scene::Needs::Components(kinds, _) = shell.registry().get(&command).unwrap().needs {
                    assert!(kinds.contains(&mode.component().unwrap()), "{command} in {mode:?} mode");
                }
            }
        }
    }

    #[test]
    fn slots_are_commands_and_directions_are_used_once() {
        let shell = Shell::default();
        for menu in [&MODES, &SELECTION, &EDIT_OBJECT, &EDIT_VERTEX, &EDIT_EDGE, &EDIT_FACE] {
            for (i, (dir, entry)) in menu.slots.iter().enumerate() {
                assert!(entry.item(&shell, &Map::new()).is_some(), "{} {dir:?}", menu.label);
                assert!(menu.slots[..i].iter().all(|(d, _)| d != dir), "{} {dir:?} twice", menu.label);
            }
        }
    }
}
