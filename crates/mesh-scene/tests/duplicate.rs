//! Copies, arrays and repeating them.

mod common;
use common::{Scene, degrees, near, same_points};
use mesh_core::DVec3;
use serde_json::json;

fn at(s: &Scene, n: &str) -> DVec3 {
    s.world(n).translation
}

#[test]
fn a_duplicate_is_independent_and_an_instance_is_not() {
    let mut s = Scene::new();
    s.create("A", json!({"position": [0.1, 0, 0]}));
    let original = s.points("A");
    let out = s.run("edit.duplicate", json!({}));
    assert_eq!((s.selected(), out.message.as_str()), (vec!["A1".to_owned()], "Duplicate 1 object"));
    same_points(&s.points("A1"), &original);
    assert_ne!(s.node("A").shape(), s.node("A1").shape());
    assert!(s.doc().shape_of(s.id("A1")).unwrap().source.is_some(), "the creation inputs come along");
    s.select(&["A"]);
    s.run("edit.duplicate", json!({"linked": true}));
    assert_eq!(s.node("A").shape(), s.node("A2").shape());
    s.pick("A2", "faces", &[1]);
    s.run("transform.move", json!({"delta": [0, 0, 0.01]}));
    same_points(&s.points("A"), &s.points("A2"));
    same_points(&s.points("A1"), &original);
}

#[test]
fn copies_of_a_group_keep_sharing_inside() {
    let mut s = Scene::new();
    s.create("Bolt1", json!({}));
    s.run("edit.duplicate_special", json!({"linked": true, "copies": 3, "translate": [0.03, 0, 0]}));
    s.run("select.all", json!({}));
    s.run("edit.group", json!({"name": "Bolts"}));
    s.on(&["Bolts"], "edit.set_locked", json!({"locked": true}));
    s.run("edit.duplicate", json!({}));
    assert_eq!(s.tree()[5..], ["Bolts1", "..Bolt5", "..Bolt6", "..Bolt7", "..Bolt8"]);
    assert_eq!(s.doc().shapes().count(), 2, "one shape for each group");
    assert!(!s.node("Bolts1").locked, "a copy can be moved");
}

#[test]
fn arrays_step_evenly_and_turn_in_place() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let p = json!({"copies": 4, "translate": ["30 mm", 0, 0], "rotate": [0, 45, 0], "scale": [1, 1.5, 1]});
    let out = s.run("edit.duplicate_special", p);
    assert_eq!(out.created.len(), 4);
    for k in 1..=4 {
        let n = format!("A{k}");
        near(at(&s, &n), [0.03 * f64::from(k), 0.0, 0.0]);
        near(degrees(s.node(&n)), [0.0, 45.0 * f64::from(k), 0.0]);
        near(s.node(&n).transform.scale, [1.0, 1.5f64.powi(k), 1.0]);
    }
    // The whole array is selected; repeating continues its end.
    s.run("edit.repeat_duplicate", json!({}));
    assert_eq!(s.selected(), ["A5"]);
    near(at(&s, "A5"), [0.15, 0.0, 0.0]);
    near(degrees(s.node("A5")), [0.0, 225.0, 0.0]);
    s.refused("edit.duplicate_special", json!({"scale": [1, 0, 1]}));
}

#[test]
fn a_bolt_circle_from_a_moved_pivot() {
    let mut s = Scene::new();
    s.create("A", json!({"position": [0.05, 0, 0]}));
    s.run("modify.set_pivot", json!({"position": [0, 0, 0]}));
    s.run("edit.duplicate_special", json!({"copies": 5, "rotate": [0, 60, 0]}));
    for k in 0..=5 {
        let a = (60.0 * f64::from(k)).to_radians();
        let n = if k == 0 { "A".to_owned() } else { format!("A{k}") };
        near(s.doc().world_bounds(s.id(&n)).center(), [0.05 * a.cos(), 0.0, -0.05 * a.sin()]);
    }
}

#[test]
fn repeating_takes_what_was_done_to_the_copy() {
    let mut s = Scene::new();
    assert_eq!(s.0.availability("edit.repeat_duplicate").reason.as_deref(), Some("Select an object"));
    s.create("A", json!({}));
    assert_eq!(s.0.availability("edit.repeat_duplicate").reason.as_deref(), Some("Duplicate something first"));
    s.create("B", json!({"position": [0, 0.1, 0]}));
    s.select(&["A", "B"]);
    s.run("edit.duplicate", json!({"linked": true}));
    s.run("transform.move", json!({"delta": [0.03, 0, 0]}));
    s.run("transform.rotate", json!({"axis": [0, 1, 0], "angle": 20}));
    for k in 2..=4 {
        s.run("edit.repeat_duplicate", json!({}));
        near(at(&s, &format!("A{k}")), [0.03 * f64::from(k), 0.0, 0.0]);
        near(at(&s, &format!("B{k}")), [0.03 * f64::from(k), 0.1, 0.0]);
        near(degrees(s.node(&format!("B{k}"))), [0.0, 20.0 * f64::from(k), 0.0]);
    }
    assert_eq!(s.doc().shapes().count(), 2, "linked copies stay linked");
    // On something else: the same step again.
    s.create("C", json!({"position": [1, 0, 0]}));
    s.run("edit.repeat_duplicate", json!({}));
    near(at(&s, "C1"), [1.03, 0.0, 0.0]);
    // A copy that is gone cannot be measured.
    s.run("edit.delete", json!({}));
    s.select(&["A"]);
    assert_eq!(s.refused("edit.repeat_duplicate", json!({})), "Duplicate something first");
}

#[test]
fn copies_below_a_stretched_parent_step_in_world_space() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.run("edit.group", json!({}));
    s.set("Group1", json!({"rotate": [0, 0, 30], "scale": [3, 1, 1], "translate": [1, 0, 0]}));
    let start = s.points("A");
    s.select(&["A"]);
    s.run("edit.duplicate_special", json!({"copies": 2, "translate": [0, 0.1, 0]}));
    assert_eq!(s.tree(), ["Group1", "..A", "..A1", "..A2"]);
    for (v, p) in s.points("A2") {
        near(p, start[&v] + DVec3::Y * 0.2);
    }
}

#[test]
fn a_thousand_copies_are_quick() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let start = std::time::Instant::now();
    s.run("edit.duplicate_special", json!({"copies": 1000, "translate": [0.03, 0, 0]}));
    assert_eq!(s.doc().node_count(), 1001);
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
}
