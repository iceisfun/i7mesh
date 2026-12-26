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

fn volume(s: &Scene, name: &str) -> f64 {
    let stats = s.doc().mesh_of(s.id(name)).unwrap().stats();
    assert!(stats.closed, "{name} is not closed");
    stats.signed_volume
}

#[test]
fn the_first_selected_is_the_target_of_a_boolean() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1, "position": [1, 0, 1]}));
    s.create("Pin2", json!({"width": 1, "height": 3, "depth": 1, "position": [-1, 0, -1]}));
    let names = |s: &Scene| s.tree();

    s.select(&["Plate", "Pin", "Pin2"]);
    let out = s.run("mesh.boolean_difference", json!({"keep": true}));
    assert_eq!(out.message, "Difference: Plate minus Pin, Pin2");
    assert!((volume(&s, "Plate") - 14.0).abs() < 1e-9);
    assert_eq!((names(&s).len(), s.selected()), (3, vec!["Plate".to_owned()]));
    s.run("edit.undo", json!({}));

    // The other way round something else is left.
    s.select(&["Pin", "Plate"]);
    s.run("mesh.boolean_difference", json!({}));
    assert!((volume(&s, "Pin") - 2.0).abs() < 1e-9);
    assert_eq!(names(&s), ["Pin", "Pin2"]);
    s.run("edit.undo", json!({}));

    s.select(&["Plate", "Pin"]);
    s.run("mesh.boolean_intersection", json!({"keep": true}));
    assert!((volume(&s, "Plate") - 1.0).abs() < 1e-9);
    s.run("edit.undo", json!({}));
    s.select(&["Plate", "Pin", "Pin2"]);
    s.run("mesh.boolean_union", json!({}));
    assert!((volume(&s, "Plate") - 20.0).abs() < 1e-9);
    assert_eq!(names(&s), ["Plate"]);
}

#[test]
fn saved_sets_and_copies_live_through_a_boolean() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"width": 1, "height": 1, "depth": 1, "position": [0, 1, 0]}));
    s.create("Pin2", json!({"width": 1, "height": 1, "depth": 1, "position": [1.5, 1, 1.5]}));
    // The top of each: whatever ids they get, the set still means them.
    for (name, set) in [("Pin", "one"), ("Pin2", "two")] {
        let mesh = s.doc().mesh_of(s.id(name)).unwrap().clone();
        let top = mesh.faces().iter().find(|f| mesh.face_normal(f).y > 0.9).unwrap().id;
        s.pick(name, "faces", &[top.0]);
        s.run("select.save_set", json!({"name": set}));
    }
    s.on(&["Plate"], "edit.duplicate", json!({"linked": true}));
    let copy = s.points("Plate1");
    s.select(&["Plate", "Pin", "Pin2"]);
    let out = s.run("mesh.boolean_union", json!({}));
    assert!(out.notes.iter().any(|n| n.message == "'Plate' no longer shares its shape"), "{:?}", out.notes);
    same_points(&s.points("Plate1"), &copy);
    for (set, at) in [("one", [0.0, 1.5, 0.0]), ("two", [1.5, 1.5, 1.5])] {
        s.run("select.load_set", json!({"name": set}));
        assert_eq!(s.components().len(), 1, "{set}");
        near(s.0.selection().world_pivot(s.doc()).unwrap(), at);
    }
}

/// A cutter that is kept is only read.
#[test]
fn a_kept_cutter_keeps_its_sets_and_may_be_locked() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 1, "depth": 4}));
    s.create("Pin", json!({"width": 1, "height": 3, "depth": 1}));
    s.pick("Plate", "faces", &[1, 2, 3, 4, 5, 6]);
    s.run("select.save_set", json!({"name": "plate"}));
    s.pick("Pin", "faces", &[1, 2, 3, 4, 5, 6]);
    s.run("select.save_set", json!({"name": "pin"}));
    let before = s.components();
    s.on(&["Pin"], "edit.set_locked", json!({"locked": true}));
    s.select(&["Plate", "Pin"]);
    let points = s.points("Pin");
    assert_eq!(s.refused("mesh.boolean_difference", json!({"keep": false})), "'Pin' is locked");
    s.run("mesh.boolean_difference", json!({"keep": true}));
    assert!((volume(&s, "Plate") - 15.0).abs() < 1e-9);
    same_points(&s.points("Pin"), &points);
    s.run("select.load_set", json!({"name": "pin"}));
    assert_eq!(s.components(), before);
    assert!(s.0.selection().components().iter().all(|(n, _)| *n == s.id("Pin")));
    // The set of the target has followed the cut: its two pierced faces are in pieces.
    s.run("select.load_set", json!({"name": "plate"}));
    assert_eq!(s.components().len(), 4 + 2 * 2);
    // The target itself is changed.
    s.select(&["Pin", "Plate"]);
    assert_eq!(s.refused("mesh.boolean_difference", json!({"keep": true})), "'Pin' is locked");
}

#[test]
fn notes_of_a_boolean_name_both_meshes() {
    let mut s = Scene::new();
    s.create("Plate", json!({"width": 4, "height": 4, "depth": 4}));
    s.create("In", json!({"position": [0.5, 0, 0]}));
    s.create("Edge", json!({"position": [2.5, 2.5, 0]}));
    for (other, note) in [
        ("In", "Nothing was added: 'In' lies inside 'Plate'"),
        ("Edge", "'Plate' and 'Edge' share no volume; the result has separate parts"),
    ] {
        s.select(&["Plate", other]);
        let out = s.run("mesh.boolean_union", json!({"keep": true}));
        assert_eq!(out.notes.iter().map(|n| n.message.as_str()).collect::<Vec<_>>(), [note]);
        s.run("edit.undo", json!({}));
    }
}

#[test]
fn a_refused_boolean_names_the_mesh() {
    let mut s = Scene::new();
    s.create("Box", json!({}));
    s.create("Open", json!({"position": [0.5, 0.5, 0.5]}));
    s.create("Far", json!({"position": [9, 0, 0]}));
    s.pick("Open", "faces", &[1]);
    s.run("edit.delete", json!({}));
    s.select(&["Box", "Far", "Open"]);
    let why = s.refused("mesh.boolean_union", json!({}));
    assert!(why.starts_with("'Open' is not closed: 4 edges"), "{why}");
    s.select(&["Box", "Far"]);
    assert_eq!(s.refused("mesh.boolean_intersection", json!({})), "Nothing would be left: 'Box' and 'Far' share no volume");
    let out = s.run("mesh.boolean_difference", json!({"keep": true}));
    assert_eq!(out.notes[0].message, "Nothing was cut away: 'Box' and 'Far' do not overlap");
    s.select(&["Box"]);
    assert_eq!(s.refused("mesh.boolean_union", json!({})), "Select at least 2 meshes");
}
