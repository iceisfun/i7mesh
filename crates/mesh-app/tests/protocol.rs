//! The control protocol itself: errors, sessions, places, screenshots, the program and its socket.

mod common;
use common::App;
use mesh_control::{Client, ClientError, CommandDto, CommandParams, Empty, HelloDto, Method, SceneDto};
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Command, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_i7mesh");

#[test]
fn every_command_is_listed_and_the_unfinished_ones_refuse_with_the_reason() {
    let mut app = App::new();
    let all: Vec<CommandDto> = app.get("command.list", json!({}));
    assert!(all.len() > 100);
    for c in &all {
        assert!(!c.label.is_empty() && !c.help.is_empty(), "{}", c.id);
        if !c.implemented {
            let why = c.reason.clone().unwrap_or_else(|| panic!("{} gives no reason", c.id));
            let e = app.call("command.run", json!({"command": c.id})).unwrap_err();
            assert_eq!((e.code.as_str(), e.message), ("unavailable", why), "{}", c.id);
        }
    }
    let s: SceneDto = app.scene();
    assert!(s.nodes.is_empty() && !s.dirty && app.history().undo.is_empty());
}

#[test]
fn errors_have_codes() {
    let mut app = App::new();
    let mut code = |m: &str, p: Value| app.call(m, p).unwrap_err().code;
    let run = |c: &str, p: Value| json!({"command": c, "params": p});
    assert_eq!(code("command.run", run("no.such", json!({}))), "unknown_command");
    assert_eq!(code("command.run", run("create.box", json!({"width": -1}))), "bad_parameter");
    assert_eq!(code("command.run", run("create.box", json!({"wdith": 1}))), "bad_parameter");
    assert_eq!(code("command.run", run("edit.delete", json!({}))), "needs_selection");
    assert_eq!(code("mesh.get", json!({"node": "Nobody"})), "not_found");
    assert_eq!(code("ui.pointer", json!({"action": "click", "at": {"widget": "nope"}})), "not_found");
    assert_eq!(code("ui.pointer", json!({"action": "click", "at": {"x": 1, "widget": "pane.top"}})), "bad_params");
    assert_eq!(code("ui.locate", json!({"at": {"pane": "top", "world": [9, 0, 0]}})), "not_visible");
    assert_eq!(code("ui.key", json!({"key": "Hyper"})), "bad_params");
    assert_eq!(code("ui.text", json!({"text": "a"})), "not_found");
}

#[test]
fn a_session_previews_totals_and_commits_once() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    let begin = json!({"command": "transform.move", "params": {"delta": [0.01, 0, 0]}});
    app.ok("session.begin", begin.clone());
    app.ok("session.update", json!({"params": {"delta": [0.02, 0, 0]}}));
    app.ok("session.update", json!({"params": {"delta": [0.03, 0, 0]}}));
    assert_eq!(app.node("Box1").translate, [0.03, 0.0, 0.0]);
    let busy = app.call("command.run", json!({"command": "create.box"})).unwrap_err();
    assert_eq!(busy.code, "busy");
    app.ok("session.commit", json!({}));
    assert_eq!(app.history().undo.len(), 2);
    app.ok("session.begin", begin);
    app.ok("session.cancel", json!({}));
    assert_eq!((app.node("Box1").translate, app.history().undo.len()), ([0.03, 0.0, 0.0], 2));
}

#[test]
fn screenshots_have_the_physical_size_and_repeat_exactly() {
    let mut app = App::new();
    app.ok("ui.resize", json!({"width": 900, "height": 600, "pixels_per_point": 2}));
    let a = app.screenshot(json!({}));
    assert_eq!(a.dimensions(), (1800, 1200));
    assert_eq!(common::difference(&a, &app.screenshot(json!({}))), 0);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pane.png");
    app.ok("screenshot", json!({"widget": "pane.top", "path": path}));
    let rect = app.pane("top").rect.unwrap();
    assert_eq!(image::image_dimensions(&path).unwrap(), ((rect.width * 2.0).round() as u32, (rect.height * 2.0).round() as u32));
}

#[test]
fn the_program_answers_on_standard_streams() {
    let mut c = Client::spawn(Path::new(PROGRAM), &[]).unwrap();
    let hello: HelloDto = c.get(Method::Hello(Empty {})).unwrap();
    assert_eq!((hello.app.as_str(), hello.mode.as_str()), ("i7mesh", "headless"));
    c.call(Method::CommandRun(CommandParams { command: "create.box".into(), ..Default::default() })).unwrap();
    let scene: SceneDto = c.get(Method::SceneGet(Empty {})).unwrap();
    assert_eq!(scene.nodes.len(), 1);
    c.call(Method::Shutdown(Empty {})).unwrap();
    assert!(matches!(c.call(Method::SceneGet(Empty {})), Err(ClientError::Closed | ClientError::Io(_))));
}

#[cfg(unix)]
#[test]
fn the_socket_is_private_and_serves_several_clients() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("control");
    let address = format!("unix:{}", path.display());
    let start = || Command::new(PROGRAM).args(["--headless", "--control", &address]).stderr(Stdio::null()).spawn().unwrap();
    let mut program = start();
    let connect = || {
        (0..200).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            Client::connect(&path).ok()
        })
    };
    let mut a = connect().expect("the socket opens");
    let mut b = Client::connect(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!start().wait().unwrap().success(), "a socket in use is not taken over");
    a.call(Method::CommandRun(CommandParams { command: "create.box".into(), ..Default::default() })).unwrap();
    let scene: SceneDto = b.get(Method::SceneGet(Empty {})).unwrap();
    assert_eq!(scene.nodes.len(), 1);
    drop(a);
    b.call(Method::Shutdown(Empty {})).unwrap();
    assert!(program.wait().unwrap().success());
}
