//! What cannot run now still shows its options and says why, and wakes up when it can.

mod common;
use common::App;
use mesh_control::WidgetDto;
use serde_json::json;

fn ids(app: &mut App, prefix: &str) -> Vec<WidgetDto> {
    app.get("ui.widgets", json!({"prefix": prefix}))
}
fn double(app: &mut App, widget: &str) {
    app.pointer(json!({"action": "double_click", "at": {"widget": widget}}));
}
/// The only window that is open, as an option box; and closes it.
#[track_caller]
fn close_box(app: &mut App, of: &str) {
    assert_eq!(app.ui().windows, [format!("options.{of}")]);
    let reason = app.widget(&format!("options.{of}.apply")).reason;
    let shown = app.find(&format!("options.{of}.error")).map(|w| w.label);
    if let Some(why) = &reason {
        // A value that is still to be typed is no reason to complain in red.
        assert!(shown.is_none() || shown.as_ref() == Some(why), "{of}: {shown:?} {why}");
        assert!(!app.widget(&format!("options.{of}.create")).enabled, "{of}");
    }
    app.click(&format!("options.{of}.close"));
    assert!(app.ui().windows.is_empty(), "{of}");
}

#[test]
fn every_option_square_opens_its_window_with_nothing_selected() {
    let mut app = App::new();
    let (mut squares, mut disabled) = (0, 0);
    for top in ids(&mut app, "menu.") {
        app.click(&top.id);
        let subs: Vec<_> = ids(&mut app, "menu.").into_iter().filter(|w| w.rect.y > top.rect.y + top.rect.height).collect();
        let own: Vec<_> = ids(&mut app, "option.").into_iter().map(|w| (None, w)).collect();
        let mut all = own.clone();
        for sub in subs {
            app.click(&sub.id);
            let more = ids(&mut app, "option.").into_iter().filter(|w| own.iter().all(|(_, o)| o.id != w.id));
            all.extend(more.map(|w| (Some(sub.id.clone()), w)));
        }
        (0..3).for_each(|_| app.key("Escape", &[]));
        for (sub, w) in all {
            assert!(w.enabled, "{w:?}");
            app.click(&top.id);
            sub.iter().for_each(|s| app.click(s));
            let command = w.id.strip_prefix("option.").unwrap();
            disabled += usize::from(!app.widget(&format!("item.{command}")).enabled);
            app.click(&w.id);
            close_box(&mut app, command);
            squares += 1;
        }
    }
    assert!(squares > 30 && disabled > 10, "{squares} {disabled}");
    assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (0, 0));
}

#[test]
fn a_box_wakes_up_when_its_command_can_run() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("select.clear", json!({}));
    app.clicks(&["menu.edit_mesh", "option.edit_mesh.extrude"]);
    let [create, apply, error] = ["create", "apply", "error"].map(|w| format!("options.edit_mesh.extrude.{w}"));
    let why = app.widget(&apply).reason.expect("nothing is selected");
    assert_eq!(app.widget(&error).label, why, "the window itself says it, not only the button");
    // The values can be set and kept meanwhile.
    app.enter("options.edit_mesh.extrude.field.distance", "4 mm");
    app.click("options.edit_mesh.extrude.save");
    assert!(app.find(&error).is_some());
    let face = app.face_towards("Box1", [0.0, 1.0, 0.0]).id;
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [face]}}));
    assert!(app.widget(&create).enabled && app.widget(&apply).enabled && app.find(&error).is_none());
    assert_eq!(app.mesh("Box1").faces.len(), 10, "and shows its preview");
    app.run("select.clear", json!({}));
    assert!(!app.widget(&apply).enabled);
    assert_eq!(app.mesh("Box1").faces.len(), 6);
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [face]}}));
    app.click(&create);
    assert_eq!((app.mesh("Box1").faces.len(), app.history().undo.len()), (10, 2));
    let b = app.node("Box1").bounds.unwrap();
    assert!((b[1][1] - b[0][1] - 0.024).abs() < 1e-9 || (b[1][1] - b[0][1] - 0.014).abs() < 1e-9, "{b:?}");
}

#[test]
fn a_box_does_not_keep_the_complaint_of_an_earlier_moment() {
    let mut app = App::new();
    app.run("window.options", json!({"command": "edit_mesh.bevel"}));
    app.run("window.options", json!({"command": "create.torus"}));
    // The torus has the preview now, and nothing is selected yet.
    assert!(!app.widget("options.edit_mesh.bevel.apply").enabled);
    app.click("options.create.torus.create");
    app.run("select.mode", json!({"mode": "edge"}));
    let edge = app.mesh("Torus1").edges[0].id;
    app.run("select.set", json!({"items": {"nodes": ["Torus1"], "edges": [edge]}}));
    assert_eq!(app.widget("options.edit_mesh.bevel.apply").reason, None);
}

#[test]
fn commands_that_do_not_exist_yet_say_so_in_a_window() {
    let mut app = App::new();
    for command in ["file.export_3mf", "tool.multi_cut", "uv.unfold"] {
        app.run("window.options", json!({"command": command}));
        let error = app.widget(&format!("options.{command}.error")).label;
        assert!(error.contains("not"), "{command}: {error}");
        close_box(&mut app, command);
    }
    // One that is there already comes to the front instead of opening twice.
    app.run("window.options", json!({"command": "create.box"}));
    app.run("window.options", json!({"command": "create.box"}));
    assert_eq!(app.ui().windows.len(), 1);
}

#[test]
fn shelf_buttons_open_their_options_whether_they_work_or_not() {
    let mut app = App::new();
    let mut disabled = 0;
    for tab in 0..4 {
        app.click(&format!("shelf.tab.{tab}"));
        let shelf = app.0.shell().profile().sections["shelves"]["shelves"][tab].clone();
        for (i, b) in shelf["buttons"].as_array().unwrap().iter().enumerate() {
            let command = b["command"].as_str().unwrap();
            let id = format!("shelf.{tab}.{i}");
            let w = app.widget(&id);
            app.pointer(json!({"action": "click", "button": "right", "at": {"widget": id}}));
            app.click("shelf.context.options");
            close_box(&mut app, command);
            if w.enabled {
                continue;
            }
            disabled += 1;
            // One click says why, two open the window.
            app.click(&id);
            let status = app.ui().status;
            assert_eq!(status.level, "warning");
            assert!(status.message.contains(w.reason.as_deref().unwrap()), "{status:?}");
            double(&mut app, &id);
            close_box(&mut app, command);
        }
    }
    assert!(disabled > 10, "{disabled}");
    assert_eq!((app.scene().nodes.len(), app.history().undo.len()), (0, 0));
}

#[test]
fn a_double_click_on_a_working_button_leaves_no_edit_behind() {
    let mut app = App::new();
    app.click("shelf.0.0");
    assert_eq!(app.scene().nodes.len(), 1, "one click makes a box");
    double(&mut app, "shelf.0.0");
    assert_eq!(app.ui().windows, ["options.create.box"]);
    assert_eq!(app.history().undo.len(), 1);
    app.click("options.create.box.close");
    assert_eq!(app.scene().nodes.len(), 1);
    // Two slow clicks are two boxes.
    app.click("shelf.0.0");
    app.click("shelf.0.0");
    assert_eq!((app.scene().nodes.len(), app.ui().windows.len()), (3, 0));
}

#[test]
fn a_double_click_takes_its_edit_back_also_when_the_history_is_full() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    for i in 0..210 {
        app.run("edit.rename", json!({"name": format!("Part{i}")}));
    }
    let full = app.history().undo.len();
    assert_eq!(full, 200, "no longer the limit; this test needs a full history");
    double(&mut app, "shelf.0.1");
    close_box(&mut app, "create.plane");
    let left = app.scene().nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>();
    assert_eq!((left, app.history().redo.len()), (vec!["Part209".to_owned()], 1));
}

#[test]
fn boxes_opened_one_after_another_can_all_be_read() {
    let mut app = App::new();
    let commands = ["mesh.boolean_union", "mesh.boolean_difference", "edit_mesh.bevel", "tool.multi_cut", "select.edge_loop"];
    for c in commands {
        app.run("window.options", json!({"command": c}));
    }
    for c in commands {
        let hidden: Vec<_> = ids(&mut app, &format!("options.{c}")).into_iter().filter(|w| w.covered_by.is_some()).collect();
        assert!(hidden.is_empty(), "{hidden:?}");
    }
}

#[test]
fn a_double_click_on_a_disabled_button_undoes_nothing() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.run("create.sphere", json!({}));
    app.run("select.all", json!({}));
    app.click("shelf.tab.2");
    app.click("shelf.2.3");
    assert!(!app.widget("shelf.2.3").enabled, "they are one object now");
    let before = (app.content(), app.history());
    app.ok("ui.step", json!({"frames": 10, "seconds": 0.5}));
    double(&mut app, "shelf.2.3");
    close_box(&mut app, "mesh.combine");
    assert!(before == (app.content(), app.history()));
}

#[test]
fn toolbox_buttons_open_their_options() {
    let mut app = App::new();
    let why = app.widget("tool.multi_cut").reason.unwrap();
    app.click("tool.multi_cut");
    assert!(app.ui().status.message.contains(&why));
    double(&mut app, "tool.multi_cut");
    close_box(&mut app, "tool.multi_cut");
    app.pointer(json!({"action": "click", "button": "right", "at": {"widget": "tool.multi_cut"}}));
    app.click("tool.context.options");
    close_box(&mut app, "tool.multi_cut");
    for (tool, field) in [("move", "snap_step"), ("scale", "handle_size"), ("select", "pick_reach")] {
        double(&mut app, &format!("tool.{tool}"));
        assert_eq!(app.ui().tool, format!("tool.{tool}"));
        app.widget(&format!("dialog.preferences.field.{field}"));
        app.click("dialog.preferences.close");
    }
}
