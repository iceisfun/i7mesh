//! Behaviour that a person can change. The values are the saved options of `preferences.set`, so
//! the option box, the settings file and the protocol all use the same table.

use mesh_scene::{ParamSpec, Params};
use mesh_view::{Gizmo, GridSettings, SnapSettings};
use serde_json::{Map, Value, json};

pub(crate) const COMMAND: &str = "preferences.set";
const NAVIGATION: &[&str] = &["alt", "alt_or_middle"];

pub(crate) const PARAMS: &[ParamSpec] = &[
    ParamSpec::number("handle_size", "Manipulator size", Gizmo::DEFAULT_SIZE)
        .range(30.0, 400.0)
        .help("Length of the handles in points; Plus and Minus change it as well"),
    ParamSpec::bool("snap_follows_grid", "Grid snap follows the grid", true)
        .help("Snap to the minor grid lines, or to the spacing below"),
    ParamSpec::length("snap_step", "Snap spacing", 0.001)
        .range(1e-6, 1e3)
        .help("For steps, and for the grid when it is not followed"),
    ParamSpec::angle("rotate_step", "Rotate step", 15.0).range(0.1, 180.0),
    ParamSpec::number("scale_step", "Scale step", 0.1).range(0.001, 10.0),
    ParamSpec::bool("marquee_encloses", "Region takes only what is inside", false)
        .help("Otherwise dragging a region also takes what it touches"),
    ParamSpec::choice("navigation", "Camera drag", NAVIGATION, "alt")
        .help("Alt + buttons always works; the second choice adds the middle button alone, with Shift to pan and Ctrl to zoom"),
    ParamSpec::number("hotbox_delay", "Hotbox delay", 0.25)
        .range(0.1, 2.0)
        .help("Seconds Space is held before the hotbox opens; a shorter press maximizes the pane"),
    ParamSpec::number("marking_delay", "Marking menu delay", 0.2)
        .range(0.0, 2.0)
        .help("Seconds before a held right button shows its menu; a quick stroke works without it"),
    ParamSpec::number("scrub_speed", "Scrub speed", 1.0).range(0.05, 20.0).help("How fast dragging a label changes its number"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Prefs {
    pub handle_size: f64,
    pub snap_follows_grid: bool,
    /// Metres.
    pub snap_step: f64,
    /// Degrees.
    pub rotate_step: f64,
    pub scale_step: f64,
    /// A selection region needs to hold things completely.
    pub marquee_encloses: bool,
    /// The middle button alone moves the camera, too.
    pub middle_navigates: bool,
    /// Seconds.
    pub hotbox_delay: f64,
    pub marking_delay: f64,
    pub scrub_speed: f64,
}

impl Default for Prefs {
    fn default() -> Self {
        // The same as in PARAMS; a test compares them.
        Prefs {
            handle_size: Gizmo::DEFAULT_SIZE,
            snap_follows_grid: true,
            snap_step: 0.001,
            rotate_step: 15.0,
            scale_step: 0.1,
            marquee_encloses: false,
            middle_navigates: false,
            hotbox_delay: 0.25,
            marking_delay: 0.2,
            scrub_speed: 1.0,
        }
    }
}

impl From<&Params> for Prefs {
    fn from(p: &Params) -> Self {
        Prefs {
            handle_size: p.num("handle_size"),
            snap_follows_grid: p.flag("snap_follows_grid"),
            snap_step: p.num("snap_step"),
            rotate_step: p.num("rotate_step"),
            scale_step: p.num("scale_step"),
            marquee_encloses: p.flag("marquee_encloses"),
            middle_navigates: p.text("navigation") == "alt_or_middle",
            hotbox_delay: p.num("hotbox_delay"),
            marking_delay: p.num("marking_delay"),
            scrub_speed: p.num("scrub_speed"),
        }
    }
}

impl Prefs {
    pub fn params(&self) -> Params {
        let v = json!({
            "handle_size": self.handle_size,
            "snap_follows_grid": self.snap_follows_grid,
            "snap_step": self.snap_step,
            "rotate_step": self.rotate_step,
            "scale_step": self.scale_step,
            "marquee_encloses": self.marquee_encloses,
            "navigation": NAVIGATION[usize::from(self.middle_navigates)],
            "hotbox_delay": self.hotbox_delay,
            "marking_delay": self.marking_delay,
            "scrub_speed": self.scrub_speed,
        });
        Params(if let Value::Object(m) = v { m } else { Map::new() })
    }

    /// What the manipulators round to while these kinds of snapping are on.
    pub fn snapping(&self, grid: &GridSettings, on: Snaps) -> SnapSettings {
        let to_grid = on.grid;
        let spacing = if to_grid && self.snap_follows_grid { grid.minor_step() } else { self.snap_step };
        SnapSettings {
            move_step: (to_grid || on.step).then_some(spacing),
            to_grid,
            rotate_step: on.step.then(|| self.rotate_step.to_radians()),
            scale_step: on.step.then_some(self.scale_step),
            to_point: None,
        }
    }
}

/// Kinds of snapping and pivot editing: switched on, or held on a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snaps {
    pub grid: bool,
    pub edge: bool,
    pub vertex: bool,
    pub step: bool,
    pub pivot: bool,
}

impl Snaps {
    pub fn or(self, o: Self) -> Self {
        Snaps {
            grid: self.grid || o.grid,
            edge: self.edge || o.edge,
            vertex: self.vertex || o.vertex,
            step: self.step || o.step,
            pivot: self.pivot || o.pivot,
        }
    }
    /// The switch of `snap.<name>` or of pivot editing.
    pub fn flag(&mut self, name: &str) -> Option<&mut bool> {
        Some(match name {
            "grid" => &mut self.grid,
            "edge" => &mut self.edge,
            "vertex" => &mut self.vertex,
            "step" => &mut self.step,
            "pivot" => &mut self.pivot,
            _ => return None,
        })
    }
}

/// Keys that act while they are held down, with the name for [`Snaps::flag`].
pub(crate) const HELD_KEYS: &[(egui::Key, &str, &str)] = &[
    (egui::Key::X, "grid", "Snap to the grid"),
    (egui::Key::C, "edge", "Snap to edges"),
    (egui::Key::V, "vertex", "Snap to vertices and pivots"),
    (egui::Key::J, "step", "Move, rotate and scale in steps"),
    (egui::Key::D, "pivot", "Move the pivot instead of the object"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_parameters_agree() {
        let p = Prefs { middle_navigates: true, rotate_step: 5.0, handle_size: 120.0, ..Prefs::default() };
        assert_eq!(Prefs::from(&p.params()), p);
        assert_eq!(p.params().0.len(), PARAMS.len());
        let resolved = Params::resolve(PARAMS, &p.params().0, None, Default::default()).unwrap();
        assert_eq!(Prefs::from(&resolved), p);
        let factory = Params::resolve(PARAMS, &Map::new(), None, Default::default()).unwrap();
        assert_eq!(Prefs::from(&factory), Prefs::default());
    }

    #[test]
    fn snapping_uses_the_grid_or_its_own_spacing() {
        let grid = GridSettings { major_every: 0.01, subdivisions: 5, ..GridSettings::default() };
        let p = Prefs { snap_step: 0.003, ..Prefs::default() };
        let on = |grid, step| Snaps { grid, step, ..Snaps::default() };
        assert_eq!(p.snapping(&grid, Snaps::default()), SnapSettings::default());
        assert_eq!(p.snapping(&grid, on(true, false)).move_step, Some(0.002));
        assert_eq!(p.snapping(&grid, on(false, true)).move_step, Some(0.003));
        let free = Prefs { snap_follows_grid: false, ..p };
        let s = free.snapping(&grid, on(true, true));
        assert_eq!((s.move_step, s.to_grid, s.scale_step), (Some(0.003), true, Some(0.1)));
    }
}
