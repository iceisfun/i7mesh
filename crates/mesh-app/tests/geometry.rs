//! The modeling operations through the real interface: menus, keys and clicks in the panes, on the
//! meshes they are meant for. What each operation does exactly is tested in `mesh-ops`.
//!
//! `I7MESH_PICTURES=<directory>` writes a picture after every step.

mod common;
use common::App;
use serde_json::{Value, json};

fn picture(app: &mut App, name: &str) {
    if let Ok(dir) = std::env::var("I7MESH_PICTURES") {
        app.run("view.frame_all", json!({"all_panes": true}));
        app.ok("screenshot", json!({"widget": "pane.persp", "path": format!("{dir}/{name}.png")}));
    }
}

/// Clicks edge `[a, b]` of a mesh, given by positions, in the perspective pane.
fn click_edge(app: &mut App, node: &str, ends: [[f64; 3]; 2], modifiers: Value) {
    let mesh = app.mesh(node);
    let near = |p: [f64; 3], q: [f64; 3]| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-9);
    let id = |p: [f64; 3]| mesh.vertices.iter().find(|v| near(v.position, p)).unwrap_or_else(|| panic!("no vertex at {p:?}")).id;
    let mut pair = ends.map(id);
    pair.sort();
    let edge = mesh.edges.iter().find(|e| e.vertices == pair).unwrap().id;
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": node, "edge": edge}, "modifiers": modifiers}));
}

fn faces(app: &mut App, node: &str) -> usize {
    app.mesh(node).faces.len()
}

#[test]
fn creation_inputs_stay_editable_until_the_mesh_is_edited() {
    let mut app = App::new();
    app.clicks(&["menu.create", "item.create.cylinder"]);
    assert_eq!(faces(&mut app, "Cylinder1"), 22);
    app.run("shape.set_param", json!({"param": "segments", "value": 32}));
    assert_eq!(faces(&mut app, "Cylinder1"), 34);
    let refused = app.call("command.run", json!({"command": "shape.set_param", "params": {"param": "segments", "value": 2}}));
    assert!(refused.is_err());
    assert_eq!(faces(&mut app, "Cylinder1"), 34);
}

#[test]
fn a_rim_is_picked_as_a_loop_and_beveled() {
    let mut app = App::new();
    app.clicks(&["menu.create", "item.create.cylinder"]);
    app.key("F10", &[]);
    let mesh = app.mesh("Cylinder1");
    let top: Vec<_> = mesh.vertices.iter().filter(|v| v.position[1] > 0.0099).collect();
    let rim = mesh.edges.iter().find(|e| e.vertices.iter().all(|v| top.iter().any(|t| t.id == *v))).unwrap().id;
    app.pointer(json!({"action": "click", "at": {"pane": "top", "node": "Cylinder1", "edge": rim}}));
    assert_eq!(app.selection().components.iter().map(|c| c.id).collect::<Vec<_>>(), [rim]);
    app.run("select.edge_loop", json!({}));
    assert_eq!((app.selection().mode.as_str(), app.selection().components.len()), ("edge", 20));
    app.run("edit_mesh.bevel", json!({"width": "2 mm", "segments": 3}));
    assert_eq!(faces(&mut app, "Cylinder1"), 22 + 60);
    assert!(app.mesh("Cylinder1").closed);
    picture(&mut app, "bevel-rim");

    let before = app.content();
    let edge = app.mesh("Cylinder1").edges[0].id;
    let targets = json!({"nodes": ["Cylinder1"], "edges": [edge]});
    let e = app.call("command.run", json!({"command": "edit_mesh.bevel", "params": {"width": "50 mm"}, "targets": targets}));
    assert!(e.unwrap_err().message.contains("largest valid width"));
    assert_eq!(app.content(), before, "a refusal changes nothing");
}

#[test]
fn box_modeling_from_a_block() {
    const H: f64 = 0.01;
    let mut app = App::new();
    app.clicks(&["menu.create", "item.create.box"]);
    let start = app.content();
    // A loop across the box, then the upper front face pulled out twice with G.
    app.key("F10", &[]);
    click_edge(&mut app, "Box1", [[H, -H, H], [H, H, H]], json!([]));
    assert_eq!(app.selection().components.len(), 1);
    app.run("edit_mesh.insert_loop", json!({"ratio": 0.5}));
    assert_eq!((app.selection().components.len(), faces(&mut app, "Box1")), (4, 10));
    picture(&mut app, "insert-loop");

    app.key("F11", &[]);
    let front = app.mesh("Box1").faces.into_iter().find(|f| f.normal[2] > 0.9 && f.center[1] > 0.001).unwrap().id;
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Box1", "face": front}}));
    app.key("E", &["ctrl"]);
    app.key("G", &[]);
    assert_eq!(app.selection().components.iter().map(|c| c.id).collect::<Vec<_>>(), [front], "the cap stays selected");
    let mesh = app.mesh("Box1");
    assert!((mesh.faces.iter().find(|f| f.id == front).unwrap().center[2] - 0.02).abs() < 1e-9, "5 mm twice");
    assert_eq!((mesh.faces.len(), mesh.closed), (18, true));
    app.run("edit_mesh.inset", json!({"amount": "2 mm"}));
    app.run("edit_mesh.extrude", json!({"distance": "-4 mm"}));
    assert!(app.mesh("Box1").closed);
    picture(&mut app, "box-modeling");
    for _ in 0..5 {
        app.key("Z", &["ctrl"]);
    }
    assert_eq!(app.content(), start, "five edits, five undos");
}

#[test]
fn a_half_becomes_a_smooth_whole() {
    let mut app = App::new();
    app.run("create.box", json!({"sub_width": 2}));
    let right: Vec<u64> = app.mesh("Box1").faces.iter().filter(|f| f.center[0] > 0.001).map(|f| f.id).collect();
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": right}}));
    app.key("Delete", &[]);
    assert!(!app.mesh("Box1").closed);
    let side = app.face_towards("Box1", [-1.0, 0.0, 0.0]).id;
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [side]}}));
    app.run("edit_mesh.extrude", json!({"distance": "10 mm", "offset": "3 mm"}));
    app.key("F8", &[]);
    app.run("mesh.mirror", json!({"axis": "x"}));
    let mesh = app.mesh("Box1");
    assert!(mesh.closed && mesh.faces.len() == 18);
    picture(&mut app, "mirror");
    app.run("mesh.smooth", json!({"levels": 2}));
    assert_eq!((faces(&mut app, "Box1"), app.mesh("Box1").closed), (18 * 16, true));
    picture(&mut app, "smooth");
}

#[test]
fn a_rounded_box() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.key("F10", &[]);
    app.run("select.all", json!({}));
    app.run("edit_mesh.bevel", json!({"width": "3 mm", "segments": 4}));
    assert!(app.mesh("Box1").closed);
    picture(&mut app, "rounded-box");
}
