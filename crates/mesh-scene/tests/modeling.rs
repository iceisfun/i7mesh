//! Mesh commands on a selection: what is selected next, repeating, sets, instances and drags.

mod common;
use common::{Scene, call};
use mesh_core::DVec3;
use mesh_scene::{SelectMode, SessionKind};
use serde_json::json;

fn face_towards(s: &Scene, name: &str, n: DVec3) -> u64 {
    let mesh = s.doc().mesh_of(s.id(name)).unwrap();
    mesh.faces().iter().find(|f| mesh.face_normal(f).dot(n) > 0.9).unwrap().id.0
}

fn height(s: &Scene) -> f64 {
    s.doc().world_bounds(s.id("A")).size().y
}

#[test]
fn extrude_selects_the_cap_so_that_repeat_goes_on() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let top = face_towards(&s, "A", DVec3::Y);
    s.pick("A", "faces", &[top]);
    s.run("edit_mesh.extrude", json!({"distance": "10 mm"}));
    s.run("edit.repeat_last", json!({}));
    s.run("edit.repeat_last", json!({}));
    assert!((height(&s) - 0.05).abs() < 1e-12);
    assert_eq!((s.0.selection().mode, s.components().len()), (SelectMode::Face, 1));
    let stats = s.doc().mesh_of(s.id("A")).unwrap().stats();
    assert!(stats.closed && stats.faces == 18);
    for _ in 0..3 {
        s.0.undo().unwrap();
    }
    assert_eq!(s.components(), [top]);
}

#[test]
fn an_extrude_drag_is_evaluated_from_the_start() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let top = face_towards(&s, "A", DVec3::Y);
    s.pick("A", "faces", &[top]);
    let entries = s.0.history().len();
    s.0.begin_session(SessionKind::Drag, call("edit_mesh.extrude", json!({"distance": 0.001}))).unwrap();
    for i in 1..=20 {
        s.0.update_session(json!({"distance": 0.001 * f64::from(i)}).as_object().unwrap().clone()).unwrap();
        assert_eq!(s.doc().mesh_of(s.id("A")).unwrap().faces().len(), 10);
    }
    s.0.commit_session().unwrap();
    assert!((height(&s) - 0.04).abs() < 1e-12);
    assert_eq!(s.0.history().len(), entries + 1);
}

#[test]
fn instances_show_the_edit_and_sets_keep_their_parts() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.run("edit.duplicate_special", json!({"linked": true, "translate": [0.1, 0, 0]}));
    let top = face_towards(&s, "A", DVec3::Y);
    s.pick("A", "faces", &[top]);
    s.run("select.save_set", json!({"name": "top"}));
    s.run("edit_mesh.poke", json!({}));
    let mesh = s.doc().mesh_of(s.id("A1")).unwrap();
    assert_eq!(mesh.faces().len(), 9);
    assert_eq!(s.doc().sets["top"].len(), 4, "a split face stays in the set as all of its parts");
    s.select(&["A1"]);
    s.run("mesh.triangulate", json!({}));
    assert_eq!(s.doc().mesh_of(s.id("A")).unwrap().faces().len(), 14);
}

#[test]
fn walking_and_converting_components() {
    let mut s = Scene::new();
    s.create("A", json!({"sub_width": 4, "sub_height": 4, "sub_depth": 4}));
    s.pick("A", "faces", &[1]);
    s.run("select.grow", json!({}));
    let grown = s.components().len();
    assert!(grown > 1);
    s.run("select.shrink", json!({}));
    assert_eq!(s.components(), [1]);
    s.run("select.convert", json!({"to": "edge"}));
    assert_eq!((s.0.selection().mode, s.components().len()), (SelectMode::Edge, 4));
    let edge = s.components()[0];
    s.pick("A", "edges", &[edge]);
    s.run("select.edge_ring", json!({}));
    assert_eq!(s.components().len(), 16, "around the box");
    s.pick("A", "faces", &[1]);
    s.run("select.shell", json!({}));
    assert_eq!(s.components().len(), 96);
    s.run("select.back", json!({}));
    assert_eq!(s.components(), [1]);
}
