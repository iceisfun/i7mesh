//! Live booleans through the real interface: made from the menu, changed by hand, shown in the outliner, the channel
//! box and the panes, and ended by an edit of the result.
//!
//! `I7MESH_PICTURES=<directory>` writes pictures.

mod common;
use common::{App, difference};
use mesh_control::MeshDto;
use serde_json::json;
use std::f64::consts::TAU;

fn picture(app: &mut App, name: &str) {
    if let Ok(dir) = std::env::var("I7MESH_PICTURES") {
        app.ok("screenshot", json!({"path": format!("{dir}/{name}.png")}));
    }
}

/// A plate of 60 x 10 x 60 mm and a standing pin through its middle, both selected.
fn parts() -> App {
    let mut app = App::new();
    app.run("create.box", json!({"name": "Plate", "width": "60 mm", "height": "10 mm", "depth": "60 mm"}));
    app.run("create.cylinder", json!({"name": "Pin", "radius": "5 mm", "height": "30 mm", "segments": 16}));
    app.run("view.frame_all", json!({"all_panes": true}));
    app.run("select.set", json!({"items": {"nodes": ["Plate", "Pin"]}}));
    app
}
const LIVE: [&str; 3] = ["menu.mesh", "menu.boolean", "item.mesh.boolean_difference:true"];
/// The same with the pin cutting the plate, made from the menu.
fn cut() -> App {
    let mut app = parts();
    app.clicks(&LIVE);
    app
}

/// In cubic millimeters.
fn volume(app: &mut App, node: &str) -> f64 {
    app.mesh(node).volume * 1e9
}
/// The cross section of the pin.
fn pin_area() -> f64 {
    8.0 * 25.0 * (TAU / 16.0).sin()
}
#[track_caller]
fn holds(app: &mut App, expected: f64) {
    let v = volume(app, "Plate");
    assert!((v - expected).abs() < 1e-4, "{v} is not {expected}");
}
/// The middle of the hole, from its upper rim, in millimeters.
fn hole(m: &MeshDto) -> [f64; 2] {
    let on = |v: &&mesh_control::MeshVertexDto| (v.position[1] - 0.005).abs() < 1e-9 && v.position[0].abs() < 0.029;
    let rim: Vec<_> = m.vertices.iter().filter(on).map(|v| v.position).collect();
    [0, 2].map(|i| rim.iter().map(|p| p[i]).sum::<f64>() / rim.len() as f64 * 1e3)
}
fn state(app: &mut App) -> Option<String> {
    app.node("Plate").boolean.map(|b| b.state)
}

#[test]
fn a_hole_is_moved_by_its_pin_and_an_edited_rim_bakes_it() {
    let mut app = cut();
    assert_eq!(app.ui().status.message, "Live difference: Plate minus Pin");
    assert_eq!(app.selection().names, ["Pin"], "ready to be moved");
    let drilled = 36000.0 - 10.0 * pin_area();
    holds(&mut app, drilled);
    picture(&mut app, "live-made");

    // The hole goes along while the handle is still held.
    let steps = app.history().undo.len();
    app.key("W", &[]);
    let handle = "pane.front.gizmo.axis_x";
    app.pointer(json!({"action": "press", "at": {"widget": handle}}));
    app.pointer(json!({"action": "move", "at": {"widget": handle, "offset": [30, 0]}}));
    let half = hole(&app.mesh("Plate"))[0];
    app.pointer(json!({"action": "move", "at": {"widget": handle, "offset": [30, 0]}}));
    app.pointer(json!({"action": "release"}));
    let to = app.node("Pin").translate[0] * 1e3;
    assert!(half > 1.0 && to > half, "{half} {to}");
    let [x, z] = hole(&app.mesh("Plate"));
    assert!((x - to).abs() < 1e-6 && z.abs() < 1e-6, "{x} {z}");
    holds(&mut app, drilled);
    assert_eq!((app.history().undo.len(), state(&mut app).as_deref()), (steps + 1, Some("current")));
    app.key("Q", &[]);
    picture(&mut app, "live-moved");

    // The far part of the rim is behind the pin, which is see-through and not in the way.
    app.click("outliner.Plate");
    app.key("F10", &[]);
    let m = app.mesh("Plate");
    let at = |id: u64| m.vertices.iter().find(|v| v.id == id).unwrap().position;
    let far = m.edges.iter().filter(|e| e.vertices.iter().all(|v| (at(*v)[1] - 0.005).abs() < 1e-9)).filter(|e| {
        let r = e.vertices.map(|v| (at(v)[0] * 1e3 - x).hypot(at(v)[2] * 1e3));
        r.iter().all(|r| (r - 5.0).abs() < 1e-6)
    });
    let depth = |e: &&mesh_control::MeshEdgeDto| e.vertices.iter().map(|v| at(*v)[0] + at(*v)[2]).sum::<f64>();
    let far = far.min_by(|a, b| depth(a).total_cmp(&depth(b))).unwrap().id;
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Plate", "edge": far}}));
    let picked = app.selection().components;
    assert_eq!((picked.len(), picked[0].id), (1, far));
    app.clicks(&["menu.select", "item.select.rim"]);
    assert_eq!(app.selection().components.len(), 16);
    let before = app.content();
    app.clicks(&["menu.edit_mesh", "option.edit_mesh.bevel"]);
    app.enter("options.edit_mesh.bevel.field.width", "1 mm");
    // It says so before anything is done.
    let warned = app.widget("options.edit_mesh.bevel.warning.0").label;
    assert!(warned.starts_with("This edit bakes the live boolean of 'Plate'"), "{warned}");
    picture(&mut app, "live-bake-warning");
    app.click("options.edit_mesh.bevel.create");
    let ui = app.ui();
    let said = "This edit bakes the live boolean of 'Plate'; the cutters are hidden. Undo brings it back";
    assert!(ui.status.message.contains(said) && ui.status.level == "warning", "{:?}", ui.status);
    assert!(state(&mut app).is_none() && !app.node("Pin").visible);
    assert!(app.find("outliner.Plate.boolean").is_none() && app.find("channel.boolean.state").is_none());
    assert!(volume(&mut app, "Plate") < drilled - 10.0);
    picture(&mut app, "live-baked");
    assert_eq!(app.history().undo.len(), steps + 2, "one step for both");
    app.key("Z", &["ctrl"]);
    assert!(app.content() == before && state(&mut app).is_some());
    // It is alive again.
    app.run("transform.set", json!({"translate": [0, 0, 0]}));
    app.ok(
        "command.run",
        json!({"command": "transform.set", "params": {"translate": [0, 0, 0.01]}, "targets": {"nodes": ["Pin"]}}),
    );
    assert!((hole(&app.mesh("Plate"))[1] - 10.0).abs() < 1e-6);
}

#[test]
fn outliner_and_channel_box_show_the_relation() {
    let mut app = cut();
    let value = |app: &mut App, id: &str| app.widget(id).value;
    assert_eq!(value(&mut app, "outliner.Pin.cuts"), json!("difference"));
    assert_eq!(app.widget("outliner.Pin.cuts").label, "Cutter of Plate (difference)");
    assert_eq!(app.widget("outliner.Plate.boolean").label, "Live boolean with Pin");
    // From one side to the other by the names in the channel box.
    assert_eq!(app.widget("channel.boolean.target.0").label, "Plate");
    app.click("channel.boolean.target.0");
    assert_eq!(app.selection().names, ["Plate"]);
    assert_eq!(value(&mut app, "channel.boolean.state"), json!("current"));
    assert!(app.find("channel.boolean.update").is_none());
    // The inputs from before the cut are there and go on working.
    app.enter("channel.input.height", "20 mm");
    holds(&mut app, 72000.0 - 20.0 * pin_area());
    app.key("Z", &["ctrl"]);

    // What the cutter does is a menu.
    app.clicks(&["channel.boolean.cutter.0.kind", "channel.boolean.cutter.0.kind:union"]);
    holds(&mut app, 36000.0 + 20.0 * pin_area());
    assert_eq!((value(&mut app, "outliner.Pin.cuts"), app.selection().names), (json!("union"), vec!["Plate".to_owned()]));
    app.clicks(&["menu.mesh", "menu.boolean", "menu.boolean_kind", "item.mesh.boolean_kind:intersection"]);
    holds(&mut app, 10.0 * pin_area());

    // While it is computed, and after that was stopped.
    let far = |x: f64| json!({"command": "transform.set", "params": {"translate": [x, 0, 0]}, "targets": {"nodes": ["Pin"]}, "wait": false});
    app.0.shell_mut().engine_mut().hold_work(true);
    app.ok("command.run", far(0.01));
    assert_eq!(value(&mut app, "outliner.Plate.boolean"), json!("working"));
    assert_eq!(value(&mut app, "channel.boolean.state"), json!("working"));
    assert!(app.widget("status.work").label.starts_with("Boolean of Plate, "));
    picture(&mut app, "live-working");
    app.key("Escape", &[]);
    app.0.shell_mut().engine_mut().hold_work(false);
    assert_eq!(value(&mut app, "channel.boolean.state"), json!("failed"));
    assert!(app.find("status.work").is_none() && app.widget("channel.boolean.reason").label.contains("ancelled"));
    app.click("channel.boolean.update");
    assert_eq!(value(&mut app, "channel.boolean.state"), json!("current"));
    assert!((app.mesh("Plate").vertices.iter().map(|v| v.position[0]).fold(0.0, f64::max) - 0.015).abs() < 1e-4);

    // Without a result the last one stays, with the reason in both places.
    app.ok("command.run", far(1.0));
    app.ok("ui.step", json!({}));
    let mark = app.widget("outliner.Plate.boolean");
    assert_eq!(mark.value, json!("failed"));
    let why = "Nothing would be left: 'Plate' and 'Pin' share no volume";
    assert!(mark.label.contains(why), "{mark:?}");
    assert_eq!(app.widget("channel.boolean.reason").label, why);
    picture(&mut app, "live-failed");
    app.key("Z", &["ctrl"]);
    app.click("channel.boolean.cutters");
    assert_eq!(app.selection().names, ["Pin"]);
    app.click("channel.boolean.target.0");
    app.click("channel.boolean.bake");
    assert!(state(&mut app).is_none() && !app.node("Pin").visible);
    assert!(app.find("channel.section.boolean").is_none());
}

#[test]
fn the_option_box_makes_live_booleans_and_turns_the_order_around() {
    let mut app = parts();
    app.clicks(&["menu.mesh", "menu.boolean", "option.mesh.boolean_difference"]);
    let of = |name: &str| format!("options.mesh.boolean_difference.{name}");
    app.click(&of("swap"));
    assert_eq!(app.widget(&of("target")).label, "Target, selected first: Pin\nCut away: Plate");
    // The preview has used up the plate already. Without it both are there, the other way round.
    assert_eq!((app.selection().names, app.scene().nodes.len()), (vec!["Pin".to_owned()], 1));
    app.click(&of("close"));
    assert_eq!((app.selection().names, app.scene().nodes.len()), (vec!["Pin".to_owned(), "Plate".to_owned()], 2));
    app.clicks(&["menu.mesh", "menu.boolean", "option.mesh.boolean_difference"]);
    app.click(&of("swap"));
    assert_eq!(app.widget(&of("target")).label, "Target, selected first: Plate\nCut away: Pin");
    assert!(app.widget(&of("field.keep")).enabled);
    app.click(&of("field.live"));
    assert!(!app.widget(&of("field.keep")).enabled, "it means nothing now");
    // The preview shows the relation already.
    assert_eq!(state(&mut app).as_deref(), Some("current"));
    picture(&mut app, "live-option-box");
    let steps = app.history().undo.len();
    app.click(&of("create"));
    assert_eq!((app.history().undo.len(), app.selection().names), (steps + 1, vec!["Pin".to_owned()]));
    holds(&mut app, 36000.0 - 10.0 * pin_area());
    app.key("Z", &["ctrl"]);
    assert!(state(&mut app).is_none());
}

#[test]
fn swap_and_remove_from_the_menu() {
    let mut app = cut();
    let before = app.content();
    let boolean = |app: &mut App, item: &str| app.clicks(&["menu.mesh", "menu.boolean", item]);
    boolean(&mut app, "item.mesh.boolean_swap");
    assert_eq!((state(&mut app), app.node("Plate").cuts.len()), (None, 1));
    assert!((volume(&mut app, "Pin") - 20.0 * pin_area()).abs() < 1e-4);
    boolean(&mut app, "item.mesh.boolean_swap");
    assert!(app.content() == before);
    boolean(&mut app, "item.mesh.boolean_release");
    holds(&mut app, 36000.0);
    assert_eq!((state(&mut app), app.scene().nodes.len()), (None, 2));
}

#[test]
fn the_faces_of_a_cut_are_one_command_away() {
    // Of a boolean that is done, from the list of a right click.
    let mut app = parts();
    app.clicks(&["menu.mesh", "menu.boolean", "item.mesh.boolean_difference"]);
    let front = json!({"pane": "front", "world": [0.02, 0, 0.03]});
    app.pointer(json!({"action": "click", "at": front, "button": "right"}));
    app.click("context.item.select.cut_faces");
    let wall = |app: &mut App| {
        let s = app.selection();
        assert_eq!((s.mode.as_str(), s.components.len()), ("face", 16));
        let m = app.mesh("Plate");
        for c in s.components {
            let at = m.faces.iter().find(|f| f.id == c.id).unwrap().center;
            assert!(at[0].hypot(at[2]) < 0.005 && at[1].abs() < 1e-9, "{at:?}");
        }
    };
    wall(&mut app);
    picture(&mut app, "cut-faces");
    // Of a live one, from its cutter.
    let mut app = cut();
    app.clicks(&["menu.select", "item.select.cut_faces"]);
    wall(&mut app);
    assert!(state(&mut app).is_some(), "selecting is no edit");
    app.key("F8", &[]);
    app.clicks(&["menu.select", "item.select.boolean_partner"]);
    assert_eq!(app.selection().names, ["Pin"]);
}

#[test]
fn cutters_are_see_through_and_still_there_to_be_clicked() {
    let mut app = cut();
    app.run("select.clear", json!({}));
    app.pointer(json!({"action": "move", "at": {"widget": "status.message"}}));
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.persp"}));
    let live = shot(&mut app);
    app.run("edit.undo", json!({}));
    app.run("select.clear", json!({}));
    let solid = shot(&mut app);
    app.run("edit.redo", json!({}));
    app.run("select.set", json!({"items": {"nodes": ["Pin"]}}));
    app.run("edit.hide", json!({}));
    app.run("select.clear", json!({}));
    let hidden = shot(&mut app);
    assert!(difference(&live, &solid) > 300 && difference(&live, &hidden) > 300);
    assert!((volume(&mut app, "Plate") - (36000.0 - 10.0 * pin_area())).abs() < 1e-4, "it goes on cutting");
    app.run("edit.undo", json!({}));
    let cap = app.face_towards("Pin", [0.0, 1.0, 0.0]).id;
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Pin", "face": cap}}));
    assert_eq!(app.selection().names, ["Pin"]);
    // Its own parts can be edited, and the hole follows.
    app.key("F11", &[]);
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Pin", "face": cap}}));
    assert_eq!(app.selection().components.len(), 1);
    app.run("transform.scale", json!({"factor": [0.5, 1, 0.5]}));
    // Half as wide at the upper end, 15 mm above the middle.
    let wide = |y: f64| 1.0 - 0.5 * (y + 15.0) / 30.0;
    let (a, b) = (wide(-5.0), wide(5.0));
    holds(&mut app, 36000.0 - 10.0 * pin_area() * (a * a + a * b + b * b) / 3.0);
}
