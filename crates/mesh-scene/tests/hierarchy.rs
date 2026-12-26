//! Grouping, parenting, names, visibility and locks.

mod common;
use common::{Scene, degrees, near, same_points};
use mesh_core::DVec3;
use mesh_scene::Payload;
use serde_json::json;

/// Outer (turned, stretched) > Inner (turned) > A; B at the top.
fn nested() -> Scene {
    let mut s = Scene::new();
    s.create("A", json!({"position": [0.1, 0.0, 0.0]}));
    s.create("B", json!({"position": [0.0, 0.2, 0.0], "width": 0.05}));
    s.select(&["A"]);
    s.run("edit.group", json!({"name": "Inner"}));
    s.run("edit.group", json!({"name": "Outer"}));
    s.set("Outer", json!({"translate": [0.3, 0, 0], "rotate": [0, 0, 30], "scale": [2, 1, 1]}));
    s.set("Inner", json!({"rotate": [20, 40, 0]}));
    s
}

#[test]
fn grouping_wraps_in_place_with_a_centred_pivot() {
    let mut s = Scene::new();
    for (n, x) in [("A", 0.0), ("B", 0.1), ("C", 0.2), ("D", 0.3)] {
        s.create(n, json!({"position": [x, 0, 0]}));
    }
    s.set("B", json!({"rotate": [0, 45, 0]}));
    let before = (s.points("B"), s.points("D"), s.node("B").transform);
    s.select(&["D", "B"]);
    let out = s.run("edit.group", json!({}));
    assert_eq!(out.message, "Group 2 objects as Group1");
    assert_eq!(s.tree(), ["A", "Group1", "..B", "..D", "C"], "at the place of the first, in outliner order");
    assert_eq!(s.selected(), ["Group1"]);
    same_points(&s.points("B"), &before.0);
    same_points(&s.points("D"), &before.1);
    assert_eq!(s.node("B").transform, before.2, "the channels are untouched");
    let g = s.id("Group1");
    near(s.doc().world_pivot(g), s.doc().world_bounds(g).center());
    s.run("edit.group", json!({"pivot": "origin", "name": "Top"}));
    near(s.doc().world_pivot(s.id("Top")), DVec3::ZERO);
}

#[test]
fn a_group_goes_under_the_closest_common_parent() {
    let mut s = nested();
    s.on(&["A"], "edit.duplicate", json!({}));
    assert_eq!(s.selected(), ["A1"]);
    let before = (s.points("A"), s.points("A1"));
    s.select(&["A", "A1"]);
    s.run("edit.group", json!({}));
    assert_eq!(s.tree(), ["Outer", "..Inner", "....Group1", "......A", "......A1", "B"]);
    same_points(&s.points("A"), &before.0);
    s.select(&["A", "B"]);
    s.run("edit.group", json!({}));
    assert_eq!(s.node("Group2").parent, None);
    same_points(&s.points("A"), &before.0);
    same_points(&s.points("A1"), &before.1);
    // A parent and its child are wrapped once.
    s.select(&["Outer", "A1"]);
    s.run("edit.group", json!({"name": "Both"}));
    assert_eq!(s.node("Both").children, [s.id("Outer")]);
}

#[test]
fn ungrouping_returns_children_to_the_place_of_the_group() {
    let mut s = nested();
    let before = s.points("A");
    s.select(&["Outer"]);
    s.run("edit.ungroup", json!({}));
    assert_eq!(s.tree(), ["Inner", "..A", "B"]);
    assert_eq!(s.selected(), ["Inner"]);
    same_points(&s.points("A"), &before);
    s.run("edit.ungroup", json!({}));
    assert_eq!(s.tree(), ["A", "B"]);
    same_points(&s.points("A"), &before);
    assert!(s.node("A").transform.shear.length() > 0.01, "the stretch under a rotation is kept as shear");
    assert_eq!(s.0.availability("edit.ungroup").reason.as_deref(), Some("Select a group"));
    assert_eq!(s.refused("edit.ungroup", json!({})), "Select a group");

    let mut s = nested();
    s.select(&["Inner", "Outer"]);
    s.run("edit.ungroup", json!({}));
    assert_eq!((s.tree(), s.selected()), (vec!["A".to_owned(), "B".into()], vec!["A".to_owned()]));
    same_points(&s.points("A"), &before);
}

#[test]
fn ungrouping_a_hidden_group_reveals_nothing() {
    let mut s = nested();
    s.on(&["Inner"], "edit.set_visible", json!({"visible": false}));
    s.on(&["Inner"], "edit.ungroup", json!({}));
    assert!(!s.doc().is_shown(s.id("A")));
}

#[test]
fn parenting_keeps_world_placement_and_the_children_selected() {
    let mut s = nested();
    let before = s.points("B");
    s.select(&["B", "Inner"]);
    s.run("edit.parent", json!({}));
    assert_eq!(s.tree(), ["Outer", "..Inner", "....A", "....B"]);
    assert_eq!(s.selected(), ["B"]);
    same_points(&s.points("B"), &before);
    s.run("edit.unparent", json!({}));
    assert_eq!(s.node("B").parent, None);
    same_points(&s.points("B"), &before);

    // Without keeping the world placement the channels stay and the object jumps.
    let channels = s.node("B").transform;
    s.select(&["B", "Inner"]);
    s.run("edit.parent", json!({"keep_world": false}));
    assert_eq!(s.node("B").transform, channels);
    assert!((s.points("B").values().next().unwrap() - before.values().next().unwrap()).length() > 0.01);
}

#[test]
fn parenting_at_an_index_is_one_step() {
    let mut s = Scene::new();
    for n in ["A", "B", "C", "D"] {
        s.create(n, json!({}));
    }
    s.select(&["A", "B"]);
    s.run("edit.group", json!({}));
    s.select(&["D", "C", "Group1"]);
    s.run("edit.parent", json!({"index": 1}));
    assert_eq!(s.tree(), ["Group1", "..A", "..D", "..C", "..B"]);
    s.select(&["C"]);
    s.run("edit.unparent", json!({"index": 0}));
    assert_eq!(s.tree(), ["C", "Group1", "..A", "..D", "..B"]);
    s.select(&["D"]);
    s.run("edit.reorder", json!({"index": 99}));
    assert_eq!(s.tree(), ["C", "Group1", "..A", "..B", "..D"]);
}

#[test]
fn placing_among_siblings_counts_those_that_stay() {
    let mut s = Scene::new();
    for n in ["A", "B", "C", "D"] {
        s.create(n, json!({}));
    }
    // A and B between C and D.
    s.on(&["A", "B"], "edit.place", json!({"index": 1}));
    assert_eq!(s.tree(), ["C", "A", "B", "D"]);
    s.on(&["D"], "edit.place", json!({"parent": "A"}));
    s.on(&["B", "C"], "edit.place", json!({"parent": s.id("A"), "index": 0}));
    assert_eq!(s.tree(), ["A", "..B", "..C", "..D"]);
    assert_eq!(s.selected(), ["D"], "the selection is the user's");
    s.select(&["A"]);
    s.refused("edit.place", json!({"parent": "A/B"}));
    s.refused("edit.place", json!({"parent": "nobody"}));
    s.on(&["A"], "edit.set_locked", json!({"locked": true}));
    s.create("E", json!({}));
    assert_eq!(s.refused("edit.place", json!({"parent": "A"})), "'A' is locked");
}

#[test]
fn cycles_are_refused_and_nested_picks_move_once() {
    let mut s = nested();
    s.select(&["Outer", "A"]);
    assert_eq!(s.refused("edit.parent", json!({})), "'Outer' cannot go under 'A', which is inside it");
    // A goes along with Outer.
    s.select(&["Outer", "A", "B"]);
    s.run("edit.parent", json!({}));
    assert_eq!(s.tree(), ["B", "..Outer", "....Inner", "......A"]);
}

#[test]
fn reparenting_does_not_make_angles_jump() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.create("P", json!({}));
    s.set("A", json!({"rotate": [0, 120, 0], "scale": [1, -2, 1]}));
    s.set("P", json!({"rotate": [0, 30, 0], "translate": [1, 2, 3]}));
    s.select(&["A", "P"]);
    s.run("edit.parent", json!({}));
    near(degrees(s.node("A")), [0.0, 90.0, 0.0]);
    near(s.node("A").transform.scale, [1.0, -2.0, 1.0]);
    s.run("edit.unparent", json!({}));
    near(degrees(s.node("A")), [0.0, 120.0, 0.0]);
}

#[test]
fn a_locked_parent_protects_everything_below_it() {
    let mut s = nested();
    s.select(&["Outer"]);
    s.run("edit.set_locked", json!({"locked": true}));
    for (command, params) in [
        ("edit.delete", json!({})),
        ("edit.rename", json!({"name": "X"})),
        ("edit.unparent", json!({})),
        ("edit.group", json!({})),
        ("edit.duplicate", json!({})),
        ("transform.move", json!({"delta": [1, 0, 0]})),
        ("transform.scale", json!({"factor": [2, 2, 2]})),
        ("transform.edit_channel", json!({"channel": "tx", "value": "1"})),
        ("shape.set_param", json!({"param": "width", "value": 1})),
        ("modify.freeze", json!({})),
        ("modify.bake_in_place", json!({})),
        ("modify.center_pivot", json!({})),
        ("modify.make_unique", json!({})),
        ("mesh.reverse", json!({})),
    ] {
        s.select(&["A"]);
        let why = s.refused(command, params);
        assert!(why.ends_with("is locked"), "{command}: {why}");
    }
    s.pick("A", "faces", &[1]);
    assert_eq!(s.refused("transform.move", json!({"delta": [1, 0, 0]})), "'A' is locked");
    assert_eq!(s.refused("edit.delete", json!({})), "'A' is locked");
    // Selecting everything leaves locked objects out.
    s.run("select.mode", json!({"mode": "object"}));
    s.run("select.all", json!({}));
    assert_eq!(s.selected(), ["B"]);
    s.select(&["B", "Inner"]);
    assert!(s.refused("edit.parent", json!({})).ends_with("is locked"));
}

#[test]
fn a_locked_occurrence_protects_the_shape_it_shares() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.run("edit.duplicate", json!({"linked": true}));
    s.on(&["A"], "edit.set_locked", json!({"locked": true}));
    let why = "'A' is locked and shares the shape of 'A1'; use Make Unique first";
    s.pick("A1", "faces", &[1]);
    assert_eq!(s.refused("transform.move", json!({"delta": [1, 0, 0]})), why);
    s.select(&["A1"]);
    assert_eq!(s.refused("mesh.reverse", json!({})), why);
    assert_eq!(s.refused("shape.set_param", json!({"param": "width", "value": 1})), why);
    s.run("modify.make_unique", json!({}));
    s.run("mesh.reverse", json!({}));
}

#[test]
fn hiding_and_showing() {
    let mut s = nested();
    assert_eq!(s.0.availability("edit.show_last_hidden").reason.as_deref(), Some("Nothing was hidden"));
    s.select(&["A", "B"]);
    s.run("edit.hide", json!({}));
    assert!(s.selected().is_empty() && !s.node("A").visible && !s.node("B").visible);
    s.run("edit.show_last_hidden", json!({}));
    assert_eq!(s.selected(), ["A", "B"]);
    assert!(s.node("A").visible);

    s.select(&["Outer", "A"]);
    s.run("edit.hide", json!({}));
    s.select(&["A"]);
    let out = s.run("edit.show", json!({}));
    assert_eq!(out.notes[0].message, "Still hidden by an object above: A");
    s.run("edit.show_all", json!({}));
    assert!(s.doc().nodes().all(|n| n.visible));
    assert!(!s.run("edit.show_all", json!({})).changed);
}

#[test]
fn names_are_numbered_when_taken() {
    let mut s = Scene::new();
    s.create("Bolt", json!({}));
    s.create("Nut", json!({}));
    let out = s.run("edit.rename", json!({"name": " Bolt "}));
    assert_eq!((s.selected(), out.notes[0].message.as_str()), (vec!["Bolt1".to_owned()], "'Bolt' is taken"));
    assert!(!s.run("edit.rename", json!({"name": "Bolt1"})).changed, "its own name is free");
    assert!(s.refused("edit.rename", json!({"name": "a/b"})).starts_with("name must not"));
    assert!(s.refused("create.box", json!({"name": "a/b"})).starts_with("name must not"));
    assert!(s.refused("edit.group", json!({"name": "a/b"})).starts_with("name must not"));
}

#[test]
fn deleting_a_group_takes_its_contents_and_datums_are_objects_too() {
    let mut s = nested();
    s.run("create.datum", json!({"name": "Origin", "position": ["1 in", 0, 0]}));
    assert_eq!(s.node("Origin").payload, Payload::Datum);
    near(s.node("Origin").transform.translation, [0.0254, 0.0, 0.0]);
    s.select(&["Outer", "A", "Origin"]);
    assert_eq!(s.run("edit.delete", json!({})).message, "Delete 2 objects");
    assert_eq!(s.tree(), ["B"]);
}

#[test]
fn emptying_a_shared_shape_removes_every_occurrence() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.run("edit.duplicate", json!({"linked": true}));
    s.create("C", json!({}));
    s.pick("A", "faces", &[1, 2, 3, 4, 5, 6]);
    s.run("edit.delete", json!({}));
    assert_eq!(s.tree(), ["C"]);
}
