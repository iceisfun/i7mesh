//! The basic tasks through the real interface: every step is a pointer or key event.
//!
//! Add a test file per area (`tests/<area>.rs`) rather than growing this one.

mod common;
use common::{App, difference};
use serde_json::json;

#[test]
fn a_menu_item_creates_and_keys_undo_and_redo() {
    let mut app = App::new();
    let empty = app.screenshot(json!({"widget": "pane.persp"}));
    app.click("menu.create");
    let item = app.widget("item.create.box");
    assert!(item.enabled && item.label == "Box");
    let planned = app.widget("item.create.sphere");
    assert_eq!(planned.enabled, planned.reason.is_none(), "a disabled entry says why");
    app.click("item.create.box");
    assert!(app.find("item.create.box").is_none(), "the menu closes");
    assert_eq!(app.history().undo, ["Create Box1"]);
    assert_eq!(app.selection().names, ["Box1"]);
    assert_eq!(app.widget("channel.name").value, "Box1");
    let with_box = app.screenshot(json!({"widget": "pane.persp"}));
    assert!(difference(&empty, &with_box) > 500, "the box is visible");

    app.key("Z", &["ctrl"]);
    assert!(app.scene().nodes.is_empty());
    assert_eq!(app.ui().status.message, "Undo Create Box1");
    app.key("Z", &["ctrl", "shift"]);
    assert_eq!(app.scene().nodes.len(), 1);
    app.key("Delete", &[]);
    assert!(app.scene().nodes.is_empty());
    assert_eq!(app.history().undo.len(), 2);
}

#[test]
fn the_option_box_previews_applies_and_remembers() {
    let mut app = App::new();
    app.click("menu.create");
    app.click("option.create.box");
    assert_eq!(app.ui().windows, ["options.create.box"]);
    assert!(app.history().undo.is_empty(), "opening creates nothing");
    app.enter("options.create.box.field.width", "4 cm");
    let preview = app.node("Box1").bounds.unwrap();
    assert!((preview[1][0] - 0.02).abs() < 1e-12, "{preview:?}");
    assert!(app.history().undo.is_empty() && !app.scene().dirty);

    app.enter("options.create.box.field.width", "wide");
    let apply = app.widget("options.create.box.apply");
    assert!(!apply.enabled && apply.reason.is_some());

    app.enter("options.create.box.field.width", "4 cm");
    app.click("options.create.box.apply");
    app.click("options.create.box.apply");
    assert_eq!(app.history().undo.len(), 2, "Apply commits once each");
    app.click("options.create.box.close");
    assert_eq!(app.scene().nodes.len(), 2, "Close leaves the applied results alone");
    assert!(app.ui().windows.is_empty());

    app.click("menu.create");
    app.click("item.create.box");
    let third = app.scene().nodes.pop().unwrap();
    assert_eq!(third.shape.unwrap().source["width"], 0.04, "the settings were saved");
}

#[test]
fn closing_the_option_box_drops_the_preview() {
    let mut app = App::new();
    for close in ["options.create.box.close", "Escape"] {
        app.click("menu.create");
        app.click("option.create.box");
        assert_eq!(app.scene().nodes.len(), 1, "preview");
        if close == "Escape" {
            app.key("Escape", &[])
        } else {
            app.click(close)
        }
        assert!(app.scene().nodes.is_empty() && app.history().undo.is_empty() && app.ui().windows.is_empty());
    }
}

#[test]
fn a_torn_off_menu_stays_and_works() {
    let mut app = App::new();
    app.click("menu.create");
    app.click("tearoff.create");
    app.click("palette.item.create.box");
    app.click("palette.item.create.box");
    assert_eq!((app.scene().nodes.len(), app.ui().windows), (2, vec!["palette.create".to_owned()]));
}

#[test]
fn clicking_in_a_pane_selects_objects_and_components() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("create.box", json!({"position": ["40 mm", 0, 0]}));
    let click = |app: &mut App, at: serde_json::Value, mods: serde_json::Value| {
        app.pointer(json!({"action": "click", "at": at, "modifiers": mods}));
    };
    click(&mut app, json!({"pane": "front", "node": "Box1"}), json!([]));
    assert_eq!(app.selection().names, ["Box1"]);
    assert_eq!(app.ui().active_pane, "front");
    click(&mut app, json!({"pane": "front", "node": "Box2"}), json!(["shift"]));
    assert_eq!(app.selection().names, ["Box1", "Box2"]);
    click(&mut app, json!({"pane": "front", "node": "Box1"}), json!(["ctrl"]));
    assert_eq!(app.selection().names, ["Box2"]);
    click(&mut app, json!({"pane": "front", "world": [0.0, 0.06, 0.0]}), json!([]));
    assert!(app.selection().names.is_empty(), "the background clears");

    click(&mut app, json!({"pane": "front", "node": "Box1"}), json!([]));
    for (key, kind) in [("F9", "vertex"), ("F10", "edge"), ("F11", "face")] {
        app.key(key, &[]);
        app.pointer(json!({"action": "click", "at": {"pane": "persp", "node": "Box1", kind: 1}}));
        let s = app.selection();
        assert_eq!((s.mode.as_str(), s.components.len()), (kind, 1));
        assert_eq!((s.components[0].kind.as_str(), s.components[0].id), (kind, 1));
    }
    let undo = app.history().undo.len();
    assert_eq!(undo, 2, "selecting is not a document change");
}

#[test]
fn alt_drags_and_the_wheel_move_the_camera_only() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    let centre = json!({"widget": "pane.persp"});
    let to = json!({"widget": "pane.persp", "offset": [60, 25]});
    let start = app.pane("persp");
    let mut last = start.clone();
    for button in ["left", "middle", "right"] {
        app.pointer(json!({"action": "drag", "at": centre, "to": to, "button": button, "modifiers": ["alt"]}));
        let now = app.pane("persp");
        match button {
            "left" => assert!(now.eye != last.eye && now.focus == last.focus && now.height == last.height),
            "middle" => assert!(now.eye != last.eye && now.focus != last.focus && now.height == last.height),
            _ => assert!(now.focus == last.focus && now.height < last.height),
        }
        last = now;
    }
    app.ok("ui.scroll", json!({"at": centre, "lines": [0, 2]}));
    assert!(app.pane("persp").height < last.height);
    for _ in 0..4 {
        app.key("OpenBracket", &[]);
    }
    assert_eq!(app.pane("persp"), start, "the camera history leads back");

    let top = app.pane("top");
    app.pointer(json!({"action": "drag", "at": {"widget": "pane.top"}, "to": {"widget": "pane.top", "offset": [50, 0]}, "modifiers": ["alt"]}));
    assert_eq!(app.pane("top"), top, "orthographic panes do not tumble");
    assert_eq!((app.history().undo.len(), app.selection().names.len()), (1, 1));
}

#[test]
fn space_maximizes_the_pane_under_the_pointer_and_restores_the_dividers() {
    let mut app = App::new();
    app.pointer(json!({"action": "drag", "at": {"widget": "divider.0"}, "to": {"widget": "divider.0", "offset": [0, 90]}}));
    let before = app.ui();
    let height = |u: &mesh_control::UiDto, i: usize| u.panes[i].rect.unwrap().height;
    assert!(height(&before, 0) > height(&before, 2) + 100.0, "the divider moved");
    app.pointer(json!({"action": "move", "at": {"widget": "pane.front"}}));
    app.key("Space", &[]);
    let max = app.ui();
    assert_eq!(max.maximized.as_deref(), Some("front"));
    assert_eq!(max.panes.iter().filter(|p| p.rect.is_some()).count(), 1);
    app.key("Space", &[]);
    let after = app.ui();
    assert_eq!(after.maximized, None);
    assert_eq!(after.panes, before.panes);
}

#[test]
fn typed_channels_move_the_object_and_never_trigger_shortcuts() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.enter("channel.tx", "25 mm");
    assert!((app.node("Box1").translate[0] - 0.025).abs() < 1e-12);
    app.enter("channel.tx", "+=5 mm");
    assert!((app.node("Box1").translate[0] - 0.03).abs() < 1e-12);
    assert_eq!(app.widget("channel.tx").value, "30 mm");
    app.enter("channel.ry", "45");
    assert!((app.node("Box1").rotate[1] - 45.0).abs() < 1e-9);
    app.enter("channel.input.height", "0.05 m");
    assert!((app.node("Box1").bounds.unwrap()[1][1] - 0.025).abs() < 1e-12);

    let undo = app.history().undo.len();
    app.click("channel.name");
    for key in ["F8", "Delete", "Z"] {
        app.key(key, &[]);
    }
    assert!(app.ui().text_focus);
    app.key("Escape", &[]);
    assert!(!app.ui().text_focus);
    assert_eq!((app.history().undo.len(), app.selection().mode.as_str()), (undo, "object"));
    assert_eq!(app.node("Box1").name, "Box1", "Escape restores the text");
}

#[test]
fn the_outliner_selects_and_hides() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("create.box", json!({"position": [0.05, 0, 0]}));
    app.click("outliner.Box1");
    assert_eq!(app.selection().names, ["Box1"]);
    app.pointer(json!({"action": "click", "at": {"widget": "outliner.Box2"}, "modifiers": ["ctrl", "shift"]}));
    assert_eq!(app.selection().names, ["Box1", "Box2"]);
    app.click("outliner.Box1.visible");
    assert!(!app.node("Box1").shown && app.node("Box2").shown);
    assert_eq!(app.selection().names, ["Box1", "Box2"], "the selection stays");
}

#[test]
fn replacing_unsaved_work_asks_first() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.key("N", &["ctrl"]);
    assert_eq!(app.ui().windows, ["dialog.unsaved"]);
    app.click("dialog.unsaved.cancel");
    assert_eq!(app.scene().nodes.len(), 1);
    app.key("N", &["ctrl"]);
    app.click("dialog.unsaved.discard");
    let s = app.scene();
    assert!(s.nodes.is_empty() && !s.dirty && app.ui().windows.is_empty());
}

#[test]
fn display_switches_change_the_picture() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("select.clear", json!({}));
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.persp"}));
    let solid = shot(&mut app);
    app.pointer(json!({"action": "move", "at": {"widget": "pane.persp", "anchor": [0.02, 0.02]}}));
    app.key("4", &[]);
    assert_eq!(app.pane("persp").display["shading"], "wireframe");
    let wire = shot(&mut app);
    assert!(difference(&solid, &wire) > 300);
    app.key("5", &[]);
    app.click("pane.persp.menu.show");
    app.click("pane.persp.item.view.toggle:grid");
    app.key("Escape", &[]);
    assert_eq!((&app.pane("persp").display["show_grid"], &app.pane("top").display["show_grid"]), (&json!(false), &json!(true)));
    assert!(difference(&solid, &shot(&mut app)) > 1000);
}
