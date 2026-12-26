//! Manipulators, marquee selection and display modes, with the pointer in the panes.

mod common;
use common::{App, difference};
use serde_json::{Value, json};

fn drag(app: &mut App, widget: &str, by: [f32; 2]) {
    app.pointer(json!({"action": "drag", "at": {"widget": widget}, "to": {"widget": widget, "offset": by}}));
}

fn marquee(app: &mut App, pane: &str, from: [f64; 3], to: [f64; 3], modifiers: Value) {
    app.pointer(json!({
        "action": "drag", "at": {"pane": pane, "world": from}, "to": {"pane": pane, "world": to}, "modifiers": modifiers
    }));
}

fn one_box() -> App {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app
}

#[test]
fn the_move_handles_move_along_their_axes_only() {
    let mut app = one_box();
    assert!(app.find("pane.persp.gizmo.axis_x").is_none(), "the select tool has no handles");
    app.key("W", &[]);
    for (i, axis) in ["x", "y", "z"].into_iter().enumerate() {
        let before = app.node("Box1").translate;
        let undo = app.history().undo.len();
        let widget = format!("pane.persp.gizmo.axis_{axis}");
        let at = app.widget(&widget).rect;
        drag(&mut app, &widget, [30.0, -30.0]);
        let after = app.node("Box1").translate;
        for k in 0..3 {
            assert_eq!(after[k] != before[k], k == i, "{axis}: {before:?} -> {after:?}");
        }
        assert_eq!(app.history().undo.len(), undo + 1, "one drag is one step");
        assert_ne!(app.widget(&widget).rect, at, "the handles move along");
    }
    app.key("Z", &["ctrl"]);
    assert_eq!(app.node("Box1").translate[2], 0.0);
    // Handles seen end-on are not offered.
    assert!(app.find("pane.front.gizmo.axis_z").is_none() && app.find("pane.front.gizmo.plane_z").is_some());
}

#[test]
fn escape_during_a_drag_restores_everything() {
    let mut app = one_box();
    app.key("W", &[]);
    let start = app.node("Box1");
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.top"}));
    let still = shot(&mut app);
    app.pointer(json!({"action": "press", "at": {"widget": "pane.front.gizmo.axis_x"}}));
    app.pointer(json!({"action": "move", "at": {"widget": "pane.front.gizmo.axis_x", "offset": [40, 0]}}));
    let moving = app.node("Box1");
    assert!(moving.translate[0] > 0.0, "the scene follows while the button is down");
    assert!(difference(&still, &shot(&mut app)) > 100, "in the other panes as well");
    app.key("Escape", &[]);
    app.pointer(json!({"action": "release"}));
    assert_eq!(app.node("Box1"), start);
    assert_eq!(app.history().undo.len(), 1);
}

#[test]
fn rotate_and_scale_handles() {
    let mut app = one_box();
    app.key("E", &[]);
    drag(&mut app, "pane.front.gizmo.axis_y", [45.0, 0.0]);
    let r = app.node("Box1").rotate;
    assert!(r[1].abs() > 10.0 && r[0].abs() < 1e-6 && r[2].abs() < 1e-6, "{r:?}");
    app.key("Z", &["ctrl"]);

    app.key("R", &[]);
    drag(&mut app, "pane.front.gizmo.axis_x", [45.0, 0.0]);
    let s = app.node("Box1").scale;
    assert!((1.3..1.7).contains(&s[0]) && s[1] == 1.0 && s[2] == 1.0, "{s:?}");
    app.key("Z", &["ctrl"]);
    drag(&mut app, "pane.front.gizmo.center", [30.0, 0.0]);
    let s = app.node("Box1").scale;
    assert!(s[0] > 1.1 && (s[0] - s[1]).abs() < 1e-12 && (s[0] - s[2]).abs() < 1e-12, "{s:?}");
}

#[test]
fn components_are_dragged_like_objects() {
    let mut app = one_box();
    app.key("F11", &[]);
    // The +Z face of the box.
    app.pointer(json!({"action": "click", "at": {"pane": "front", "world": [0.004, 0.004, 0.01]}}));
    assert_eq!(app.selection().components.len(), 1);
    app.key("W", &[]);
    let before = app.node("Box1").bounds.unwrap();
    drag(&mut app, "pane.persp.gizmo.axis_z", [-20.0, 20.0]);
    let after = app.node("Box1").bounds.unwrap();
    assert!(after[1][2] > before[1][2], "{before:?} {after:?}");
    assert_eq!((after[0], after[1][0], after[1][1]), (before[0], before[1][0], before[1][1]), "only the face moved");
    assert_eq!(app.node("Box1").translate, [0.0; 3], "the object did not");
}

#[test]
fn a_marquee_selects_what_shows_and_follows_the_modifiers() {
    let mut app = App::new();
    for x in [-0.04, 0.0, 0.04] {
        app.run("create.box", json!({"position": [x, 0, 0]}));
    }
    marquee(&mut app, "front", [-0.055, 0.02, 0.0], [0.005, -0.02, 0.0], json!([]));
    assert_eq!(app.selection().names, ["Box1", "Box2"]);
    marquee(&mut app, "front", [-0.005, 0.02, 0.0], [0.055, -0.02, 0.0], json!(["shift"]));
    assert_eq!(app.selection().names, ["Box1", "Box3"], "Shift toggles");
    marquee(&mut app, "front", [-0.055, 0.02, 0.0], [-0.025, -0.02, 0.0], json!(["ctrl"]));
    assert_eq!(app.selection().names, ["Box3"], "Ctrl removes");
    marquee(&mut app, "front", [-0.06, 0.03, 0.0], [-0.055, 0.02, 0.0], json!([]));
    assert!(app.selection().names.is_empty(), "an empty region clears");

    app.pointer(json!({"action": "click", "at": {"pane": "front", "node": "Box2"}}));
    app.key("F9", &[]);
    marquee(&mut app, "front", [-0.02, 0.02, 0.0], [0.02, -0.02, 0.0], json!([]));
    let s = app.selection();
    assert_eq!((s.mode.as_str(), s.components.len()), ("vertex", 4), "the back corners are hidden");
}

#[test]
fn xray_shows_what_is_inside() {
    let mut app = App::new();
    app.run("create.box", json!({"width": 0.06, "height": 0.06, "depth": 0.06}));
    app.run("create.box", json!({}));
    app.run("select.clear", json!({}));
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.persp"}));
    let solid = shot(&mut app);
    app.run("view.toggle", json!({"what": "xray", "pane": "persp"}));
    assert_eq!(app.pane("persp").display["xray"], true);
    assert!(difference(&solid, &shot(&mut app)) > 2000);
    app.run("view.toggle", json!({"what": "xray", "pane": "persp"}));
    assert_eq!(difference(&solid, &shot(&mut app)), 0);
}

#[test]
fn a_drag_snaps_to_a_vertex_while_v_is_held() {
    let mut app = App::new();
    app.run("create.box", json!({"position": [-0.04, 0.013, 0]}));
    app.run("create.box", json!({}));
    app.key("W", &[]);
    // Drag the centre onto the upper right front corner of the other box.
    let corner = [-0.03, 0.023, 0.01];
    app.pointer(json!({"action": "press", "at": {"widget": "pane.front.gizmo.center"}}));
    app.ok("ui.key", json!({"key": "V", "action": "press"}));
    app.pointer(json!({"action": "move", "at": {"pane": "front", "world": corner, "offset": [6, -4]}}));
    app.pointer(json!({"action": "move", "at": {"pane": "front", "world": corner, "offset": [4, -4]}}));
    if let Ok(path) = std::env::var("I7MESH_PICTURES") {
        app.ok("screenshot", json!({"path": format!("{path}/window-snap.png")}));
    }
    app.pointer(json!({"action": "release"}));
    app.ok("ui.key", json!({"key": "V", "action": "release"}));
    let t = app.node("Box2").translate;
    assert!((0..3).all(|k| (t[k] - corner[k]).abs() < 1e-12), "{t:?}");
    assert_eq!(app.history().undo.len(), 3);
}

#[test]
fn a_drag_with_grid_snapping_lands_on_grid_lines() {
    let mut app = App::new();
    app.run("create.box", json!({"position": [0.0013, 0.0, 0.0]}));
    app.key("W", &[]);
    app.pointer(json!({"action": "press", "at": {"widget": "pane.front.gizmo.axis_x"}}));
    app.ok("ui.key", json!({"key": "X", "action": "press"}));
    app.pointer(json!({"action": "move", "at": {"widget": "pane.front.gizmo.axis_x", "offset": [31, 0]}}));
    app.pointer(json!({"action": "release"}));
    app.ok("ui.key", json!({"key": "X", "action": "release"}));
    let t = app.node("Box1").translate;
    // Minor lines every 2 mm.
    let cells = t[0] / 0.002;
    assert!((cells - cells.round()).abs() < 1e-9 && t[0] > 0.004 && t[1] == 0.0 && t[2] == 0.0, "{t:?}");
}

#[test]
fn the_smooth_preview_keys_change_the_pane_and_not_the_mesh() {
    let mut app = one_box();
    app.run("select.clear", json!({}));
    app.pointer(json!({"action": "move", "at": {"widget": "pane.persp", "anchor": [0.02, 0.02]}}));
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.persp"}));
    let cage = shot(&mut app);
    app.key("3", &[]);
    assert_eq!(app.pane("persp").display["smooth_preview"], "smooth");
    let smooth = shot(&mut app);
    app.key("2", &[]);
    let both = shot(&mut app);
    assert!(difference(&cage, &smooth) > 300 && difference(&smooth, &both) > 50);
    app.key("1", &[]);
    assert_eq!(difference(&cage, &shot(&mut app)), 0);
    assert_eq!(app.node("Box1").shape.unwrap().faces, 6);
    assert_eq!(app.history().undo.len(), 1);
}
