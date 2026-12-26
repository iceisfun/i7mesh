//! Help > Check for Updates by hand, against a release server on this machine.

mod common;
#[path = "../../mesh-update/tests/common/mod.rs"]
mod release;

use common::App;
use mesh_ui::AppRequest;
use mesh_update::Platform;
use release::{Answer, Installed, Server, good, pack};
use serde_json::json;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const P: Platform = Platform::LINUX;

fn text(app: &mut App) -> String {
    app.widget("dialog.updates.text").label
}

/// The updater works by the clock on the wall, the interface by its frames.
#[track_caller]
fn until(app: &mut App, what: &str, done: impl Fn(&mut App) -> bool) {
    let limit = Instant::now() + Duration::from_secs(30);
    while !done(app) {
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(5));
        app.ok("ui.step", json!({"frames": 1}));
    }
    // A window that changed takes a frame to find its size: a click before that can miss its button.
    app.ok("ui.step", json!({"frames": 3}));
}

fn app_with(installed: &Installed, server: &Server) -> App {
    let mut app = App::new();
    app.0.shell_mut().enable_updates(installed.updater(server.source()));
    app
}

#[test]
fn an_update_by_hand_from_the_menu_to_the_restart() {
    let (server, installed) = (Server::new(), Installed::new(P));
    let package = pack(P, &good(P, "0.1.7"));
    let blob = server.release(P, "0.1.7", &package);
    server.set(&blob, Answer::Hang(package.clone()));
    let mut app = app_with(&installed, &server);
    app.clicks(&["menu.help", "item.help.check_updates"]);
    until(&mut app, "an update is found", |a| text(a).contains("0.1.7 is available"));
    app.click("dialog.updates.install");
    until(&mut app, "the download is shown", |a| a.find("dialog.updates.progress").is_some());
    app.click("dialog.updates.cancel");
    until(&mut app, "it is offered again", |a| a.find("dialog.updates.install").is_some());
    server.set(&blob, Answer::Body(package));
    app.click("dialog.updates.install");
    // Work goes on meanwhile. The window moves its buttons when the download ends, so a key closes it.
    app.key("Escape", &[]);
    app.run("create.box", json!({}));
    until(&mut app, "it is installed", |a| a.find("status.update").is_some_and(|w| w.label.contains("Restart")));
    assert_eq!(installed.versions(), ["0.1.7", "0.1.7"]);
    assert!(app.ui().windows.is_empty(), "nobody is interrupted");

    // The unsaved box keeps the program from restarting until somebody decides.
    app.clicks(&["status.update", "dialog.updates.restart"]);
    assert_eq!(app.ui().windows, ["dialog.unsaved"]);
    app.click("dialog.unsaved.cancel");
    assert!(!app.0.asked().contains(&AppRequest::Restart) && app.scene().nodes.len() == 1);
    app.clicks(&["status.update", "dialog.updates.restart", "dialog.unsaved.save"]);
    assert_eq!(app.ui().windows, ["dialog.file"], "without a name there is nothing to restart with yet");
    assert!(!app.0.asked().contains(&AppRequest::Restart));
    app.click("dialog.file.cancel");
    let file = installed.dir.path().join("part.i7mesh");
    app.run("file.save_as", json!({"path": file}));
    app.clicks(&["status.update", "dialog.updates.restart"]);
    assert!(app.0.asked().contains(&AppRequest::Restart));
}

#[test]
fn the_start_looks_quietly_and_only_if_wanted() {
    let (server, installed) = (Server::new(), Installed::new(P));
    // Turned off by hand, in the window of the updates.
    let mut app = app_with(&installed, &server);
    app.run("help.check_updates", json!({}));
    until(&mut app, "no release", |a| text(a).contains("Nothing has been released"));
    app.click("dialog.updates.at_start");
    app.click("dialog.updates.close");
    let asked = server.asked().len();
    assert_eq!(app.run("preferences.get", json!({}))["data"]["preferences"]["check_updates"], false);
    app.0.shell_mut().check_updates_at_start();
    app.ok("ui.step", json!({"frames": 5}));
    assert_eq!(server.asked().len(), asked);

    // On again: a failure says nothing at all.
    app.run("preferences.set", json!({"check_updates": true}));
    let before = app.ui().status.message;
    app.0.shell_mut().check_updates_at_start();
    until(&mut app, "asked", |_| server.asked().len() > asked);
    std::thread::sleep(Duration::from_millis(50));
    app.ok("ui.step", json!({"frames": 5}));
    assert_eq!((app.ui().status.message, app.ui().windows.len()), (before, 0));
    assert!(app.find("status.update").is_none());

    // And a new version is a button, not a window in the way.
    server.release(P, "0.1.7", &pack(P, &good(P, "0.1.7")));
    app.0.shell_mut().check_updates_at_start();
    until(&mut app, "the button", |a| a.find("status.update").is_some_and(|w| w.label == "Update 0.1.7"));
    assert!(app.ui().windows.is_empty());
    assert_eq!(installed.versions(), ["0.1.5", "0.1.5"]);
}

#[test]
fn the_rest_of_the_help_menu() {
    let mut app = App::new();
    app.clicks(&["menu.help", "item.window.shortcuts"]);
    assert!(app.ui().windows.contains(&"dialog.shortcuts".to_owned()));
    app.key("Escape", &[]);
    app.clicks(&["menu.help", "item.window.about"]);
    assert_eq!(app.widget("dialog.about.version").label, format!("Version {}", mesh_control::version()));
    app.click("dialog.about.close");
    app.clicks(&["menu.help", "item.help.documentation"]);
    app.clicks(&["menu.help", "item.help.report_issue"]);
    let AppRequest::OpenUrl(issue) = app.0.asked().last().unwrap() else { panic!() };
    assert!(issue.starts_with("https://github.com/iceisfun/i7mesh/issues/new?body=") && issue.contains(mesh_control::version()));
    assert_eq!(app.0.asked()[0], AppRequest::OpenUrl("https://github.com/iceisfun/i7mesh#readme".into()));
}

/// The program itself, with a server it could reach.
#[test]
fn without_a_window_nothing_ever_asks_the_server() {
    let server = Server::new();
    let mut program = Command::new(env!("CARGO_BIN_EXE_i7mesh"))
        .arg("--headless")
        .env("I7MESH_TEST_RELEASE_PORT", server.port.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = program.stdin.take().unwrap();
    for (method, params) in [
        ("command.run", json!({"command": "help.check_updates"})),
        ("command.run", json!({"command": "help.install_update"})),
        ("ui.step", json!({"frames": 10})),
    ] {
        writeln!(input, "{}", json!({"id": 1, "method": method, "params": params})).unwrap();
    }
    drop(input);
    let out = program.wait_with_output().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    assert!(out.matches("Only the program in a window").count() >= 2, "{out}");
    assert_eq!(server.asked(), Vec::<String>::new());
}
