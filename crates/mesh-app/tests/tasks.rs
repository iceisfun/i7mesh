//! Whole pieces of work as a person would do them, from the empty scene to the file, with nothing
//! but the pointer and the keyboard. The protocol is only asked what came of it.

mod common;
use common::{App, difference};
use serde_json::json;

const MM: f64 = 0.001;

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} instead of {b}");
}

/// Opens an option box from a menu, fills it in and presses its first button.
#[track_caller]
fn with_options(app: &mut App, menu: &str, command: &str, fields: &[(&str, &str)]) {
    app.clicks(&[&format!("menu.{menu}"), &format!("option.{command}")]);
    for (name, value) in fields {
        app.enter(&format!("options.{command}.field.{name}"), value);
    }
    app.click(&format!("options.{command}.create"));
    let ui = app.ui();
    assert!(ui.windows.is_empty() && ui.status.level == "info", "{command}: {:?} {:?}", ui.windows, ui.status);
}

/// Types a path into the open file dialog.
#[track_caller]
fn choose_file(app: &mut App, path: &std::path::Path) {
    assert_eq!(app.ui().windows, ["dialog.file"]);
    app.click("dialog.file.name");
    app.key("A", &["ctrl"]);
    app.ok("ui.text", json!({"text": path}));
    app.click("dialog.file.ok");
    assert!(app.ui().windows.is_empty(), "{:?}", app.find("dialog.file.error"));
}

#[test]
fn a_mounting_plate_from_the_empty_scene_to_the_printer() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new();

    // A plate with exact sizes.
    with_options(&mut app, "create", "create.box", &[("width", "60 mm"), ("height", "6 mm"), ("depth", "40 mm")]);
    near(app.mesh("Box1").volume, 60.0 * 6.0 * 40.0 * MM.powi(3));
    app.enter("channel.name", "Plate");

    // A raised boss: inset the top face and pull the middle up.
    app.key("F11", &[]);
    let top = app.face_towards("Plate", [0.0, 1.0, 0.0]);
    app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Plate", "face": top.id}}));
    assert_eq!(app.selection().components.iter().map(|c| c.id).collect::<Vec<_>>(), [top.id]);
    with_options(&mut app, "edit_mesh", "edit_mesh.inset", &[("amount", "10 mm")]);
    with_options(&mut app, "edit_mesh", "edit_mesh.extrude", &[("distance", "12 mm")]);
    let m = app.mesh("Plate");
    assert!(m.closed && m.shells == 1);
    near(m.volume, (60.0 * 6.0 * 40.0 + 40.0 * 20.0 * 12.0) * MM.powi(3));
    assert_eq!(app.selection().components.len(), 1, "the raised cap stays selected for the next step");

    // Round its rim.
    app.key("F10", &[]);
    let cap = app.face_towards("Plate", [0.0, 1.0, 0.0]);
    let on_cap = |e: &&mesh_control::MeshEdgeDto| e.vertices.iter().all(|v| cap.vertices.contains(v));
    let rim: Vec<u64> = app.mesh("Plate").edges.iter().filter(on_cap).map(|e| e.id).collect();
    assert_eq!(rim.len(), 4);
    for (i, e) in rim.iter().enumerate() {
        let modifiers: &[&str] = if i == 0 { &[] } else { &["shift"] };
        app.pointer(json!({"action": "click", "at": {"pane": "top", "node": "Plate", "edge": e}, "modifiers": modifiers}));
    }
    assert_eq!(app.selection().components.len(), 4);
    let before = app.mesh("Plate");
    with_options(&mut app, "edit_mesh", "edit_mesh.bevel", &[("width", "2 mm"), ("segments", "3")]);
    let m = app.mesh("Plate");
    assert!(m.closed && m.volume < before.volume && m.faces.len() >= before.faces.len() + 12);

    // Move it with the manipulator, along one axis only.
    app.key("F8", &[]);
    app.key("W", &[]);
    let handle = "pane.front.gizmo.axis_x";
    app.drag(json!({"widget": handle}), json!({"widget": handle, "offset": [60, 25]}), &[]);
    let t = app.node("Plate").translate;
    assert!(t[0] > 5.0 * MM && t[1] == 0.0 && t[2] == 0.0, "{t:?}");
    app.enter("channel.tx", "0");

    // Four in a row, in a group.
    app.key("D", &["ctrl"]);
    app.enter("channel.tx", "80 mm");
    app.key("D", &["shift"]);
    app.key("D", &["shift"]);
    let x: Vec<f64> = app.scene().nodes.iter().map(|n| (n.translate[0] / MM).round()).collect();
    assert_eq!(x, [0.0, 80.0, 160.0, 240.0]);
    app.key("A", &["shift"]);
    app.clicks(&["menu.select", "item.select.all"]);
    app.key("G", &["ctrl"]);
    assert_eq!(app.scene().nodes.iter().filter(|n| n.kind == "group").count(), 1);

    // Save under a name, start over, open again.
    let made = app.content();
    let scene = dir.path().join("plates.i7mesh");
    app.key("S", &["ctrl"]);
    choose_file(&mut app, &scene);
    assert!(!app.scene().dirty && scene.exists());
    app.key("N", &["ctrl"]);
    assert!(app.scene().nodes.is_empty());
    app.key("O", &["ctrl"]);
    choose_file(&mut app, &scene);
    assert_eq!(app.content(), made);

    // And out for printing.
    let stl = dir.path().join("plates.stl");
    app.clicks(&["menu.file", "menu.export", "item.file.export_stl"]);
    choose_file(&mut app, &stl);
    let bytes = std::fs::read(&stl).unwrap();
    let triangles = u32::from_le_bytes(bytes[80..84].try_into().unwrap());
    assert_eq!(bytes.len(), 84 + 50 * triangles as usize);
    assert!(triangles > 4 * 40, "{triangles}");
}

#[test]
fn every_primitive_is_created_from_the_menu_and_seen() {
    let mut app = App::new();
    let empty = app.screenshot(json!({"widget": "pane.persp"}));
    let (rect, open) = (app.pane("persp").rect, ["plane", "disc"]);
    for kind in ["box", "plane", "sphere", "icosphere", "cylinder", "cone", "torus", "pipe", "disc"] {
        app.clicks(&["menu.create", &format!("item.create.{kind}")]);
        let node = app.scene().nodes.pop().unwrap();
        let mesh = app.mesh(&node.name);
        assert_eq!(mesh.closed, !open.contains(&kind), "{kind}");
        assert!(mesh.closed == (mesh.volume > 0.0) && mesh.area > 0.0, "{kind}: {} {}", mesh.volume, mesh.area);
        let round = if ["torus", "pipe"].contains(&kind) { 0 } else { 2 };
        assert!(open.contains(&kind) || mesh.euler == round, "{kind}: Euler characteristic {}", mesh.euler);
        assert_eq!(app.pane("persp").rect, rect, "{kind}: the panes keep their size");
        let picture = app.screenshot(json!({"widget": "pane.persp"}));
        assert!(difference(&empty, &picture) > 200, "{kind} is not visible");
        app.key("Delete", &[]);
        assert!(app.scene().nodes.is_empty());
    }
}

#[test]
fn components_are_edited_step_by_step_and_all_of_it_undone() {
    let mut app = App::new();
    app.clicks(&["menu.create", "item.create.box"]);
    let start = app.content();
    let pick = |app: &mut App, kind: &str, id: u64| {
        app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Box1", kind: id}}));
        assert_eq!(app.selection().components.iter().map(|c| c.id).collect::<Vec<_>>(), [id]);
    };
    let top = [0.0, 1.0, 0.0];

    // Pull a vertex.
    app.key("F9", &[]);
    let corner = app.face_towards("Box1", top).vertices[0];
    pick(&mut app, "vertex", corner);
    app.key("W", &[]);
    let handle = "pane.front.gizmo.axis_y";
    app.drag(json!({"widget": handle}), json!({"widget": handle, "offset": [10, -40]}), &[]);
    let at = |m: &mesh_control::MeshDto, id| m.vertices.iter().find(|v| v.id == id).unwrap().position;
    let (now, then) = (app.mesh("Box1"), &start.1[0]);
    assert!(at(&now, corner)[1] > at(then, corner)[1] + MM);
    assert!(now.vertices.iter().filter(|v| v.position != at(then, v.id)).count() == 1, "only this vertex moved");
    app.key("Z", &["ctrl"]);
    assert_eq!(app.content(), start);

    // A loop around the box, then a hole in it, closed again.
    app.key("Q", &[]);
    app.key("F10", &[]);
    let upright = now.edges.iter().find(|e| {
        let [a, b] = e.vertices.map(|v| at(then, v));
        a[1] != b[1] && a[0] > 0.0 && a[2] > 0.0
    });
    pick(&mut app, "edge", upright.unwrap().id);
    app.clicks(&["menu.edit_mesh", "item.edit_mesh.insert_loop"]);
    assert_eq!(app.mesh("Box1").faces.len(), 10);
    app.key("F11", &[]);
    let lid = app.face_towards("Box1", top).id;
    pick(&mut app, "face", lid);
    app.key("Delete", &[]);
    let m = app.mesh("Box1");
    assert_eq!((m.closed, m.border_edges, m.faces.len()), (false, 4, 9));
    app.key("F8", &[]);
    app.clicks(&["menu.mesh", "item.mesh.fill_holes"]);
    assert!(app.mesh("Box1").closed);

    // Smooth it for real, not just as a preview.
    app.clicks(&["menu.mesh", "item.mesh.smooth"]);
    let m = app.mesh("Box1");
    assert!(m.closed && m.faces.len() == 40 && m.volume < then.volume, "{} faces", m.faces.len());

    while app.widget("status.message").value.is_null() || !app.history().undo.is_empty() {
        let left = app.history().undo.len();
        app.key("Z", &["ctrl"]);
        assert_eq!(app.history().undo.len(), left - 1);
        if left == 2 {
            assert_eq!(app.content(), start);
        }
    }
    assert!(app.scene().nodes.is_empty());
}
