//! Combining, separating, extracting and booleans: what happens to the objects around the geometry.
//! Each needs a geometry operation; until that is there the command has to refuse with its reason.

mod common;
use common::{Scene, near, same_points};
use mesh_ops::{Op, support};
use serde_json::json;
use std::collections::BTreeSet;

/// Whether the operation exists. When it does not, checks that the command says so.
fn ready(s: &mut Scene, op: Op, command: &str) -> bool {
    let Some(why) = support(op).reason() else { return true };
    assert_eq!(s.0.availability(command).reason.as_deref(), Some(why));
    assert_eq!(s.refused(command, json!({})), why);
    false
}

fn two() -> Scene {
    let mut s = Scene::new();
    s.create("A", json!({"position": [0.1, 0, 0]}));
    s.set("A", json!({"rotate": [0, 30, 0], "scale": [-1, 2, 1]}));
    s.create("B", json!({"width": 0.05}));
    s.create("Child", json!({"position": [0, 0.3, 0]}));
    s.select(&["Child", "B"]);
    s.run("edit.parent", json!({}));
    s.select(&["A", "B"]);
    s
}

fn cloud(s: &Scene, names: &[&str]) -> BTreeSet<[i64; 3]> {
    let all = names.iter().flat_map(|n| s.points(n).into_values());
    all.map(|p| p.to_array().map(|x| (x * 1e9).round() as i64)).collect()
}

#[test]
fn combining_joins_into_the_first() {
    let mut s = two();
    if !ready(&mut s, Op::Combine, "mesh.combine") {
        return;
    }
    // Sets keep meaning the same geometry, whatever ids it gets.
    s.pick("B", "faces", &[3]);
    let spot = s.0.selection().world_pivot(s.doc()).unwrap();
    s.run("select.save_set", json!({"name": "spot"}));
    s.select(&["A", "B"]);
    let (before, child, pose) = (cloud(&s, &["A", "B"]), s.points("Child"), s.node("A").transform);
    s.run("mesh.combine", json!({}));
    assert_eq!((s.tree(), s.selected()), (vec!["A".to_owned(), "..Child".into()], vec!["A".to_owned()]));
    assert_eq!(cloud(&s, &["A"]), before);
    assert_eq!(s.node("A").transform, pose);
    same_points(&s.points("Child"), &child);
    let stats = s.doc().mesh_of(s.id("A")).unwrap().stats();
    assert_eq!((stats.shells, stats.faces), (2, 12));

    s.run("select.load_set", json!({"name": "spot"}));
    near(s.0.selection().world_pivot(s.doc()).unwrap(), spot);
    s.select(&["A"]);
    if ready(&mut s, Op::Separate, "mesh.separate") {
        s.run("mesh.separate", json!({}));
        assert_eq!(s.tree(), ["A", "..Child", "A1"]);
        assert_eq!(s.selected(), ["A", "A1"]);
        s.run("select.load_set", json!({"name": "spot"}));
        assert_eq!(s.0.selection().components()[0].0, s.id("A1"));
        near(s.0.selection().world_pivot(s.doc()).unwrap(), spot);
        s.select(&["A", "A1"]);
        assert_eq!(cloud(&s, &["A", "A1"]), before);
        assert!(!s.run("mesh.separate", json!({})).changed, "single shells stay as they are");
    }
}

#[test]
fn combining_leaves_other_occurrences_alone() {
    let mut s = two();
    if !ready(&mut s, Op::Combine, "mesh.combine") {
        return;
    }
    s.on(&["A"], "edit.duplicate", json!({"linked": true}));
    let copy = s.points("A1");
    s.select(&["A", "B"]);
    s.run("mesh.combine", json!({}));
    same_points(&s.points("A1"), &copy);
}

#[test]
fn extracting_makes_a_sibling_in_place() {
    let mut s = two();
    s.pick("B", "faces", &[1, 2]);
    if !ready(&mut s, Op::ExtractFaces, "edit_mesh.extract") {
        return;
    }
    let before = cloud(&s, &["B"]);
    s.run("edit_mesh.extract", json!({"duplicate": true}));
    assert_eq!((s.tree(), s.selected()), (["A", "B", "..Child", "B1"].map(str::to_owned).to_vec(), vec!["B1".to_owned()]));
    let faces = |s: &Scene, n: &str| s.doc().mesh_of(s.id(n)).unwrap().faces().len();
    assert_eq!((faces(&s, "B"), faces(&s, "B1")), (6, 2));
    assert!(cloud(&s, &["B1"]).is_subset(&before));
    s.pick("B", "faces", &[1, 2]);
    s.run("edit_mesh.extract", json!({}));
    assert_eq!((faces(&s, "B"), faces(&s, "B2")), (4, 2));
    assert_eq!(cloud(&s, &["B", "B2"]), before);
    s.run("select.mode", json!({"mode": "face"}));
    s.run("select.all", json!({}));
    assert!(s.refused("edit_mesh.extract", json!({})).contains("an object already"));
}

#[test]
fn booleans_cut_the_first() {
    let mut s = two();
    if !ready(&mut s, Op::Boolean, "mesh.boolean_difference") {
        return;
    }
    s.run("mesh.boolean_union", json!({"keep": true}));
    assert_eq!(s.doc().node_count(), 3);
    s.select(&["A", "B"]);
    s.run("mesh.boolean_union", json!({}));
    assert_eq!((s.tree(), s.selected()), (vec!["A".to_owned(), "..Child".into()], vec!["A".to_owned()]));
}
