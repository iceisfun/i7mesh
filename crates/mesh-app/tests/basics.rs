//! Every basic task of a modeler once, the way a person does it: menus, keys, clicks and drags. The
//! protocol only says where things are and what came of it; no test here runs a command by name.
//!
//! `tasks.rs` joins such steps to longer work, `sweep.rs` runs what no task here needs.

mod common;
use common::{App, difference};
use mesh_control::{MeshDto, MeshEdgeDto, PaneDto, WidgetDto};
use serde_json::{Value, json};
use std::path::Path;

const MM: f64 = 0.001;

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} instead of {b}");
}
#[track_caller]
fn all_near(a: [f64; 3], b: [f64; 3]) {
    assert!((0..3).all(|i| (a[i] - b[i]).abs() < 1e-9), "{a:?} instead of {b:?}");
}

/// Opens a menu, and submenus after it, and clicks an item. The item must have worked.
#[track_caller]
fn menu(app: &mut App, path: &[&str]) {
    let (item, menus) = path.split_last().unwrap();
    for m in menus {
        app.click(&format!("menu.{m}"));
    }
    app.click(&if item.starts_with("option.") { (*item).to_owned() } else { format!("item.{item}") });
    fine(app);
}

/// A key, for the pane with the pointer. It must have worked.
#[track_caller]
fn key(app: &mut App, key: &str, modifiers: &[&str]) {
    app.key(key, modifiers);
    fine(app);
}

/// The last thing did not end in a warning or an error.
#[track_caller]
fn fine(app: &mut App) {
    let status = app.ui().status;
    assert_eq!(status.level, "info", "{}", status.message);
}

#[track_caller]
fn click(app: &mut App, at: Value, modifiers: &[&str]) {
    app.pointer(json!({"action": "click", "at": at, "modifiers": modifiers}));
}

/// An empty scene with one box of 20 mm, made from the menu.
fn one_box() -> App {
    let mut app = App::new();
    menu(&mut app, &["create", "create.box"]);
    app
}

/// Three boxes in a row, 40 mm apart, made and placed by hand.
fn row() -> App {
    let mut app = one_box();
    for x in ["40 mm", "80 mm"] {
        menu(&mut app, &["create", "create.box"]);
        app.enter("channel.tx", x);
    }
    app
}

fn names(app: &mut App) -> Vec<String> {
    app.scene().nodes.iter().map(|n| n.name.clone()).collect()
}
fn paths(app: &mut App) -> Vec<String> {
    app.scene().nodes.iter().map(|n| n.path.clone()).collect()
}

fn undo_everything(app: &mut App) {
    while !app.history().undo.is_empty() {
        let left = app.history().undo.len();
        key(app, "Z", &["ctrl"]);
        assert_eq!(app.history().undo.len(), left - 1);
    }
}

/// The edit just made is one undo step that restores everything, and redo makes it again.
#[track_caller]
fn one_step(app: &mut App, before: &(Vec<mesh_control::NodeDto>, Vec<MeshDto>)) {
    let after = app.content();
    assert!(after != *before, "nothing changed");
    key(app, "Z", &["ctrl"]);
    assert!(app.content() == *before, "undo leaves something behind");
    key(app, "Z", &["ctrl", "shift"]);
    assert!(app.content() == after, "redo gives something else");
}

/// Types a path into the open file dialog.
#[track_caller]
fn choose_file(app: &mut App, path: &Path) {
    assert_eq!(app.ui().windows, ["dialog.file"]);
    app.click("dialog.file.name");
    app.key("A", &["ctrl"]);
    app.ok("ui.text", json!({"text": path}));
    app.click("dialog.file.ok");
    assert!(app.ui().windows.is_empty(), "{:?}", app.find("dialog.file.error"));
    fine(app);
}

#[test]
fn new_scene() {
    let mut app = one_box();
    menu(&mut app, &["file", "file.new"]);
    assert_eq!(app.ui().windows, ["dialog.unsaved"], "unsaved work is not dropped without asking");
    app.click("dialog.unsaved.cancel");
    assert_eq!(names(&mut app), ["Box1"]);
    menu(&mut app, &["file", "file.new"]);
    app.click("dialog.unsaved.discard");
    let scene = app.scene();
    assert!(scene.nodes.is_empty() && !scene.dirty && scene.file.is_none());
    assert!(app.history().undo.is_empty() && app.ui().windows.is_empty());
    menu(&mut app, &["file", "file.new"]);
    assert!(app.ui().windows.is_empty(), "nothing to ask about in an empty scene");
}

/// Kind, one size to type, and the size of the bounding box that must come of it, in mm.
const PRIMITIVES: [(&str, &str, &str, [f64; 3]); 9] = [
    ("box", "width", "50 mm", [50.0, 20.0, 20.0]),
    ("plane", "width", "5 cm", [50.0, 0.0, 40.0]),
    ("sphere", "radius", "0.025 m", [50.0, 50.0, 50.0]),
    ("icosphere", "radius", "1 in", [0.0; 3]),
    ("cylinder", "height", "50 mm", [20.0, 50.0, 20.0]),
    ("cone", "height", "50 mm", [20.0, 50.0, 20.0]),
    ("torus", "radius", "30 mm", [0.0; 3]),
    ("pipe", "height", "50 mm", [20.0, 50.0, 20.0]),
    ("disc", "radius", "25 mm", [50.0, 0.0, 50.0]),
];

#[test]
fn create_each_primitive_from_the_menu_and_the_option_box() {
    let mut app = App::new();
    for (kind, field, value, size) in PRIMITIVES {
        let command = format!("create.{kind}");
        menu(&mut app, &["create", &command]);
        let plain = app.scene().nodes.pop().unwrap();
        assert!(plain.name.to_lowercase().starts_with(kind) && app.history().undo.len() == 1, "{}", plain.name);

        menu(&mut app, &["create", &format!("option.{command}")]);
        app.enter(&format!("options.{command}.field.{field}"), value);
        assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (2, 1), "{kind}: only a preview so far");
        app.click(&format!("options.{command}.create"));
        fine(&mut app);
        assert!(app.ui().windows.is_empty() && app.history().undo.len() == 2, "{kind}");
        let made = app.scene().nodes.pop().unwrap();
        let [low, high] = made.bounds.unwrap();
        for i in 0..3 {
            let got = (high[i] - low[i]) / MM;
            assert!(size == [0.0; 3] || (got - size[i]).abs() < 1e-6, "{kind}: {got} instead of {} along {i}", size[i]);
        }
        let (small, large) = (app.mesh(&plain.id), app.mesh(&made.id));
        assert!(large.area > small.area && large.closed == !["plane", "disc"].contains(&kind), "{kind}");
        undo_everything(&mut app);
        assert!(app.scene().nodes.is_empty());
    }
}

#[test]
fn option_boxes_leave_the_active_pane_in_view() {
    for active in ["persp", "top", "side", "front"] {
        let mut app = App::new();
        click(&mut app, json!({"widget": format!("pane.{active}")}), &[]);
        for kind in ["box", "cylinder"] {
            menu(&mut app, &["create", &format!("option.create.{kind}")]);
        }
        let pane = app.pane(active).rect.unwrap();
        for kind in ["box", "cylinder"] {
            let r = app.widget(&format!("options.create.{kind}")).rect;
            let covers = |at: f32, size: f32, middle: f32| at < middle && middle < at + size;
            let (x, y) = (pane.x + pane.width / 2.0, pane.y + pane.height / 2.0);
            assert!(!(covers(r.x, r.width, x) && covers(r.y, r.height, y)), "{kind} hides its preview in {active}: {r:?}");
        }
    }
}

#[test]
fn select_objects_and_components_by_clicking() {
    let mut app = row();
    // Each pane looks from another side; what is clicked has to face it.
    for (pane, towards) in [("persp", [0.3, 1.0, 0.3]), ("top", [0.0, 1.0, 0.0]), ("front", [0.0, 0.0, 1.0])] {
        key(&mut app, "F8", &[]);
        app.click("status.mode.object");
        click(&mut app, json!({"pane": pane, "node": "Box2"}), &[]);
        assert_eq!((app.selection().names, app.ui().active_pane), (vec!["Box2".to_owned()], pane.to_owned()));
        click(&mut app, json!({"pane": pane, "node": "Box3"}), &["shift"]);
        assert_eq!(app.selection().names, ["Box2", "Box3"]);
        click(&mut app, json!({"pane": pane, "node": "Box3"}), &["ctrl"]);
        assert_eq!(app.selection().names, ["Box2"]);

        let face = app.face_towards("Box2", towards);
        let edge = app.mesh("Box2").edges.into_iter().find(|e| e.vertices.iter().all(|v| face.vertices.contains(v)));
        for (press, kind, id) in [("F9", "vertex", face.vertices[0]), ("F10", "edge", edge.unwrap().id), ("F11", "face", face.id)]
        {
            key(&mut app, press, &[]);
            click(&mut app, json!({"pane": pane, "node": "Box2", kind: id}), &[]);
            let s = app.selection();
            assert_eq!((s.mode.as_str(), s.names.as_slice()), (kind, ["Box2".to_owned()].as_slice()), "{pane}");
            let got: Vec<_> = s.components.iter().map(|c| (c.kind.as_str(), c.id)).collect();
            assert_eq!(got, [(kind, id)], "{pane}");
            assert_eq!(app.widget("status.selection").value, Value::Null);
            assert_eq!(app.widget("status.selection").label, format!("1 {kind}"));
        }
        key(&mut app, "F8", &[]);
    }
    assert_eq!(app.history().undo.len(), 5, "selecting is not an edit");
}

fn sorted_ids(app: &mut App) -> Vec<u64> {
    let mut ids: Vec<u64> = app.selection().components.iter().map(|c| c.id).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn double_clicks_select_what_is_connected() {
    let mut app = App::new();
    menu(&mut app, &["create", "create.cylinder"]);
    let mesh = app.mesh("Cylinder1");
    let at = |v: &u64| mesh.vertices.iter().find(|p| p.id == *v).unwrap().position;
    // Edges that face the camera: on the upper rim, and standing upright. More about loops: `loops.rs`.
    let sum = |e: &MeshEdgeDto, i: usize| at(&e.vertices[0])[i] + at(&e.vertices[1])[i];
    let mut edges: Vec<_> = mesh.edges.iter().collect();
    edges.sort_by(|a, b| (sum(b, 2) + sum(b, 0)).total_cmp(&(sum(a, 2) + sum(a, 0))));
    let rim = edges.iter().find(|e| sum(e, 1) > 19.0 * MM).unwrap().id;
    let upright: Vec<u64> = edges.iter().filter(|e| sum(e, 1).abs() < 0.1 * MM).map(|e| e.id).collect();
    assert_eq!(upright.len(), 20);
    let place = |kind: &str, id: u64| json!({"pane": "persp", "node": "Cylinder1", kind: id});
    let double = |app: &mut App, at: Value, modifiers: &[&str]| {
        app.pointer(json!({"action": "double_click", "at": at, "modifiers": modifiers}));
        fine(app);
        sorted_ids(app)
    };

    key(&mut app, "F10", &[]);
    // Two edges across a quad: the ring.
    click(&mut app, place("edge", upright[0]), &[]);
    let mut ring = upright.clone();
    ring.sort_unstable();
    assert_eq!(double(&mut app, place("edge", upright[1]), &["shift"]), ring);
    // A new loop around the wall, and nothing but a double click to find it again.
    menu(&mut app, &["edit_mesh", "edit_mesh.insert_loop"]);
    let new = sorted_ids(&mut app);
    click(&mut app, place("edge", rim), &[]);
    let cut = app.mesh("Cylinder1");
    let place_of = |v: &u64| cut.vertices.iter().find(|p| p.id == *v).unwrap().position;
    let front = |e: &&MeshEdgeDto| e.vertices.iter().map(place_of).map(|p| p[0] + p[2]).sum::<f64>();
    let waist = cut.edges.iter().filter(|e| new.contains(&e.id)).max_by(|a, b| front(a).total_cmp(&front(b))).unwrap().id;
    assert_eq!(double(&mut app, place("edge", waist), &[]), new);
    // Shift adds and takes away whole loops.
    assert!(double(&mut app, place("edge", waist), &["shift"]).is_empty());
    assert_eq!(double(&mut app, place("edge", waist), &["shift"]), new);
    assert!(double(&mut app, place("edge", waist), &["ctrl"]).is_empty());

    key(&mut app, "F11", &[]);
    let top = app.face_towards("Cylinder1", [0.0, 1.0, 0.0]);
    assert_eq!(double(&mut app, place("face", top.id), &[]).len(), cut.faces.len(), "the shell");
    key(&mut app, "F9", &[]);
    assert_eq!(double(&mut app, place("vertex", top.vertices[0]), &[]).len(), cut.vertices.len());
}

#[test]
fn move_rotate_and_scale_by_manipulator() {
    // What a handle changes, and what it must leave alone.
    for pane in ["persp", "front"] {
        let mut app = one_box();
        click(&mut app, json!({"pane": pane, "node": "Box1"}), &[]);
        let start = app.content();
        for (tool, handle) in [("W", "axis_x"), ("E", "axis_z"), ("R", "axis_y")] {
            key(&mut app, tool, &[]);
            let handle = format!("pane.{pane}.gizmo.{handle}");
            // Halfway through, the status line tells the change so far and nothing is final.
            app.pointer(json!({"action": "press", "at": {"widget": handle}}));
            let mut place = |at: Value| {
                let p = app.ok("ui.locate", json!({"at": at}));
                (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
            };
            let (grip, centre) = (place(json!({"widget": handle})), place(json!({"pane": pane, "node": "Box1"})));
            // Arrows are pulled outward, rings along their circle.
            let out = (grip.0 - centre.0, grip.1 - centre.1);
            let way = if tool == "E" { (-out.1, out.0) } else { out };
            let far = 45.0 / way.0.hypot(way.1);
            let to = json!({"x": grip.0 + way.0 * far, "y": grip.1 + way.1 * far});
            app.pointer(json!({"action": "move", "at": to}));
            let word = ["Move X ", "Rotate Z ", "Scale Y "].into_iter().find(|w| app.ui().status.message.starts_with(w));
            assert!(word.is_some(), "{pane} {tool}: {}", app.ui().status.message);
            assert_eq!(app.history().undo.len(), 1);
            app.pointer(json!({"action": "release", "at": to}));
            fine(&mut app);
            let n = app.node("Box1");
            assert_eq!(app.history().undo.len(), 2, "{pane} {tool}: one step");
            let (t, r, s) = (n.translate, n.rotate, n.scale);
            match tool {
                "W" => assert!(t[0] > 5.0 * MM && t[1] == 0.0 && t[2] == 0.0 && r == [0.0; 3] && s == [1.0; 3], "{n:?}"),
                "E" => assert!(r[2].abs() > 5.0 && r[0] == 0.0 && r[1] == 0.0 && t == [0.0; 3], "{n:?}"),
                _ => assert!(s[1] > 1.1 && s[0] == 1.0 && s[2] == 1.0 && t == [0.0; 3], "{n:?}"),
            }
            one_step(&mut app, &start);
            key(&mut app, "Z", &["ctrl"]);
        }
    }
}

#[test]
fn move_rotate_and_scale_by_channel_box() {
    let mut app = one_box();
    for (channel, text) in [
        ("tx", "1 in"),
        ("ty", "+=5 mm"),
        ("tz", "-0.01 m"),
        ("rx", "30"),
        ("ry", "-45"),
        ("rz", "90"),
        ("sx", "2"),
        ("sy", "0.5"),
        ("sz", "*=3"),
    ] {
        let before = app.content();
        app.enter(&format!("channel.{channel}"), text);
        fine(&mut app);
        one_step(&mut app, &before);
    }
    let n = app.node("Box1");
    all_near(n.translate, [25.4 * MM, 5.0 * MM, -10.0 * MM]);
    all_near(n.rotate, [30.0, -45.0, 90.0]);
    all_near(n.scale, [2.0, 0.5, 3.0]);

    let undo = app.history().undo.len();
    app.enter("channel.tx", "far");
    assert_eq!((app.ui().status.level.as_str(), app.history().undo.len()), ("error", undo), "nonsense is refused");
    all_near(app.node("Box1").translate, n.translate);
}

/// Picks the top face of Box1 and returns its id.
fn pick_top(app: &mut App) -> u64 {
    key(app, "F11", &[]);
    let top = app.face_towards("Box1", [0.0, 1.0, 0.0]).id;
    click(app, json!({"pane": "persp", "node": "Box1", "face": top}), &[]);
    assert_eq!(app.selection().components.len(), 1);
    top
}

#[test]
fn extrude_by_menu_key_and_shelf() {
    let mut app = one_box();
    let top = pick_top(&mut app);
    let before = app.content();
    let volume = before.1[0].volume;

    menu(&mut app, &["edit_mesh", "option.edit_mesh.extrude"]);
    app.enter("options.edit_mesh.extrude.field.distance", "5 mm");
    app.enter("options.edit_mesh.extrude.field.divisions", "2");
    app.click("options.edit_mesh.extrude.create");
    fine(&mut app);
    let m = app.mesh("Box1");
    assert!(m.closed && m.faces.len() == 6 + 8);
    near(m.volume, volume + 20.0 * 20.0 * 5.0 * MM.powi(3));
    let s = app.selection();
    assert_eq!((s.components.len(), s.components[0].id), (1, top), "the raised face stays selected");
    one_step(&mut app, &before);

    // The settings were remembered, for the key and for the shelf.
    for (n, how) in ["key", "shelf", "repeat"].into_iter().enumerate() {
        match how {
            "key" => key(&mut app, "E", &["ctrl"]),
            "shelf" => {
                let shelf: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "shelf.0.", "label": "Extrude"}));
                app.click(&shelf[0].id);
                fine(&mut app);
            }
            _ => key(&mut app, "G", &[]),
        }
        near(app.mesh("Box1").volume, volume + 20.0 * 20.0 * 5.0 * (n + 2) as f64 * MM.powi(3));
    }
}

#[test]
fn bevel_by_menu_and_key() {
    let mut app = one_box();
    let top = app.face_towards("Box1", [0.0, 1.0, 0.0]);
    let mesh = app.mesh("Box1");
    let z = |v: &u64| mesh.vertices.iter().find(|p| p.id == *v).unwrap().position[2];
    let front = mesh.edges.iter().find(|e| e.vertices.iter().all(|v| top.vertices.contains(v) && z(v) > 0.0)).unwrap().id;
    key(&mut app, "F10", &[]);
    click(&mut app, json!({"pane": "persp", "node": "Box1", "edge": front}), &[]);
    let before = app.content();

    menu(&mut app, &["edit_mesh", "option.edit_mesh.bevel"]);
    app.enter("options.edit_mesh.bevel.field.width", "4 mm");
    app.enter("options.edit_mesh.bevel.field.segments", "1");
    assert_eq!(app.widget("status.selection").label, "1 edge", "the preview has replaced it, but it is what is worked on");
    app.click("options.edit_mesh.bevel.create");
    fine(&mut app);
    let m = app.mesh("Box1");
    assert!(m.closed && m.faces.len() == 7);
    near(m.volume, (20f64.powi(3) - 0.5 * 4.0 * 4.0 * 20.0) * MM.powi(3));
    one_step(&mut app, &before);
    key(&mut app, "Z", &["ctrl"]);
    key(&mut app, "B", &["ctrl"]);
    assert_eq!(app.mesh("Box1"), m, "the key uses the same settings");

    // A width with no room for it changes nothing and says how much there is.
    key(&mut app, "Z", &["ctrl"]);
    menu(&mut app, &["edit_mesh", "option.edit_mesh.bevel"]);
    app.enter("options.edit_mesh.bevel.field.width", "30 mm");
    let create = app.widget("options.edit_mesh.bevel.create");
    assert!(!create.enabled && create.reason.unwrap().contains("mm"));
    app.key("Escape", &[]);
    assert!(app.content() == before);
}

#[test]
fn delete_objects_and_components() {
    let mut app = row();
    let before = app.content();
    app.click("outliner.Box2");
    key(&mut app, "Delete", &[]);
    assert_eq!(names(&mut app), ["Box1", "Box3"]);
    one_step(&mut app, &before);
    key(&mut app, "Z", &["ctrl"]);

    app.click("outliner.Box1");
    for (press, kind, faces, border) in [("F11", "face", 5, 4), ("F10", "edge", 4, 6), ("F9", "vertex", 3, 6)] {
        key(&mut app, press, &[]);
        let top = app.face_towards("Box1", [0.0, 1.0, 0.0]);
        let edge = app.mesh("Box1").edges.into_iter().find(|e| e.vertices.iter().all(|v| top.vertices.contains(v)));
        let id = [("face", top.id), ("edge", edge.unwrap().id), ("vertex", top.vertices[0])].into_iter().find(|k| k.0 == kind);
        click(&mut app, json!({"pane": "persp", "node": "Box1", kind: id.unwrap().1}), &[]);
        menu(&mut app, &["edit", "edit.delete"]);
        let m = app.mesh("Box1");
        assert_eq!((m.faces.len(), m.border_edges), (faces, border), "{kind}");
        one_step(&mut app, &before);
        key(&mut app, "Z", &["ctrl"]);
    }
}

#[test]
fn duplicate_objects() {
    let mut app = one_box();
    let before = app.content();
    key(&mut app, "D", &["ctrl"]);
    assert_eq!((names(&mut app), app.selection().names), (vec!["Box1".to_owned(), "Box2".into()], vec!["Box2".to_owned()]));
    let shape = |app: &mut App, n: &str| app.node(n).shape.unwrap();
    assert_ne!(shape(&mut app, "Box1").id, shape(&mut app, "Box2").id, "a copy of its own");
    one_step(&mut app, &before);
    app.enter("channel.tx", "30 mm");
    key(&mut app, "D", &["shift"]);
    near(app.node("Box3").translate[0], 60.0 * MM);

    // An array of linked copies from the option box, which has a key of its own.
    key(&mut app, "D", &["ctrl", "shift"]);
    let field = |n: &str| format!("options.edit.duplicate_special.field.{n}");
    app.enter(&field("copies"), "3");
    app.enter(&field("translate.z"), "25 mm");
    if app.widget(&field("linked")).value == json!(false) {
        app.click(&field("linked"));
    }
    app.click("options.edit.duplicate_special.create");
    fine(&mut app);
    let z: Vec<f64> = app.scene().nodes[3..].iter().map(|n| (n.translate[2] / MM).round()).collect();
    assert_eq!(z, [25.0, 50.0, 75.0]);
    assert_eq!(shape(&mut app, "Box3").users, 4);
    undo_everything(&mut app);
    assert!(app.scene().nodes.is_empty());
}

#[test]
fn group_and_parent() {
    let mut app = row();
    let start = app.content();
    let places = |app: &mut App| -> Vec<_> {
        let all = app.scene().nodes;
        ["Box1", "Box2", "Box3"].map(|n| all.iter().find(|m| m.name == n).unwrap().bounds).to_vec()
    };
    let there = places(&mut app);
    app.click("outliner.Box1");
    click(&mut app, json!({"widget": "outliner.Box2"}), &["ctrl", "shift"]);
    key(&mut app, "G", &["ctrl"]);
    assert_eq!(paths(&mut app), ["/Group1", "/Group1/Box1", "/Group1/Box2", "/Box3"].map(|p| paths_like(p, &start)));
    assert_eq!(app.selection().names, ["Group1"]);
    assert_eq!(places(&mut app), there, "nothing moves");
    one_step(&mut app, &start);
    // Moving the group takes its children along.
    app.enter("channel.ty", "+=10 mm");
    near(app.node("Box2").bounds.unwrap()[0][1], 0.0);
    key(&mut app, "Z", &["ctrl"]);

    // The last one selected becomes the parent.
    app.click("outliner.Box3");
    click(&mut app, json!({"widget": "outliner.Group1"}), &["ctrl", "shift"]);
    key(&mut app, "P", &[]);
    let parent = app.node("Group1").id;
    assert_eq!(app.node("Box3").parent, Some(parent));
    assert_eq!(places(&mut app), there);
    app.click("outliner.Group1/Box3");
    key(&mut app, "P", &["shift"]);
    assert_eq!(app.node("Box3").parent, None);

    app.click("outliner.Group1");
    menu(&mut app, &["edit", "edit.ungroup"]);
    assert!(app.scene().nodes.iter().all(|n| n.parent.is_none() && n.kind != "group"));
    assert_eq!(places(&mut app), there);
}

/// Paths as the protocol writes them, with or without a leading slash.
fn paths_like(path: &str, sample: &(Vec<mesh_control::NodeDto>, Vec<MeshDto>)) -> String {
    if sample.0[0].path.starts_with('/') { path.to_owned() } else { path.trim_start_matches('/').to_owned() }
}

#[test]
fn rename_objects() {
    let mut app = row();
    let before = app.content();
    app.click("outliner.Box1");
    app.enter("channel.name", "Base plate");
    assert_eq!(names(&mut app), ["Base plate", "Box2", "Box3"]);
    one_step(&mut app, &before);

    app.pointer(json!({"action": "double_click", "at": {"widget": "outliner.Box2"}}));
    app.key("A", &["ctrl"]);
    app.ok("ui.text", json!({"text": "Lid"}));
    app.key("Enter", &[]);
    fine(&mut app);
    app.click("outliner.Box3");
    menu(&mut app, &["edit", "edit.rename"]);
    app.enter("options.edit.rename.field.name", "Hinge");
    app.click("options.edit.rename.create");
    fine(&mut app);
    assert_eq!(names(&mut app), ["Base plate", "Lid", "Hinge"]);
}

#[test]
fn undo_and_redo() {
    let mut app = App::new();
    let mut states = vec![app.content()];
    menu(&mut app, &["create", "create.box"]);
    states.push(app.content());
    app.enter("channel.tx", "10 mm");
    states.push(app.content());
    pick_top(&mut app);
    key(&mut app, "E", &["ctrl"]);
    states.push(app.content());
    key(&mut app, "F8", &[]);
    key(&mut app, "D", &["ctrl"]);
    states.push(app.content());

    for s in states.iter().rev().skip(1) {
        menu(&mut app, &["edit", "edit.undo"]);
        assert!(app.content() == *s);
    }
    app.click("menu.edit");
    let undo = app.widget("item.edit.undo");
    assert!(!undo.enabled && undo.reason.is_some());
    app.key("Escape", &[]);
    for s in &states[1..] {
        menu(&mut app, &["edit", "edit.redo"]);
        assert!(app.content() == *s);
    }
    // The classic keys, and an edit that ends the way forward.
    key(&mut app, "Z", &[]);
    key(&mut app, "Z", &["shift"]);
    assert!(app.content() == *states.last().unwrap());
    key(&mut app, "Z", &[]);
    menu(&mut app, &["create", "create.cone"]);
    assert!(app.history().redo.is_empty());
}

#[test]
fn hide_and_show() {
    let mut app = row();
    click(&mut app, json!({"widget": "pane.top", "anchor": [0.02, 0.02]}), &[]);
    let shown = |app: &mut App| -> Vec<bool> { app.scene().nodes.iter().map(|n| n.shown).collect() };
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.top"}));
    menu(&mut app, &["select", "select.clear"]);
    let all = shot(&mut app);
    app.click("outliner.Box2");
    key(&mut app, "H", &["ctrl"]);
    assert_eq!(shown(&mut app), [true, false, true]);
    menu(&mut app, &["select", "select.clear"]);
    assert!(difference(&all, &shot(&mut app)) > 300, "it is gone from the picture");
    let undo = app.history().undo.len();
    click(&mut app, json!({"pane": "top", "node": "Box2"}), &[]);
    assert!(app.selection().names.is_empty(), "what is hidden cannot be clicked");
    app.click("outliner.Box2");
    key(&mut app, "H", &["shift"]);
    assert_eq!(shown(&mut app), [true; 3]);
    assert_eq!(app.history().undo.len(), undo + 1);

    app.click("outliner.Box1.visible");
    app.click("outliner.Box3.visible");
    assert_eq!(shown(&mut app), [false, true, false]);
    menu(&mut app, &["display", "edit.show_all"]);
    assert_eq!(shown(&mut app), [true; 3]);
    menu(&mut app, &["select", "select.clear"]);
    assert_eq!(difference(&all, &shot(&mut app)), 0, "and everything looks as before");
}

#[test]
fn navigate_the_camera() {
    let mut app = one_box();
    for id in ["persp", "top", "front", "side"] {
        let at = json!({"widget": format!("pane.{id}")});
        let to = json!({"widget": format!("pane.{id}"), "offset": [70, 30]});
        let start = app.pane(id);
        let mut now = start.clone();
        for button in ["left", "middle", "right"] {
            let before = now;
            app.pointer(json!({"action": "drag", "at": at, "to": to, "button": button, "modifiers": ["alt"]}));
            now = app.pane(id);
            let distance = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt();
            match button {
                "left" if id == "persp" => {
                    near(distance(now.eye, now.focus), distance(before.eye, before.focus));
                    assert!(now.eye != before.eye && now.focus == before.focus);
                }
                "left" => assert_eq!(now, before, "{id} does not turn"),
                "middle" => assert!(now.focus != before.focus && now.height == before.height, "{id}"),
                _ => assert!(now.height < before.height, "{id}: right means closer"),
            }
        }
        // The wheel zooms at the pointer: what is under it stays there.
        let point = json!({"pane": id, "node": "Box1"});
        let there = app.ok("ui.locate", json!({"at": point}));
        app.ok("ui.scroll", json!({"at": point, "lines": [0, 3]}));
        assert!(app.pane(id).height < now.height);
        let after = app.ok("ui.locate", json!({"at": point}));
        for axis in ["x", "y"] {
            assert!((there[axis].as_f64().unwrap() - after[axis].as_f64().unwrap()).abs() < 1.0, "{id}: {there} {after}");
        }
        // Back through the camera history.
        for _ in 0..8 {
            app.key("OpenBracket", &[]);
        }
        assert_eq!(app.pane(id), start);
    }
    assert_eq!((app.history().undo.len(), app.selection().names.len()), (1, 1), "cameras are not edits");

    menu_in(&mut app, "persp", "view", "view.preset:front");
    let p = app.pane("persp");
    assert!((p.eye[2] - p.focus[2]) > 0.0 && (p.eye[0] - p.focus[0]).abs() < 1e-9);
}

/// Picks an entry of a menu in a pane's header.
#[track_caller]
fn menu_in(app: &mut App, pane: &str, menu: &str, item: &str) {
    app.clicks(&[&format!("pane.{pane}.menu.{menu}"), &format!("pane.{pane}.item.{item}")]);
    app.key("Escape", &[]);
    fine(app);
}

/// How far a point in the scene is from the middle of a pane, as parts of its height.
fn off_centre(app: &mut App, pane: &str, world: [f64; 3]) -> f32 {
    let r = app.pane(pane).rect.unwrap();
    let at = app.ok("ui.locate", json!({"at": {"pane": pane, "world": world}}));
    let get = |k: &str| at[k].as_f64().unwrap() as f32;
    (get("x") - r.x - r.width / 2.0).hypot(get("y") - r.y - r.height / 2.0) / r.height
}

#[test]
fn frame_the_selection_and_everything() {
    let mut app = row();
    let over = |app: &mut App, pane: &str| {
        app.pointer(json!({"action": "move", "at": {"widget": format!("pane.{pane}")}}));
        app.pointer(json!({"action": "click", "at": {"pane": pane, "node": "Box3"}}));
    };
    over(&mut app, "front");
    let wide = app.pane("front").height;
    key(&mut app, "F", &[]);
    assert!(app.pane("front").height < wide && off_centre(&mut app, "front", [80.0 * MM, 0.0, 0.0]) < 0.01);
    assert!(off_centre(&mut app, "top", [80.0 * MM, 0.0, 0.0]) > 0.1, "only this pane");
    key(&mut app, "A", &[]);
    assert!(off_centre(&mut app, "front", [40.0 * MM, 0.0, 0.0]) < 0.01);

    // A single face, from the menu, and all panes at once.
    app.click("outliner.Box1");
    let top = pick_top(&mut app);
    let centre = app.mesh("Box1").faces.into_iter().find(|f| f.id == top).unwrap().center;
    menu(&mut app, &["display", "view.frame_selection"]);
    assert!(off_centre(&mut app, "persp", centre) < 0.02);
    key(&mut app, "A", &["shift"]);
    for pane in ["persp", "top", "front", "side"] {
        assert!(off_centre(&mut app, pane, [40.0 * MM, 0.0, 0.0]) < 0.05, "{pane}");
    }
}

#[test]
fn switch_layouts() {
    let mut app = one_box();
    let shown = |app: &mut App| -> Vec<PaneDto> { app.ui().panes.into_iter().filter(|p| p.rect.is_some()).collect() };
    for (layout, count) in [("single", 1), ("two_side", 2), ("two_stacked", 2), ("four", 4)] {
        for how in ["menu", "toolbox"] {
            match how {
                "menu" => menu(&mut app, &["window", &format!("layout.{layout}")]),
                _ => app.click(&format!("tool.layout.{layout}")),
            }
            let panes = shown(&mut app);
            assert_eq!(panes.len(), count, "{layout} from the {how}");
            let rects: Vec<_> = panes.iter().map(|p| p.rect.unwrap()).collect();
            match layout {
                "two_side" => assert!(rects[0].y == rects[1].y && rects[0].x != rects[1].x),
                "two_stacked" => assert!(rects[0].x == rects[1].x && rects[0].y != rects[1].y),
                _ => {}
            }
            // Every pane shown can be worked in.
            for p in panes {
                click(&mut app, json!({"pane": p.id, "node": "Box1"}), &[]);
                assert_eq!((app.ui().active_pane, app.selection().names.len()), (p.id, 1));
            }
        }
    }
    for (id, _) in [("persp", 0), ("side", 0)] {
        app.pointer(json!({"action": "move", "at": {"widget": format!("pane.{id}")}}));
        key(&mut app, "Space", &[]);
        assert_eq!(app.ui().maximized.as_deref(), Some(id));
        key(&mut app, "Space", &[]);
        assert_eq!(shown(&mut app).len(), 4);
    }
    // The side panels make room for the panes.
    let width = app.pane("persp").rect.unwrap().width;
    menu(&mut app, &["window", "panel.toggle:outliner"]);
    menu(&mut app, &["window", "panel.toggle:channels"]);
    assert!(app.pane("persp").rect.unwrap().width > width + 100.0 && app.find("channel.name").is_none());
}

#[test]
fn shading_modes() {
    let mut app = one_box();
    menu(&mut app, &["select", "select.clear"]);
    app.pointer(json!({"action": "move", "at": {"widget": "pane.persp", "anchor": [0.02, 0.02]}}));
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.persp", "path": null}));
    let solid = shot(&mut app);
    let front = app.screenshot(json!({"widget": "pane.front"}));
    let mut seen = vec![solid.clone()];
    for (press, option, value) in [
        ("4", "shading", json!("wireframe")),
        ("5", "shading", json!("solid")),
        ("2", "smooth_preview", json!("cage_and_smooth")),
        ("3", "smooth_preview", json!("smooth")),
        ("1", "smooth_preview", json!("off")),
    ] {
        key(&mut app, press, &[]);
        assert_eq!(app.pane("persp").display[option], value);
        let now = shot(&mut app);
        if ["1", "5"].contains(&press) {
            assert_eq!(difference(&now, &solid), 0, "{press} leads back");
        } else {
            assert!(seen.iter().all(|s| difference(s, &now) > 150), "{press} looks like another mode");
            seen.push(now);
        }
    }
    for what in ["wire_overlay", "xray"] {
        menu_in(&mut app, "persp", "shading", &format!("view.toggle:{what}"));
        assert!(difference(&shot(&mut app), &solid) > 150, "{what}");
        menu_in(&mut app, "persp", "shading", &format!("view.toggle:{what}"));
        app.pointer(json!({"action": "move", "at": {"widget": "pane.persp", "anchor": [0.02, 0.02]}}));
        assert_eq!(difference(&shot(&mut app), &solid), 0, "{what} off again");
    }
    let front_now = app.screenshot(json!({"widget": "pane.front"}));
    assert_eq!(difference(&front, &front_now), 0, "the other panes keep theirs");
    // Textures are not there yet. The key says so and changes nothing.
    app.key("6", &[]);
    assert!(app.ui().status.level == "error" && !app.ui().status.message.is_empty());
    assert_eq!(difference(&shot(&mut app), &solid), 0);
}

#[test]
fn snap_to_the_grid() {
    let mut app = one_box();
    key(&mut app, "W", &[]);
    let handle = "pane.front.gizmo.axis_x";
    let drag = |app: &mut App| {
        app.drag(json!({"widget": handle}), json!({"widget": handle, "offset": [37, 5]}), &[]);
        let x = app.node("Box1").translate[0] / MM;
        key(app, "Z", &["ctrl"]);
        x
    };
    let on_grid = |x: f64| x > 1.0 && (x / 2.0 - (x / 2.0).round()).abs() < 1e-9;
    assert!(!on_grid(drag(&mut app)));
    app.click("status.snap.grid");
    assert!(on_grid(drag(&mut app)), "minor lines are 2 mm apart");
    app.click("status.snap.grid");
    assert!(!on_grid(drag(&mut app)));
    menu(&mut app, &["modify", "snap", "snap.grid"]);
    assert!(on_grid(drag(&mut app)));
    menu(&mut app, &["modify", "snap", "snap.grid"]);
    // Only while X is down.
    app.ok("ui.key", json!({"key": "X", "action": "press"}));
    assert!(app.widget("status.tool").label.contains("grid"));
    app.pointer(json!({"action": "drag", "at": {"widget": handle}, "to": {"widget": handle, "offset": [37, 5]}}));
    app.ok("ui.key", json!({"key": "X", "action": "release"}));
    assert!(on_grid(app.node("Box1").translate[0] / MM));
    key(&mut app, "Z", &["ctrl"]);
    assert!(!on_grid(drag(&mut app)));
}

#[test]
fn tear_off_a_menu() {
    let mut app = App::new();
    app.clicks(&["menu.create", "tearoff.create"]);
    assert_eq!(app.ui().windows, ["palette.create"]);
    assert!(app.find("item.create.box").is_none(), "the menu itself is closed");
    app.clicks(&["palette.item.create.box", "palette.item.create.torus"]);
    assert_eq!(names(&mut app), ["Box1", "Torus1"]);

    // It moves by its title, stays out of the way of other work and has working option squares.
    let before = app.widget("palette.create").rect;
    let title = json!({"widget": "palette.create", "anchor": [0.5, 0.04]});
    app.drag(title.clone(), json!({"widget": "palette.create", "anchor": [0.5, 0.04], "offset": [60, 90]}), &[]);
    let after = app.widget("palette.create").rect;
    assert!((after.x - before.x - 60.0).abs() < 2.0 && (after.y - before.y - 90.0).abs() < 2.0, "{before:?} {after:?}");
    key(&mut app, "Z", &["ctrl"]);
    app.click("palette.option.create.cone");
    app.click("options.create.cone.create");
    assert_eq!(names(&mut app), ["Box1", "Cone1"]);

    // Entries follow the selection like those of the menu, and the submenus tear off as well.
    app.clicks(&["menu.edit_mesh", "tearoff.edit_mesh"]);
    let extrude = |app: &mut App| app.widget("palette.item.edit_mesh.extrude");
    assert!(!extrude(&mut app).enabled && extrude(&mut app).reason.is_some());
    app.click("outliner.Box1");
    key(&mut app, "F11", &[]);
    menu(&mut app, &["select", "select.all"]);
    assert!(extrude(&mut app).enabled);
    app.clicks(&["palette.edit_mesh.x", "palette.create.x"]);
    assert!(app.ui().windows.is_empty(), "{:?}", app.ui().windows);
}

#[test]
fn save_reopen_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = row();
    key(&mut app, "A", &["shift"]);
    app.click("outliner.Box1");
    pick_top(&mut app);
    key(&mut app, "E", &["ctrl"]);
    key(&mut app, "F8", &[]);
    menu(&mut app, &["select", "select.all"]);
    key(&mut app, "G", &["ctrl"]);
    app.enter("channel.ry", "30");
    let made = app.content();

    let file = dir.path().join("work.i7mesh");
    menu(&mut app, &["file", "file.save"]);
    choose_file(&mut app, &file);
    assert!(!app.scene().dirty && app.widget("status.document").label == "work.i7mesh");
    app.enter("channel.name", "Row");
    assert!(app.scene().dirty);
    key(&mut app, "S", &["ctrl"]);
    assert!(!app.scene().dirty && app.ui().windows.is_empty(), "the second time without asking");
    key(&mut app, "Z", &["ctrl"]);
    menu(&mut app, &["file", "file.save_as"]);
    let copy = dir.path().join("copy.i7mesh");
    choose_file(&mut app, &copy);

    menu(&mut app, &["file", "file.new"]);
    assert!(app.scene().nodes.is_empty());
    menu(&mut app, &["file", "file.open"]);
    choose_file(&mut app, &copy);
    assert!(app.content() == made, "everything comes back");
    menu(&mut app, &["file", "recent", "recent.1"]);
    assert_eq!(app.scene().nodes[0].name, "Row");

    let triangles = |m: &MeshDto| m.faces.iter().map(|f| f.vertices.len() - 2).sum::<usize>();
    let expected: usize = app.content().1.iter().map(triangles).sum();
    let stl = dir.path().join("row.stl");
    menu(&mut app, &["file", "export", "file.export_stl"]);
    choose_file(&mut app, &stl);
    let bytes = std::fs::read(&stl).unwrap();
    assert_eq!(u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize, expected);
    let obj = dir.path().join("row.obj");
    menu(&mut app, &["file", "export", "file.export_obj"]);
    choose_file(&mut app, &obj);
    let text = std::fs::read_to_string(&obj).unwrap();
    let count = |start: &str| text.lines().filter(|l| l.starts_with(start)).count();
    let faces: usize = app.content().1.iter().map(|m| m.faces.len()).sum();
    assert_eq!((count("o "), count("f ")), (3, faces));
}

#[test]
fn repeat_after_extrude_and_a_drag_extrudes_again_without_the_drag() {
    let mut app = one_box();
    app.run("select.mode", json!({"mode": "face"}));
    let top = app.face_towards("Box1", [0.0, 1.0, 0.0]);
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [top.id]}}));
    let height = |app: &mut App| app.mesh("Box1").vertices.iter().map(|v| v.position[1]).fold(f64::MIN, f64::max);
    let start = height(&mut app);
    key(&mut app, "E", &["ctrl"]);
    let extruded = height(&mut app);
    let faces = app.mesh("Box1").faces.len();
    key(&mut app, "W", &[]);
    let handle = "pane.front.gizmo.axis_y";
    app.drag(json!({"widget": handle}), json!({"widget": handle, "offset": [0, -40]}), &[]);
    let dragged = height(&mut app);
    assert!(dragged > extruded, "the drag pulls the face out");
    key(&mut app, "G", &[]);
    assert!(app.mesh("Box1").faces.len() > faces, "G extrudes again");
    // By the thickness of the extrude, not by that of the drag as well.
    assert!((height(&mut app) - dragged - (extruded - start)).abs() < 1e-9);
}
