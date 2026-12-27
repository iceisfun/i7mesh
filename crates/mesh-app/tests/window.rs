//! The windowed application behind an offscreen renderer: the same `eframe::App`, without a desktop.

#[path = "../../mesh-update/tests/common/mod.rs"]
mod release;

use eframe::App as _;
use egui_kittest::Harness;
use mesh_app::{ControlAddress, WindowApp, serve};
use mesh_control::{Client, ControlError, HelloDto, Response, SceneDto, UiDto};
use mesh_ui::Shell;
use serde_json::{Value, json};
use std::sync::mpsc::channel;

struct Window {
    harness: Harness<'static, WindowApp>,
    tx: std::sync::mpsc::Sender<mesh_app::Incoming>,
    /// The window has asked to be closed.
    closed: bool,
}

impl Window {
    fn new() -> Self {
        Self::with(Shell::default())
    }
    fn with(shell: Shell) -> Self {
        let (tx, rx) = channel();
        let harness = Harness::builder()
            .with_size([1200.0, 800.0])
            // About real time, so that a press and its release stay a click.
            .with_step_dt(0.002)
            .wgpu()
            .build_eframe(move |cc| WindowApp::new(cc, shell, Some(rx)).expect("a wgpu renderer"));
        Window { harness, tx, closed: false }
    }

    fn step(&mut self) {
        self.harness.step();
        let out = &self.harness.output().viewport_output;
        self.closed |= out.values().any(|v| v.commands.contains(&egui::ViewportCommand::Close));
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, ControlError> {
        let line = json!({"id": 5, "method": method, "params": params}).to_string();
        let request = mesh_control::Request::parse(&line).map_err(|(_, e)| e)?;
        let (reply, answer) = channel::<Response>();
        self.tx.send(mesh_app::Incoming::Request { client: 1, request: Box::new(request), reply }).unwrap();
        for _ in 0..2000 {
            // eframe runs this hook before every frame; the harness leaves it out.
            let ctx = self.harness.ctx.clone();
            // The window of a scripted program is usually not the one in front.
            let mut raw = egui::RawInput { focused: false, ..Default::default() };
            self.harness.state_mut().raw_input_hook(&ctx, &mut raw);
            self.harness.input_mut().focused = raw.focused;
            self.harness.input_mut().events.extend(raw.events);
            self.step();
            if let Ok(r) = answer.try_recv() {
                return r.into_result();
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("{method} was not answered");
    }
}

#[test]
fn scripted_input_and_commands_reach_the_window() {
    let mut w = Window::new();
    let hello: HelloDto = serde_json::from_value(w.call("hello", json!({})).unwrap()).unwrap();
    assert_eq!(hello.mode, "windowed");
    w.call("ui.pointer", json!({"action": "click", "at": {"widget": "menu.create"}})).unwrap();
    w.call("ui.pointer", json!({"action": "click", "at": {"widget": "item.create.box"}})).unwrap();
    let scene: SceneDto = serde_json::from_value(w.call("scene.get", json!({})).unwrap()).unwrap();
    assert_eq!(scene.nodes[0].name, "Box1");
    w.call("command.run", json!({"command": "layout.single"})).unwrap();
    let ui: UiDto = serde_json::from_value(w.call("ui.state", json!({})).unwrap()).unwrap();
    assert_eq!(ui.panes.iter().filter(|p| p.rect.is_some()).count(), 1);
    assert_eq!(w.call("ui.resize", json!({"width": 500, "height": 500})).unwrap_err().code, "unsupported");
    assert_eq!(w.harness.state().shell().title(), "*Untitled - i7mesh");
}

#[test]
fn quitting_is_answered_before_the_window_closes() {
    for (method, params) in [("command.run", json!({"command": "file.quit"})), ("shutdown", json!({}))] {
        let mut w = Window::new();
        w.call(method, params).unwrap();
        assert!(!w.closed, "{method}");
        w.step();
        assert!(w.closed, "{method}");
    }
}

#[test]
fn a_restart_closes_the_window_and_a_page_opens_outside_of_it() {
    use mesh_update::{Platform, State};
    let p = Platform::LINUX;
    let (server, installed) = (release::Server::new(), release::Installed::new(p));
    server.release(p, "0.1.6", &release::pack(p, &release::good(p, "0.1.6")));
    let mut updater = installed.updater(server.source());
    updater.check(false);
    release::wait(&mut updater);
    updater.install().unwrap();
    assert_eq!(release::wait(&mut updater), State::Installed);
    let mut shell = Shell::default();
    shell.enable_updates(updater);
    let mut w = Window::with(shell);
    w.call("command.run", json!({"command": "help.documentation"})).unwrap();
    // The command went out in one of the frames of the answer.
    let said = w.call("ui.state", json!({})).unwrap()["status"]["message"].clone();
    assert!(said.as_str().unwrap().contains("github.com/iceisfun/i7mesh"), "{said}");
    w.call("command.run", json!({"command": "create.box"})).unwrap();
    w.call("command.run", json!({"command": "help.restart"})).unwrap();
    for _ in 0..5 {
        w.step();
    }
    assert!(!w.closed, "not over unsaved work");
    w.call("ui.pointer", json!({"action": "click", "at": {"widget": "dialog.unsaved.cancel"}})).unwrap();
    assert!(!w.closed);
    w.call("command.run", json!({"command": "help.restart", "params": {"discard": true}})).unwrap();
    w.step();
    assert!(w.closed);
}

#[test]
fn keys_work_in_a_window_without_the_focus() {
    let mut w = Window::new();
    let maximized = |w: &mut Window| w.call("ui.state", json!({})).unwrap()["maximized"].clone();
    w.call("ui.pointer", json!({"action": "move", "at": {"widget": "pane.front"}})).unwrap();
    w.call("ui.key", json!({"key": "Space"})).unwrap();
    assert_eq!(maximized(&mut w), "front");
    w.call("ui.key", json!({"key": "Space", "action": "press"})).unwrap();
    w.call("ui.step", json!({"frames": 3})).unwrap();
    w.call("ui.key", json!({"key": "Space", "action": "release"})).unwrap();
    assert_eq!(maximized(&mut w), Value::Null, "a key can be held across requests");
}

#[test]
fn both_hosts_draw_the_same_interface() {
    let mut w = Window::new();
    w.call("command.run", json!({"command": "create.box"})).unwrap();
    let window = w.harness.render().unwrap();
    let mut h = mesh_app::Headless::new([1200.0, 800.0], 1.0, mesh_app::Adapter::Auto).unwrap();
    let run = json!({"id": 1, "method": "command.run", "params": {"command": "create.box"}}).to_string();
    h.call(mesh_control::Request::parse(&run).unwrap().method).unwrap();
    let headless = h.image().unwrap();
    assert_eq!(window.dimensions(), headless.dimensions());
    let far = window.pixels().zip(headless.pixels()).filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 8)).count();
    assert!(far < 200, "{far} pixels differ");
}

#[cfg(unix)]
#[test]
fn a_live_file_is_never_replaced_by_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "keep").unwrap();
    assert!(serve(&ControlAddress::Unix(path.clone()), || {}).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep");
    assert!(Client::connect(&path).is_err());
}

#[test]
fn an_edit_ends_with_the_client_that_began_it() {
    let begin = json!({"command": "transform.move", "params": {"delta": [1, 0, 0]}});
    let mut w = Window::new();
    w.call("command.run", json!({"command": "create.box"})).unwrap();
    w.call("session.begin", begin.clone()).unwrap();
    w.tx.send(mesh_app::Incoming::Left(2)).unwrap();
    assert_eq!(w.call("command.run", json!({"command": "create.box"})).unwrap_err().code, "busy", "somebody else left");
    w.tx.send(mesh_app::Incoming::Left(1)).unwrap();
    w.call("command.run", json!({"command": "create.box"})).unwrap();
    let scene: SceneDto = serde_json::from_value(w.call("scene.get", json!({})).unwrap()).unwrap();
    assert_eq!((scene.nodes.len(), scene.nodes[0].translate[0]), (2, 0.0));
}

#[cfg(unix)]
#[test]
fn a_closed_socket_ends_its_edit_without_a_window() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("control");
    let requests = serve(&ControlAddress::Unix(path.clone()), || {}).unwrap();
    let client = std::thread::spawn(move || {
        let run = |c: &mut Client, method: &str, params: Value| {
            c.call(serde_json::from_value(json!({"method": method, "params": params})).unwrap())
        };
        let mut first = Client::connect(&path).unwrap();
        run(&mut first, "command.run", json!({"command": "create.box"})).unwrap();
        run(&mut first, "session.begin", json!({"command": "transform.move", "params": {"delta": [1, 0, 0]}})).unwrap();
        let mut second = Client::connect(&path).unwrap();
        let busy = run(&mut second, "command.run", json!({"command": "create.box"})).is_err();
        drop(first);
        // The end of a connection is noticed a moment later.
        let mut after = false;
        for _ in 0..200 {
            after = run(&mut second, "command.run", json!({"command": "create.box"})).is_ok();
            if after {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        run(&mut second, "shutdown", json!({})).unwrap();
        (busy, after)
    });
    let mut h = mesh_app::Headless::new([800.0, 600.0], 1.0, mesh_app::Adapter::Auto).unwrap();
    h.serve(&requests, |_| {});
    assert_eq!(client.join().unwrap(), (true, true));
}

/// The window goes on while a boolean is computed, and Escape stops it.
#[test]
fn a_dense_boolean_does_not_hold_up_the_window() {
    let mut w = Window::new();
    let sphere = |x: &str| json!({"radius": "1 cm", "segments": 200, "rings": 120, "position": [x, "3 mm", "2 mm"]});
    for x in ["0 mm", "4 mm"] {
        w.call("command.run", json!({"command": "create.sphere", "params": sphere(x)})).unwrap();
    }
    let on = json!({"nodes": ["Sphere1", "Sphere2"]});
    let union = |wait: bool| json!({"command": "mesh.boolean_union", "targets": on, "wait": wait});
    let nodes = |w: &mut Window| w.call("scene.get", json!({})).unwrap()["nodes"].as_array().unwrap().len();
    assert_eq!(w.call("command.run", union(false)).unwrap()["pending"], true);
    let ui = w.call("ui.state", json!({})).unwrap();
    assert_eq!((&ui["work"]["label"], &ui["work"]["of"]), (&json!("Union"), &json!(1)), "{ui}");
    w.call("ui.key", json!({"key": "Escape"})).unwrap();
    let ui = w.call("ui.state", json!({})).unwrap();
    assert_eq!((&ui["work"], &ui["status"]["message"]), (&Value::Null, &json!("Cancelled Union")));
    assert_eq!(nodes(&mut w), 2);
    // The answer has the result, and there were frames meanwhile.
    let line = json!({"id": 5, "method": "command.run", "params": union(true)}).to_string();
    let request = mesh_control::Request::parse(&line).unwrap();
    let (reply, answer) = channel::<Response>();
    w.tx.send(mesh_app::Incoming::Request { client: 1, request: Box::new(request), reply }).unwrap();
    let mut frames = 0;
    let r = loop {
        w.step();
        frames += usize::from(w.harness.state().shell().is_working());
        if let Ok(r) = answer.try_recv() {
            break r.into_result().unwrap();
        }
        assert!(frames < 100_000);
    };
    assert_eq!((&r["message"], &r["changed"]), (&json!("Union: Sphere1 with Sphere2"), &json!(true)), "{r}");
    assert!(r.get("pending").is_none() && frames > 3, "{frames} frames");
    assert_eq!(nodes(&mut w), 1);
}
