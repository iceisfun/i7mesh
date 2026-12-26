//! Moving, freezing, baking, pivots, matching and aligning.

mod common;
use common::{Scene, call, degrees, near, same_points};
use mesh_core::{DAffine3, DVec3, Transform};
use mesh_scene::{SessionKind, Targets};
use serde_json::json;

const SKEW: &str = r#"{"translate": [0.1, -0.2, 0.3], "rotate": [20, 40, 60], "scale": [2, 0.5, 1.5], "shear": [0.2, 0, 0.1]}"#;

fn skew() -> serde_json::Value {
    serde_json::from_str(SKEW).unwrap()
}

/// P (skewed) > C (turned) > G; and Q, an unrelated occurrence of the shape of P.
fn family() -> Scene {
    let mut s = Scene::new();
    s.create("P", json!({"width": 0.03}));
    s.run("edit.duplicate", json!({"linked": true}));
    s.run("edit.rename", json!({"name": "Q"}));
    s.create("C", json!({"position": [0.05, 0, 0]}));
    s.create("G", json!({"position": [0.05, 0.05, 0]}));
    s.set("C", json!({"rotate": [10, 0, 0]}));
    s.select(&["G", "C"]);
    s.run("edit.parent", json!({}));
    s.select(&["C", "P"]);
    s.run("edit.parent", json!({}));
    s.on(&["P"], "modify.set_pivot", json!({"position": [0.01, 0.0, 0.0]}));
    s.set("P", skew());
    s
}

#[test]
fn freezing_moves_nothing() {
    for (which, neutral) in [
        (json!({}), Transform::IDENTITY),
        (json!({"rotate": false, "scale": false}), Transform::IDENTITY),
        (json!({"translate": false, "scale": false}), Transform::IDENTITY),
        (json!({"translate": false, "rotate": false}), Transform::IDENTITY),
        (json!({"translate": false}), Transform::IDENTITY),
        (json!({"scale": false}), Transform::IDENTITY),
    ] {
        for mirrored in [false, true] {
            let mut s = family();
            if mirrored {
                s.set("P", json!({"scale": [-2, 0.5, 1.5]}));
            }
            let before = ["P", "Q", "C", "G"].map(|n| s.points(n));
            let old = s.node("P").transform;
            let volume = |s: &Scene| {
                let mut m = (**s.doc().mesh_of(s.id("P")).unwrap()).clone();
                m.transform(&s.world("P"));
                m.stats().signed_volume
            };
            let (pivot, solid) = (s.doc().world_pivot(s.id("P")), volume(&s));
            s.select(&["P"]);
            let out = s.run("modify.freeze", which.clone());
            assert_eq!(out.notes.len(), 1, "the creation inputs are gone: {:?}", out.notes);
            for (n, p) in ["P", "Q", "C", "G"].iter().zip(&before) {
                same_points(&s.points(n), p);
            }
            near(s.doc().world_pivot(s.id("P")), pivot);
            assert!((volume(&s) - solid).abs() < 1e-15 && solid > 0.0, "the outside stays out");
            let now = s.node("P").transform;
            let on = |k: &str| which.get(k).is_none();
            assert_eq!(now.translation, if on("translate") { neutral.translation } else { old.translation });
            assert_eq!(now.rotation, if on("rotate") { neutral.rotation } else { old.rotation });
            assert_eq!((now.scale, now.shear), if on("scale") { (neutral.scale, neutral.shear) } else { (old.scale, old.shear) });
            if which == json!({}) {
                assert_eq!(s.world("P"), DAffine3::IDENTITY, "a full freeze is exact");
            }
            assert!(!s.run("modify.freeze", which.clone()).changed, "a second time does nothing");
        }
    }
}

#[test]
fn freezing_a_group_and_its_children_together() {
    let mut s = family();
    s.select(&["C"]);
    s.run("edit.group", json!({}));
    s.set("Group1", skew());
    let before = ["C", "G"].map(|n| s.points(n));
    s.select(&["C", "Group1"]);
    s.run("modify.freeze", json!({}));
    same_points(&s.points("C"), &before[0]);
    same_points(&s.points("G"), &before[1]);
    for n in ["C", "Group1"] {
        assert_eq!(s.doc().local_matrix(s.id(n)), DAffine3::IDENTITY);
    }
}

#[test]
fn frozen_instances_with_the_same_placement_keep_sharing() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.run("edit.duplicate_special", json!({"linked": true, "copies": 2, "translate": [0.1, 0, 0]}));
    for n in ["A", "A1", "A2"] {
        s.set(n, json!({"scale": [2, 1, 1]}));
    }
    s.select(&["A", "A1"]);
    s.run("modify.freeze", json!({"translate": false}));
    assert_eq!(s.node("A").shape(), s.node("A1").shape());
    assert_ne!(s.node("A").shape(), s.node("A2").shape());
    near(s.node("A2").transform.scale, [2.0, 1.0, 1.0]);
}

#[test]
fn datums_are_not_frozen() {
    let mut s = Scene::new();
    s.create("A", json!({"position": [0.1, 0, 0]}));
    s.run("create.datum", json!({"position": [1, 0, 0]}));
    assert!(s.refused("modify.freeze", json!({})).contains("datum"));
    s.select(&["A", "Datum1"]);
    let out = s.run("modify.freeze", json!({}));
    assert!(out.notes.iter().any(|n| n.message == "Datums were left alone: Datum1"));
    near(s.world("Datum1").translation, [1.0, 0.0, 0.0]);
    assert_eq!(
        s.refused("modify.freeze", json!({"translate": false, "rotate": false, "scale": false})),
        "Choose at least one of translate, rotate and scale"
    );
}

#[test]
fn baking_makes_static_meshes_at_the_top() {
    let mut s = family();
    s.select(&["P"]);
    s.run("edit.group", json!({"name": "Station"}));
    s.set("Station", json!({"translate": [1, 0, 0], "rotate": [0, 0, 15], "scale": [1, 3, 1]}));
    let before = ["P", "Q", "C", "G"].map(|n| s.points(n));
    let pivot = s.doc().world_pivot(s.id("C"));
    // Only C: its unselected child G stays below it and does not move.
    s.select(&["C"]);
    s.run("modify.bake_in_place", json!({}));
    assert_eq!(s.tree(), ["Station", "..P", "Q", "C", "..G"]);
    assert_eq!((s.world("C"), s.doc().world_pivot(s.id("C"))), (DAffine3::IDENTITY, pivot));
    for (n, p) in ["P", "Q", "C", "G"].iter().zip(&before) {
        same_points(&s.points(n), p);
    }
    // A group stands for the meshes in it, and goes when it is empty.
    s.select(&["Station", "Q"]);
    s.run("modify.bake_in_place", json!({}));
    assert_eq!(s.tree(), ["Q", "C", "..G", "P"]);
    assert_eq!(s.selected(), ["P", "Q"]);
    assert_ne!(s.node("P").shape(), s.node("Q").shape());
    for (n, p) in ["P", "Q", "C", "G"].iter().zip(&before) {
        same_points(&s.points(n), p);
    }
}

#[test]
fn baking_leaves_hidden_meshes_alone() {
    let mut s = family();
    s.on(&["C"], "edit.set_visible", json!({"visible": false}));
    s.select(&["C"]);
    assert_eq!(s.refused("modify.bake_in_place", json!({})), "Select a visible mesh");
    s.select(&["C", "Q"]);
    let out = s.run("modify.bake_in_place", json!({}));
    assert!(out.notes.iter().any(|n| n.message == "1 object hidden and left alone"), "{:?}", out.notes);
}

#[test]
fn pivots() {
    let mut s = family();
    let before = s.points("P");
    s.select(&["P"]);
    s.run("modify.set_pivot", json!({"position": ["10 mm", "1/2 in", 0]}));
    near(s.doc().world_pivot(s.id("P")), [0.01, 0.0127, 0.0]);
    s.run("transform.edit_channel", json!({"channel": "px", "value": "+=5 mm"}));
    same_points(&s.points("P"), &before);
    s.run("modify.center_pivot", json!({}));
    near(s.doc().world_pivot(s.id("P")), s.doc().world_bounds(s.id("P")).center());
    same_points(&s.points("P"), &before);
    let pivot = s.doc().world_pivot(s.id("P"));
    s.run("transform.rotate", json!({"axis": [1, 2, 3], "angle": 77}));
    s.run("transform.scale", json!({"factor": [2, 3, 0.5]}));
    near(s.doc().world_pivot(s.id("P")), pivot);
}

#[test]
fn a_parent_and_its_child_move_once() {
    let mut s = family();
    let before = ["P", "C", "G"].map(|n| s.world(n).translation);
    s.select(&["G", "P", "C"]);
    s.run("transform.move", json!({"delta": ["10 mm", 0, 0]}));
    for (n, p) in ["P", "C", "G"].iter().zip(before) {
        near(s.world(n).translation, p + DVec3::new(0.01, 0.0, 0.0));
    }
}

#[test]
fn turning_and_scaling_keep_readable_channels() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    for i in 1..=5 {
        s.run("transform.rotate", json!({"axis": [0, 1, 0], "angle": 75}));
        near(degrees(s.node("A")), [0.0, 75.0 * f64::from(i), 0.0]);
    }
    s.run("transform.scale", json!({"factor": [1, -2, 1]}));
    near(s.node("A").transform.scale, [1.0, -2.0, 1.0]);
    near(degrees(s.node("A")), [0.0, 375.0, 0.0]);
    s.run("transform.scale", json!({"factor": [1, 3, 1], "space": "world"}));
    near(s.node("A").transform.scale, [1.0, -6.0, 1.0]);
    near(degrees(s.node("A")), [0.0, 375.0, 0.0]);
    assert_eq!(s.refused("transform.scale", json!({"factor": [1, 0, 1]})), "factor must not be zero");
}

#[test]
fn a_rotation_drag_is_one_entry_from_the_start_state() {
    let mut s = Scene::new();
    s.create("A", json!({"position": [0.1, 0, 0]}));
    let entries = s.0.history().len();
    let spin = |a: i32| json!({"axis": [0, 1, 0], "angle": a, "pivot": [0, 0, 0]}).as_object().unwrap().clone();
    s.0.begin_session(SessionKind::Drag, call("transform.rotate", json!({"axis": [0, 1, 0]}))).unwrap();
    for a in (0..=90).step_by(5) {
        s.0.update_session(spin(a)).unwrap();
        near(degrees(s.node("A")), [0.0, f64::from(a), 0.0]);
    }
    assert_eq!(s.0.commit_session().unwrap().message, "Rotate");
    near(s.world("A").translation, [0.0, 0.0, -0.1]);
    assert_eq!(s.0.history().len(), entries + 1);
    s.0.undo().unwrap();
    assert_eq!(s.node("A").transform, Transform::from_translation(DVec3::new(0.1, 0.0, 0.0)));
}

#[test]
fn component_moves_follow_the_axes_asked_for() {
    let mut s = family();
    s.pick("P", "vertices", &[1]);
    let at = |s: &Scene| s.points("P")[&mesh_core::VertexId(1)];
    let (start, others) = (at(&s), s.points("P"));
    s.run("transform.move", json!({"delta": [0, "5 mm", 0]}));
    near(at(&s), start + DVec3::Y * 0.005);
    s.run("transform.move", json!({"delta": [0, "5 mm", 0], "space": "local"}));
    let y = s.world("P").matrix3;
    let x = y.x_axis.normalize();
    let y = (y.y_axis - x * x.dot(y.y_axis)).normalize();
    near(at(&s), start + (DVec3::Y + y) * 0.005);
    for (v, p) in s.points("P").iter().skip(1) {
        near(*p, others[v]);
    }
    // Rotating and scaling components works about their centre.
    s.pick("P", "faces", &[1]);
    let c = s.0.selection().world_pivot(s.doc()).unwrap();
    s.run("transform.rotate", json!({"axis": [0, 0, 1], "angle": 90}));
    s.run("transform.scale", json!({"factor": [0.5, 0.5, 0.5]}));
    near(s.0.selection().world_bounds(s.doc()).center(), c);
}

#[test]
fn a_vertex_picked_on_two_instances_moves_once() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    s.run("edit.duplicate_special", json!({"linked": true, "translate": [0.1, 0, 0]}));
    let start = s.points("A")[&mesh_core::VertexId(1)];
    let items = json!([{"nodes": ["A"], "vertices": [1]}, {"nodes": ["A1"], "vertices": [1, 2]}]);
    s.run("select.set", json!({"items": items}));
    let second = s.points("A")[&mesh_core::VertexId(2)];
    s.run("transform.move", json!({"delta": [0, 0.01, 0]}));
    near(s.points("A")[&mesh_core::VertexId(1)], start + DVec3::Y * 0.01);
    near(s.points("A")[&mesh_core::VertexId(2)], second + DVec3::Y * 0.01);
}

#[test]
fn matching_transforms() {
    let mut s = family();
    s.create("T", json!({}));
    s.set("T", json!({"translate": [1, 2, 3], "rotate": [0, 120, 0], "scale": [1, 2, 3]}));
    s.create("X", json!({}));
    s.select(&["X", "G", "T"]);
    s.run("modify.match_transform", json!({}));
    assert_eq!(s.node("X").transform, s.node("T").transform, "siblings get equal channels");
    assert!(s.world("G").abs_diff_eq(s.world("T"), 1e-9), "also below another parent");

    s.set("X", json!({"translate": [0, 0, 0], "rotate": [0, 0, 0], "scale": [5, 5, 5]}));
    s.select(&["X", "T"]);
    s.run("modify.match_transform", json!({"translate": false, "scale": false}));
    near(degrees(s.node("X")), [0.0, 120.0, 0.0]);
    near(s.node("X").transform.scale, [5.0; 3]);
    near(s.world("X").translation, DVec3::ZERO);

    s.select(&["P", "G"]);
    assert_eq!(s.refused("modify.match_transform", json!({})), "'G' is inside 'C' and would move with it".replace("'C'", "'P'"));
}

#[test]
fn aligning() {
    let mut s = Scene::new();
    s.create("A", json!({"width": 0.02, "position": [0.1, 0.3, 0]}));
    s.create("B", json!({"width": 0.04, "position": [0.2, 0.2, 0]}));
    s.create("C", json!({"width": 0.06, "position": [0.5, 0.1, 0]}));
    let x = |s: &Scene, n: &str| s.world(n).translation.x;
    s.select(&["A", "B", "C"]);
    s.run("modify.align", json!({"mode": "min"}));
    assert!((x(&s, "A") - 0.48).abs() < 1e-12 && (x(&s, "B") - 0.49).abs() < 1e-12 && x(&s, "C") == 0.5);
    s.run("modify.align", json!({"mode": "center", "y": true, "to": "first"}));
    near(s.world("B").translation, [0.48, 0.3, 0.0]);
    near(s.world("C").translation, [0.48, 0.3, 0.0]);
    s.set("A", json!({"translate": [0, 0, 0]}));
    s.set("B", json!({"translate": [0.1, 0, 0]}));
    s.select(&["A", "B"]);
    s.run("modify.align", json!({"mode": "max", "to": "all"}));
    assert!((x(&s, "A") - 0.11).abs() < 1e-12 && (x(&s, "B") - 0.1).abs() < 1e-12);
    s.refused("modify.align", json!({"x": false}));
}

#[test]
fn typed_values_understand_units() {
    let mut s = Scene::new();
    s.create("A", json!({"width": "1/8 in", "height": "1 ft 6 in", "depth": 0.01}));
    near(s.doc().world_bounds(s.id("A")).size(), [0.003175, 0.4572, 0.01]);
    let x = |s: &Scene| s.node("A").transform.translation.x;
    for (text, want) in [("25 mm", 0.025), ("+=5", 0.03), ("*=2", 0.06), ("-=1 cm", 0.05), ("/=5", 0.01), ("-3 1/2 in", -0.0889)]
    {
        s.run("transform.edit_channel", json!({"channel": "tx", "value": text}));
        assert!((x(&s) - want).abs() < 1e-12, "{text}: {}", x(&s));
    }
    s.run("document.set_unit", json!({"unit": "in"}));
    s.run("transform.edit_channel", json!({"channel": "tx", "value": "2"}));
    assert!((x(&s) - 0.0508).abs() < 1e-12);
    s.run("shape.set_param", json!({"param": "depth", "value": "+=5 mm"}));
    s.run("shape.set_param", json!({"param": "sub_depth", "value": "*=3"}));
    s.run("shape.set_param", json!({"param": "height", "value": "/=2"}));
    near(s.doc().world_bounds(s.id("A")).size(), [0.003175, 0.2286, 0.015]);
    assert_eq!(s.doc().mesh_of(s.id("A")).unwrap().faces().len(), 14);
    assert!(s.refused("shape.set_param", json!({"param": "depth", "value": "-=5 m"})).contains("at least"));
    assert!(!s.run("shape.set_param", json!({"param": "sub_depth", "value": 3})).changed);
    for v in ["", "x", "5 deg", "1/0"] {
        s.refused("transform.edit_channel", json!({"channel": "tx", "value": v}));
    }
    s.run("transform.edit_channel", json!({"channel": "rz", "value": "0.5 rad"}));
    assert!((s.node("A").transform.rotation.z - 0.5).abs() < 1e-15);
}

#[test]
fn targets_work_on_everything_without_selecting() {
    let mut s = family();
    s.select(&["Q"]);
    let c = call("modify.freeze", json!({})).on(Targets { nodes: vec!["P/C".into()], ..Targets::default() });
    s.try_call(&c).unwrap();
    assert_eq!(s.selected(), ["Q"]);
    assert_eq!(s.doc().local_matrix(s.id("C")), DAffine3::IDENTITY);
}
