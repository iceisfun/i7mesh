//! Behaviour that a person can change. The values are the saved options of `preferences.set`, so
//! the window, the settings file and the protocol all use the same table.

use crate::commands::UNITS;
use egui::{Color32, Modifiers, PointerButton};
use mesh_core::LengthUnit;
use mesh_scene::{CommandError, ParamDefault, ParamSpec, Params};
use mesh_view::{Gizmo, GridSettings, Palette, SnapSettings};
use serde_json::{Map, Value, json};

pub(crate) const COMMAND: &str = "preferences.set";
const NAVIGATION: &[&str] = &["alt", "alt_or_middle", "custom"];
const THEMES: &[&str] = &["dark", "light", "high_contrast"];

const fn color(name: &'static str, label: &'static str, hex: &'static str) -> ParamSpec {
    ParamSpec { default: ParamDefault::Text(hex), ..ParamSpec::text(name, label) }.help("Red, green and blue, like #faaa40")
}
const fn drag(name: &'static str, label: &'static str, chord: &'static str) -> ParamSpec {
    ParamSpec { default: ParamDefault::Text(chord), ..ParamSpec::text(name, label) }
        .help("Used when the camera drag is custom. Keys and a mouse button, like Alt+Left or Shift+Middle")
}

pub(crate) const PARAMS: &[ParamSpec] = &[
    // Interface.
    ParamSpec::number("ui_scale", "Interface scale", 1.0)
        .range(0.5, 3.0)
        .help("Size of text and controls; never so large that the window has no room for them"),
    ParamSpec::choice("theme", "Theme", THEMES, "dark").help("Colors of menus, panels and windows; the panes have their own"),
    color("accent", "Accent color", "#faaa40"),
    ParamSpec::number("tooltip_delay", "Tooltip delay (s)", 0.5)
        .range(0.0, 10.0)
        .help("Seconds the pointer rests before a tooltip"),
    ParamSpec::number("double_click_time", "Double click time (s)", 0.5)
        .range(0.1, 2.0)
        .help("Two clicks at one place are a double click when they come closer together than this"),
    ParamSpec::number("hotbox_delay", "Hotbox delay (s)", 0.25)
        .range(0.1, 2.0)
        .help("Seconds a key is held before the hotbox opens; a shorter press is a tap"),
    ParamSpec::number("marking_delay", "Marking menu delay (s)", 0.2)
        .range(0.0, 2.0)
        .help("Seconds before a held right button shows its menu; a quick stroke works without it"),
    ParamSpec::number("scrub_speed", "Scrub speed", 1.0).range(0.05, 20.0).help("How fast dragging a label changes its number"),
    // Panes.
    color("background_color", "Background", "#34383d"),
    color("grid_color", "Grid lines", "#636970"),
    color("wire_color", "Edges", "#141a1f"),
    color("selection_color", "Selection", "#faa833"),
    color("hover_color", "Under the pointer", "#73d9f2"),
    // Navigation.
    ParamSpec::choice("navigation", "Camera drag", NAVIGATION, "alt")
        .help("Alt + buttons; that and the middle button alone, with Shift to pan and Ctrl to zoom; or the buttons below"),
    drag("orbit_drag", "Orbit", "Alt+Left"),
    drag("pan_drag", "Pan", "Alt+Middle"),
    drag("zoom_drag", "Zoom", "Alt+Right"),
    ParamSpec::number("orbit_speed", "Orbit speed", 1.0).range(0.05, 10.0),
    ParamSpec::number("zoom_speed", "Zoom speed", 1.0).range(0.05, 10.0).help("For dragging and for the wheel"),
    ParamSpec::bool("wheel_reversed", "Reverse the wheel", false).help("Otherwise turning it away from you moves closer"),
    ParamSpec::bool("zoom_to_pointer", "Wheel zooms at the pointer", true).help("Otherwise at the middle of the pane"),
    // Manipulators and snapping.
    ParamSpec::number("handle_size", "Manipulator size", Gizmo::DEFAULT_SIZE)
        .range(30.0, 400.0)
        .help("Length of the handles in points"),
    ParamSpec::number("handle_reach", "Handle reach", 7.0)
        .range(1.0, 40.0)
        .help("How near the pointer has to be to take a handle, in points"),
    ParamSpec::bool("snap_follows_grid", "Grid snap follows the grid", true)
        .help("Snap to the minor grid lines, or to the spacing below"),
    ParamSpec::length("snap_step", "Snap spacing", 0.001)
        .range(1e-6, 1e3)
        .help("For steps, and for the grid when it is not followed"),
    ParamSpec::angle("rotate_step", "Rotate step", 15.0).range(0.1, 180.0),
    ParamSpec::number("scale_step", "Scale step", 0.1).range(0.001, 10.0),
    ParamSpec::number("snap_reach", "Point and edge snap reach", 14.0)
        .range(2.0, 100.0)
        .help("How near the pointer has to be to a vertex or edge to snap to it, in points"),
    // Selection.
    ParamSpec::number("pick_reach", "Pick reach", 8.0)
        .range(1.0, 40.0)
        .help("How far from a vertex or edge a click still picks it, in points"),
    ParamSpec::bool("marquee_encloses", "Region takes only what is inside", false)
        .help("Otherwise dragging a region also takes what it touches"),
    ParamSpec::bool("hover_highlight", "Highlight what a click would pick", true),
    ParamSpec::bool("double_click_extends", "Double click takes what is connected", true)
        .help("The loop of an edge, the shell of a face or vertex"),
    // Units.
    ParamSpec::choice("new_scene_unit", "Unit of new scenes", UNITS, "mm").help("A file keeps its own unit"),
    // Files.
    ParamSpec::number("autosave_minutes", "Recovery copy every (min)", 1.0)
        .range(0.0, 240.0)
        .help("Minutes between copies of unsaved work, kept for after a crash; 0 makes none. Your own file is never touched"),
    ParamSpec::bool("open_last", "Open the last file at the start", false).help("Unless a file is named"),
    ParamSpec::bool("check_updates", "Check for updates at the start", true)
        .help("Asks GitHub for the number of the newest release. It is only installed when you say so"),
    ParamSpec::integer("recent_limit", "Recent files listed", 12).range(1.0, 50.0),
];

/// A mouse button with the keys held for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Chord {
    pub button: PointerButton,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Chord {
    pub const fn new(button: PointerButton) -> Self {
        Chord { button, ctrl: false, shift: false, alt: false }
    }
    const fn alt(button: PointerButton) -> Self {
        Chord { alt: true, ..Self::new(button) }
    }
    pub fn of(button: PointerButton, m: Modifiers) -> Self {
        Chord { button, ctrl: m.ctrl || m.command, shift: m.shift, alt: m.alt }
    }
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad = || format!("'{text}' is not keys and a mouse button, like Alt+Left");
        let mut parts: Vec<String> = text.split('+').map(|p| p.trim().to_ascii_lowercase()).collect();
        let button = match parts.pop().as_deref() {
            Some("left") => PointerButton::Primary,
            Some("middle") => PointerButton::Middle,
            Some("right") => PointerButton::Secondary,
            _ => return Err(bad()),
        };
        let mut c = Chord::new(button);
        for p in parts {
            match p.as_str() {
                "ctrl" => c.ctrl = true,
                "shift" => c.shift = true,
                "alt" => c.alt = true,
                _ => return Err(bad()),
            }
        }
        c.allowed().map(|()| c)
    }
    /// The left button picks and the right one opens menus, also with Shift and Ctrl.
    pub fn allowed(self) -> Result<(), String> {
        match self.button {
            PointerButton::Primary if !self.alt => Err(format!("{self} picks; use it with Alt")),
            PointerButton::Secondary if !self.alt => Err(format!("{self} opens the marking menu; use it with Alt")),
            PointerButton::Extra1 | PointerButton::Extra2 => Err("only the left, middle and right button can be used".into()),
            _ => Ok(()),
        }
    }
}

impl std::fmt::Display for Chord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(match self.button {
            PointerButton::Primary => "Left",
            PointerButton::Middle => "Middle",
            PointerButton::Secondary => "Right",
            PointerButton::Extra1 | PointerButton::Extra2 => "Extra",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CameraDrag {
    Orbit,
    Pan,
    Zoom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Navigation {
    Alt,
    AltOrMiddle,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThemeKind {
    Dark,
    Light,
    HighContrast,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Prefs {
    pub ui_scale: f64,
    pub theme: ThemeKind,
    pub accent: Color32,
    /// Seconds.
    pub tooltip_delay: f64,
    pub double_click_time: f64,
    pub hotbox_delay: f64,
    pub marking_delay: f64,
    pub scrub_speed: f64,
    pub background: Color32,
    pub grid_color: Color32,
    pub wire: Color32,
    pub selection: Color32,
    pub hover: Color32,
    pub navigation: Navigation,
    /// Orbit, pan and zoom, for [`Navigation::Custom`].
    pub drags: [Chord; 3],
    pub orbit_speed: f64,
    pub zoom_speed: f64,
    pub wheel_reversed: bool,
    pub zoom_to_pointer: bool,
    /// Points.
    pub handle_size: f64,
    pub handle_reach: f64,
    pub snap_follows_grid: bool,
    /// Metres.
    pub snap_step: f64,
    /// Degrees.
    pub rotate_step: f64,
    pub scale_step: f64,
    /// Points.
    pub snap_reach: f64,
    pub pick_reach: f64,
    /// A selection region needs to hold things completely.
    pub marquee_encloses: bool,
    pub hover_highlight: bool,
    pub double_click_extends: bool,
    pub new_scene_unit: LengthUnit,
    /// 0 is never.
    pub autosave_minutes: f64,
    pub open_last: bool,
    pub check_updates: bool,
    pub recent_limit: u32,
}

const CLASSIC_DRAGS: [Chord; 3] =
    [Chord::alt(PointerButton::Primary), Chord::alt(PointerButton::Middle), Chord::alt(PointerButton::Secondary)];

impl Default for Prefs {
    fn default() -> Self {
        let c = |hex| parse_color(hex).unwrap_or_default();
        // The same as in PARAMS; a test compares them.
        Prefs {
            ui_scale: 1.0,
            theme: ThemeKind::Dark,
            accent: c("#faaa40"),
            tooltip_delay: 0.5,
            double_click_time: 0.5,
            hotbox_delay: 0.25,
            marking_delay: 0.2,
            scrub_speed: 1.0,
            background: c("#34383d"),
            grid_color: c("#636970"),
            wire: c("#141a1f"),
            selection: c("#faa833"),
            hover: c("#73d9f2"),
            navigation: Navigation::Alt,
            drags: CLASSIC_DRAGS,
            orbit_speed: 1.0,
            zoom_speed: 1.0,
            wheel_reversed: false,
            zoom_to_pointer: true,
            handle_size: Gizmo::DEFAULT_SIZE,
            handle_reach: 7.0,
            snap_follows_grid: true,
            snap_step: 0.001,
            rotate_step: 15.0,
            scale_step: 0.1,
            snap_reach: 14.0,
            pick_reach: 8.0,
            marquee_encloses: false,
            hover_highlight: true,
            double_click_extends: true,
            new_scene_unit: LengthUnit::Mm,
            autosave_minutes: 1.0,
            open_last: false,
            check_updates: true,
            recent_limit: 12,
        }
    }
}

pub(crate) fn parse_color(text: &str) -> Result<Color32, String> {
    let hex = text.trim();
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    let bad = || format!("'{text}' is not a color like #faaa40");
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let n = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
    let [_, r, g, b] = n.to_be_bytes();
    Ok(Color32::from_rgb(r, g, b))
}

pub(crate) fn color_text(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

impl Prefs {
    /// The parameters are resolved, so only what the table cannot say is checked here.
    pub fn read(p: &Params) -> Result<Self, CommandError> {
        let bad = |name: &str, problem: String| CommandError::BadParameter { name: name.into(), problem };
        let color = |name: &str| parse_color(p.text(name)).map_err(|e| bad(name, e));
        let drag = |name: &str| Chord::parse(p.text(name)).map_err(|e| bad(name, e));
        let drags = [drag("orbit_drag")?, drag("pan_drag")?, drag("zoom_drag")?];
        for (i, name) in [(1, "pan_drag"), (2, "zoom_drag")] {
            if drags[..i].contains(&drags[i]) {
                return Err(bad(name, format!("cannot be {} as well", drags[i])));
            }
        }
        Ok(Prefs {
            ui_scale: p.num("ui_scale"),
            theme: match p.text("theme") {
                "light" => ThemeKind::Light,
                "high_contrast" => ThemeKind::HighContrast,
                _ => ThemeKind::Dark,
            },
            accent: color("accent")?,
            tooltip_delay: p.num("tooltip_delay"),
            double_click_time: p.num("double_click_time"),
            hotbox_delay: p.num("hotbox_delay"),
            marking_delay: p.num("marking_delay"),
            scrub_speed: p.num("scrub_speed"),
            background: color("background_color")?,
            grid_color: color("grid_color")?,
            wire: color("wire_color")?,
            selection: color("selection_color")?,
            hover: color("hover_color")?,
            navigation: match p.text("navigation") {
                "alt_or_middle" => Navigation::AltOrMiddle,
                "custom" => Navigation::Custom,
                _ => Navigation::Alt,
            },
            drags,
            orbit_speed: p.num("orbit_speed"),
            zoom_speed: p.num("zoom_speed"),
            wheel_reversed: p.flag("wheel_reversed"),
            zoom_to_pointer: p.flag("zoom_to_pointer"),
            handle_size: p.num("handle_size"),
            handle_reach: p.num("handle_reach"),
            snap_follows_grid: p.flag("snap_follows_grid"),
            snap_step: p.num("snap_step"),
            rotate_step: p.num("rotate_step"),
            scale_step: p.num("scale_step"),
            snap_reach: p.num("snap_reach"),
            pick_reach: p.num("pick_reach"),
            marquee_encloses: p.flag("marquee_encloses"),
            hover_highlight: p.flag("hover_highlight"),
            double_click_extends: p.flag("double_click_extends"),
            new_scene_unit: LengthUnit::from_symbol(p.text("new_scene_unit")).unwrap_or_default(),
            autosave_minutes: p.num("autosave_minutes"),
            open_last: p.flag("open_last"),
            check_updates: p.flag("check_updates"),
            recent_limit: p.count("recent_limit"),
        })
    }

    pub fn params(&self) -> Params {
        let v = json!({
            "ui_scale": self.ui_scale,
            "theme": THEMES[self.theme as usize],
            "accent": color_text(self.accent),
            "tooltip_delay": self.tooltip_delay,
            "double_click_time": self.double_click_time,
            "hotbox_delay": self.hotbox_delay,
            "marking_delay": self.marking_delay,
            "scrub_speed": self.scrub_speed,
            "background_color": color_text(self.background),
            "grid_color": color_text(self.grid_color),
            "wire_color": color_text(self.wire),
            "selection_color": color_text(self.selection),
            "hover_color": color_text(self.hover),
            "navigation": NAVIGATION[self.navigation as usize],
            "orbit_drag": self.drags[0].to_string(),
            "pan_drag": self.drags[1].to_string(),
            "zoom_drag": self.drags[2].to_string(),
            "orbit_speed": self.orbit_speed,
            "zoom_speed": self.zoom_speed,
            "wheel_reversed": self.wheel_reversed,
            "zoom_to_pointer": self.zoom_to_pointer,
            "handle_size": self.handle_size,
            "handle_reach": self.handle_reach,
            "snap_follows_grid": self.snap_follows_grid,
            "snap_step": self.snap_step,
            "rotate_step": self.rotate_step,
            "scale_step": self.scale_step,
            "snap_reach": self.snap_reach,
            "pick_reach": self.pick_reach,
            "marquee_encloses": self.marquee_encloses,
            "hover_highlight": self.hover_highlight,
            "double_click_extends": self.double_click_extends,
            "new_scene_unit": self.new_scene_unit.symbol(),
            "autosave_minutes": self.autosave_minutes,
            "open_last": self.open_last,
            "check_updates": self.check_updates,
            "recent_limit": self.recent_limit,
        });
        Params(if let Value::Object(m) = v { m } else { Map::new() })
    }

    /// Only what is not as it came, so that a later version can choose better defaults.
    pub fn changed(&self) -> Params {
        let mut p = self.params();
        p.0.retain(|k, v| PARAMS.iter().find(|s| s.name == k).and_then(|s| s.default.to_json()).as_ref() != Some(v));
        p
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

    /// The colours of the panes. Those without a setting are derived, so that they go together.
    pub fn palette(&self) -> Palette {
        let d = Prefs::default();
        let base = Palette::default();
        let rgb = |c: Color32| [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0);
        let mix = |a: Color32, b: Color32, t: f32| {
            let (a, b) = (rgb(a), rgb(b));
            [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
        };
        let with = |[r, g, b]: [f32; 3], a: f32| [r, g, b, a];
        let mut p = base;
        if self.background != d.background {
            p.background = rgb(self.background);
        }
        if (self.background, self.grid_color) != (d.background, d.grid_color) {
            p.grid_major = with(rgb(self.grid_color), 1.0);
            p.grid_minor = with(mix(self.background, self.grid_color, 0.5), 1.0);
            // Readable on any ground.
            let ground: f32 = p.background.iter().sum::<f32>() / 3.0;
            p.label = with(if ground > 0.5 { [0.25; 3] } else { [0.7; 3] }, 1.0);
        }
        if self.wire != d.wire {
            p.wire = with(rgb(self.wire), 1.0);
            p.vertex = p.wire;
            p.cage = p.wire;
        }
        if self.selection != d.selection {
            p.selected = with(rgb(self.selection), 1.0);
            p.active = with(mix(self.selection, Color32::WHITE, 0.45), 1.0);
            p.selected_face = with(rgb(self.selection), 0.45);
        }
        if self.hover != d.hover {
            p.hover = with(rgb(self.hover), 1.0);
        }
        p
    }

    /// The camera motion of a press, if it is one.
    pub fn camera_drag(&self, button: PointerButton, m: Modifiers) -> Option<CameraDrag> {
        const ACTIONS: [CameraDrag; 3] = [CameraDrag::Orbit, CameraDrag::Pan, CameraDrag::Zoom];
        if self.navigation == Navigation::Custom {
            let now = Chord::of(button, m);
            return self.drags.iter().position(|c| *c == now).map(|i| ACTIONS[i]);
        }
        match button {
            PointerButton::Primary if m.alt => Some(CameraDrag::Orbit),
            PointerButton::Middle if m.alt => Some(CameraDrag::Pan),
            PointerButton::Secondary if m.alt => Some(CameraDrag::Zoom),
            PointerButton::Middle if self.navigation == Navigation::AltOrMiddle => Some(match (m.shift, m.ctrl || m.command) {
                (true, _) => CameraDrag::Pan,
                (_, true) => CameraDrag::Zoom,
                _ => CameraDrag::Orbit,
            }),
            _ => None,
        }
    }

    /// How to orbit, pan and zoom, for the help line.
    pub fn camera_hint(&self) -> String {
        let [orbit, pan, zoom] = if self.navigation == Navigation::Custom { self.drags } else { CLASSIC_DRAGS };
        if [orbit, pan, zoom] == CLASSIC_DRAGS {
            return "Alt + left, middle, right: orbit, pan, zoom".into();
        }
        format!("{orbit}: orbit, {pan}: pan, {zoom}: zoom")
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

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(v: &Value) -> Params {
        Params::resolve(PARAMS, v.as_object().unwrap(), None, Default::default()).unwrap()
    }

    #[test]
    fn values_and_parameters_agree() {
        let p = Prefs {
            navigation: Navigation::Custom,
            drags: [Chord::new(PointerButton::Middle), CLASSIC_DRAGS[1], CLASSIC_DRAGS[2]],
            theme: ThemeKind::HighContrast,
            accent: Color32::from_rgb(1, 2, 250),
            rotate_step: 5.0,
            handle_size: 120.0,
            new_scene_unit: LengthUnit::In,
            ..Prefs::default()
        };
        assert_eq!(Prefs::read(&p.params()), Ok(p));
        assert_eq!(p.params().0.len(), PARAMS.len());
        assert_eq!(Prefs::read(&resolve(&Value::Object(p.params().0))), Ok(p));
        assert_eq!(p.changed().0.len(), 7, "{:?}", p.changed());
        assert_eq!(Prefs::read(&resolve(&Value::Object(p.changed().0))), Ok(p));
        let factory = resolve(&json!({}));
        assert_eq!(Prefs::read(&factory), Ok(Prefs::default()));
        assert!(Prefs::default().changed().0.is_empty(), "{:?}", Prefs::default().changed());
    }

    #[test]
    fn colors_and_drags_are_checked() {
        for (name, v) in [
            ("accent", "red"),
            ("grid_color", "#12345"),
            ("hover_color", "#gg0000"),
            ("orbit_drag", "Left"),
            ("orbit_drag", "Shift+Right"),
            ("pan_drag", "Alt+Left"),
            ("zoom_drag", "Alt+Wheel"),
            ("zoom_drag", ""),
        ] {
            match Prefs::read(&resolve(&json!({name: v}))) {
                Err(CommandError::BadParameter { name: n, .. }) => assert_eq!(n, name),
                r => panic!("{name} {v}: {r:?}"),
            }
        }
        assert_eq!(parse_color("FAAA40").map(color_text).as_deref(), Ok("#faaa40"));
        assert_eq!(Chord::parse("ctrl + shift+middle").unwrap().to_string(), "Ctrl+Shift+Middle");
    }

    #[test]
    fn drags_follow_the_choice() {
        let mut p = Prefs::default();
        let (alt, none, shift) = (Modifiers::ALT, Modifiers::NONE, Modifiers::SHIFT);
        assert_eq!(p.camera_drag(PointerButton::Primary, alt), Some(CameraDrag::Orbit));
        assert_eq!(p.camera_drag(PointerButton::Middle, none), None);
        p.navigation = Navigation::AltOrMiddle;
        assert_eq!(p.camera_drag(PointerButton::Middle, shift), Some(CameraDrag::Pan));
        p.navigation = Navigation::Custom;
        p.drags[0] = Chord::new(PointerButton::Middle);
        assert_eq!(p.camera_drag(PointerButton::Middle, none), Some(CameraDrag::Orbit));
        assert_eq!(p.camera_drag(PointerButton::Primary, alt), None);
        assert!(p.camera_hint().starts_with("Middle: orbit"), "{}", p.camera_hint());
    }

    #[test]
    fn untouched_colors_leave_the_panes_as_they_are() {
        assert_eq!(Prefs::default().palette(), Palette::default());
        let p = Prefs { background: Color32::WHITE, ..Prefs::default() }.palette();
        assert!(p.background == [1.0; 3] && p.label[0] < 0.5);
        // The defaults of the table are the colours on screen, to within a step of 8 bits.
        let near =
            |a: Color32, b: [f32; 3]| [a.r(), a.g(), a.b()].iter().zip(b).all(|(a, b)| (f32::from(*a) / 255.0 - b).abs() < 0.003);
        let (d, base) = (Prefs::default(), Palette::default());
        let rgb = |c: [f32; 4]| [c[0], c[1], c[2]];
        assert!(near(d.background, base.background) && near(d.grid_color, rgb(base.grid_major)));
        assert!(near(d.wire, rgb(base.wire)) && near(d.selection, rgb(base.selected)) && near(d.hover, rgb(base.hover)));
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
