//! Values at and beyond the limits, and what the messages about them say.

mod common;
use common::Scene;
use mesh_scene::MAX_SIZE;
use serde_json::json;

#[test]
fn nothing_becomes_infinite_or_absurdly_large() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    for (command, params, why) in [
        ("create.box", json!({"width": 1e20}), "width is too large"),
        ("transform.set", json!({"rotate": [1e308, 0, 0]}), "rotate is too large"),
        ("transform.move", json!({"delta": [1.7e308, 0, 0]}), "delta is too large"),
        ("mesh.mirror", json!({"offset": 1e308}), "offset is too large"),
        ("edit.duplicate_special", json!({"scale": [1e300, 1, 1]}), "scale is too large"),
        (
            "edit.duplicate_special",
            json!({"scale": [10, 10, 10], "copies": 400}),
            "would be too large or too far away (the limit is 1000000 km)",
        ),
        ("transform.edit_channel", json!({"channel": "rx", "value": "1e308"}), "Rotate X is too large"),
        ("transform.edit_channel", json!({"channel": "hxy", "value": "1e308"}), "Shear XY is too large"),
    ] {
        let e = s.refused(command, params);
        assert!(e.ends_with(why), "{command}: {e}");
    }
    // Step by step it is no different.
    s.run("transform.move", json!({"delta": [0.9 * MAX_SIZE, 0, 0]}));
    let far = "'A' would be too large or too far away (the limit is 1000000 km)";
    assert_eq!(s.refused("transform.move", json!({"delta": [0.9 * MAX_SIZE, 0, 0]})), far);
    s.set("A", json!({"translate": [0, 0, 0]}));
    s.pick("A", "faces", &[1]);
    s.run("edit_mesh.extrude", json!({"distance": 0.9 * MAX_SIZE}));
    assert_eq!(s.refused("edit_mesh.extrude", json!({"distance": 0.9 * MAX_SIZE})), far);
    // What hangs below a parent counts with the parent's size.
    let mut s = Scene::new();
    s.create("Top", json!({}));
    s.create("Low", json!({}));
    s.select(&["Low", "Top"]);
    s.run("edit.parent", json!({}));
    s.set("Low", json!({"scale": [1e6, 1, 1]}));
    s.select(&["Top"]);
    assert!(s.refused("transform.scale", json!({"factor": [1e6, 1, 1]})).starts_with("'Low' would be too large"));
}

#[test]
fn a_scale_that_would_show_as_zero_is_refused() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let why = "must be at least 0.000001 (or at most -0.000001)";
    for v in ["0", "1e-9", "-1e-9"] {
        assert_eq!(s.refused("transform.edit_channel", json!({"channel": "sx", "value": v})), format!("Scale X {why}"));
    }
    assert_eq!(s.refused("transform.set", json!({"scale": [1, 1e-9, 1]})), format!("scale {why}"));
    assert_eq!(s.refused("transform.scale", json!({"factor": [1, 1e-9, 1]})), format!("factor {why}"));
    assert_eq!(s.refused("edit.duplicate_special", json!({"scale": [1, 0, 1]})), format!("scale {why}"));
    s.run("transform.edit_channel", json!({"channel": "sx", "value": "-0.000001"}));
    assert_eq!(s.refused("transform.scale", json!({"factor": [0.5, 1, 1]})), "factor would make the object too small");
    // The small axis does not get in the way of the others.
    s.run("transform.edit_channel", json!({"channel": "sy", "value": "2"}));
}

#[test]
fn commands_that_change_nothing_say_so() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    for (command, params, says) in [
        ("edit.unparent", json!({}), "Already at the top level"),
        ("edit.show", json!({}), "The selection is not hidden"),
        ("edit.rename", json!({"name": "A"}), "The name is A already"),
        ("modify.make_unique", json!({}), "The shape is not shared, so it is unique already"),
        ("modify.reset", json!({}), "The transforms are neutral already"),
        ("modify.center_pivot", json!({}), "Center Pivot: nothing to change"),
        ("transform.move", json!({}), "Move: nothing to change"),
        ("transform.edit_channel", json!({"channel": "ty", "value": "0"}), "Translate Y stays the same"),
    ] {
        let out = s.run(command, params);
        assert_eq!((out.message.as_str(), out.changed), (says, false), "{command}");
    }
    s.run("modify.delete_history", json!({}));
    assert_eq!(s.run("modify.delete_history", json!({})).message, "There are no creation inputs to forget");
    let out = s.run("transform.edit_channel", json!({"channel": "ty", "value": "5"}));
    assert_eq!((out.message.as_str(), out.changed), ("Set Translate Y", true));
}

#[test]
fn mistakes_read_as_sentences() {
    let mut s = Scene::new();
    s.create("A", json!({}));
    let tx = |s: &mut Scene, v: &str| s.refused("transform.edit_channel", json!({"channel": "tx", "value": v}));
    assert_eq!(tx(&mut s, ""), "Translate X must not be empty");
    assert_eq!(tx(&mut s, "abc"), "Translate X is not a number: 'abc'");
    assert_eq!(tx(&mut s, "1/0"), "Translate X divides by zero");
    assert_eq!(tx(&mut s, "5 deg"), "Translate X has a unit that does not fit here: 'deg'");
    let set = s.refused("shape.set_param", json!({"param": "sub_width", "value": 0}));
    assert_eq!(set, "Width subdivisions must be at least 1");
    s.pick("A", "faces", &[1]);
    let items = json!({"items": {"nodes": ["A"], "faces": [99]}});
    assert_eq!(s.refused("select.set", items), "face 99 is not in this mesh");
}

#[test]
fn names_stay_on_one_line() {
    let mut s = Scene::new();
    s.create("A\nB\tC", json!({}));
    assert_eq!(s.tree(), ["A B C"]);
    s.run("edit.rename", json!({"name": "\r\nD\n"}));
    s.run("edit.group", json!({"name": "G\nH"}));
    assert_eq!(s.tree(), ["G H", "..D"]);
    s.run("select.save_set", json!({"name": "one\ntwo"}));
    assert!(s.doc().sets.contains_key("one two"));
    assert!(s.refused("edit.rename", json!({"name": "\n"})).starts_with("name must not be empty"));
}
