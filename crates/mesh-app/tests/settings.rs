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

/// The program goes on without the settings, says so, and keeps what was in the file.
#[test]
fn a_broken_settings_file_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    std::fs::write(&path, "{ my notes").unwrap();
    let mut c = start(&["--profile", path.to_str().unwrap()]);
    let ui: UiDto = serde_json::from_value(call(&mut c, "ui.state", json!({}))).unwrap();
    assert_eq!(ui.status.level, "warning");
    assert!(ui.status.message.contains("profile.json.bad"), "{}", ui.status.message);
    call(&mut c, "command.run", json!({"command": "preferences.set", "params": {"theme": "light"}}));
    drop(c);
    assert_eq!(std::fs::read_to_string(dir.path().join("profile.json.bad")).unwrap(), "{ my notes");
    let new: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(new["options"]["preferences.set"], json!({"theme": "light"}));
}

#[test]
fn settings_of_a_newer_version_are_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    let text = r#"{"version": 99, "options": {}}"#;
    std::fs::write(&path, text).unwrap();
    let mut c = start(&["--profile", path.to_str().unwrap()]);
    call(&mut c, "command.run", json!({"command": "keys.unbind", "params": {"keys": "Q"}}));
    drop(c);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count(), 1);
}

/// A profile as version 0.1.0 wrote it: all keys in a list, all preferences spelled out.
#[test]
fn an_old_profile_keeps_its_keys_and_gets_the_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    let old = json!({"version": 1,
        "options": {"preferences.set": {"handle_size": 120.0, "middle_navigates": true, "hotbox_delay": 0.25}},
        "sections": {"keymap": [{"keys": "Ctrl+K", "command": "tool.rotate"}, {"keys": "W", "command": "tool.move"},
            {"keys": "Ctrl+Shift+Comma", "command": "create.box"}]}});
    std::fs::write(&path, old.to_string()).unwrap();
    let mut c = start(&["--profile", path.to_str().unwrap()]);
    let ui: UiDto = serde_json::from_value(call(&mut c, "ui.state", json!({}))).unwrap();
    assert_eq!(ui.status.level, "info", "{:?}", ui.status);
    call(&mut c, "ui.key", json!({"key": "K", "modifiers": ["ctrl"]}));
    let ui: UiDto = serde_json::from_value(call(&mut c, "ui.state", json!({}))).unwrap();
    assert_eq!(ui.tool, "tool.rotate");
    let keys = call(&mut c, "command.run", json!({"command": "keys.list"}));
    let keys = keys["data"]["bindings"].to_string();
    assert!(keys.contains("Hold Space") && keys.contains("Ctrl+Comma") && !keys.contains("tool.select"), "{keys}");
    assert!(keys.contains("select.grow_loop") && !keys.contains("select.shrink_loop"), "that key was in use: {keys}");
}

#[test]
fn keys_and_preferences_are_kept_at_once_and_survive_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    let mut c = start(&["--profile", path.to_str().unwrap()]);
    for w in ["menu.edit", "item.window.preferences", "dialog.preferences.category.selection"] {
        click(&mut c, w);
    }
    click(&mut c, "dialog.preferences.field.marquee_encloses");
    call(&mut c, "command.run", json!({"command": "keys.bind", "params": {"keys": "Hold K", "command": "tool.move"}}));
    // No proper end: what counts is what is in the file now.
    let kept = std::fs::read_to_string(&path).unwrap();
    std::mem::forget(c);
    let again = dir.path().join("again.json");
    std::fs::write(&again, kept).unwrap();
    let mut c = start(&["--profile", again.to_str().unwrap()]);
    let p = call(&mut c, "command.run", json!({"command": "preferences.get"}));
    assert_eq!(p["data"]["changed"], json!(["marquee_encloses"]));
    call(&mut c, "ui.key", json!({"key": "K", "action": "press"}));
    let ui: UiDto = serde_json::from_value(call(&mut c, "ui.state", json!({}))).unwrap();
    assert_eq!(ui.tool, "tool.move");
}

/// Two windows at a time: each keeps what it changed, whoever writes last.
#[test]
fn programs_on_one_profile_keep_what_the_other_changed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let run =
        |c: &mut Client, command: &str, params: Value| call(c, "command.run", json!({"command": command, "params": params}));
    let args = ["--profile", path.to_str().unwrap()];
    let (mut a, mut b) = (start(&args), start(&args));
    run(&mut a, "keys.bind", json!({"keys": "Ctrl+K", "command": "create.box"}));
    run(&mut b, "preferences.set", json!({"theme": "light"}));
    run(&mut a, "preferences.set", json!({"open_last": true}));
    run(&mut b, "keys.unbind", json!({"keys": "Q"}));
    run(&mut b, "keys.bind", json!({"keys": "Ctrl+L", "command": "create.cone"}));
    run(&mut b, "file.save_as", json!({"path": dir.path().join("b.i7mesh")}));
    run(&mut a, "file.save_as", json!({"path": dir.path().join("a.i7mesh")}));
    // And one of them takes its own change back.
    run(&mut a, "keys.unbind", json!({"keys": "Ctrl+K"}));
    run(&mut a, "keys.bind", json!({"keys": "Ctrl+J", "command": "create.box"}));
    drop(a);
    drop(b);
    let p = read();
    assert_eq!(p["options"]["preferences.set"], json!({"theme": "light", "open_last": true}));
    let keys = &p["sections"]["keymap"];
    assert_eq!(keys["removed"], json!(["Q"]));
    let mut added: Vec<_> = keys["added"].as_array().unwrap().iter().map(|k| k["keys"].as_str().unwrap()).collect();
    added.sort_unstable();
    assert_eq!(added, ["Ctrl+J", "Ctrl+L"]);
    assert_eq!(p["recent_files"], json!([dir.path().join("a.i7mesh"), dir.path().join("b.i7mesh")]));
    let mut c = start(&args);
    let got = run(&mut c, "preferences.get", json!({}));
    assert_eq!(got["data"]["changed"], json!(["open_last", "theme"]));
}

#[test]
fn preferences_of_a_newer_version_stay_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let old = json!({"version": 1, "later": 5, "sections": {}, "options": {
        "preferences.set": {"theme": "light", "future_pref": 3}, "future.cmd": {"a": 1}, "create.box": {"future_size": 2}}});
    std::fs::write(&path, old.to_string()).unwrap();
    let mut c = start(&["--profile", path.to_str().unwrap()]);
    let run =
        |c: &mut Client, command: &str, params: Value| call(c, "command.run", json!({"command": command, "params": params}));
    run(&mut c, "preferences.set", json!({"open_last": true}));
    let got = &read()["options"];
    assert_eq!(got["preferences.set"], json!({"theme": "light", "open_last": true, "future_pref": 3}));
    run(&mut c, "preferences.reset", json!({}));
    for w in ["menu.create", "option.create.box", "options.create.box.save"] {
        click(&mut c, w);
    }
    drop(c);
    let p = read();
    assert_eq!(p["options"]["preferences.set"], json!({"future_pref": 3}));
    assert_eq!((&p["options"]["future.cmd"], &p["later"]), (&json!({"a": 1}), &json!(5)));
    assert_eq!((&p["options"]["create.box"]["future_size"], &p["options"]["create.box"]["width"]), (&json!(2), &json!(0.02)));
}
