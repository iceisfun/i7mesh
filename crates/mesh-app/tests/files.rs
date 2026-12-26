//! Files through the real interface: save, open, export and import.

mod common;
use common::App;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(name)
}

fn scene_text(app: &mut App) -> Value {
    let mut v = app.ok("scene.get", json!({}));
    // The file name is the one thing that may differ.
    v.as_object_mut().unwrap().remove("file");
    v
}

#[test]
fn a_scene_is_saved_and_opened_in_another_process_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.i7mesh");
    let mut app = App::new();
    app.run("create.box", json!({"width": "40 mm", "name": "Plate", "position": ["1 mm", 0, 0]}));
    app.run("edit.duplicate", json!({"linked": true}));
    app.run("transform.move", json!({"delta": ["50 mm", 0, 0]}));
    assert!(app.scene().dirty);
    app.run("file.save_as", json!({"path": path}));
    assert!(!app.scene().dirty);
    let saved = scene_text(&mut app);

    let mut other = App::new();
    other.run("file.open", json!({"path": path}));
    assert_eq!(scene_text(&mut other), saved);
    let node = other.node("Plate").id;
    let mesh = |a: &mut App| a.ok("mesh.get", json!({"node": node}));
    assert_eq!(mesh(&mut other), mesh(&mut app));

    // Saving over an existing file needs a word of consent, except for the open one.
    let e = App::new().call("command.run", json!({"command": "file.save_as", "params": {"path": path}})).unwrap_err();
    assert!(e.to_string().contains("exists"), "{e}");
    other.run("create.box", json!({}));
    assert!(other.scene().dirty);
    other.run("file.save", json!({}));
    assert!(!other.scene().dirty);
}

#[test]
fn save_as_asks_for_a_name_in_a_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("typed.i7mesh");
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.key("S", &["ctrl"]);
    app.click("dialog.file.name");
    app.key("A", &["ctrl"]);
    // An absolute name replaces the directory of the dialog.
    app.ok("ui.text", json!({"text": path.with_extension("").to_str().unwrap()}));
    app.click("dialog.file.ok");
    assert!(app.find("dialog.file.ok").is_none(), "the dialog closed");
    assert!(path.exists());
    assert!(!app.scene().dirty);
}

#[test]
fn the_fixture_opens_and_exports_with_its_volume() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new();
    app.run("file.open", json!({"path": fixture("unique.i7mesh")}));
    let middle = app.node("Plate 2").id;
    let mesh = app.ok("mesh.get", json!({"node": middle}));
    assert_eq!(mesh["faces"].as_array().map_or_else(|| mesh["faces"].as_u64().unwrap() as usize, Vec::len), 128);

    let stl = dir.path().join("a.stl");
    let r = app.run("file.export_stl", json!({"path": stl}));
    assert_eq!((r["data"]["objects"].as_u64(), r["data"]["faces"].as_u64()), (Some(3), Some(768)));
    assert_eq!(std::fs::metadata(&stl).unwrap().len(), 84 + 50 * 768);
    assert!(!app.scene().dirty, "exporting is not an edit");
}

#[test]
fn obj_goes_out_and_comes_back_as_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let obj = dir.path().join("a.obj");
    let mut app = App::new();
    app.run("create.box", json!({"name": "Cube"}));
    app.run("file.export_obj", json!({"path": obj, "unit": "mm"}));
    let before = app.scene().nodes.len();
    let r = app.run("file.import_obj", json!({"path": obj, "unit": "mm"}));
    assert_eq!(r["created"].as_array().unwrap().len(), 1);
    assert_eq!(app.scene().nodes.len(), before + 1);
    let volume = |a: &mut App, name: &str| {
        let node = a.node(name).id;
        a.ok("mesh.get", json!({"node": node}))["volume"].as_f64().unwrap()
    };
    let name = app.scene().nodes.last().unwrap().name.clone();
    assert!((volume(&mut app, "Cube") - volume(&mut app, &name)).abs() < 1e-15);
    app.key("Z", &["ctrl"]);
    assert_eq!(app.scene().nodes.len(), before);
}

#[test]
fn a_damaged_file_is_refused_and_the_scene_stays() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.i7mesh");
    let mut data = std::fs::read(fixture("array.i7mesh")).unwrap();
    let at = data.windows(4).position(|w| w == b"I7PG").unwrap();
    data[at + 200] ^= 1;
    std::fs::write(&bad, data).unwrap();
    let mut app = App::new();
    app.run("create.box", json!({"name": "Mine"}));
    let e = app.call("command.run", json!({"command": "file.open", "params": {"path": bad, "discard": true}})).unwrap_err();
    assert!(e.to_string().contains("digest"), "{e}");
    app.node("Mine");
}

#[test]
fn a_typed_folder_is_entered_and_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("parts")).unwrap();
    // A folder may even look like a scene.
    std::fs::create_dir(dir.path().join("parts/old.i7mesh")).unwrap();
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.key("S", &["ctrl"]);
    let enter = |app: &mut App, text: &str| {
        app.click("dialog.file.name");
        app.key("A", &["ctrl"]);
        app.ok("ui.text", json!({"text": text}));
        let ok = app.widget("dialog.file.ok");
        app.key("Enter", &[]);
        ok.label
    };
    assert_eq!(enter(&mut app, dir.path().join("parts").to_str().unwrap()), "Go to Folder");
    assert_eq!(enter(&mut app, "old.i7mesh"), "Go to Folder");
    assert_eq!(enter(&mut app, "new"), "Save");
    assert!(dir.path().join("parts/old.i7mesh/new.i7mesh").is_file());
    let folder = json!({"path": dir.path().join("parts"), "overwrite": true});
    let e = app.call("command.run", json!({"command": "file.export_stl", "params": folder})).unwrap_err();
    assert!(e.message.ends_with("is a folder"), "{e}");
}

#[test]
fn saving_never_silently_replaces_what_another_program_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.i7mesh");
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("file.save_as", json!({"path": path}));
    app.run("create.box", json!({}));
    app.run("file.save", json!({}));
    assert!(!app.scene().dirty, "its own changes are no surprise");

    let mut other = App::new();
    other.run("file.open", json!({"path": path}));
    other.run("create.torus", json!({}));
    other.run("file.save", json!({}));
    let theirs = std::fs::read(&path).unwrap();

    app.run("create.box", json!({}));
    for save in ["file.save", "file.save_as"] {
        let params = if save == "file.save" { json!({}) } else { json!({"path": path}) };
        let r = app.run(save, params);
        assert_eq!(r["data"]["dialog"], "changed", "{save}: {r}");
        app.click("dialog.changed.cancel");
        assert!(app.scene().dirty && std::fs::read(&path).unwrap() == theirs, "{save}");
    }
    app.key("S", &["ctrl"]);
    app.click("dialog.changed.as");
    assert!(app.find("dialog.file.name").is_some());
    app.key("Escape", &[]);
    app.key("S", &["ctrl"]);
    app.click("dialog.changed.replace");
    assert!(!app.scene().dirty && std::fs::read(&path).unwrap() != theirs);
    app.run("create.box", json!({}));
    app.run("file.save", json!({}));
    assert!(!app.scene().dirty, "asked once");
}
