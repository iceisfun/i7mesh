//! Panels, menus, keys and layouts, used the way a person does.

mod common;
use common::App;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Lets time pass with nothing happening.
fn wait(app: &mut App, seconds: f64) {
    app.ok("ui.step", json!({"frames": (seconds / 0.02).ceil() as u32, "seconds": 0.02}));
}
fn hold(app: &mut App, key: &str, action: &str) {
    app.ok("ui.key", json!({"key": key, "action": action}));
}
fn over(app: &mut App, pane: &str) {
    app.pointer(json!({"action": "move", "at": {"widget": format!("pane.{pane}")}}));
}
fn right(app: &mut App, action: &str, at: Value, modifiers: &[&str]) {
    app.pointer(json!({"action": action, "button": "right", "at": at, "modifiers": modifiers}));
}
fn paths(app: &mut App) -> Vec<String> {
    app.scene().nodes.into_iter().map(|n| n.path).collect()
}
/// Three boxes in a row.
fn boxes() -> App {
    let mut app = App::new();
    for x in [-0.04, 0.0, 0.04] {
        app.run("create.box", json!({"position": [x, 0, 0]}));
    }
    app
}

#[test]
fn panes_keep_their_place_when_the_selection_changes() {
    let mut app = App::new();
    let place = |app: &mut App| app.ui().panes.into_iter().map(|p| p.rect).collect::<Vec<_>>();
    let before = place(&mut app);
    for command in ["create.cylinder", "create.torus", "create.box"] {
        app.run(command, json!({}));
        wait(&mut app, 0.1);
        assert_eq!(place(&mut app), before, "after {command}");
    }
    for section in ["history", "object"] {
        app.click(&format!("channel.section.{section}"));
        wait(&mut app, 0.5);
        assert_eq!(place(&mut app), before, "with {section} open");
    }
}

#[test]
fn space_is_a_tap_or_a_hold() {
    let mut app = App::new();
    over(&mut app, "front");
    hold(&mut app, "Space", "press");
    wait(&mut app, 0.1);
    assert!(app.ui().windows.is_empty(), "too short for the hotbox");
    hold(&mut app, "Space", "release");
    assert_eq!(app.ui().maximized.as_deref(), Some("front"));
    app.key("Space", &[]);
    assert_eq!(app.ui().maximized, None);

    hold(&mut app, "Space", "press");
    wait(&mut app, 0.4);
    assert_eq!(app.ui().windows, ["hotbox"]);
    app.clicks(&["hotbox.menu.create", "hotbox.item.create.box"]);
    assert_eq!(app.scene().nodes.len(), 1);
    app.clicks(&["hotbox.menu.recent", "hotbox.recent.0"]);
    assert_eq!(app.scene().nodes.len(), 2, "the last command again");
    app.click("hotbox.view.top");
    assert_eq!(app.pane("front").preset, "top", "the pane under the pointer");
    hold(&mut app, "Space", "release");
    assert!(app.ui().windows.is_empty());
    assert_eq!(app.ui().maximized, None, "a hold does not maximize");

    // From the menu it has no key to wait for.
    app.run("window.hotbox", json!({}));
    app.click("hotbox.layout.single");
    assert!(app.ui().windows.is_empty());
    assert_eq!(app.ui().panes.iter().filter(|p| p.rect.is_some()).count(), 1);
}

#[test]
fn the_right_button_marks_by_direction() {
    let mut app = boxes();
    let at = json!({"node": "Box2", "pane": "persp"});
    let to = |x: f64, y: f64| json!({"node": "Box2", "pane": "persp", "offset": [x, y]});
    // Fast, before anything is drawn.
    right(&mut app, "press", at.clone(), &[]);
    right(&mut app, "move", to(-60.0, 0.0), &[]);
    right(&mut app, "release", to(-60.0, 0.0), &[]);
    let s = app.selection();
    assert_eq!((s.mode.as_str(), s.names), ("vertex", vec!["Box2".to_owned()]), "works on what is under the pointer");

    // Slow, with the menu on screen.
    right(&mut app, "press", at.clone(), &[]);
    assert!(app.find("mark.select.mode:face").is_none());
    wait(&mut app, 0.3);
    app.widget("mark.select.mode:face");
    let uv = app.widget("mark.select.uv_mode");
    assert!(!uv.enabled && uv.reason.is_some());
    right(&mut app, "move", to(0.0, 60.0), &[]);
    right(&mut app, "release", to(0.0, 60.0), &[]);
    assert_eq!(app.selection().mode, "face");
    assert!(app.find("mark.select.mode:face").is_none());

    // Back to the middle, or Escape: nothing.
    right(&mut app, "press", at.clone(), &[]);
    wait(&mut app, 0.3);
    right(&mut app, "move", to(-60.0, 0.0), &[]);
    right(&mut app, "move", at.clone(), &[]);
    right(&mut app, "release", at.clone(), &[]);
    right(&mut app, "press", at.clone(), &[]);
    right(&mut app, "move", to(-60.0, 0.0), &[]);
    app.key("Escape", &[]);
    right(&mut app, "release", to(-60.0, 0.0), &[]);
    assert_eq!(app.selection().mode, "face");
    assert!(app.ui().windows.is_empty());

    // Unfinished or impossible directions say why.
    right(&mut app, "press", at.clone(), &[]);
    right(&mut app, "move", to(60.0, 0.0), &[]);
    right(&mut app, "release", to(60.0, 0.0), &[]);
    assert_eq!((app.ui().status.level.as_str(), app.selection().mode.as_str()), ("warning", "face"));

    // Shift edits.
    app.run("select.mode", json!({"mode": "object"}));
    app.run("select.set", json!({"items": {"nodes": ["Box2"]}}));
    right(&mut app, "press", at.clone(), &["shift"]);
    right(&mut app, "move", to(0.0, 60.0), &["shift"]);
    right(&mut app, "release", to(0.0, 60.0), &["shift"]);
    assert_eq!(paths(&mut app), ["Box1", "Box3"]);
}

#[test]
fn a_right_click_opens_a_labeled_list() {
    let mut app = boxes();
    let at = json!({"node": "Box1", "pane": "persp"});
    right(&mut app, "click", at.clone(), &[]);
    assert_eq!(app.ui().windows, ["context"]);
    assert_eq!(app.selection().names, ["Box1"]);
    app.key("W", &[]);
    assert_eq!(app.ui().tool, "tool.select", "an open menu keeps the keys");
    app.key("Escape", &[]);
    assert!(app.ui().windows.is_empty());
    right(&mut app, "click", at, &[]);
    app.click("context.item.edit.delete");
    assert_eq!(paths(&mut app), ["Box2", "Box3"]);
    assert!(app.ui().windows.is_empty());
}

#[test]
fn outliner_rows_are_renamed_moved_and_nested() {
    let mut app = boxes();
    let row = |name: &str, v: f64| json!({"widget": format!("outliner.{name}"), "anchor": [0.3, v]});
    // Before, after, into.
    app.drag(row("Box3", 0.5), row("Box1", 0.1), &[]);
    assert_eq!(paths(&mut app), ["Box3", "Box1", "Box2"]);
    app.drag(row("Box3", 0.5), row("Box2", 0.9), &[]);
    assert_eq!(paths(&mut app), ["Box1", "Box2", "Box3"]);
    let before = app.node("Box2").world_matrix;
    app.drag(row("Box2", 0.5), row("Box1", 0.5), &[]);
    assert_eq!(paths(&mut app).len(), 3);
    let inner = app.node("Box2");
    assert_eq!((inner.parent, &inner.world_matrix), (Some(app.node("Box1").id), &before), "it stays where it is");
    let inner = inner.path;
    assert_eq!(app.history().undo.len(), 6, "one step per drop");

    // A parent cannot go below its own child.
    app.drag(row("Box1", 0.5), row(&inner, 0.5), &[]);
    assert_eq!(app.node("Box1").parent, None);
    assert_eq!(app.ui().status.level, "error");

    app.click("outliner.Box1.expand");
    assert!(app.find(&format!("outliner.{inner}")).is_none(), "closed");
    app.click("outliner.Box1.expand");
    app.widget(&format!("outliner.{inner}"));

    // Escape during a drag; then out again, below everything.
    app.pointer(json!({"action": "press", "at": row(&inner, 0.5)}));
    app.pointer(json!({"action": "move", "at": row("Box3", 0.1)}));
    app.key("Escape", &[]);
    app.pointer(json!({"action": "release", "at": row("Box3", 0.1)}));
    assert!(app.node("Box2").parent.is_some());
    app.drag(row(&inner, 0.5), json!({"widget": "outliner.Box3", "offset": [0, 80]}), &[]);
    assert_eq!(paths(&mut app), ["Box1", "Box3", "Box2"]);

    // Names: double click, F2, Escape.
    app.pointer(json!({"action": "double_click", "at": row("Box3", 0.5)}));
    app.key("A", &["ctrl"]);
    app.ok("ui.text", json!({"text": "Lid"}));
    app.key("Enter", &[]);
    assert_eq!(paths(&mut app), ["Box1", "Lid", "Box2"]);
    assert_eq!(app.history().undo.last().map(String::as_str), Some("Rename to Lid"));
    app.click("outliner.Box1");
    app.key("F2", &[]);
    assert!(app.ui().text_focus);
    app.ok("ui.text", json!({"text": "wrong"}));
    app.key("Escape", &[]);
    assert!(!app.ui().text_focus && app.find("outliner.Box1").is_some());

    app.click("panel.outliner.filter");
    app.ok("ui.text", json!({"text": "li"}));
    assert!(app.find("outliner.Lid").is_some() && app.find("outliner.Box1").is_none());
}

#[test]
fn channel_labels_scrub_as_one_step() {
    let mut app = boxes();
    let label = json!({"widget": "channel.tx.scrub"});
    let right_by = |x: f64| json!({"widget": "channel.tx.scrub", "offset": [x, 0]});
    app.run("select.set", json!({"items": {"nodes": ["Box1", "Box2"]}}));
    app.widget("channel.tx.mixed");
    let steps = app.history().undo.len();
    app.pointer(json!({"action": "press", "at": label}));
    app.pointer(json!({"action": "move", "at": right_by(20.0)}));
    app.pointer(json!({"action": "move", "at": right_by(40.0)}));
    let moved = app.node("Box2").translate[0];
    assert!(moved > 1e-4, "{moved}");
    assert_eq!(app.history().undo.len(), steps, "still a preview");
    app.pointer(json!({"action": "release", "at": right_by(40.0)}));
    assert_eq!(app.history().undo.len(), steps + 1);
    assert!((app.node("Box1").translate[0] - (moved - 0.04)).abs() < 1e-9, "all selected objects, by the same amount");
    app.key("Z", &["ctrl"]);
    assert_eq!(app.node("Box2").translate[0], 0.0);

    app.pointer(json!({"action": "press", "at": label}));
    app.pointer(json!({"action": "move", "at": right_by(40.0)}));
    app.key("Escape", &[]);
    assert_eq!(app.node("Box2").translate[0], 0.0);
    app.pointer(json!({"action": "release", "at": right_by(40.0)}));
    assert_eq!((app.node("Box2").translate[0], app.history().undo.len()), (0.0, steps));

    // Creation parameters, while the shape has them.
    app.drag(
        json!({"widget": "channel.input.width.scrub"}),
        json!({"widget": "channel.input.width.scrub", "offset": [40, 0]}),
        &[],
    );
    let b = app.node("Box2").bounds.unwrap();
    assert!(b[1][0] - b[0][0] > 0.0201, "{b:?}");
}

#[test]
fn the_shelf_takes_commands_from_menus() {
    let mut app = App::new();
    app.click("shelf.tab.4");
    assert!(app.find("shelf.4.0").is_none());
    app.click("menu.create");
    app.pointer(json!({"action": "press", "button": "middle", "at": {"widget": "item.create.box"}}));
    app.pointer(json!({"action": "move", "at": {"widget": "shelf"}}));
    app.pointer(json!({"action": "release", "button": "middle", "at": {"widget": "shelf"}}));
    assert!(app.scene().nodes.is_empty(), "dragging creates nothing");
    app.key("Escape", &[]);
    app.click("shelf.4.0");
    assert_eq!(app.scene().nodes.len(), 1);

    // Pinned settings stay when the defaults change.
    right(&mut app, "click", json!({"widget": "shelf.4.0"}), &[]);
    app.click("shelf.context.pin");
    app.run("window.options", json!({"command": "create.box"}));
    app.enter("options.create.box.field.width", "50 mm");
    app.click("options.create.box.save");
    app.click("options.create.box.close");
    app.click("shelf.4.0");
    let width = |app: &mut App, n: &str| app.node(n).bounds.map(|b| ((b[1][0] - b[0][0]) * 1e3).round()).unwrap();
    assert_eq!(width(&mut app, "Box2"), 20.0);
    app.run("create.box", json!({}));
    assert_eq!(width(&mut app, "Box3"), 50.0);

    right(&mut app, "click", json!({"widget": "shelf.4.0"}), &[]);
    let left = app.widget("shelf.context.left");
    assert!(!left.enabled && left.reason.is_some());
    app.click("shelf.context.remove");
    assert!(app.find("shelf.4.0").is_none());
}

#[test]
fn keys_are_looked_up_and_changed() {
    let mut app = App::new();
    app.clicks(&["menu.help", "item.window.shortcuts"]);
    app.click("dialog.shortcuts.filter");
    app.ok("ui.text", json!({"text": "rotate"}));
    app.widget("dialog.shortcuts.keys.E");
    assert!(app.find("dialog.shortcuts.keys.W").is_none());
    assert_eq!(app.ui().tool, "tool.select", "typing the search ran nothing");

    app.click("dialog.shortcuts.keys.E");
    app.key("W", &[]);
    let asked = app.widget("dialog.shortcuts.capture").label;
    assert!(asked.contains("Move"), "{asked}");
    app.click("dialog.shortcuts.keep");
    app.click("dialog.shortcuts.keys.E");
    app.key("K", &["ctrl"]);
    app.click("dialog.shortcuts.close");
    app.key("E", &[]);
    assert_eq!(app.ui().tool, "tool.select", "the old key is free");
    app.key("K", &["ctrl"]);
    assert_eq!(app.ui().tool, "tool.rotate");
    let e = app.call("command.run", json!({"command": "keys.bind", "params": {"keys": "W", "command": "create.box"}}));
    assert!(e.is_err(), "taking over a key needs consent");
    app.run("keys.reset", json!({}));
    app.key("W", &[]);
    assert_eq!(app.ui().tool, "tool.move");
}

#[test]
fn typing_never_runs_shortcuts() {
    let mut app = boxes();
    let scene = paths(&mut app);
    let steps = app.history().undo.len();
    for (window, field) in [
        (None, "panel.outliner.filter"),
        (None, "channel.tx"),
        (None, "channel.name"),
        (Some("options.create.torus"), "options.create.torus.field.radius"),
        (Some("dialog.shortcuts"), "dialog.shortcuts.filter"),
    ] {
        match window {
            Some("dialog.shortcuts") => drop(app.run("window.shortcuts", json!({}))),
            Some(_) => drop(app.run("window.options", json!({"command": "create.torus"}))),
            None => {}
        }
        app.click(field);
        assert!(app.ui().text_focus, "{field}");
        for (key, m) in [("W", &[][..]), ("Delete", &[]), ("G", &[]), ("Space", &[]), ("F8", &[]), ("D", &["ctrl"]), ("X", &[])] {
            app.key(key, m);
        }
        let ui = app.ui();
        assert_eq!((ui.tool.as_str(), ui.maximized), ("tool.select", None), "{field}");
        assert_eq!(app.selection().mode, "object", "{field}");
        app.key("Escape", &[]);
        let ui = app.ui();
        assert!(!ui.text_focus, "{field}");
        assert_eq!(ui.windows, Vec::from_iter(window), "Escape in a field leaves the window open");
        if window.is_some() {
            app.key("Escape", &[]);
            assert!(app.ui().windows.is_empty(), "the next one closes {field}");
        }
    }
    assert_eq!((paths(&mut app), app.history().undo.len()), (scene.clone(), steps));

    // A question keeps every key to itself.
    app.run("select.clear", json!({}));
    app.key("N", &["ctrl"]);
    assert_eq!(app.ui().windows.last().map(String::as_str), Some("dialog.unsaved"));
    app.key("W", &[]);
    app.key("Z", &["ctrl"]);
    assert_eq!((app.ui().tool.as_str(), paths(&mut app)), ("tool.select", scene));
    app.key("Escape", &[]);
    app.click("pane.front");
    app.key("W", &[]);
    assert_eq!(app.ui().tool, "tool.move");
}

#[test]
fn held_and_latched_keys_snap_the_move() {
    let mut app = App::new();
    app.run("create.box", json!({"position": ["1.3 mm", "0 mm", 0]}));
    app.key("W", &[]);
    over(&mut app, "front");
    let drag = |app: &mut App| {
        app.drag(
            json!({"widget": "pane.front.gizmo.axis_x"}),
            json!({"widget": "pane.front.gizmo.axis_x", "offset": [23, 0]}),
            &[],
        );
        app.node("Box1").translate[0]
    };
    let off = |x: f64| (x / 0.002 - (x / 0.002).round()).abs();
    let free = drag(&mut app);
    assert!(off(free) > 1e-3, "{free}");
    hold(&mut app, "X", "press");
    assert_eq!(app.widget("status.snap.grid").value, true);
    let snapped = drag(&mut app);
    assert!(off(snapped) < 1e-6 && snapped > free, "{snapped}");
    hold(&mut app, "X", "release");
    assert_eq!(app.widget("status.snap.grid").value, false);
    app.click("status.snap.grid");
    let latched = drag(&mut app);
    assert!(off(latched) < 1e-6 && latched > snapped, "{latched}");
    app.click("status.snap.grid");

    // D drags the pivot and leaves the object.
    let before = app.node("Box1");
    hold(&mut app, "D", "press");
    drag(&mut app);
    hold(&mut app, "D", "release");
    let after = app.node("Box1");
    assert_eq!(after.bounds, before.bounds);
    assert_ne!(after.pivot, before.pivot);
}

#[test]
fn layouts_palettes_and_preferences_survive_a_restart() {
    let mut app = App::new();
    let shown =
        |app: &mut App| app.ui().panes.into_iter().filter(|p| p.rect.is_some()).map(|p| p.id).collect::<HashSet<_>>().len();
    for (layout, panes) in [("single", 1), ("two_side", 2), ("two_stacked", 2), ("four", 4)] {
        app.click(&format!("tool.layout.{layout}"));
        assert_eq!(shown(&mut app), panes, "{layout}");
    }
    app.click("tool.layout.two_stacked");
    app.run("view.toggle", json!({"what": "xray", "pane": "persp"}));
    app.run("window.tear_off", json!({"menu": "mesh"}));
    app.run("window.preferences", json!({}));
    app.click("dialog.preferences.category.manipulators");
    app.enter("dialog.preferences.field.handle_size", "120");
    app.click("dialog.preferences.close");
    app.run("display.grid", json!({"major_every": 0.02}));
    wait(&mut app, 0.1);
    let profile = app.0.shell().profile();
    let text = serde_json::to_string(&profile).unwrap();

    let mut next = App::new();
    let bad = next.0.shell_mut().apply_profile(serde_json::from_str(&text).unwrap());
    assert!(bad.is_empty(), "{bad:?}");
    wait(&mut next, 0.1);
    assert_eq!(shown(&mut next), 2);
    assert_eq!(next.ui().windows, ["palette.mesh"]);
    assert_eq!(next.pane("persp").display["xray"], true);
    assert_eq!(serde_json::to_value(next.0.shell().profile()).unwrap(), serde_json::to_value(&profile).unwrap());
}

#[test]
fn a_view_is_saved_as_a_picture() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view.png");
    app.run("file.capture_view", json!({"path": path, "scale": 2}));
    let rect = app.pane("persp").rect.unwrap();
    let img = image::open(&path).unwrap().to_rgba8();
    assert!((f64::from(img.width()) - f64::from(rect.width) * 2.0).abs() <= 2.0);
    let first = *img.get_pixel(0, 0);
    let box_pixels = img.pixels().filter(|p| **p != first).count();
    assert!(box_pixels > 1000 && box_pixels < img.pixels().len(), "{box_pixels}");
    assert!(
        app.call("command.run", json!({"command": "file.capture_view", "params": {"path": path}})).is_err(),
        "no silent overwrite"
    );
}

#[test]
fn every_control_has_one_id_and_disabled_ones_a_reason() {
    let mut app = boxes();
    app.run("window.options", json!({"command": "create.torus"}));
    app.run("window.shortcuts", json!({}));
    app.run("window.preferences", json!({"page": "viewport"}));
    app.run("window.tear_off", json!({"menu": "edit_mesh"}));
    app.run("window.hotbox", json!({}));
    let all: Vec<mesh_control::WidgetDto> = app.get("ui.widgets", json!({}));
    let mut seen = HashSet::new();
    for w in &all {
        assert!(seen.insert(w.id.clone()), "{} is there twice", w.id);
        assert!(w.enabled || w.reason.as_deref().is_some_and(|r| r.len() > 5), "{} does not say why", w.id);
        assert!(!w.label.is_empty(), "{} has no label", w.id);
    }
    assert!(all.len() > 150, "{}", all.len());
}

#[test]
fn option_labels_scrub_the_preview() {
    let mut app = App::new();
    app.run("window.options", json!({"command": "create.box"}));
    let label = "options.create.box.field.width.scrub";
    let width = |app: &mut App| app.node("Box1").bounds.map(|b| b[1][0] - b[0][0]).unwrap();
    let before = width(&mut app);
    app.drag(json!({"widget": label}), json!({"widget": label, "offset": [50, 0]}), &[]);
    let after = width(&mut app);
    assert!(after > before + 1e-4, "{before} {after}");
    assert!(app.history().undo.is_empty(), "still a preview");
    app.click("options.create.box.create");
    assert_eq!((app.history().undo.len(), width(&mut app)), (1, after));
}

#[test]
fn the_middle_button_can_be_set_to_move_the_camera() {
    let mut app = App::new();
    let drag = |app: &mut App| {
        let from = json!({"widget": "pane.persp"});
        app.pointer(
            json!({"action": "drag", "button": "middle", "at": from, "to": {"widget": "pane.persp", "offset": [40, 10]}}),
        );
        app.pane("persp").eye
    };
    let start = app.pane("persp").eye;
    assert_eq!(drag(&mut app), start);
    let commands: Vec<mesh_control::CommandDto> = app.get("command.list", json!({"prefix": "preferences.set"}));
    let navigation = commands[0].params.iter().find(|p| p.name == "navigation").unwrap();
    let choices: Vec<String> = serde_json::from_value(navigation.kind["choices"].clone()).unwrap();
    let other = choices.iter().find(|c| json!(c) != navigation.default).unwrap();
    app.run("preferences.set", json!({"navigation": other}));
    assert_ne!(drag(&mut app), start);
}
