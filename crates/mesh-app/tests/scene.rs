//! Hierarchy, placement, duplicates and sets through the running program: keys, menus and typed values.

mod common;
use common::App;
use serde_json::{Value, json};

/// Three boxes in a row, 30 mm apart: Box1, Box2, Box3.
fn row() -> App {
    let mut app = App::new();
    for x in 0..3 {
        app.run("create.box", json!({"position": [0.03 * f64::from(x), 0, 0]}));
    }
    app
}

fn select(app: &mut App, names: &[&str]) {
    app.run("select.set", json!({"items": {"nodes": names}}));
}

/// Names with their depth, as the Outliner lists them.
fn tree(app: &mut App) -> Vec<String> {
    app.scene().nodes.iter().map(|n| format!("{}{}", "..".repeat(n.path.matches('/').count()), n.name)).collect()
}

fn center(app: &mut App, name: &str) -> [f64; 3] {
    let b = app.node(name).bounds.unwrap();
    std::array::from_fn(|i| (b[0][i] + b[1][i]) * 0.5)
}

#[track_caller]
fn near(a: [f64; 3], b: [f64; 3]) {
    assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9), "{a:?} is not {b:?}");
}

#[test]
fn group_move_and_ungroup_with_keys() {
    let mut app = row();
    select(&mut app, &["Box1", "Box3"]);
    app.key("G", &["ctrl"]);
    assert_eq!(tree(&mut app), ["Group1", "..Box1", "..Box3", "Box2"]);
    assert_eq!(app.selection().names, ["Group1"]);
    app.enter("channel.ty", "+=1/2 in");
    near(center(&mut app, "Box3"), [0.06, 0.0127, 0.0]);
    app.run("edit.ungroup", json!({}));
    near(center(&mut app, "Box3"), [0.06, 0.0127, 0.0]);
    assert_eq!(tree(&mut app), ["Box1", "Box3", "Box2"]);
    for _ in 0..3 {
        app.key("Z", &["ctrl"]);
    }
    assert_eq!(tree(&mut app), ["Box1", "Box2", "Box3"]);
    near(center(&mut app, "Box3"), [0.06, 0.0, 0.0]);
}

#[test]
fn parent_and_unparent_with_keys() {
    let mut app = row();
    app.run("transform.set", json!({"rotate": [0, 0, 40], "scale": [2, 1, 1]}));
    select(&mut app, &["Box1", "Box2", "Box3"]);
    app.key("P", &[]);
    assert_eq!(tree(&mut app), ["Box3", "..Box1", "..Box2"]);
    near(center(&mut app, "Box1"), [0.0; 3]);
    app.key("P", &["shift"]);
    assert_eq!(tree(&mut app), ["Box3", "Box1", "Box2"]);
    near(center(&mut app, "Box2"), [0.03, 0.0, 0.0]);
}

#[test]
fn duplicate_move_and_repeat_makes_a_row() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    app.key("D", &["ctrl"]);
    app.enter("channel.tz", "25 mm");
    app.key("D", &["shift"]);
    app.key("D", &["shift"]);
    near(center(&mut app, "Box4"), [0.0, 0.0, 0.075]);
    assert_eq!(app.history().undo.len(), 5, "one entry for each action");
}

#[test]
fn hide_and_show_with_keys() {
    let mut app = row();
    select(&mut app, &["Box1", "Box2"]);
    app.key("H", &["ctrl"]);
    let shown = |app: &mut App| app.scene().nodes.iter().filter(|n| n.visible).count();
    assert_eq!((shown(&mut app), app.selection().names.len()), (1, 0));
    app.key("H", &["ctrl", "shift"]);
    assert_eq!((shown(&mut app), app.selection().names), (3, vec!["Box1".to_owned(), "Box2".into()]));
}

#[test]
fn freezing_and_aligning_from_the_menus() {
    let mut app = row();
    app.run("transform.set", json!({"rotate": [10, 20, 30], "scale": [1, 2, 1]}));
    let before = app.node("Box3").bounds;
    app.click("menu.modify");
    app.click("item.modify.freeze");
    assert_eq!(app.widget("channel.tx").value, "0 mm");
    assert_eq!(app.widget("channel.sy").value, "1");
    let after = app.node("Box3").bounds;
    for (a, b) in before.unwrap().iter().flatten().zip(after.unwrap().iter().flatten()) {
        assert!((a - b).abs() < 1e-12);
    }
    select(&mut app, &["Box1", "Box2"]);
    app.click("menu.modify");
    app.click("item.modify.align");
    near(center(&mut app, "Box1"), [0.03, 0.0, 0.0]);
}

#[test]
fn locked_objects_refuse_and_say_so() {
    let mut app = row();
    app.run("edit.set_locked", json!({"locked": true}));
    app.key("Delete", &[]);
    assert_eq!(app.scene().nodes.len(), 3);
    assert!(app.ui().status.message.contains("'Box3' is locked"), "{}", app.ui().status.message);
}

#[test]
fn sets_and_measuring_over_the_protocol() {
    let mut app = row();
    select(&mut app, &["Box3", "Box1"]);
    app.run("select.save_set", json!({"name": "ends"}));
    app.run("select.clear", json!({}));
    app.run("select.load_set", json!({"name": "ends"}));
    assert_eq!(app.selection().names, ["Box3", "Box1"]);
    let m = app.run("measure.selection", json!({}));
    assert_eq!(m["data"]["between"]["distance"], Value::from(0.06));
    let undo = app.history().undo.len();
    app.run("measure.selection", json!({}));
    assert_eq!(app.history().undo.len(), undo);
}
