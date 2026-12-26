//! Measuring, in world space and display units.

mod common;
use common::Scene;
use mesh_core::DVec3;
use serde_json::{Value, json};

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("{v} is not a number"))
}

#[track_caller]
fn close(v: &Value, want: f64) {
    assert!((num(v) - want).abs() < 1e-12 * want.abs().max(1.0), "{v} is not {want}");
}

#[test]
fn objects() {
    let mut s = Scene::new();
    s.create("A", json!({"width": 0.01, "height": 0.02, "depth": 0.03}));
    let m = s.run("measure.selection", json!({}));
    assert_eq!(m.message, "10 x 20 x 30 mm, area 2200 mm\u{b2}, volume 6000 mm\u{b3}");
    assert!(!m.changed);
    s.set("A", json!({"scale": [-2, 1, 1]}));
    let m = s.run("measure.selection", json!({})).data;
    close(&m["volume"], 12e-6);
    s.create("B", json!({"position": [0.03, 0.04, 0]}));
    s.select(&["A", "B"]);
    let m = s.run("measure.selection", json!({}));
    close(&m.data["between"]["distance"], 0.05);
    assert!(m.message.ends_with("between pivots 50 mm (x 30, y 40, z 0)"), "{}", m.message);
    // Within a group everything counts once.
    s.run("edit.group", json!({}));
    s.run("select.hierarchy", json!({}));
    close(&s.run("measure.selection", json!({})).data["volume"], 20e-6);
    s.pick("B", "faces", &[1]);
    s.run("edit.delete", json!({}));
    s.select(&["B"]);
    let m = s.run("measure.selection", json!({}));
    assert!(m.message.ends_with("open") && m.data.get("volume").is_none(), "{}", m.message);
    s.run("create.datum", json!({"position": [0, "1 in", 0]}));
    assert_eq!(s.run("measure.selection", json!({})).message, "at 0 mm, 25.4 mm, 0 mm");
}

#[test]
fn components() {
    let mut s = Scene::new();
    s.create("A", json!({"width": 0.01, "height": 0.02, "depth": 0.03}));
    s.set("A", json!({"scale": [2, 1, 1], "translate": [1, 0, 0]}));
    s.run("document.set_unit", json!({"unit": "cm"}));
    let mesh = s.doc().mesh_of(s.id("A")).unwrap().clone();
    let face = |n: DVec3| mesh.faces().iter().find(|f| mesh.face_normal(f).dot(n) > 0.9).unwrap().id.0;

    s.pick("A", "faces", &[face(DVec3::Y), face(-DVec3::Y)]);
    let m = s.run("measure.selection", json!({}));
    close(&m.data["area"], 2.0 * 0.02 * 0.03);
    close(&m.data["angle"], 180.0);
    close(&m.data["plane_distance"], 0.02);
    assert!(m.message.ends_with("planes 2 cm apart"), "{}", m.message);
    s.pick("A", "faces", &[face(DVec3::Y), face(DVec3::X)]);
    close(&s.run("measure.selection", json!({})).data["angle"], 90.0);

    let edge = |x: bool| {
        let d = |e: &mesh_topology::Edge| mesh.position(e.v[1]).unwrap() - mesh.position(e.v[0]).unwrap();
        mesh.edges().iter().find(|e| (d(e).x.abs() > 1e-9) == x).unwrap()
    };
    let (long, other) = (edge(true), edge(false));
    s.pick("A", "edges", &[long.id.0]);
    assert_eq!(s.run("measure.selection", json!({})).message, "Length 2 cm");
    s.pick("A", "edges", &[long.id.0, other.id.0]);
    close(&s.run("measure.selection", json!({})).data["angle"], 90.0);
    s.pick("A", "vertices", &long.v.map(|v| v.0));
    close(&s.run("measure.selection", json!({})).data["between"]["distance"], 0.02);
    s.pick("A", "vertices", &[long.v[0].0]);
    assert!(s.run("measure.selection", json!({})).message.starts_with("At "));
}
