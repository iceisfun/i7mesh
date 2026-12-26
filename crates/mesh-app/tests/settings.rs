//! What a person set up is there again after a restart of the program.

mod common;
use mesh_control::*;
use serde_json::{Value, json};
use std::path::Path;

fn start(args: &[&str]) -> Client {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    Client::spawn(Path::new(env!("CARGO_BIN_EXE_i7mesh")), &args).unwrap()
}
#[track_caller]
fn call(c: &mut Client, method: &str, params: Value) -> Value {
    let r = Request::parse(&json!({"id": 1, "method": method, "params": params}).to_string()).unwrap();
    c.call(r.method).unwrap_or_else(|e| panic!("{method} {params}: {e}"))
}
fn click(c: &mut Client, widget: &str) {
    call(c, "ui.pointer", json!({"action": "click", "at": {"widget": widget}}));
}

#[test]
fn options_and_recent_files_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (profile, scene) = (dir.path().join("settings/profile.json"), dir.path().join("part.i7mesh"));
    let (profile, scene) = (profile.to_str().unwrap(), scene.to_str().unwrap());

    let mut c = start(&["--profile", profile]);
    for w in ["menu.create", "option.create.box", "options.create.box.field.width"] {
        click(&mut c, w);
    }
    call(&mut c, "ui.key", json!({"key": "A", "modifiers": ["ctrl"]}));
    call(&mut c, "ui.text", json!({"text": "35 mm"}));
    call(&mut c, "ui.key", json!({"key": "Enter"}));
    click(&mut c, "options.create.box.create");
    call(&mut c, "command.run", json!({"command": "file.save_as", "params": {"path": scene}}));
    call(&mut c, "command.run", json!({"command": "file.quit"}));
    drop(c);

    // A file on the command line is opened after the settings are read, and is the most recent one.
    let mut c = start(&["--profile", profile, scene]);
    let s: SceneDto = serde_json::from_value(call(&mut c, "scene.get", json!({}))).unwrap();
    assert_eq!((s.nodes.len(), s.dirty, s.file.as_deref()), (1, false, Some(scene)));
    click(&mut c, "menu.create");
    click(&mut c, "item.create.box");
    let s: SceneDto = serde_json::from_value(call(&mut c, "scene.get", json!({}))).unwrap();
    assert_eq!(s.nodes[1].shape.as_ref().unwrap().source["width"], 0.035);
    // The end of the connection ends the program and keeps the settings as well.
    drop(c);
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(profile).unwrap()).unwrap();
    assert_eq!(kept["recent_files"], json!([scene]));
}

#[test]
fn a_broken_settings_file_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    std::fs::write(&path, "{ my notes").unwrap();
    let mut c = start(&["--profile", path.to_str().unwrap()]);
    assert!(c.call(Method::Hello(Empty {})).is_err(), "the program says so and stops");
    drop(c);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ my notes");
}
