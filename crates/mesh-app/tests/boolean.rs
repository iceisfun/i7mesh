//! Union, difference and intersection through the real interface: which mesh is the target, what the
//! windows say about it, and that the result can be worked on.
//!
//! `I7MESH_PICTURES=<directory>` writes pictures.

mod common;
use common::App;
use mesh_control::MeshDto;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::f64::consts::TAU;

fn picture(app: &mut App, name: &str) {
    if let Ok(dir) = std::env::var("I7MESH_PICTURES") {
        app.ok("screenshot", json!({"path": format!("{dir}/{name}.png")}));
    }
}

/// Of a closed mesh, in cubic millimeters.
#[track_caller]
fn volume(m: &MeshDto) -> f64 {
    assert!(m.closed);
    let at: HashMap<u64, [f64; 3]> = m.vertices.iter().map(|v| (v.id, v.position)).collect();
    let six = |[a, b, c]: [[f64; 3]; 3]| {
        a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0])
    };
    // A fan is right for every flat polygon, since what it covers twice it also takes away.
    let of_face = |f: &mesh_control::MeshFaceDto| -> f64 {
        (2..f.vertices.len()).map(|i| six([0, i - 1, i].map(|k| at[&f.vertices[k]]))).sum()
    };
    m.faces.iter().map(of_face).sum::<f64>() / 6.0 * 1e9
}

fn euler(m: &MeshDto) -> i64 {
    m.vertices.len() as i64 - m.edges.len() as i64 + m.faces.len() as i64
}

/// Clicks an object where nothing covers it: the end of a pin, or the front of the plate.
fn click_on(app: &mut App, node: &str, modifiers: Value) {
    let face = app.face_towards(node, if node == "Plate" { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] }).id;
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": node, "face": face}, "modifiers": modifiers}));
}

/// A plate of 60 x 10 x 60 mm with standing pins where the holes will be.
fn plate(pins: &[[f64; 2]]) -> App {
    let mut app = App::new();
    app.run("create.box", json!({"name": "Plate", "width": "60 mm", "height": "10 mm", "depth": "60 mm"}));
    for (i, [x, z]) in pins.iter().enumerate() {
        let at = [format!("{x} mm"), "0 mm".into(), format!("{z} mm")];
        let size = json!({"name": format!("Pin{}", i + 1), "radius": "5 mm", "height": "30 mm", "segments": 16, "position": at});
        app.run("create.cylinder", size);
    }
    app.run("select.clear", json!({}));
    app.run("view.frame_all", json!({"all_panes": true}));
    app
}

const CORNERS: [[f64; 2]; 4] = [[-18.0, -18.0], [18.0, -18.0], [18.0, 18.0], [-18.0, 18.0]];

/// The cross section of a pin with 16 sides.
fn pin_area() -> f64 {
    8.0 * 25.0 * (TAU / 16.0).sin()
}

#[test]
fn four_holes_are_drilled_and_a_rim_is_beveled() {
    let mut app = plate(&CORNERS);
    let before = app.content();
    let steps = app.history().undo.len();
    click_on(&mut app, "Plate", json!([]));
    for i in 1..=4 {
        click_on(&mut app, &format!("Pin{i}"), json!(["shift"]));
    }
    assert_eq!(app.selection().objects.len(), 5);
    picture(&mut app, "boolean-before");
    app.clicks(&["menu.mesh", "menu.boolean", "item.mesh.boolean_difference"]);
    assert_eq!(app.scene().nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["Plate"]);
    let m = app.mesh("Plate");
    assert!((volume(&m) - (36000.0 - 40.0 * pin_area())).abs() < 1e-4, "{}", volume(&m));
    assert_eq!(euler(&m), 2 - 2 * 4);
    assert_eq!(app.history().undo.len(), steps + 1, "one step for all four");
    picture(&mut app, "boolean-plate");

    // The rim of the hole at the front right. Three or five edges meet in its corners, so it is no loop, and the
    // status line says what does take it.
    let top: Vec<_> = m.vertices.iter().filter(|v| (v.position[1] - 0.005).abs() < 1e-9).collect();
    let on_rim =
        |id: u64| top.iter().any(|v| v.id == id && ((v.position[0] - 0.018).hypot(v.position[2] - 0.018) - 0.005).abs() < 1e-9);
    let rim: Vec<u64> = m.edges.iter().filter(|e| e.vertices.iter().all(|v| on_rim(*v))).map(|e| e.id).collect();
    assert_eq!(rim.len(), 16);
    app.run("select.mode", json!({"mode": "edge"}));
    let plain = |e: &u64| {
        let ends = &m.edges.iter().find(|x| x.id == *e).unwrap().vertices;
        ends.iter().all(|v| m.edges.iter().filter(|x| x.vertices.contains(v)).count() == 3)
    };
    let one = *rim.iter().find(|e| plain(e)).unwrap();
    app.pointer(json!({"action": "double_click", "at": {"pane": "top", "node": "Plate", "edge": one}}));
    assert_eq!(app.selection().components.len(), 1);
    assert!(app.ui().status.message.contains("Select > Rim"), "{}", app.ui().status.message);
    app.clicks(&["menu.select", "item.select.rim"]);
    let mut picked: Vec<u64> = app.selection().components.iter().map(|c| c.id).collect();
    picked.sort_unstable();
    let mut expected = rim.clone();
    expected.sort_unstable();
    assert_eq!(picked, expected);
    app.clicks(&["menu.edit_mesh", "option.edit_mesh.bevel"]);
    app.enter("options.edit_mesh.bevel.field.width", "1 mm");
    app.click("options.edit_mesh.bevel.create");
    let beveled = app.mesh("Plate");
    assert_eq!((euler(&beveled), beveled.faces.len() > m.faces.len()), (-6, true));
    // The area of a polygon grows with the square of its size; its sides move out by 1 mm.
    let inner = 5.0 * (TAU / 32.0).cos();
    let grown = pin_area() * ((inner + 1.0) / inner).powi(2);
    let cut = (pin_area() + grown + (pin_area() * grown).sqrt()) / 3.0 - pin_area();
    assert!((volume(&m) - volume(&beveled) - cut).abs() < 1e-4, "{} {cut}", volume(&m) - volume(&beveled));
    picture(&mut app, "boolean-bevel");

    app.key("Z", &["ctrl"]);
    app.key("Z", &["ctrl"]);
    assert_eq!(app.content(), before);
    app.key("Z", &["ctrl", "shift"]);
    assert_eq!(app.mesh("Plate"), m);
}

#[test]
fn the_window_says_which_mesh_is_the_target() {
    let mut app = plate(&[[0.0, 0.0]]);
    click_on(&mut app, "Pin1", json!([]));
    app.clicks(&["menu.mesh", "menu.boolean", "option.mesh.boolean_difference"]);
    let [target, error] = ["target", "error"].map(|w| format!("options.mesh.boolean_difference.{w}"));
    assert_eq!(app.widget(&error).label, "Select at least 2 meshes");
    click_on(&mut app, "Plate", json!(["shift"]));
    assert_eq!(app.widget(&target).label, "Target, selected first: Pin1\nCut away: Plate");
    assert!(app.find(&error).is_none());
    // The preview shows what that would be: the pin without its middle.
    let m = app.mesh("Pin1");
    assert!((volume(&m) - 20.0 * pin_area()).abs() < 1e-4);
    picture(&mut app, "boolean-window");
    // Selecting in the other order turns it around, preview included.
    app.run("select.set", json!({"items": {"nodes": ["Plate", "Pin1"]}}));
    assert_eq!(app.widget(&target).label, "Target, selected first: Plate\nCut away: Pin1");
    app.click("options.mesh.boolean_difference.field.keep");
    app.click("options.mesh.boolean_difference.create");
    assert_eq!(app.scene().nodes.len(), 2, "the pin was kept");
    assert!((volume(&app.mesh("Plate")) - (36000.0 - 10.0 * pin_area())).abs() < 1e-4);
    // Undone in one step, whatever the preview did before.
    app.key("Z", &["ctrl"]);
    assert_eq!(app.mesh("Plate").faces.len(), 6);
}

/// The panes emphasize the object selected last, but a boolean changes the first one. While one is pointed at, that
/// is the one to see.
#[test]
fn the_panes_show_the_target_while_a_boolean_is_pointed_at() {
    let mut app = plate(&CORNERS);
    app.run("select.set", json!({"items": {"nodes": ["Plate", "Pin1", "Pin2", "Pin3", "Pin4"]}}));
    let mark = |app: &mut App| app.find("pane.persp.target").map(|w| w.value);
    // With the pointer where it highlights nothing.
    let away = json!({"action": "move", "at": {"widget": "status.message"}});
    app.pointer(away.clone());
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.front"}));
    assert_eq!(mark(&mut app), None);
    let before = shot(&mut app);
    app.clicks(&["menu.mesh", "menu.boolean"]);
    assert_eq!(mark(&mut app), None);
    app.pointer(json!({"action": "move", "at": {"widget": "item.mesh.boolean_difference"}}));
    assert_eq!(mark(&mut app), Some(json!("Plate")));
    picture(&mut app, "boolean-target");
    assert!(common::difference(&shot(&mut app), &before) > 20);
    // The square beside it is about the same command. Its window keeps showing it, as far as the preview has more
    // than one mesh left to tell apart.
    app.pointer(json!({"action": "move", "at": {"widget": "option.mesh.boolean_difference"}}));
    assert_eq!(mark(&mut app), Some(json!("Plate")));
    app.click("option.mesh.boolean_difference");
    assert_eq!(mark(&mut app), Some(json!("Plate")));
    app.click("options.mesh.boolean_difference.close");
    assert_eq!(mark(&mut app), None);
    app.pointer(away);
    assert!(shot(&mut app) == before);
    // Nothing is a target where the order does not matter, or for one mesh.
    app.clicks(&["menu.mesh"]);
    app.pointer(json!({"action": "move", "at": {"widget": "item.mesh.separate"}}));
    assert_eq!(mark(&mut app), None);
    app.key("Escape", &[]);
    // After it has run there is one mesh, and no label is left behind.
    app.clicks(&["menu.mesh", "menu.boolean", "item.mesh.boolean_difference"]);
    assert_eq!((app.scene().nodes.len(), mark(&mut app)), (1, None));
}

#[test]
fn the_shelf_joins_and_intersects() {
    let mut app = plate(&[[10.0, 0.0]]);
    let tabs: Vec<mesh_control::WidgetDto> = app.get("ui.widgets", json!({"prefix": "shelf.tab."}));
    let precision = tabs.into_iter().find(|t| t.label == "Precision").unwrap().id;
    app.click(&precision);
    let button = |app: &mut App, label: &str| {
        let all: Vec<mesh_control::WidgetDto> = app.get("ui.widgets", json!({"prefix": "shelf."}));
        all.into_iter().find(|w| w.label == label).unwrap_or_else(|| panic!("no {label}"))
    };
    assert_eq!(button(&mut app, "Union").reason.as_deref(), Some("Select at least 2 meshes"));
    let whole = 36000.0 + 20.0 * pin_area();
    for (label, expected) in [("Union", whole), ("Intersection", 10.0 * pin_area())] {
        app.run("select.set", json!({"items": {"nodes": ["Plate", "Pin1"]}}));
        let b = button(&mut app, label);
        assert!(b.enabled, "{b:?}");
        app.click(&b.id);
        assert!((volume(&app.mesh("Plate")) - expected).abs() < 1e-4, "{label}");
        assert_eq!(app.scene().nodes.len(), 1);
        app.key("Z", &["ctrl"]);
        assert_eq!(app.scene().nodes.len(), 2);
    }
}

#[test]
fn an_open_mesh_is_refused_by_name() {
    let mut app = plate(&[[0.0, 0.0]]);
    let cap = app.face_towards("Pin1", [0.0, 1.0, 0.0]).id;
    app.run("select.set", json!({"items": {"nodes": ["Pin1"], "faces": [cap]}}));
    app.run("edit.delete", json!({}));
    app.run("select.set", json!({"items": {"nodes": ["Plate", "Pin1"]}}));
    let before = app.content();
    let e = app.call("command.run", json!({"command": "mesh.boolean_difference"})).unwrap_err();
    assert_eq!(e.message, "'Pin1' is not closed: 16 edges with a face on one side only. Mesh > Fill Holes closes gaps");
    app.clicks(&["menu.mesh", "menu.boolean", "option.mesh.boolean_difference"]);
    assert_eq!(app.widget("options.mesh.boolean_difference.error").label, e.message);
    app.click("options.mesh.boolean_difference.close");
    assert_eq!(app.content(), before);
}

/// Two spheres whose union takes a moment.
fn dense() -> App {
    let mut app = App::new();
    for (name, x) in [("A", "0 mm"), ("B", "4 mm")] {
        let size = json!({"name": name, "radius": "1 cm", "segments": 200, "rings": 120, "position": [x, "3 mm", "2 mm"]});
        app.run("create.sphere", size);
    }
    app.run("select.set", json!({"items": {"nodes": ["A", "B"]}}));
    app
}
#[track_caller]
fn begin(app: &mut App) {
    let r = app.ok("command.run", json!({"command": "mesh.boolean_union", "wait": false}));
    assert_eq!((&r["pending"], &r["changed"]), (&json!(true), &json!(false)), "{r}");
}

#[test]
fn what_is_being_computed_is_shown_and_can_be_stopped() {
    let mut app = dense();
    let steps = app.history().undo.len();
    let stops: [fn(&mut App); 4] = [
        |app| app.click("status.work.cancel"),
        |app| app.key("Escape", &[]),
        |app| app.key("Z", &["ctrl"]),
        |app| app.clicks(&["menu.edit", "item.edit.cancel_work"]),
    ];
    for (i, stop) in stops.into_iter().enumerate() {
        app.0.shell_mut().engine_mut().hold_work(i > 0);
        begin(&mut app);
        let work = app.ui().work.unwrap();
        assert_eq!((work.label.as_str(), work.step, work.of), ("Union", 1, 1));
        assert!(app.widget("status.work").label.starts_with("Union, "));
        if i == 0 {
            picture(&mut app, "boolean-working");
        }
        stop(&mut app);
        let ui = app.ui();
        assert_eq!((ui.work, ui.status.message.as_str()), (None, "Cancelled Union"), "{i}");
        assert!(app.find("status.work").is_none());
        assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (2, steps));
    }
    app.0.shell_mut().engine_mut().hold_work(false);
    // One that nobody waited for is there at a later request.
    begin(&mut app);
    app.0.shell_mut().engine_mut().finish(None);
    assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (1, steps + 1));
}

#[test]
fn an_option_box_does_not_wait_for_its_preview() {
    let mut app = dense();
    let hold = |app: &mut App, on: bool| app.0.shell_mut().engine_mut().hold_work(on);
    let of = |name: &str| format!("options.mesh.boolean_union.{name}");
    let open = |app: &mut App| {
        app.ok("command.run", json!({"command": "window.options", "params": {"command": "mesh.boolean_union"}, "wait": false}));
    };
    hold(&mut app, true);
    open(&mut app);
    assert_eq!(app.widget(&of("working")).label, "Working...");
    picture(&mut app, "boolean-option-box-working");
    // Escape first stops the preview, then closes the box.
    app.key("Escape", &[]);
    assert_eq!(app.widget(&of("working")).label, "The preview was cancelled; a change starts it again");
    app.key("Escape", &[]);
    assert!(app.ui().windows.is_empty() && app.scene().nodes.len() == 2);
    // The values can be changed meanwhile, and the last ones count.
    open(&mut app);
    app.click(&of("field.keep"));
    assert!(app.ui().work.is_some());
    hold(&mut app, false);
    app.ok("ui.step", json!({}));
    let steps = app.history().undo.len();
    app.click(&of("create"));
    app.0.shell_mut().engine_mut().finish(None);
    assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (2, steps + 1), "it was kept");
    assert!(app.ui().windows.is_empty());
    app.key("Z", &["ctrl"]);
    // Everything waits for the preview when the client asks for it.
    app.clicks(&["menu.mesh", "menu.boolean", "option.mesh.boolean_union"]);
    assert!(app.ui().work.is_none() && app.find(&of("working")).is_none());
}

#[test]
fn a_second_click_on_a_button_stops_what_the_first_began() {
    let mut app = dense();
    let steps = app.history().undo.len();
    let tabs: Vec<mesh_control::WidgetDto> = app.get("ui.widgets", json!({"prefix": "shelf.tab."}));
    app.click(&tabs.into_iter().find(|t| t.label == "Precision").unwrap().id);
    let all: Vec<mesh_control::WidgetDto> = app.get("ui.widgets", json!({"prefix": "shelf."}));
    let union = all.into_iter().find(|w| w.label == "Union").unwrap().id;
    app.pointer(json!({"action": "double_click", "at": {"widget": union}}));
    // It opens the options in its place.
    assert_eq!((app.history().undo.len(), app.ui().work), (steps, None));
    assert_eq!(app.ui().windows, ["options.mesh.boolean_union"]);
    app.click("options.mesh.boolean_union.close");
    assert_eq!(app.scene().nodes.len(), 2);
    app.click(&union);
    assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (1, steps + 1));
}

/// The answer to a request belongs to the finished result, also when this fails after the command itself has ended.
#[test]
fn live_booleans_over_the_protocol() {
    let mut app = dense();
    let names: Vec<String> = app.scene().nodes.iter().map(|n| n.name.clone()).collect();
    let both = json!({"nodes": names});
    let live = json!({"command": "mesh.boolean_difference", "params": {"live": true}, "targets": both});
    app.ok("command.run", live);
    let nodes = app.scene().nodes;
    let of = nodes[0].boolean.clone().unwrap();
    assert_eq!((of.state.as_str(), of.cutters.len(), of.cutters[0].kind.as_str()), ("current", 1, "difference"));
    assert_eq!((&of.cutters[0].node, &nodes[1].cuts), (&nodes[1].id, &vec![nodes[0].id.clone()]));
    assert!(nodes[1].boolean.is_none() && nodes[0].cuts.is_empty());
    let before = volume(&app.mesh(&names[0]));

    let mut run = |command: &str, params: Value, wait: bool| {
        app.ok("command.run", json!({"command": command, "params": params, "targets": {"nodes": [names[1]]}, "wait": wait}))
    };
    let kind = run("mesh.boolean_kind", json!({"kind": "intersection"}), true);
    assert!(kind.get("notes").is_none(), "{kind}");
    let far = run("transform.set", json!({"translate": [5, 0, 0]}), true);
    let said = far["notes"][0]["message"].as_str().unwrap();
    assert!(said.starts_with(&format!("'{}' shows its last result: Nothing would be left", names[0])), "{far}");
    let ui = app.ui();
    assert!(ui.status.message.contains("shows its last result") && ui.status.level == "warning", "{:?}", ui.status);
    let of = app.scene().nodes[0].boolean.clone().unwrap();
    assert!(of.state == "failed" && of.reason.unwrap().starts_with("Nothing would be left"));

    // Without waiting it is `working`, and says what it is.
    app.0.shell_mut().engine_mut().hold_work(true);
    let near =
        json!({"command": "transform.set", "params": {"translate": [0, 0, 0]}, "targets": {"nodes": [names[1]]}, "wait": false});
    app.ok("command.run", near);
    assert_eq!(app.scene().nodes[0].boolean.clone().unwrap().state, "working");
    assert_eq!(app.ui().work.unwrap().label, format!("Boolean of {}", names[0]));
    app.0.shell_mut().engine_mut().hold_work(false);
    app.run("edit.undo", json!({}));
    app.run("edit.undo", json!({}));
    app.run("edit.undo", json!({}));
    assert_eq!(app.scene().nodes[0].boolean.clone().unwrap().state, "current");
    assert!((volume(&app.mesh(&names[0])) - before).abs() < 1e-6);
}
