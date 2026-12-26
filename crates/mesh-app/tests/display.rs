//! Grid lines and the axis lines through the origin have a switch each, in every pane.

mod common;

use common::{App, difference};
use mesh_app::Settings;
use serde_json::{Value, json};
use std::path::Path;

const PANES: [&str; 4] = ["top", "persp", "front", "side"];

/// Clicks an entry of the Show menu of a pane.
fn show(app: &mut App, pane: &str, what: &str) {
    app.click(&format!("pane.{pane}.menu.show"));
    app.click(&format!("pane.{pane}.item.view.toggle:{what}"));
    app.key("Escape", &[]);
}

fn switches(app: &mut App, pane: &str) -> (bool, bool) {
    let d = app.pane(pane).display;
    (d["show_grid"].as_bool().unwrap(), d["show_axis_lines"].as_bool().unwrap())
}

fn with_profile(path: &Path) -> (App, Settings) {
    let mut app = App::new();
    let (settings, notice) = Settings::load(path, app.0.shell_mut());
    assert_eq!(notice, None);
    app.ok("ui.step", json!({"frames": 3}));
    (app, settings)
}

#[test]
fn each_pane_switches_grid_lines_and_axis_lines_by_hand() {
    let mut app = App::new();
    for pane in PANES {
        let others: Vec<_> = PANES.iter().filter(|p| **p != pane).collect();
        let before: Vec<_> = others.iter().map(|p| switches(&mut app, p)).collect();
        let mut shots = vec![];
        // Both, axes alone, neither, grid lines alone.
        for (what, now) in [("", (true, true)), ("grid", (false, true)), ("axis_lines", (false, false)), ("grid", (true, false))]
        {
            if !what.is_empty() {
                show(&mut app, pane, what);
            }
            assert_eq!(switches(&mut app, pane), now, "{pane}");
            app.pointer(json!({"action": "move", "at": {"widget": "status.message"}}));
            shots.push(app.screenshot(json!({"widget": format!("pane.{pane}")})));
        }
        for i in 0..4 {
            for j in 0..i {
                assert!(difference(&shots[i], &shots[j]) > 100, "{pane}: {i} and {j} look alike");
            }
        }
        assert_eq!(others.iter().map(|p| switches(&mut app, p)).collect::<Vec<_>>(), before, "only {pane} changes");
        show(&mut app, pane, "axis_lines");
    }
}

#[test]
fn the_axis_lines_have_a_command_a_key_and_a_reason_when_they_stay_hidden() {
    let mut app = App::new();
    app.run("keys.bind", json!({"keys": "Ctrl+Alt+G", "command": "view.toggle", "params": {"what": "axis_lines"}}));
    app.pointer(json!({"action": "move", "at": {"widget": "pane.front"}}));
    app.key("G", &["ctrl", "alt"]);
    assert_eq!((switches(&mut app, "front"), switches(&mut app, "persp")), ((true, false), (true, true)));
    app.run("display.grid", json!({"show_axes": false}));
    let said = app.run("view.toggle", json!({"what": "axis_lines", "pane": "front"}));
    assert!(said["message"].as_str().unwrap().contains("off in the Grid Settings"), "{said}");
    app.run("display.grid_toggle", json!({}));
    app.run("view.toggle", json!({"what": "grid", "pane": "front"}));
    let said = app.run("view.toggle", json!({"what": "grid", "pane": "front"}));
    assert!(said["message"].as_str().unwrap().contains("in all panes"), "{said}");
}

#[test]
fn the_switches_are_kept_and_an_old_profile_looks_as_it_did() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.json");
    let (mut app, mut settings) = with_profile(&path);
    show(&mut app, "top", "grid");
    show(&mut app, "front", "axis_lines");
    settings.save(app.0.shell()).unwrap();
    let (mut again, _) = with_profile(&path);
    let all = PANES.map(|p| switches(&mut again, p));
    assert_eq!(all, [(false, true), (true, true), (true, false), (true, true)]);

    // As versions before this one wrote it: one switch for both kinds of lines.
    let mut old: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    for pane in old["sections"]["workspace"]["display"].as_array_mut().unwrap() {
        pane[1].as_object_mut().unwrap().remove("show_axis_lines").unwrap();
    }
    std::fs::write(&path, old.to_string()).unwrap();
    let (mut app, _) = with_profile(&path);
    let all = PANES.map(|p| switches(&mut app, p));
    assert_eq!(all, [(false, false), (true, true), (true, true), (true, true)]);
}
