//! Preferences and the Hotkey Editor, used the way a person does.

mod common;
use common::{App, difference};
use mesh_control::*;
use serde_json::{Value, json};

const PAGES: [&str; 8] = ["interface", "viewport", "navigation", "manipulators", "selection", "units", "files", "export"];

fn field(name: &str) -> String {
    format!("dialog.preferences.field.{name}")
}
fn page(app: &mut App, page: &str) {
    app.run("window.preferences", json!({"page": page}));
}
/// A choice from a list.
#[track_caller]
fn choose(app: &mut App, name: &str, value: &str) {
    app.click(&field(name));
    app.click(&format!("{}:{value}", field(name)));
}
#[track_caller]
fn pref(app: &mut App, name: &str) -> Value {
    app.run("preferences.get", json!({}))["data"]["preferences"][name].clone()
}
fn changed(app: &mut App) -> Value {
    app.run("preferences.get", json!({}))["data"]["changed"].clone()
}
fn keys_of(app: &mut App, command: &str) -> Vec<String> {
    app.get::<Vec<CommandDto>>("command.list", json!({"prefix": command}))
        .into_iter()
        .find(|c| c.id == command)
        .unwrap()
        .shortcuts
}
fn hold(app: &mut App, key: &str, action: &str) {
    app.ok("ui.key", json!({"key": key, "action": action}));
}
fn wait(app: &mut App, seconds: f64) {
    app.ok("ui.step", json!({"frames": (seconds / 0.02).ceil() as u32, "seconds": 0.02}));
}
fn drag_pane(app: &mut App, button: &str, modifiers: &[&str]) -> (Value, Value) {
    let look = |app: &mut App| {
        let p = app.pane("persp");
        (json!([p.eye, p.focus, p.height]), json!(p.focus))
    };
    let before = look(app);
    app.pointer(json!({"action": "drag", "button": button, "modifiers": modifiers, "at": {"widget": "pane.persp"},
        "to": {"widget": "pane.persp", "offset": [40, 10]}}));
    app.key("Escape", &[]);
    let after = look(app);
    if before.0 == after.0 { (json!("still"), json!(null)) } else { (json!("moved"), json!(before.1 != after.1)) }
}

#[test]
fn the_window_opens_from_both_menus_and_fits_small_screens() {
    for (w, h) in [(640, 400), (1024, 768), (1400, 880)] {
        let mut app = App::new();
        app.ok("ui.resize", json!({"width": w, "height": h}));
        for (menu, window) in [
            ("menu.edit", "preferences"),
            ("menu.window", "preferences"),
            ("menu.edit", "shortcuts"),
            ("menu.window", "shortcuts"),
        ] {
            if h < 700 {
                // The menu is longer than the window there, and scrolls.
                app.run(&format!("window.{window}"), json!({}));
            } else {
                app.clicks(&[menu, &format!("item.window.{window}")]);
            }
            let r = app.widget(&format!("dialog.{window}")).rect;
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.x + r.width <= w as f32 && r.y + r.height <= h as f32,
                "{w}x{h} {window} {r:?}"
            );
            if window == "preferences" {
                for p in PAGES {
                    app.click(&format!("dialog.preferences.category.{p}"));
                    let all: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "dialog.preferences."}));
                    assert!(all.iter().any(|w| w.id.contains(".field.")), "{p}");
                    for c in all.iter().map(|w| &w.rect) {
                        assert!(c.x >= r.x && c.x + c.width <= r.x + r.width + 0.5, "{w}x{h} {p}: {c:?} in {r:?}");
                    }
                }
            }
            app.click(&format!("dialog.{window}.close"));
            assert!(app.ui().windows.is_empty());
        }
    }
}

#[test]
fn everything_of_the_main_window_is_on_a_small_screen() {
    let mut app = App::new();
    app.ok("ui.resize", json!({"width": 1024, "height": 700}));
    let all: Vec<WidgetDto> = app.get("ui.widgets", json!({}));
    for w in &all {
        let (r, id) = (&w.rect, &w.id);
        assert!(r.x >= 0.0 && r.x + r.width <= 1024.5 && r.y + r.height <= 700.5, "{id} is off the window: {r:?}");
    }
    for part in
        ["channel.name", "status.unit", "shelf.0.0", "tool.layout.four", "pane.persp", "panel.outliner.filter", "menu.help"]
    {
        if part != "channel.name" {
            app.widget(part);
        }
    }
}

#[test]
fn the_interface_changes_at_once() {
    let mut app = App::new();
    page(&mut app, "interface");
    let dark = app.screenshot(json!({}));
    choose(&mut app, "theme", "light");
    let light = app.screenshot(json!({}));
    assert!(difference(&dark, &light) > 200_000);
    let bar = |i: &image::RgbaImage| i.get_pixel(1200, 5).0;
    assert!(bar(&light)[0] > 180 && bar(&dark)[0] < 80, "{:?} {:?}", bar(&light), bar(&dark));
    choose(&mut app, "theme", "high_contrast");
    assert_eq!(bar(&app.screenshot(json!({})))[..3], [0, 0, 0]);
    choose(&mut app, "theme", "dark");
    app.enter(&field("accent"), "#40a0ff");
    assert_eq!(pref(&mut app, "accent"), "#40a0ff");
    let blue = app.screenshot(json!({})).pixels().filter(|p| p.0[..3] == [0x40, 0xa0, 0xff]).count();
    assert!(blue > 100, "{blue}");
    app.enter(&field("accent"), "blue");
    let status = app.ui().status;
    assert_eq!((status.level.as_str(), pref(&mut app, "accent")), ("error", json!("#40a0ff")), "{status:?}");

    // Twice the size, and the same picture size.
    let before = app.ui();
    app.enter(&field("ui_scale"), "2");
    let now = app.ui();
    assert_eq!((now.pixels_per_point, now.size), (before.pixels_per_point * 2.0, [700.0, 440.0]));
    assert_eq!(app.screenshot(json!({})).dimensions(), (1400, 880));
    app.click("dialog.preferences.field.ui_scale");
    app.key("Escape", &[]);
    app.key("0", &["ctrl"]);
    assert_eq!(app.ui().size, before.size);
    app.key("Equals", &["ctrl"]);
    assert_eq!(pref(&mut app, "ui_scale"), 1.1);
    app.key("Minus", &["ctrl"]);
    assert_eq!(pref(&mut app, "ui_scale"), 1.0);

    // No scale makes the program unusable.
    app.run("preferences.set", json!({"ui_scale": 3}));
    let ui = app.ui();
    assert!(ui.size[0] >= 639.0 && ui.size[1] >= 399.0 && ui.pixels_per_point < 2.3, "{ui:?}");
    assert!(app.call("command.run", json!({"command": "preferences.set", "params": {"ui_scale": 30}})).is_err());
}

#[test]
fn colors_and_the_grid_of_the_panes_change() {
    let mut app = App::new();
    page(&mut app, "viewport");
    app.click("dialog.preferences.close");
    let ground = |app: &mut App| app.screenshot(json!({"widget": "pane.persp"})).get_pixel(5, 40).0;
    let before = ground(&mut app);
    page(&mut app, "viewport");
    app.enter(&field("background_color"), "#102030");
    app.enter(&field("grid.major_every"), "2 cm");
    app.click(&field("grid.show_minor"));
    app.click("dialog.preferences.close");
    let after = ground(&mut app);
    assert!(before != after && after[2] > after[0], "{before:?} {after:?}");
    let grid = app.run("preferences.get", json!({}))["data"]["display.grid"].clone();
    assert_eq!((&grid["major_every"], &grid["show_minor"]), (&json!(0.02), &json!(false)));
    page(&mut app, "viewport");
    app.click("dialog.preferences.default.background_color");
    app.click("dialog.preferences.close");
    assert_eq!(ground(&mut app), before);
}

#[test]
fn camera_buttons_are_chosen_and_swapped() {
    let mut app = App::new();
    assert_eq!(drag_pane(&mut app, "middle", &[]).0, "still");
    page(&mut app, "navigation");
    choose(&mut app, "orbit_drag", "Middle");
    assert_eq!(pref(&mut app, "navigation"), "custom");
    // The one that is taken changes places.
    choose(&mut app, "pan_drag", "Middle");
    assert_eq!((pref(&mut app, "pan_drag"), pref(&mut app, "orbit_drag")), (json!("Middle"), json!("Alt+Middle")));
    let e = app.call("command.run", json!({"command": "preferences.set", "params": {"zoom_drag": "Middle"}})).unwrap_err();
    assert!(e.message.contains("Middle"), "{e}");
    assert!(app.call("command.run", json!({"command": "preferences.set", "params": {"zoom_drag": "Left"}})).is_err());
    app.click("dialog.preferences.close");
    assert_eq!(drag_pane(&mut app, "middle", &[]), (json!("moved"), json!(true)), "pan");
    assert_eq!(drag_pane(&mut app, "middle", &["alt"]), (json!("moved"), json!(false)), "orbit");
    assert_eq!(drag_pane(&mut app, "left", &["alt"]).0, "still");
    app.pointer(json!({"action": "move", "at": {"widget": "pane.persp"}}));
    assert!(app.widget("status.help").label.contains("Middle: pan"), "{}", app.widget("status.help").label);

    // The wheel.
    let zoom = |app: &mut App| {
        let before = app.pane("persp").height;
        app.ok("ui.scroll", json!({"at": {"widget": "pane.persp"}, "lines": [0, 1]}));
        app.pane("persp").height / before
    };
    let usual = zoom(&mut app);
    assert!(usual < 1.0);
    app.run("preferences.set", json!({"wheel_reversed": true, "zoom_speed": 2}));
    assert!((zoom(&mut app) - 1.0 / (usual * usual)).abs() < 1e-6);
}

#[test]
fn reaches_and_selection_follow_the_preferences() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("select.mode", json!({"mode": "vertex"}));
    let v = app.mesh("Box1").vertices[0].id;
    // Beside the box, on the side of the corner away from it in the front pane.
    let near = |app: &mut App, by: f32| {
        app.run("select.set", json!({"items": []}));
        let c: Value = app.ok("ui.locate", json!({"at": {"node": "Box1", "pane": "front"}}));
        let p: Value = app.ok("ui.locate", json!({"at": {"node": "Box1", "vertex": v, "pane": "front"}}));
        let side = (p["x"].as_f64().unwrap() - c["x"].as_f64().unwrap()).signum() as f32;
        app.pointer(json!({"action": "click", "at": {"node": "Box1", "vertex": v, "pane": "front", "offset": [by * side, 0]}}));
        app.selection().components.len()
    };
    assert_eq!((near(&mut app, 4.0), near(&mut app, 14.0)), (1, 0));
    page(&mut app, "selection");
    app.enter(&field("pick_reach"), "20");
    app.click("dialog.preferences.close");
    assert_eq!(near(&mut app, 14.0), 1);
    app.run("preferences.set", json!({"pick_reach": 2}));
    assert_eq!(near(&mut app, 4.0), 0);
    app.run("preferences.reset", json!({}));

    // A double click is two clicks when it is not to extend.
    app.run("select.mode", json!({"mode": "face"}));
    let face = app.face_towards("Box1", [0.0, 1.0, 0.0]).id;
    let twice = |app: &mut App| {
        app.pointer(json!({"action": "double_click", "at": {"node": "Box1", "face": face, "pane": "top"}}));
        app.selection().components.len()
    };
    assert_eq!(twice(&mut app), 6);
    app.run("preferences.set", json!({"double_click_extends": false}));
    assert_eq!(twice(&mut app), 1);

    // Without the highlight, nothing in the pane answers to the pointer.
    let rest = |app: &mut App, pane: &str| {
        app.pointer(json!({"action": "move", "at": {"widget": "status.document"}}));
        let away = app.screenshot(json!({"widget": format!("pane.{pane}")}));
        app.pointer(json!({"action": "move", "at": {"node": "Box1", "face": face, "pane": pane, "offset": [3, 3]}}));
        difference(&away, &app.screenshot(json!({"widget": format!("pane.{pane}")})))
    };
    app.run("select.set", json!({"items": []}));
    assert!(rest(&mut app, "top") > 100);
    app.run("preferences.set", json!({"hover_highlight": false}));
    assert_eq!(rest(&mut app, "top"), 0);
}

#[test]
fn units_and_export_options_are_used() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new();
    app.run("create.box", json!({}));
    page(&mut app, "units");
    choose(&mut app, "scene.unit", "cm");
    assert_eq!(app.scene().display_unit, "cm");
    choose(&mut app, "new_scene_unit", "in");
    app.click("dialog.preferences.category.export");
    choose(&mut app, "obj.up", "z");
    choose(&mut app, "obj.unit", "cm");
    app.click("dialog.preferences.close");
    let path = dir.path().join("a.obj");
    app.run("file.export_obj", json!({"path": path}));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.lines().take(3).any(|l| l.contains("cm") && l.contains("Z up")), "{text}");
    app.run("file.new", json!({"discard": true}));
    let s = app.scene();
    assert_eq!((s.display_unit.as_str(), s.dirty), ("in", false));

    app.run("preferences.reset", json!({"page": "export"}));
    app.run("create.box", json!({}));
    app.run("file.export_obj", json!({"path": path, "overwrite": true}));
    assert!(std::fs::read_to_string(&path).unwrap().contains("Y up"));
    assert_eq!(changed(&mut app), json!(["new_scene_unit"]), "the other pages stay");
}

#[test]
fn labels_scrub_escape_puts_back_and_reset_brings_all_back() {
    let mut app = App::new();
    page(&mut app, "manipulators");
    let label = format!("{}.scrub", field("handle_size"));
    let start = pref(&mut app, "handle_size").as_f64().unwrap();
    app.drag(json!({"widget": label}), json!({"widget": label, "offset": [60, 0]}), &["shift"]);
    let after = pref(&mut app, "handle_size").as_f64().unwrap();
    assert!(after > start, "{start} {after}");
    app.pointer(json!({"action": "press", "at": {"widget": label}, "modifiers": ["shift"]}));
    app.pointer(json!({"action": "move", "at": {"widget": label, "offset": [90, 0]}, "modifiers": ["shift"]}));
    assert!(pref(&mut app, "handle_size").as_f64().unwrap() > after);
    app.key("Escape", &[]);
    assert_eq!(pref(&mut app, "handle_size"), after);
    app.pointer(json!({"action": "release", "at": {"widget": label, "offset": [90, 0]}}));
    assert_eq!(pref(&mut app, "handle_size"), after);

    app.enter(&field("rotate_step"), "45");
    app.enter(&field("snap_step"), "1 in");
    assert!((pref(&mut app, "snap_step").as_f64().unwrap() - 0.0254).abs() < 1e-12);
    app.click("dialog.preferences.category.selection");
    app.click(&field("marquee_encloses"));
    app.click("dialog.preferences.reset");
    assert_eq!(changed(&mut app), json!(["handle_size", "rotate_step", "snap_step"]));
    // A search goes over all pages.
    app.click("dialog.preferences.filter");
    app.ok("ui.text", json!({"text": "axes"}));
    assert!(app.find(&field("grid.show_axes")).is_some() && app.find(&field("rotate_step")).is_none());
    app.click("dialog.preferences.reset_all");
    assert_eq!(changed(&mut app), json!([]));
}

// The Hotkey Editor.

fn editor(app: &mut App, search: &str) {
    app.run("window.shortcuts", json!({"search": search}));
}

#[test]
fn a_command_gets_several_keys_and_the_menus_show_them() {
    let mut app = App::new();
    editor(&mut app, "create.torus");
    app.click("dialog.shortcuts.add.create.torus");
    app.key("T", &[]);
    app.click("dialog.shortcuts.add.create.torus");
    app.key("T", &["ctrl", "shift"]);
    assert_eq!(keys_of(&mut app, "create.torus"), ["T", "Ctrl+Shift+T"]);
    assert_eq!(app.scene().nodes.len(), 0, "the keys went to the editor");
    app.click("dialog.shortcuts.category.customized");
    let all: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "dialog.shortcuts.entry."}));
    assert_eq!(all.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["dialog.shortcuts.entry.create.torus"]);
    app.click("dialog.shortcuts.close");
    app.key("T", &[]);
    app.key("T", &["ctrl", "shift"]);
    assert_eq!(app.scene().nodes.len(), 2);
    app.click("menu.create");
    app.pointer(json!({"action": "move", "at": {"widget": "item.create.torus"}}));
    assert!(app.widget("status.help").label.ends_with("(T, Ctrl+Shift+T)"), "{}", app.widget("status.help").label);
    app.key("Escape", &[]);
    editor(&mut app, "torus");
    app.click("dialog.shortcuts.remove.T");
    assert_eq!(keys_of(&mut app, "create.torus"), ["Ctrl+Shift+T"]);
    app.click("dialog.shortcuts.reset.create.torus");
    assert!(keys_of(&mut app, "create.torus").is_empty());
}

#[test]
fn every_command_is_in_the_editor() {
    let mut app = App::new();
    let commands: Vec<CommandDto> = app.get("command.list", json!({}));
    for c in commands {
        editor(&mut app, &c.id);
        let all: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "dialog.shortcuts.add."}));
        let own = format!("dialog.shortcuts.add.{}", c.id);
        assert!(all.iter().any(|w| w.id == own || w.id.starts_with(&format!("{own}:"))), "{}", c.id);
    }
}

#[test]
fn keys_that_are_taken_change_hands_only_after_a_question() {
    let mut app = App::new();
    editor(&mut app, "create.cone");
    app.click("dialog.shortcuts.add.create.cone");
    app.key("X", &[]);
    let asked = app.widget("dialog.shortcuts.capture").label;
    assert!(asked.contains("Hold X runs Snap to Grid"), "{asked}");
    app.click("dialog.shortcuts.keep");
    assert!(keys_of(&mut app, "create.cone").is_empty() && keys_of(&mut app, "snap.grid") == ["Hold X"]);
    app.click("dialog.shortcuts.add.create.cone");
    app.key("X", &[]);
    app.click("dialog.shortcuts.replace");
    assert_eq!((keys_of(&mut app, "create.cone"), keys_of(&mut app, "snap.grid")), (vec!["X".into()], vec![]));
    // The way back asks again, because the key is somebody else's now.
    editor(&mut app, "snap.grid");
    app.click("dialog.shortcuts.reset.snap.grid");
    assert!(app.widget("dialog.shortcuts.capture").label.contains("Cone"));
    app.click("dialog.shortcuts.replace");
    assert_eq!((keys_of(&mut app, "create.cone"), keys_of(&mut app, "snap.grid")), (vec![], vec!["Hold X".into()]));
    // Keys with a fixed meaning are refused, and the next one is taken.
    app.click("dialog.shortcuts.add.snap.grid");
    app.key("Enter", &[]);
    assert!(app.widget("dialog.shortcuts.capture").label.contains("fixed meaning"));
    app.key("Escape", &[]);
    assert!(app.find("dialog.shortcuts.capture").is_none());
    assert_eq!(app.ui().windows, ["dialog.shortcuts"], "Escape only ended the question");
}

#[test]
fn taps_and_holds_are_chosen_in_the_editor() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    editor(&mut app, "tool.rotate");
    app.click("dialog.shortcuts.add.tool.rotate");
    app.click("dialog.shortcuts.on.hold");
    app.key("K", &[]);
    app.click("dialog.shortcuts.add.tool.rotate");
    app.click("dialog.shortcuts.on.tap");
    app.key("H", &[]);
    assert_eq!(keys_of(&mut app, "tool.rotate"), ["E", "Hold K", "Tap H"]);
    editor(&mut app, "create.box");
    app.click("dialog.shortcuts.add.create.box");
    assert!(!app.widget("dialog.shortcuts.on.hold").enabled, "a box is not made for a while");
    app.click("dialog.shortcuts.cancel_capture");
    app.click("dialog.shortcuts.close");

    hold(&mut app, "K", "press");
    assert_eq!(app.ui().tool, "tool.rotate");
    hold(&mut app, "K", "release");
    assert_eq!(app.ui().tool, "tool.select", "back to the tool from before");
    hold(&mut app, "H", "press");
    assert_eq!(app.ui().tool, "tool.select");
    wait(&mut app, 1.0);
    hold(&mut app, "H", "release");
    assert_eq!(app.ui().tool, "tool.select", "that was no tap");
    app.key("H", &[]);
    assert_eq!(app.ui().tool, "tool.rotate");

    // The hotbox moves to another key, and Space has nothing to do any more.
    app.run("keys.bind", json!({"keys": "Hold N", "command": "window.hotbox", "instead_of": "Hold Space"}));
    app.run("keys.unbind", json!({"keys": "Tap Space"}));
    hold(&mut app, "Space", "press");
    wait(&mut app, 0.5);
    let ui = app.ui();
    assert!(ui.windows.is_empty() && ui.maximized.is_none());
    hold(&mut app, "Space", "release");
    hold(&mut app, "N", "press");
    wait(&mut app, 0.5);
    assert_eq!(app.ui().windows, ["hotbox"]);
    hold(&mut app, "N", "release");
    let ui = app.ui();
    assert!(ui.windows.is_empty() && ui.maximized.is_none());
    // Snapping on another key, and the help line knows.
    app.run("keys.bind", json!({"keys": "Hold M", "command": "snap.grid", "instead_of": "Hold X"}));
    app.run("tool.move", json!({}));
    app.pointer(json!({"action": "move", "at": {"widget": "pane.persp", "anchor": [0.1, 0.9]}}));
    assert!(app.widget("status.help").label.contains("hold M, C, V, J to snap"), "{}", app.widget("status.help").label);
    hold(&mut app, "M", "press");
    assert_eq!(app.widget("status.snap.grid").value, true);
    hold(&mut app, "M", "release");
    assert_eq!(app.widget("status.snap.grid").value, false);
}

#[test]
fn a_key_is_looked_up_by_pressing_it() {
    let mut app = App::new();
    editor(&mut app, "nothing like this");
    app.click("dialog.shortcuts.find");
    app.key("Space", &[]);
    let all: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "dialog.shortcuts.entry."}));
    let mut found: Vec<_> = all.iter().map(|w| w.id.trim_start_matches("dialog.shortcuts.entry.")).collect();
    found.sort_unstable();
    assert_eq!(found, ["layout.toggle_maximize", "window.hotbox"]);
    assert_eq!(app.ui().maximized, None);
    app.click("dialog.shortcuts.key");
    let all: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "dialog.shortcuts.entry."}));
    assert!(all.len() > 10);
}

#[test]
fn keys_go_to_a_file_and_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mine");
    let mut app = App::new();
    app.run("keys.bind", json!({"keys": "Ctrl+K", "command": "create.box"}));
    editor(&mut app, "");
    app.click("dialog.shortcuts.export");
    app.enter("dialog.file.name", path.to_str().unwrap());
    assert!(dir.path().join("mine.json").exists());
    app.click("dialog.shortcuts.reset_all");
    app.click("dialog.shortcuts.keep");
    assert_eq!(keys_of(&mut app, "create.box"), ["Ctrl+K"]);
    app.click("dialog.shortcuts.reset_all");
    app.click("dialog.shortcuts.replace");
    assert!(keys_of(&mut app, "create.box").is_empty());
    app.click("dialog.shortcuts.import");
    app.enter("dialog.file.name", path.to_str().unwrap());
    assert_eq!(keys_of(&mut app, "create.box"), ["Ctrl+K"]);

    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, "{\"format\": \"other\"}").unwrap();
    assert!(app.call("command.run", json!({"command": "keys.import", "params": {"path": bad}})).is_err());
    assert_eq!(keys_of(&mut app, "create.box"), ["Ctrl+K"], "a file that cannot be used changes nothing");
}

/// A hand presses Ctrl before the key it is for, and the keyboard reports both.
#[test]
fn modifiers_are_waited_out_when_a_key_is_asked_for() {
    let mut app = App::new();
    editor(&mut app, "create.cone");
    for (held, key, slot) in [("ctrl", "K", "Ctrl+K"), ("shift", "2", "Shift+2"), ("alt", "K", "Alt+K")] {
        app.click("dialog.shortcuts.add.create.cone");
        hold(&mut app, held, "press");
        assert!(app.widget("dialog.shortcuts.capture").label.contains("Press the key"), "{held}");
        hold(&mut app, key, "press");
        hold(&mut app, key, "release");
        hold(&mut app, held, "release");
        assert!(keys_of(&mut app, "create.cone").contains(&slot.to_owned()), "{slot}");
        assert!(app.find("dialog.shortcuts.capture").is_none());
    }
    editor(&mut app, "create.torus");
    app.click("dialog.shortcuts.add.create.torus");
    for key in ["ShiftRight", "CapsLock", "NumLock", "SuperLeft"] {
        app.key(key, &[]);
    }
    // The desktop has the keys with Super; without a word it would become a plain K.
    hold(&mut app, "SuperLeft", "press");
    app.key("K", &[]);
    assert!(app.widget("dialog.shortcuts.capture").label.contains("Super"));
    hold(&mut app, "SuperLeft", "release");
    app.key("Escape", &[]);
    assert!(keys_of(&mut app, "create.torus").is_empty());

    app.click("dialog.shortcuts.find");
    app.key("Z", &["ctrl"]);
    assert_eq!(app.widget("dialog.shortcuts.key").value, "Ctrl+Z");
    app.click("dialog.shortcuts.close");
    app.key("ctrl", &[]);
    assert_eq!(app.scene().nodes.len(), 0);
    for keys in ["ControlLeft", "Ctrl+ShiftLeft", "Hold AltLeft", "CapsLock"] {
        let bind = json!({"command": "keys.bind", "params": {"keys": keys, "command": "snap.grid"}});
        assert!(app.call("command.run", bind).is_err(), "{keys}");
    }
}

#[test]
fn going_to_a_text_field_ends_the_wait_for_a_key() {
    let mut app = App::new();
    editor(&mut app, "cone");
    for start in ["dialog.shortcuts.add.create.cone", "dialog.shortcuts.find"] {
        app.click(start);
        app.click("dialog.shortcuts.filter");
        assert!(app.find("dialog.shortcuts.capture").is_none(), "{start}");
        app.key("E", &[]);
        assert!(app.find("dialog.shortcuts.key").is_none());
        assert!(app.widget("dialog.shortcuts.filter").value.as_str().unwrap().contains('e'));
        editor(&mut app, "cone");
    }
    assert!(keys_of(&mut app, "create.cone").is_empty());
    // With a field left open elsewhere, the wait that a menu starts is not over at once.
    app.click("dialog.shortcuts.filter");
    app.pointer(json!({"action": "click", "button": "right", "at": {"widget": "tool.move"}}));
    app.click("tool.context.shortcut");
    app.key("K", &["alt"]);
    assert_eq!(keys_of(&mut app, "tool.move"), ["W", "Alt+K"]);
}

#[test]
fn escape_keeps_the_key_where_it_is_and_the_editor_open() {
    let mut app = App::new();
    editor(&mut app, "cone");
    app.click("dialog.shortcuts.add.create.cone");
    app.key("Q", &[]);
    app.widget("dialog.shortcuts.replace");
    app.key("Escape", &[]);
    assert!(app.find("dialog.shortcuts.replace").is_none());
    assert_eq!(app.ui().windows, ["dialog.shortcuts"]);
    assert_eq!((keys_of(&mut app, "tool.select"), keys_of(&mut app, "create.cone")), (vec!["Q".into()], vec![]));
    app.key("Escape", &[]);
    assert!(app.ui().windows.is_empty());
}

#[test]
fn a_key_file_names_what_it_cannot_bring() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.json");
    let good = json!({"keys": "M", "command": "create.box", "params": {"width": 0.1}});
    let bad =
        [json!({"keys": "K", "command": "create.bxo"}), json!({"keys": "L", "command": "create.box", "params": {"bogus": 1}})];
    let write = |list: Value| {
        std::fs::write(&path, json!({"format": "i7mesh-keys", "version": 2, "bindings": list}).to_string()).unwrap();
    };
    let import = json!({"command": "keys.import", "params": {"path": path}});
    let mut app = App::new();
    write(json!(bad));
    let e = app.call("command.run", import.clone()).unwrap_err();
    assert!(e.message.contains("create.bxo"), "{e}");
    assert_eq!(keys_of(&mut app, "tool.select"), ["Q"], "nothing changed");
    write(json!([bad[0], good, bad[1]]));
    let r = app.ok("command.run", import);
    assert_eq!(r["data"]["left_out"].as_array().unwrap().len(), 2, "{r}");
    let status = app.ui().status;
    assert_eq!(status.level, "warning");
    assert!(status.message.contains("K: ") && status.message.contains("create.bxo"), "{}", status.message);
    assert!(status.message.contains("L: ") && status.message.contains("bogus"), "{}", status.message);
    let keys = app.run("keys.list", json!({}));
    assert_eq!(keys["data"]["bindings"], json!([good]));
}

#[test]
fn a_shorter_list_of_recent_files_forgets_none() {
    let dir = tempfile::tempdir().unwrap();
    let mut app = App::new();
    for i in 0..6 {
        app.run("file.save_as", json!({"path": dir.path().join(format!("{i}.i7mesh"))}));
    }
    let known = |app: &App| app.0.shell().profile().recent_files.len();
    page(&mut app, "files");
    let label = format!("{}.scrub", field("recent_limit"));
    app.pointer(json!({"action": "press", "at": {"widget": label}}));
    app.pointer(json!({"action": "move", "at": {"widget": label, "offset": [-300, 0]}}));
    assert_eq!(pref(&mut app, "recent_limit"), 1);
    app.key("Escape", &[]);
    app.pointer(json!({"action": "release"}));
    assert_eq!((pref(&mut app, "recent_limit"), known(&app)), (json!(12), 6));
    app.enter(&field("recent_limit"), "2");
    app.click("dialog.preferences.close");
    app.clicks(&["menu.file", "menu.recent"]);
    let listed: Vec<WidgetDto> = app.get("ui.widgets", json!({"prefix": "item.recent."}));
    assert_eq!((listed.len(), known(&app)), (2, 6));
}

#[test]
fn a_camera_button_goes_back_and_changes_places_again() {
    let mut app = App::new();
    page(&mut app, "navigation");
    choose(&mut app, "orbit_drag", "Alt+Middle");
    assert_eq!(pref(&mut app, "pan_drag"), "Alt+Left");
    app.click("dialog.preferences.default.orbit_drag");
    assert_eq!((pref(&mut app, "orbit_drag"), pref(&mut app, "pan_drag")), (json!("Alt+Left"), json!("Alt+Middle")));
    assert_eq!(changed(&mut app), json!(["navigation"]));
}

// Recovery.

#[test]
fn unsaved_work_is_copied_and_the_copy_goes_when_it_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let copies = |kind: &str| {
        let all = std::fs::read_dir(dir.path().join("recovery")).unwrap();
        all.filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == kind)).count()
    };
    let mut app = App::new();
    app.0.shell_mut().enable_recovery(&dir.path().join("recovery")).unwrap();
    app.run("preferences.set", json!({"autosave_minutes": 2}));
    let minute = |app: &mut App| app.ok("ui.step", json!({"frames": 2, "seconds": 30})).clone();
    app.run("create.box", json!({}));
    minute(&mut app);
    assert_eq!(copies("json"), 0, "not yet");
    minute(&mut app);
    app.ok("ui.step", json!({"frames": 3, "seconds": 1}));
    assert_eq!((copies("json"), copies("i7mesh")), (1, 1));
    app.run("file.save_as", json!({"path": dir.path().join("a.i7mesh")}));
    assert_eq!((copies("json"), copies("i7mesh"), copies("lock")), (0, 0, 1));
    app.run("preferences.set", json!({"autosave_minutes": 0}));
    app.run("create.box", json!({}));
    (0..5).for_each(|_| drop(minute(&mut app)));
    assert_eq!(copies("json"), 0, "switched off");
    drop(app);
    assert_eq!(copies("lock"), 0, "a proper end leaves nothing");
}

#[test]
fn a_panic_leaves_a_copy_of_the_last_state() {
    let dir = tempfile::tempdir().unwrap();
    let recovery = dir.path().join("recovery");
    let work = |fail: bool| {
        let recovery = recovery.clone();
        std::thread::spawn(move || {
            let mut app = App::new();
            app.0.shell_mut().enable_recovery(&recovery).unwrap();
            app.run("create.box", json!({}));
            app.run("create.cone", json!({}));
            assert!(!fail, "on purpose");
        })
        .join()
    };
    work(false).unwrap();
    assert_eq!(std::fs::read_dir(&recovery).unwrap().count(), 0);
    work(true).unwrap_err();
    let mut app = App::new();
    assert_eq!(app.0.shell_mut().enable_recovery(&recovery), Ok(1));
    let found = app.run("file.recover", json!({}))["data"]["copies"][0]["id"].clone();
    app.run("file.recover", json!({"id": found}));
    assert_eq!(app.0.shell().engine().document().node_count(), 2);
    // The same for a program that notices that it has to end.
    assert_eq!(app.0.shell_mut().rescue(), Ok(true));
    drop(app);
    assert_eq!(App::new().0.shell_mut().enable_recovery(&recovery), Ok(1));
}

/// The real program, ended by force.
#[cfg(unix)]
#[test]
fn work_is_recovered_after_a_crash() {
    use std::process::{Command, Stdio};
    let dir = tempfile::tempdir().unwrap();
    let (profile, socket, file) = (dir.path().join("p.json"), dir.path().join("s"), dir.path().join("part.i7mesh"));
    let start = || {
        let _ = std::fs::remove_file(&socket);
        let mut child = Command::new(env!("CARGO_BIN_EXE_i7mesh"))
            .args(["--headless", "--profile", profile.to_str().unwrap(), "--control"])
            .arg(format!("unix:{}", socket.display()))
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        for _ in 0..500 {
            if let Ok(c) = Client::connect(&socket) {
                return (child, c);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = (child.kill(), child.wait());
        panic!("the program does not answer");
    };
    let call = |c: &mut Client, method: &str, params: Value| {
        let r = Request::parse(&json!({"id": 1, "method": method, "params": params}).to_string()).unwrap();
        c.call(r.method).unwrap_or_else(|e| panic!("{method}: {e}"))
    };
    let run =
        |c: &mut Client, command: &str, params: Value| call(c, "command.run", json!({"command": command, "params": params}));
    let scene = |c: &mut Client| -> SceneDto { serde_json::from_value(call(c, "scene.get", json!({}))).unwrap() };

    let (mut child, mut c) = start();
    run(&mut c, "create.box", json!({}));
    run(&mut c, "file.save_as", json!({"path": file}));
    run(&mut c, "create.cone", json!({}));
    call(&mut c, "ui.step", json!({"frames": 8, "seconds": 60}));
    call(&mut c, "ui.step", json!({"frames": 3, "seconds": 0.1}));
    child.kill().unwrap();
    child.wait().unwrap();
    // Somebody else writes the file in the meantime.
    std::fs::write(&file, std::fs::read(&file).unwrap()).unwrap();

    let (mut child, mut c) = start();
    assert_eq!(scene(&mut c).nodes.len(), 0);
    let found = run(&mut c, "file.recover", json!({}));
    assert_eq!(found["data"]["copies"].as_array().unwrap().len(), 1, "{found}");
    call(&mut c, "ui.pointer", json!({"action": "click", "at": {"widget": "dialog.recover.open.0"}}));
    let s = scene(&mut c);
    assert_eq!((s.nodes.len(), s.dirty, s.file.as_deref()), (2, true, file.to_str()));
    // Saving asks, because the file is not the one the copy was made of.
    assert_eq!(run(&mut c, "file.save", json!({}))["data"]["dialog"], "changed");
    // A second crash right away loses nothing either.
    call(&mut c, "ui.step", json!({"frames": 3, "seconds": 0.1}));
    child.kill().unwrap();
    child.wait().unwrap();
    let (mut child, mut c) = start();
    let found = run(&mut c, "file.recover", json!({}));
    let copies = found["data"]["copies"].as_array().unwrap().clone();
    assert_eq!(copies.len(), 1, "{found}");
    run(&mut c, "file.recover", json!({"id": copies[0]["id"]}));
    assert_eq!(scene(&mut c).nodes.len(), 2);
    run(&mut c, "file.save", json!({"overwrite": true}));
    call(&mut c, "shutdown", json!({}));
    child.wait().unwrap();
    let left: Vec<_> = std::fs::read_dir(dir.path().join("recovery")).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(left.is_empty(), "{left:?}");
}
