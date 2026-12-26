//! Modes, order, walking, sets, similarity and the selection history.

mod common;
use common::{Scene, call};
use mesh_core::{ComponentKind, EdgeId, FaceId};
use mesh_scene::{SelectMode, Targets};
use serde_json::json;

fn row() -> Scene {
    let mut s = Scene::new();
    for (i, n) in ["A", "B", "C"].iter().enumerate() {
        s.create(n, json!({"position": [0.1 * i as f64, 0, 0]}));
    }
    s
}

#[test]
fn the_last_picked_is_active() {
    let mut s = row();
    s.select(&["A", "B"]);
    s.run("select.set", json!({"items": {"nodes": ["A"]}, "op": "add"}));
    assert_eq!(s.selected(), ["B", "A"]);
    assert_eq!(s.0.selection().active_object(), Some(s.id("A")));
    s.run("select.set", json!({"items": {"nodes": ["C", "B"]}, "op": "toggle"}));
    assert_eq!(s.selected(), ["A", "C"]);
    s.run("select.set", json!({"items": [{"nodes": ["A"]}], "op": "remove"}));
    assert_eq!(s.selected(), ["C"]);
    s.run("select.invert", json!({}));
    assert_eq!(s.selected(), ["A", "B"]);
    s.refused("select.set", json!({"items": [{"nodes": ["A"]}, {"nodes": ["B"], "faces": [1]}]}));
    s.refused("select.set", json!({"items": {"nodes": ["A"], "faces": [1], "edges": [1]}}));
    s.refused("select.set", json!({"items": {"nodes": ["A"], "faces": [99]}}));
    s.refused("select.set", json!({"items": {"nodes": ["Z"]}}));
}

#[test]
fn walking_the_hierarchy() {
    let mut s = row();
    s.select(&["A", "B"]);
    s.run("edit.group", json!({"name": "G"}));
    for (command, want) in [
        ("select.walk_down", "A"),
        ("select.walk_next", "B"),
        ("select.walk_next", "A"),
        ("select.walk_previous", "B"),
        ("select.walk_up", "G"),
        ("select.walk_next", "C"),
    ] {
        s.run(command, json!({}));
        assert_eq!(s.selected(), [want], "{command}");
    }
    for command in ["select.walk_up", "select.walk_down"] {
        assert!(!s.run(command, json!({})).changed);
    }
    s.select(&["G"]);
    s.run("select.hierarchy", json!({}));
    assert_eq!(s.selected(), ["G", "A", "B"]);
}

#[test]
fn modes_keep_the_objects_open() {
    let mut s = row();
    s.select(&["A", "B"]);
    s.run("select.mode", json!({"mode": "edge"}));
    s.run("select.all", json!({}));
    assert_eq!(s.components().len(), 24);
    s.run("select.clear", json!({}));
    assert_eq!((s.components().len(), s.selected()), (0, vec!["A".to_owned(), "B".into()]));
    s.pick("B", "edges", &[3]);
    s.run("select.invert", json!({}));
    assert_eq!(s.components().len(), 23);
    s.run("select.toggle_mode", json!({}));
    assert_eq!(s.0.selection().mode, SelectMode::Object);
    s.run("select.toggle_mode", json!({}));
    assert_eq!((s.0.selection().mode, s.components().len()), (SelectMode::Vertex, 0));
}

#[test]
fn going_back_and_forward_is_separate_from_undo() {
    let mut s = row();
    let entries = s.0.history().len();
    s.select(&["A"]);
    s.select(&["B"]);
    s.pick("B", "faces", &[1, 2]);
    s.run("select.back", json!({}));
    s.run("select.back", json!({}));
    assert_eq!(s.selected(), ["A"]);
    s.run("select.forward", json!({}));
    s.run("select.forward", json!({}));
    assert_eq!((s.components(), s.0.history().len()), (vec![1, 2], entries));
    assert!(!s.0.availability("select.forward").enabled);
    // Steps to things that are gone are passed over.
    s.on(&["B"], "edit.delete", json!({}));
    s.select(&["C"]);
    s.run("select.back", json!({}));
    s.run("select.back", json!({}));
    assert_eq!(s.selected(), ["A"]);
}

#[test]
fn selecting_does_not_lose_redo() {
    let mut s = row();
    s.0.undo().unwrap();
    s.select(&["A"]);
    assert!(s.0.availability("edit.redo").enabled);
    s.0.redo().unwrap();
    assert_eq!(s.selected(), ["C"]);
}

#[test]
fn saved_sets_can_be_recalled_and_undone() {
    let mut s = row();
    assert!(!s.0.availability("select.load_set").enabled);
    s.pick("A", "faces", &[5, 2]);
    s.run("select.save_set", json!({"name": "caps"}));
    s.select(&["C", "A"]);
    s.run("select.save_set", json!({"name": "ends"}));
    s.run("select.load_set", json!({"name": "caps"}));
    assert_eq!((s.0.selection().mode, s.components()), (SelectMode::Face, vec![5, 2]));
    s.run("select.load_set", json!({"name": "ends"}));
    assert_eq!((s.0.selection().mode, s.selected()), (SelectMode::Object, vec!["C".to_owned(), "A".into()]));
    s.select(&["B"]);
    s.run("select.load_set", json!({"name": "ends", "op": "add"}));
    assert_eq!(s.selected(), ["B", "C", "A"]);
    assert_eq!(s.refused("select.load_set", json!({"name": "x"})), "name 'x' is not a saved set (known: caps, ends)");

    // Deleted things leave the sets, empty sets go, undo brings both back.
    s.select(&["A"]);
    s.run("edit.delete", json!({}));
    assert_eq!(s.doc().sets.keys().collect::<Vec<_>>(), ["ends"]);
    assert_eq!(s.doc().sets["ends"].len(), 1);
    s.0.undo().unwrap();
    assert_eq!(s.doc().sets.len(), 2);
    s.run("select.delete_set", json!({"name": "ends"}));
    assert_eq!(s.doc().sets.len(), 1);
    s.pick("A", "faces", &[2]);
    s.run("edit.delete", json!({}));
    assert_eq!(s.doc().sets["caps"].len(), 1);
}

#[test]
fn similar_components() {
    let mut s = Scene::new();
    s.create("A", json!({"width": 0.04, "sub_width": 2}));
    let mesh = s.doc().mesh_of(s.id("A")).unwrap().clone();
    let top = mesh.faces().iter().find(|f| mesh.face_normal(f).y > 0.9).unwrap().id.0;
    let side = mesh.faces().iter().find(|f| mesh.face_normal(f).x > 0.9).unwrap().id.0;
    let mut count = |kind: &str, id: u64, p: serde_json::Value| {
        s.pick("A", kind, &[id]);
        s.run("select.similar", p);
        assert_eq!(s.components().last(), Some(&id), "the picked one stays active");
        s.components().len()
    };
    assert_eq!(count("faces", top, json!({})), 2);
    assert_eq!(count("faces", top, json!({"angle": 90})), 8);
    assert_eq!(count("faces", side, json!({"by": "normal"})), 1);
    assert_eq!(count("faces", side, json!({"by": "area"})), 10);
    assert_eq!(count("faces", side, json!({"by": "sides"})), 10);
    let along = |x: bool| {
        let at = |v| mesh.position(v).unwrap();
        mesh.edges().iter().find(|e| ((at(e.v[1]) - at(e.v[0])).normalize().x.abs() > 0.9) == x).unwrap().id.0
    };
    assert_eq!(count("edges", along(true), json!({"by": "direction"})), 8);
    assert_eq!(count("edges", along(true), json!({"by": "length"})), mesh.edges().len());
    // The four edges between the halves are flat, the others are ridges of 90 degrees.
    assert_eq!(count("edges", along(true), json!({"by": "fold"})), mesh.edges().len() - 4);
    assert_eq!(count("vertices", 1, json!({})), 8);
    s.pick("A", "vertices", &[1]);
    assert!(s.refused("select.similar", json!({"by": "area"})).contains("does not fit"));
}

#[test]
fn similar_lengths_are_measured_as_seen() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.set("A", json!({"scale": [2, 1, 1]}));
    let mesh = s.doc().mesh_of(s.id("A")).unwrap().clone();
    let at = |v| mesh.position(v).unwrap();
    let long = mesh.edges().iter().find(|e| (at(e.v[1]) - at(e.v[0])).x.abs() > 1e-6).unwrap().id;
    s.pick("A", "edges", &[long.0]);
    s.run("select.similar", json!({}));
    assert_eq!(s.components().len(), 4);
}

#[test]
fn instances_of_a_shape() {
    let mut s = row();
    s.select(&["A"]);
    s.run("edit.duplicate_special", json!({"linked": true, "copies": 2, "translate": [0, 0.1, 0]}));
    s.select(&["A1"]);
    s.run("select.instances", json!({}));
    assert_eq!(s.selected(), ["A", "A2", "A1"]);
}

#[test]
fn mesh_edits_follow_other_occurrences_and_do_nothing_twice() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.pick("A", "edges", &[1, 2]);
    s.run("edit_mesh.harden", json!({}));
    let again = s.run("edit_mesh.harden", json!({}));
    assert!(!again.changed, "no undo entry for an edit that changes nothing");
    assert!(s.doc().mesh_of(s.id("A")).unwrap().edge(EdgeId(1)).unwrap().hard);

    s.run("edit.duplicate", json!({"linked": true}));
    let items = json!([{"nodes": ["A"], "faces": [1, 2]}, {"nodes": ["A1"], "faces": [2, 3]}]);
    s.run("select.set", json!({"items": items}));
    s.run("edit.delete", json!({}));
    let left = s.doc().mesh_of(s.id("A")).unwrap().component_ids(ComponentKind::Face);
    assert_eq!(left, [4, 5, 6].map(|i| FaceId(i).into()), "each listed face once");
    assert!(s.components().is_empty());
}

#[test]
fn an_explicit_target_leaves_the_mode_alone() {
    let mut s = row();
    s.pick("A", "faces", &[1]);
    let c = call("edit.delete", json!({}));
    s.try_call(&c.clone().on(Targets { nodes: vec!["B".into()], ..Targets::default() })).unwrap();
    assert_eq!((s.0.selection().mode, s.components()), (SelectMode::Face, vec![1]));
    let bad = Targets { nodes: vec!["A".into(), "C".into()], faces: vec![1], ..Targets::default() };
    assert_eq!(s.try_call(&c.on(bad)).unwrap_err().code(), "bad_parameter");
}

#[test]
fn sets_do_not_wander_when_a_primitive_is_rebuilt() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.pick("A", "faces", &[3]);
    s.run("select.save_set", json!({"name": "f"}));
    let out = s.run("shape.set_param", json!({"param": "width", "value": "3 cm"}));
    assert!(out.notes.is_empty() && s.components() == [3], "the same faces, only larger");
    let out = s.run("shape.set_param", json!({"param": "sub_width", "value": 4}));
    assert_eq!(out.notes.len(), 1);
    assert!(s.doc().sets.is_empty() && s.components().is_empty());
}
