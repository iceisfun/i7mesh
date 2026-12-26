//! What a click, a key or a message must not get wrong: each test is a mistake that was once made.

mod common;
use common::{App, difference};
use mesh_control::WidgetDto;
use serde_json::{Value, json};

fn hover(app: &mut App, at: Value) {
    app.pointer(json!({"action": "move", "at": at}));
}
fn click(app: &mut App, at: Value, modifiers: &[&str]) {
    app.pointer(json!({"action": "click", "at": at, "modifiers": modifiers}));
}
fn message(app: &mut App) -> (String, String) {
    let s = app.ui().status;
    (s.level, s.message)
}
fn boxes(n: usize) -> App {
    let mut app = App::new();
    for i in 0..n {
        app.run("create.box", json!({"position": [format!("{} mm", 40 * i), 0, 0]}));
    }
    app
}
fn ids(app: &mut App, prefix: &str) -> Vec<WidgetDto> {
    app.get("ui.widgets", json!({"prefix": prefix}))
}
/// Lies fully in the window and gets the clicks.
fn reachable(app: &mut App, w: &WidgetDto) -> bool {
    let [width, height] = app.ui().size;
    w.covered_by.is_none()
        && w.rect.x >= 0.0
        && w.rect.y >= 0.0
        && w.rect.x + w.rect.width <= width
        && w.rect.y + w.rect.height <= height
}

#[test]
fn the_highlight_is_always_what_a_click_would_pick() {
    let mut app = boxes(1);
    app.run("select.clear", json!({}));
    let shot = |app: &mut App| app.screenshot(json!({"widget": "pane.front"}));
    let plain = shot(&mut app);
    // The very first move shows it.
    let on = json!({"pane": "front", "world": [0.002, 0.012, 0.01]});
    hover(&mut app, on.clone());
    let object = shot(&mut app);
    assert!(difference(&plain, &object) > 50);

    // Modes, undo and a click change what is under a resting pointer. The picture must be the same
    // as after moving away and coming back.
    app.click("outliner.Box1");
    hover(&mut app, on.clone());
    for key in ["F11", "F10", "F9", "F8"] {
        app.key(key, &[]);
        let resting = shot(&mut app);
        hover(&mut app, json!({"widget": "pane.persp"}));
        hover(&mut app, on.clone());
        assert_eq!(difference(&resting, &shot(&mut app)), 0, "{key}");
    }
    app.key("Delete", &[]);
    let gone = shot(&mut app);
    hover(&mut app, json!({"widget": "pane.persp"}));
    assert_eq!(difference(&gone, &shot(&mut app)), 0, "nothing stays lit after a delete");
}

#[test]
fn the_extrude_key_follows_the_kind_that_is_picked() {
    let mut app = App::new();
    app.run("create.plane", json!({}));
    let edge = app.mesh("Plane1").edges[0].id;
    app.run("select.set", json!({"items": {"nodes": ["Plane1"], "edges": [edge]}}));
    let faces = app.mesh("Plane1").faces.len();
    hover(&mut app, json!({"widget": "pane.persp"}));
    app.key("E", &["ctrl"]);
    assert_eq!((message(&mut app).0.as_str(), app.mesh("Plane1").faces.len()), ("info", faces + 1));
    // The button of the shelf does the same.
    let button = ids(&mut app, "shelf.0.").into_iter().find(|w| w.label.starts_with("Extrude")).unwrap();
    assert!(button.enabled, "{:?}", button.reason);
    app.click(&button.id);
    assert_eq!(app.mesh("Plane1").faces.len(), faces + 2);
}

#[test]
fn double_clicks_reach_through_the_handles() {
    for tool in ["Q", "W", "E", "R"] {
        let mut app = App::new();
        app.run("create.cylinder", json!({}));
        app.key("F11", &[]);
        hover(&mut app, json!({"widget": "pane.persp"}));
        app.key(tool, &[]);
        let top = app.face_towards("Cylinder1", [0.0, 1.0, 0.0]).id;
        let node = app.node("Cylinder1").id;
        let content = app.content();
        let undo = app.history().undo.len();
        app.pointer(json!({"action": "double_click", "at": {"pane": "persp", "node": node, "face": top}}));
        let picked = app.selection().components.len();
        assert_eq!(picked, app.mesh("Cylinder1").faces.len(), "{tool}: the whole shell");
        assert!(app.content() == content && app.history().undo[undo..].iter().all(|u| !u.contains("Move")), "{tool}");
        // Refused while an edit is running.
        app.run("select.clear", json!({}));
    }
}

#[test]
fn tab_goes_from_value_to_value() {
    let mut app = App::new();
    app.clicks(&["menu.create", "option.create.box", "options.create.box.field.width"]);
    app.key("A", &["ctrl"]);
    for text in ["11 mm", "22 mm", "33 mm"] {
        app.ok("ui.text", json!({"text": text}));
        app.key("Tab", &[]);
    }
    for (field, value) in [("width", "11 mm"), ("height", "22 mm"), ("depth", "33 mm")] {
        assert_eq!(app.widget(&format!("options.create.box.field.{field}")).value, value);
    }
    app.click("options.create.box.create");
    let b = app.node("Box1").bounds.unwrap();
    assert!((b[1][2] - b[0][2] - 0.033).abs() < 1e-9, "{b:?}");
}

#[test]
fn picking_goes_on_while_an_option_box_is_open() {
    let mut app = boxes(3);
    app.click("outliner.Box1");
    app.clicks(&["menu.edit", "option.edit.duplicate"]);
    assert_eq!(app.ui().windows, ["options.edit.duplicate"]);
    app.click("outliner.Box2");
    assert_eq!(app.selection().names, ["Box2"], "the pick shows at once");
    app.click("options.edit.duplicate.apply");
    let made = app.selection().names;
    assert_eq!(made.len(), 1);
    let at = app.node(&made[0]).translate[0];
    assert!((at - 0.04).abs() < 0.02, "the copy is one of Box2: {at}");

    // Deleting what was selected, and undoing it, does not end the usefulness of a create box.
    let mut app = boxes(1);
    app.clicks(&["menu.create", "option.create.box"]);
    hover(&mut app, json!({"widget": "pane.front"}));
    app.key("Z", &["ctrl"]);
    assert!(app.widget("options.create.box.apply").enabled);
    app.click("options.create.box.apply");
    assert_eq!(app.history().undo, ["Create Box1"]);
}

#[test]
fn a_drag_in_a_pane_sets_the_preview_aside_and_brings_it_back() {
    let mut app = boxes(1);
    hover(&mut app, json!({"widget": "pane.front"}));
    app.key("W", &[]);
    app.clicks(&["menu.edit_mesh", "option.edit_mesh.extrude"]);
    app.click("options.edit_mesh.extrude.close");
    app.clicks(&["menu.create", "option.create.box"]);
    app.enter("options.create.box.field.width", "50 mm");
    assert_eq!(app.scene().nodes.len(), 2, "a preview");
    let handle = "pane.front.gizmo.axis_x";
    let before = app.node("Box1").translate[0];
    app.drag(json!({"widget": handle}), json!({"widget": handle, "offset": [30, 0]}), &[]);
    assert!(app.node("Box1").translate[0] > before, "the drag works");
    assert_eq!(app.history().undo, ["Create Box1", "Move"]);
    assert_eq!(app.scene().nodes.len(), 2, "the preview is back");
    app.click("options.create.box.close");
    assert_eq!(app.scene().nodes.len(), 1);
}

#[test]
fn everything_can_be_reached_in_a_small_window() {
    let mut app = App::new();
    app.ok("ui.resize", json!({"width": 800, "height": 600}));
    let tabs = ids(&mut app, "shelf.tab.");
    assert!(tabs.len() > 3);
    for tab in &tabs {
        let w = app.widget(&tab.id);
        assert!(reachable(&mut app, &w), "{w:?}");
        app.click(&tab.id);
        let n = tab.id.rsplit('.').next().unwrap();
        assert_eq!(app.widget(&tab.id).value, true);
        let shelf = app.widget("shelf").rect;
        for b in ids(&mut app, &format!("shelf.{n}.")) {
            // Beyond two rows the shelf scrolls.
            let mut b = b;
            for _ in 0..20 {
                if b.rect.y + b.rect.height <= shelf.y + shelf.height + 1.0 {
                    break;
                }
                app.ok("ui.scroll", json!({"at": {"widget": "shelf"}, "lines": [0, -1]}));
                b = app.widget(&b.id);
            }
            assert!(reachable(&mut app, &b), "{b:?}");
        }
    }
    // Two whole rows show, not a part of the second.
    app.click("shelf.tab.0");
    let (shelf, last) = (app.widget("shelf").rect, ids(&mut app, "shelf.0.").pop().unwrap().rect);
    assert!(last.y > shelf.y + 40.0 && last.y + last.height <= shelf.y + shelf.height, "{shelf:?} {last:?}");
    // More tabs than fit in two rows: the open one is in view.
    for i in 0..30 {
        app.run("shelf.new_tab", json!({"name": format!("A Long Shelf Name {i}")}));
    }
    let last = ids(&mut app, "shelf.tab.").pop().unwrap();
    assert!(last.value == true && reachable(&mut app, &last), "{last:?}");
    assert!(app.widget("pane.persp").rect.height > 60.0, "there is room left for the panes");

    app.ok("ui.resize", json!({"width": 800, "height": 380}));
    for menu in ["edit", "edit_mesh", "display"] {
        app.click(&format!("menu.{menu}"));
        let at = |w: &WidgetDto| json!({"x": w.rect.x + 40.0, "y": w.rect.y + 5.0});
        let first = ids(&mut app, "item.").remove(0);
        app.ok("ui.scroll", json!({"at": at(&first), "lines": [0, -40]}));
        let last = ids(&mut app, "item.").pop().unwrap();
        assert!(last.id != first.id && reachable(&mut app, &last), "{menu}: {last:?}");
        assert!(ids(&mut app, "option.").iter().all(|o| o.covered_by.is_none()));
        app.key("Escape", &[]);
        app.key("Escape", &[]);
    }
}

#[test]
fn a_covered_control_is_not_clicked() {
    let mut app = boxes(1);
    app.clicks(&["menu.create", "option.create.box"]);
    let window = app.widget("options.create.box");
    let under = |w: &WidgetDto| w.covered_by.as_deref() == Some("options.create.box");
    // Put the window over the channel box.
    let to = app.widget("channel.tx").rect;
    let grab = json!({"x": window.rect.x + 30.0, "y": window.rect.y + 12.0});
    app.drag(grab, json!({"x": to.x - 40.0, "y": to.y - 60.0}), &[]);
    assert!(under(&app.widget("channel.tx")), "{:?}", app.widget("channel.tx"));
    let e = app.call("ui.pointer", json!({"action": "click", "at": {"widget": "channel.tx"}})).unwrap_err();
    assert_eq!((e.code.as_str(), e.message.as_str()), ("not_visible", "'channel.tx' is covered by options.create.box"));
    assert!(app.widget("options.create.box.field.width").covered_by.is_none());
    app.click("options.create.box.close");
    app.click("channel.tx");
}

#[test]
fn a_click_that_closes_a_menu_does_nothing_else() {
    let mut app = boxes(1);
    app.click("menu.create");
    click(&mut app, json!({"widget": "pane.front", "anchor": [0.9, 0.9]}), &[]);
    assert!(app.find("item.create.box").is_none(), "the menu is closed");
    assert_eq!(app.selection().names, ["Box1"]);
    app.pointer(json!({"action": "click", "button": "right", "at": {"pane": "front", "node": "Box1"}}));
    assert!(app.find("context").is_some());
    click(&mut app, json!({"widget": "pane.front", "anchor": [0.95, 0.95]}), &[]);
    assert!(app.find("context").is_none());
    assert_eq!(app.selection().names, ["Box1"]);
    click(&mut app, json!({"widget": "pane.front", "anchor": [0.95, 0.95]}), &[]);
    assert!(app.selection().names.is_empty(), "the next one does");
}

#[test]
fn a_click_on_another_object_keeps_the_picked_components() {
    let mut app = boxes(2);
    app.click("outliner.Box1");
    app.key("F11", &[]);
    click(&mut app, json!({"pane": "front", "node": "Box1"}), &[]);
    let picked = app.selection().components;
    assert_eq!(picked.len(), 1);
    click(&mut app, json!({"pane": "front", "node": "Box2"}), &[]);
    assert_eq!(app.selection().components, picked);
    let (level, text) = message(&mut app);
    assert!(level == "warning" && text.starts_with("Box2 is not being edited"), "{level} {text}");
    click(&mut app, json!({"widget": "pane.front", "anchor": [0.02, 0.9]}), &[]);
    assert!(app.selection().components.is_empty(), "a click on nothing still clears");
}

#[test]
fn messages_use_the_words_of_the_interface() {
    let mut app = boxes(1);
    app.click("menu.display");
    app.click("item.view.toggle:xray");
    assert_eq!(message(&mut app).1, "X-Ray on");
    app.run("panel.toggle", json!({"panel": "channels"}));
    assert_eq!(message(&mut app).1, "Hide Channel Box");
    app.run("panel.toggle", json!({"panel": "channels"}));
    app.enter("channel.ty", "5 bananas");
    let (level, text) = message(&mut app);
    assert!(level == "error" && text.starts_with("Translate Y "), "{level} {text}");

    app.clicks(&["menu.create", "option.create.box"]);
    app.enter("options.create.box.field.width", "wide");
    let why = app.widget("options.create.box.apply").reason.unwrap();
    assert!(why.starts_with("Width "), "{why}");
}

#[test]
fn a_new_shelf_asks_for_its_name() {
    let mut app = App::new();
    let count = ids(&mut app, "shelf.tab.").len();
    app.run("window.options", json!({"command": "shelf.new_tab"}));
    app.key("Escape", &[]);
    assert!(app.ui().windows.is_empty(), "one press is enough");
    app.run("window.options", json!({"command": "shelf.new_tab"}));
    let box_ = app.widget("options.shelf.new_tab").rect;
    let red = |app: &mut App| {
        let img = app.screenshot(json!({}));
        let inside = |x: u32, y: u32| {
            let (x, y) = (x as f32, y as f32);
            x > box_.x && x < box_.x + box_.width && y > box_.y && y < box_.y + box_.height
        };
        img.enumerate_pixels().filter(|(x, y, p)| inside(*x, *y) && p[0] > 200 && p[1] < 150 && (90..130).contains(&p[2])).count()
    };
    assert_eq!(red(&mut app), 0, "no complaint before anything was typed");
    app.ok("ui.text", json!({"text": "Mine"}));
    assert_eq!(app.widget("options.shelf.new_tab.field.name").value, "Mine", "the field has the keyboard");
    app.key("Backspace", &[]);
    for _ in 0..4 {
        app.key("Backspace", &[]);
    }
    assert!(red(&mut app) > 5, "now it is a mistake");
    app.ok("ui.text", json!({"text": "Mine"}));
    app.click("options.shelf.new_tab.create");
    assert_eq!(ids(&mut app, "shelf.tab.").len(), count + 1);
}

#[test]
fn dropping_a_deleted_outliner_row_is_explained() {
    let mut app = boxes(2);
    app.click("outliner.Box1");
    app.pointer(json!({"action": "press", "button": "middle", "at": {"widget": "outliner.Box1"}}));
    hover(&mut app, json!({"widget": "outliner.Box2"}));
    let id = app.node("Box1").id;
    app.run("edit.delete", json!({}));
    app.pointer(json!({"action": "release", "button": "middle", "at": {"widget": "outliner.Box2"}}));
    let text = message(&mut app).1;
    assert!(!text.contains(&id) && text.contains("no longer in the scene"), "{text}");
}

#[test]
fn escape_ends_an_edit_a_script_left_open() {
    let mut app = boxes(1);
    let still = app.content();
    let begin = json!({"command": "transform.move", "params": {"delta": [0.05, 0, 0]}});
    app.ok("session.begin", begin.clone());
    let e = app.call("command.run", json!({"command": "create.box"})).unwrap_err();
    assert!(e.message.contains("Escape"), "{e}");
    hover(&mut app, json!({"widget": "pane.front"}));
    app.key("Escape", &[]);
    assert!(app.content() == still && message(&mut app).1 == "Cancelled");
    app.ok("session.begin", begin);
    app.key("Enter", &[]);
    assert_eq!(app.history().undo, ["Create Box1", "Move"]);
    app.run("create.box", json!({}));
}

/// Types into a field without Enter.
fn type_into(app: &mut App, widget: &str, text: &str) {
    app.click(widget);
    app.key("A", &["ctrl"]);
    app.ok("ui.text", json!({"text": text}));
}

#[test]
fn a_typed_value_goes_to_the_object_it_was_typed_for() {
    let at = |app: &mut App, name: &str| app.node(name).translate[1];
    // Whatever ends the typing, also when it selects or makes something else.
    type Way = (&'static str, fn(&mut App));
    let ways: [Way; 7] = [
        ("a row of the outliner", |app| app.click("outliner.Box1")),
        ("a create button", |app| app.click("shelf.0.3")),
        ("a menu item", |app| app.clicks(&["menu.select", "item.select.clear"])),
        ("the object in a pane", |app| click(app, json!({"pane": "front", "node": "Box1"}), &[])),
        ("the panel is hidden", |app| drop(app.run("panel.toggle", json!({"panel": "channels"})))),
        ("a command of a script", |app| {
            app.run("select.set", json!({"items": {"nodes": ["Box1"]}}));
        }),
        ("an edit of a script", |app| {
            app.ok("session.begin", json!({"command": "create.cone"}));
            app.ok("session.commit", json!({}));
        }),
    ];
    for (what, end) in ways {
        let mut app = boxes(2);
        type_into(&mut app, "channel.ty", "11");
        end(&mut app);
        assert_eq!((at(&mut app, "Box2"), at(&mut app, "Box1")), (0.011, 0.0), "{what}");
        let sets = app.history().undo.iter().filter(|u| u.contains("Translate Y")).count();
        assert_eq!(sets, 1, "{what}: {:?}", app.history().undo);
        app.key("Enter", &[]);
        assert_eq!(app.history().undo.iter().filter(|u| u.contains("Translate Y")).count(), 1, "{what}: once");
    }

    let mut app = boxes(2);
    type_into(&mut app, "channel.name", "Foo");
    app.click("outliner.Box1");
    assert_eq!((app.scene().nodes[1].name.as_str(), app.selection().names), ("Foo", vec!["Box1".to_owned()]));
    app.click("outliner.Foo");
    type_into(&mut app, "channel.input.width", "55");
    app.click("outliner.Box1");
    let width = |app: &mut App, n: &str| app.node(n).bounds.map(|b| b[1][0] - b[0][0]).unwrap();
    assert!((width(&mut app, "Foo") - 0.055).abs() < 1e-9 && (width(&mut app, "Box1") - 0.02).abs() < 1e-9);

    // A name typed into a row, with a click on the row above and on the one below.
    for (row, other) in [("Foo", "Box1"), ("Box1", "Foo")] {
        app.click(&format!("outliner.{row}"));
        app.key("F2", &[]);
        app.ok("ui.text", json!({"text": format!("{row}X")}));
        app.click(&format!("outliner.{other}"));
        app.node(&format!("{row}X"));
        assert_eq!(app.selection().names, [other]);
        app.run("edit.undo", json!({}));
    }
}

#[test]
fn fields_above_and_below_finish_each_other() {
    let mut app = boxes(1);
    type_into(&mut app, "channel.ty", "11");
    type_into(&mut app, "channel.tx", "12");
    type_into(&mut app, "channel.tz", "13");
    app.key("Escape", &[]);
    assert_eq!(app.node("Box1").translate, [0.012, 0.011, 0.0]);
}

#[test]
fn a_refused_value_is_reported_although_the_click_worked() {
    let mut app = boxes(2);
    type_into(&mut app, "channel.ty", "5 bananas");
    app.click("outliner.Box1");
    assert_eq!(app.selection().names, ["Box1"]);
    let (level, text) = message(&mut app);
    assert!(level == "error" && text.starts_with("Translate Y "), "{level} {text}");
}

#[test]
fn keys_for_a_pane_go_to_the_one_under_the_pointer() {
    let mut app = boxes(1);
    click(&mut app, json!({"widget": "pane.top", "anchor": [0.1, 0.1]}), &[]);
    app.click("outliner.Box1");
    assert_eq!(app.ui().active_pane, "top");
    let (top, persp) = (app.pane("top"), app.pane("persp"));
    hover(&mut app, json!({"widget": "pane.persp"}));
    app.key("F", &[]);
    assert_eq!(app.pane("top").height, top.height);
    let framed = app.pane("persp").height;
    assert!(framed != persp.height && app.ui().active_pane == "persp");
    app.key("4", &[]);
    assert_eq!(
        (app.pane("persp").display["shading"].clone(), app.pane("top").display.clone()),
        (json!("wireframe"), top.display)
    );
    app.key("OpenBracket", &[]);
    assert_eq!(app.pane("persp").height, persp.height);
    app.key("CloseBracket", &[]);
    assert_eq!(app.pane("persp").height, framed);

    // Keys that are not about a pane leave the active one alone, and so do those that name one.
    hover(&mut app, json!({"widget": "pane.side"}));
    app.key("W", &[]);
    app.key("F", &["shift"]);
    app.run("keys.bind", json!({"keys": "Ctrl+Alt+T", "command": "view.frame_all", "params": {"pane": "top"}}));
    app.key("T", &["ctrl", "alt"]);
    assert_eq!(app.ui().active_pane, "persp");
    assert!(app.pane("top").height != top.height);
    // Away from the panes the active one is meant.
    hover(&mut app, json!({"widget": "outliner.Box1"}));
    app.key("5", &[]);
    assert_eq!(app.pane("persp").display["shading"], "solid");
}

#[test]
fn notes_of_a_command_are_in_the_status_line() {
    // Two boxes face to face become one mesh whose faces in between coincide.
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("create.box", json!({"position": ["20 mm", 0, 0]}));
    app.run("select.all", json!({}));
    app.run("mesh.combine", json!({}));
    app.key("F9", &[]);
    app.run("select.all", json!({}));
    app.clicks(&["menu.edit_mesh", "item.edit_mesh.merge"]);
    let (level, text) = message(&mut app);
    assert_eq!(level, "warning");
    assert!(text.starts_with("Merge vertices. 4 edges are now shared by more than two faces"), "{text}");
    assert!(text.ends_with("Merged 8 vertices into 4"), "{text}");
    assert_eq!(app.widget("status.message").label, text);

    // Through an option box as well. What is only worth knowing is no warning.
    let mut app = boxes(1);
    app.enter("channel.tx", "5");
    app.clicks(&["menu.modify", "option.modify.freeze", "options.modify.freeze.create"]);
    let (level, text) = message(&mut app);
    assert_eq!((level.as_str(), text.as_str()), ("info", "Freeze transforms. Creation inputs are no longer editable: Box1"));
}

#[test]
fn an_inset_over_a_ridge_keeps_the_solid() {
    let mut app = App::new();
    app.run("create.cone", json!({"segments": 6}));
    let before = app.mesh("Cone1");
    app.key("F11", &[]);
    let side = before.faces.iter().find(|f| f.normal[1] > 0.1 && f.normal[2] > 0.1).unwrap();
    let next = |f: &&mesh_control::MeshFaceDto| {
        f.id != side.id && f.normal[1] > 0.1 && f.vertices.iter().filter(|v| side.vertices.contains(v)).count() == 2
    };
    let next = before.faces.iter().filter(next).max_by(|a, b| a.normal[2].total_cmp(&b.normal[2])).unwrap();
    for (f, m) in [(side, &[][..]), (next, &["shift"][..])] {
        click(&mut app, json!({"pane": "persp", "node": "Cone1", "face": f.id}), m);
    }
    assert_eq!(app.selection().components.len(), 2);
    app.clicks(&["menu.edit_mesh", "option.edit_mesh.inset"]);
    app.enter("options.edit_mesh.inset.field.amount", "1 mm");
    app.click("options.edit_mesh.inset.create");
    let after = app.mesh("Cone1");
    assert_eq!(after.faces.len(), before.faces.len() + 4);
    assert!((after.volume / before.volume - 1.0).abs() < 1e-9, "{} {}", before.volume, after.volume);
}
