use egui::Rect;
use egui_tiles::{Container, Linear, LinearDir, Tile, TileId, Tiles, Tree};
use mesh_view::{Camera, DisplaySettings, ViewPreset};
use serde::{Deserialize, Serialize};

/// The four model panes. A pane can show any camera; its id only names the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneId {
    Top,
    Persp,
    Front,
    Side,
}

impl PaneId {
    pub const ALL: [PaneId; 4] = [PaneId::Top, PaneId::Persp, PaneId::Front, PaneId::Side];

    pub const fn id(self) -> &'static str {
        match self {
            PaneId::Top => "top",
            PaneId::Persp => "persp",
            PaneId::Front => "front",
            PaneId::Side => "side",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }
}

const CAMERA_HISTORY: usize = 50;

#[derive(Clone, Debug)]
pub struct Pane {
    pub id: PaneId,
    pub camera: Camera,
    pub display: DisplaySettings,
    back: Vec<Camera>,
    forward: Vec<Camera>,
    /// The part showing the scene, in points; `None` while the pane is not shown.
    pub rect: Option<Rect>,
}

impl Pane {
    fn new(id: PaneId) -> Self {
        let preset = match id {
            PaneId::Top => ViewPreset::Top,
            PaneId::Persp => ViewPreset::Perspective,
            PaneId::Front => ViewPreset::Front,
            PaneId::Side => ViewPreset::Side,
        };
        Pane {
            id,
            camera: Camera::new(preset),
            display: DisplaySettings::default(),
            back: Vec::new(),
            forward: Vec::new(),
            rect: None,
        }
    }

    /// Call with the camera from before a completed change.
    pub fn remember(&mut self, before: Camera) {
        if before != self.camera && self.back.last() != Some(&before) {
            self.back.push(before);
            if self.back.len() > CAMERA_HISTORY {
                self.back.remove(0);
            }
            self.forward.clear();
        }
    }

    /// Steps through the camera history. False at the end of it.
    pub fn step_camera(&mut self, back: bool) -> bool {
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        let Some(c) = from.pop() else { return false };
        to.push(std::mem::replace(&mut self.camera, c));
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Single,
    /// Side by side: top and perspective.
    TwoSide,
    /// One above the other: perspective and front.
    TwoStacked,
    /// Top, perspective, front and side.
    Four,
}

/// Panes and their arrangement. Not part of the document undo.
#[derive(Debug)]
pub struct Workspace {
    panes: [Pane; 4],
    pub(crate) tree: Tree<PaneId>,
    pub layout: Layout,
    /// Receives commands that do not name a pane.
    pub active: PaneId,
    /// Shown alone while the arrangement waits untouched.
    pub maximized: Option<PaneId>,
}

impl Default for Workspace {
    fn default() -> Self {
        Workspace {
            panes: PaneId::ALL.map(Pane::new),
            tree: arrange(Layout::Four, PaneId::Persp),
            layout: Layout::Four,
            active: PaneId::Persp,
            maximized: None,
        }
    }
}

fn arrange(layout: Layout, active: PaneId) -> Tree<PaneId> {
    let mut tiles = Tiles::default();
    let row = |tiles: &mut Tiles<PaneId>, a, b| {
        let children = vec![tiles.insert_pane(a), tiles.insert_pane(b)];
        tiles.insert_horizontal_tile(children)
    };
    let root = match layout {
        Layout::Single => tiles.insert_pane(active),
        Layout::TwoSide => row(&mut tiles, PaneId::Top, PaneId::Persp),
        Layout::TwoStacked => {
            let children = vec![tiles.insert_pane(PaneId::Persp), tiles.insert_pane(PaneId::Front)];
            tiles.insert_vertical_tile(children)
        }
        Layout::Four => {
            let rows = vec![row(&mut tiles, PaneId::Top, PaneId::Persp), row(&mut tiles, PaneId::Front, PaneId::Side)];
            tiles.insert_vertical_tile(rows)
        }
    };
    Tree::new(egui::Id::unique("panes"), root, tiles)
}

impl Workspace {
    pub fn pane(&self, id: PaneId) -> &Pane {
        &self.panes[PaneId::ALL.iter().position(|p| *p == id).unwrap_or(0)]
    }
    pub fn pane_mut(&mut self, id: PaneId) -> &mut Pane {
        &mut self.panes[PaneId::ALL.iter().position(|p| *p == id).unwrap_or(0)]
    }
    pub fn panes(&self) -> &[Pane] {
        &self.panes
    }
    pub(crate) fn panes_mut(&mut self) -> &mut [Pane] {
        &mut self.panes
    }

    /// Replaces the arrangement with equal shares.
    pub fn set_layout(&mut self, layout: Layout) {
        let shown = match layout {
            Layout::Single | Layout::Four => true,
            Layout::TwoSide => matches!(self.active, PaneId::Top | PaneId::Persp),
            Layout::TwoStacked => matches!(self.active, PaneId::Persp | PaneId::Front),
        };
        if !shown {
            self.active = PaneId::Persp;
        }
        self.tree = arrange(layout, self.active);
        self.layout = layout;
        self.maximized = None;
    }

    pub fn toggle_maximize(&mut self, pane: PaneId) {
        self.maximized = if self.maximized.is_some() { None } else { Some(pane) };
        self.active = pane;
    }

    /// The share each child has of its container: where the dividers are. The order depends only on
    /// the layout.
    pub fn shares(&self) -> Vec<f32> {
        let mut out = Vec::new();
        for id in self.containers() {
            if let Some(Tile::Container(Container::Linear(Linear { children, shares, .. }))) = self.tree.tiles.get(id) {
                out.extend(children.iter().map(|c| shares[*c]));
            }
        }
        out
    }

    /// Puts the dividers back. A list that does not fit the layout is ignored.
    pub fn set_shares(&mut self, list: &[f32]) {
        if list.len() != self.shares().len() || !list.iter().all(|s| (0.01..=100.0).contains(s)) {
            return;
        }
        let mut list = list.iter();
        for id in self.containers() {
            if let Some(Tile::Container(Container::Linear(Linear { children, shares, .. }))) = self.tree.tiles.get_mut(id) {
                for (c, s) in children.iter().zip(&mut list) {
                    shares.set_share(*c, *s);
                }
            }
        }
    }

    fn containers(&self) -> Vec<TileId> {
        let mut out = Vec::new();
        let mut visit: Vec<TileId> = self.tree.root().into_iter().collect();
        while let Some(id) = visit.pop() {
            if let Some(Tile::Container(Container::Linear(l))) = self.tree.tiles.get(id) {
                debug_assert!(matches!(l.dir, LinearDir::Horizontal | LinearDir::Vertical));
                out.push(id);
                visit.extend(l.children.iter().rev());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_history_steps_both_ways() {
        let mut p = Pane::new(PaneId::Persp);
        let first = p.camera;
        p.camera.dolly(0.5);
        p.remember(first);
        let second = p.camera;
        assert!(p.step_camera(true) && p.camera == first && !p.step_camera(true));
        assert!(p.step_camera(false) && p.camera == second && !p.step_camera(false));
    }

    #[test]
    fn maximize_keeps_the_arrangement() {
        let mut w = Workspace::default();
        let before = w.shares();
        w.toggle_maximize(PaneId::Front);
        assert_eq!((w.maximized, w.active), (Some(PaneId::Front), PaneId::Front));
        w.toggle_maximize(PaneId::Front);
        assert_eq!((w.maximized, w.shares()), (None, before));
    }

    #[test]
    fn dividers_can_be_put_back() {
        let mut w = Workspace::default();
        let moved = [0.7, 1.3, 0.5, 1.5, 1.2, 0.8];
        w.set_shares(&moved);
        assert_eq!(w.shares(), moved);
        w.set_shares(&[1.0]);
        w.set_shares(&[f32::NAN; 6]);
        assert_eq!(w.shares(), moved, "nonsense is ignored");
        w.active = PaneId::Side;
        w.set_layout(Layout::TwoStacked);
        assert_eq!((w.shares().len(), w.active), (2, PaneId::Persp));
    }
}
