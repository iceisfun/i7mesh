//! Live booleans in files: what comes back, and what happens when a program that knows nothing of them, or a hostile
//! one, was there in between.

mod common;
use common::*;
use mesh_core::{DVec3, LengthUnit, NodeId};
use mesh_scene::{CommandCall, Document, Engine, LiveState, Targets};
use mesh_store::{
    ExportScope, LoadReport, ObjOptions, StoreError, UpAxis, encode_polygon, export_obj, load, object_digest, save,
};
use mesh_topology::PolyMesh;
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn run(e: &mut Engine, command: &str, nodes: &[&str], params: Value) {
    let Value::Object(params) = params else { panic!("{params}") };
    let targets = Targets { nodes: nodes.iter().map(|n| (*n).to_owned()).collect(), ..Targets::default() };
    let targets = (!nodes.is_empty()).then_some(targets);
    e.run(&CommandCall { command: command.into(), params, targets }).unwrap_or_else(|x| panic!("{command}: {x}"));
}

/// A plate of 4 x 1 x 4 with a pin of 1 x 3 x 1 through it, which is a tube itself, and a loose copy of the pin's
/// drill that is turned oddly.
fn engine() -> Engine {
    let mut e = Engine::default();
    let boxes = [("Plate", [4.0, 1.0, 4.0]), ("Pin", [1.0, 3.0, 1.0]), ("Drill", [0.5, 5.0, 0.5])];
    for (name, [w, h, d]) in boxes {
        run(&mut e, "create.box", &[], json!({"name": name, "width": w, "height": h, "depth": d}));
    }
    // So that the tests find their records.
    let mut doc = e.committed().doc.clone();
    for (name, _) in boxes {
        let shape = doc.shape_of(id(&doc, name)).unwrap().clone();
        doc.insert_shape(mesh_scene::Shape { label: name.into(), ..shape });
    }
    let mut e = Engine::new(doc);
    run(&mut e, "transform.set", &["Pin"], json!({"translate": [0.1, 0.2, 0.3], "rotate": [0, 17, 3]}));
    run(&mut e, "transform.set", &["Drill"], json!({"translate": [0.1, 0.2, 0.3]}));
    run(&mut e, "mesh.boolean_difference", &["Pin", "Drill"], json!({"live": true}));
    run(&mut e, "mesh.boolean_difference", &["Plate", "Pin"], json!({"live": true}));
    e
}
fn id(d: &Document, name: &str) -> NodeId {
    d.find(name).unwrap()
}
fn mesh<'a>(d: &'a Document, name: &str) -> &'a Arc<PolyMesh> {
    d.mesh_of(id(d, name)).unwrap()
}
fn volume(d: &Document, name: &str) -> f64 {
    mesh(d, name).stats().signed_volume
}
fn saved(dir: &tempfile::TempDir, doc: &Document) -> PathBuf {
    let path = dir.path().join("a.i7mesh");
    save(doc, &path).unwrap();
    path
}

/// The part record with this label.
fn part(path: &Path, label: &str) -> Value {
    let parts = objects(path).into_iter().filter(|o| o.1 == "part.v1").map(|o| serde_json::from_slice::<Value>(&o.2).unwrap());
    parts.into_iter().find(|p| p["label"] == label).unwrap()
}

/// What another program would write: records changed by `edit`, which gets their kind, and new polygons. References
/// follow.
fn rewrite(path: &Path, add: &[&PolyMesh], edit: impl Fn(&str, &mut Map<String, Value>)) {
    let old = objects(path);
    let document: String = open(path).query_row("SELECT document_id FROM header", [], |r| r.get(0)).unwrap();
    let mut done: Vec<(String, String, Vec<u8>)> = old.iter().filter(|o| o.2.first() != Some(&b'{')).cloned().collect();
    done.extend(
        add.iter().map(|m| encode_polygon(m).unwrap()).map(|d| (object_digest("polygon.v1", &d), "polygon.v1".into(), d)),
    );
    let mut names: Vec<(String, String)> = Vec::new();
    for kind in ["part.v1", "scene.v1", "project.v1"] {
        for (digest, _, data) in old.iter().filter(|o| o.1 == kind) {
            let mut text = String::from_utf8(data.clone()).unwrap();
            for (a, b) in &names {
                text = text.replace(a, b);
            }
            let mut v: Map<String, Value> = serde_json::from_str(&text).unwrap();
            edit(kind, &mut v);
            let data = serde_json::to_vec(&v).unwrap();
            let new = object_digest(kind, &data);
            names.push((digest.clone(), new.clone()));
            done.push((new, kind.into(), data));
        }
    }
    let root = names.last().unwrap().1.clone();
    std::fs::remove_file(path).unwrap();
    let db = Connection::open(path).unwrap();
    db.execute_batch(&std::fs::read_to_string(fixture("schema.sql")).unwrap()).unwrap();
    done.sort();
    done.dedup();
    for (digest, kind, data) in done {
        db.execute("INSERT INTO objects VALUES (?1, ?2, 'raw', ?3, ?4)", params![digest, kind, data.len() as i64, data]).unwrap();
    }
    db.execute("INSERT INTO header VALUES (1, ?1, ?2)", [&document, &root]).unwrap();
}
/// Changes the part record of one object.
fn edit_part(path: &Path, label: &str, edit: impl Fn(&mut Map<String, Value>)) {
    rewrite(path, &[], |kind, m| {
        if kind == "part.v1" && m["label"] == label {
            edit(m);
        }
    });
}
/// Changes a node in the scene record.
fn edit_nodes(path: &Path, edit: impl Fn(&mut Vec<Value>)) {
    rewrite(path, &[], |kind, m| {
        if kind == "scene.v1" {
            edit(m["nodes"].as_array_mut().unwrap());
        }
    });
}
fn node<'a>(list: &'a mut [Value], name: &str) -> &'a mut Value {
    list.iter_mut().find(|n| n["label"] == name).unwrap()
}

#[track_caller]
fn all_current(d: &Document) {
    for n in ["Plate", "Pin"] {
        assert_eq!(d.live_state(id(d, n)), Some(LiveState::Current), "{n}");
    }
}
/// The plate is an ordinary mesh with the result, and everything else is as before. It can be saved and opened again.
#[track_caller]
fn ended(r: &LoadReport, before: &Document, warning: &str) {
    let d = &r.document;
    assert!(d.live_of(id(d, "Plate")).is_none(), "{:?}", r.warnings);
    let said: Vec<_> = r.warnings.iter().filter(|w| !w.contains("unused records")).collect();
    assert_eq!(said.len(), usize::from(!warning.is_empty()), "{said:?}");
    assert!(warning.is_empty() || said[0].contains(warning), "{said:?}");
    assert!(mesh(d, "Plate") == mesh(before, "Plate"), "it keeps the result");
    let dir = tempfile::tempdir().unwrap();
    let again = load(&saved(&dir, d)).unwrap();
    assert!(again.document.live_of(id(d, "Plate")).is_none());
}

#[test]
fn everything_comes_back_and_nothing_is_computed() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine();
    // UVs, hard edges and materials of the target and of a cutter are in records of their own.
    run(&mut e, "edit.duplicate", &["Plate"], json!({"linked": true}));
    run(&mut e, "edit.set_visible", &["Pin"], json!({"visible": false}));
    let doc = &e.committed().doc;
    let path = saved(&dir, doc);
    let r = load(&path).unwrap();
    assert_eq!(r.warnings, Vec::<String>::new());
    let back = &r.document;
    assert_same(doc, back);
    all_current(back);
    for name in ["Plate", "Pin"] {
        let (a, b) = (doc.shape_of(id(doc, name)).unwrap(), back.shape_of(id(back, name)).unwrap());
        let (l, m) = (a.live.as_ref().unwrap(), b.live.as_ref().unwrap());
        assert_eq!((l.target, l.base_source, &l.steps), (m.target, m.base_source, &m.steps));
        assert!(l.base == m.base && a.cut_faces == b.cut_faces && !b.cut_faces.is_empty());
    }
    let mut opened = Engine::new(back.clone());
    opened.hold_work(true);
    assert!(opened.work().is_none() && !opened.is_dirty());
    opened.hold_work(false);
    // Written again it is the same file, also when nothing remembers the old records.
    let to = dir.path().join("b.i7mesh");
    save(back, &to).unwrap();
    assert_eq!(objects(&path), objects(&to));
    save(doc, &to).unwrap();
    assert_eq!(objects(&path), objects(&to));
    // And it goes on.
    run(&mut opened, "transform.set", &["Pin"], json!({"translate": [9, 0, 0]}));
    assert!((volume(opened.document(), "Plate") - 16.0).abs() < 1e-9);
    run(&mut opened, "edit.delete", &["Pin"], json!({}));
    let plate = opened.document().shape_of(id(opened.document(), "Plate")).unwrap();
    assert!(plate.source.is_some() && *plate.mesh == doc.live_of(id(doc, "Plate")).unwrap().base.as_ref().clone());
}

#[test]
fn the_record_is_as_documented_and_needs_no_new_reader() {
    let dir = tempfile::tempdir().unwrap();
    let doc = engine().committed().doc.clone();
    let path = saved(&dir, &doc);
    let p = part(&path, "Plate");
    let digest = |v: &Value| v.as_str().is_some_and(|d| objects(&path).iter().any(|o| o.0 == d && o.1 == "polygon.v1"));
    assert!(digest(&p["refs"]["surface"]) && digest(&p["refs"]["boolean_base"]) && p.get("primitive").is_none());
    let b = &p["boolean"];
    assert_eq!((&b["version"], &b["target"]), (&json!(1), &json!(id(&doc, "Plate"))));
    assert_eq!((&b["result"], &b["result_attributes"]), (&p["refs"]["surface"], &p["refs"]["attributes"]));
    assert_eq!(b["primitive"]["width"], 4.0);
    let steps = b["steps"].as_array().unwrap();
    assert_eq!((steps.len(), &steps[0]["kind"], &steps[0]["node"]), (1, &json!("difference"), &json!(id(&doc, "Pin"))));
    assert_eq!(steps[0]["surface"], part(&path, "Pin")["refs"]["surface"]);
    assert_eq!(steps[0]["matrix"].as_array().unwrap().len(), 16);
    let faces: Vec<[u64; 2]> = serde_json::from_value(p["cut_faces"].clone()).unwrap();
    let count: u64 = faces.iter().map(|r| r[1] - r[0] + 1).sum();
    assert_eq!(count as usize, doc.shape_of(id(&doc, "Plate")).unwrap().cut_faces.len());
    // Nothing that an older program would refuse.
    assert_eq!(json_of(&path, "project.v1")["requires"], json!(["polygon.v1"]));
    for (_, kind, _) in objects(&path) {
        let old = ["polygon.v1", "polygon-attributes.v1", "part.v1", "scene.v1", "project.v1"];
        assert!(old.contains(&kind.as_str()), "{kind}");
    }
}

#[test]
fn it_can_be_saved_before_the_result_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine();
    e.hold_work(true);
    let far = json!({"translate": [2.0, 0, 0], "rotate": [0, 0, 0]});
    let Value::Object(far) = far else { unreachable!() };
    let on = Targets { nodes: vec!["Drill".into()], ..Targets::default() };
    e.start(&CommandCall { command: "transform.set".into(), params: far, targets: Some(on) }).unwrap();
    assert_eq!(e.document().live_state(id(e.document(), "Plate")), Some(LiveState::Working));
    let path = dir.path().join("a.i7mesh");
    let report = save(&e.committed().doc, &path).unwrap();
    let old = |n: &str, why: &str| {
        format!("'{n}' {why}; the file has its last result, which i7mesh 0.1.6 and older show as if it were the present one")
    };
    assert_eq!(report.warnings, [old("Pin", "is still being cut"), old("Plate", "is still being cut")]);
    let r = load(&path).unwrap();
    assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
    assert!(r.warnings.iter().any(|w| w.contains("of 'Pin' is out of date and is computed again")), "{:?}", r.warnings);
    assert!(*mesh(&r.document, "Plate") == *mesh(&e.committed().doc, "Plate"), "the last result meanwhile");
    let mut opened = Engine::new(r.document);
    opened.finish(None);
    e.hold_work(false);
    e.finish(None);
    all_current(opened.document());
    assert!(save(&e.committed().doc, &path).unwrap().warnings.is_empty());
    assert!(mesh(opened.document(), "Plate") == mesh(e.document(), "Plate"));
    assert!(!opened.is_dirty() && opened.history().is_empty(), "opening is not an edit");
    // After a change of the list of cutters the result belongs to none of it.
    e.hold_work(true);
    let on = Targets { nodes: vec!["Plate".into()], ..Targets::default() };
    let Value::Object(kind) = json!({"kind": "union"}) else { unreachable!() };
    e.start(&CommandCall { command: "mesh.boolean_kind".into(), params: kind, targets: Some(on) }).unwrap();
    let path = saved(&dir, &e.committed().doc);
    assert!(part(&path, "Plate")["boolean"]["steps"][0].get("surface").is_none());
    let mut opened = Engine::new(load(&path).unwrap().document);
    opened.finish(None);
    assert!(volume(opened.document(), "Plate") > 16.0);
}

#[test]
fn a_failed_boolean_fails_again_after_opening() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine();
    run(&mut e, "mesh.boolean_kind", &["Plate"], json!({"kind": "intersection"}));
    run(&mut e, "transform.set", &["Pin"], json!({"translate": [50, 0, 0]}));
    let doc = &e.committed().doc;
    let failed = |d: &Document| matches!(d.live_state(id(d, "Plate")), Some(LiveState::Failed(_)));
    assert!(failed(doc));
    let warnings = save(doc, &dir.path().join("b.i7mesh")).unwrap().warnings;
    assert!(warnings.len() == 1 && warnings[0].starts_with("'Plate' does not show its present cutters (Nothing would be left"));
    let mut opened = Engine::new(load(&saved(&dir, doc)).unwrap().document);
    opened.finish(None);
    assert!(failed(opened.document()) && opened.take_notices().iter().any(|n| n.message.contains("shows its last result")));
    assert!(mesh(opened.document(), "Plate") == mesh(doc, "Plate"));
}

/// Row by row what is documented for readers.
#[test]
fn what_another_program_did_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let doc = engine().committed().doc.clone();
    let path = || saved(&dir, &doc);

    // It deleted the target and kept a copy that shares the part.
    let p = path();
    edit_nodes(&p, |n| node(n, "Plate")["id"] = json!(NODE));
    ended(&load(&p).unwrap(), &doc, "");

    // It edited the result.
    let p = path();
    let mut other = (**mesh(&doc, "Plate")).clone();
    other.set_position(other.vertices()[0].id, DVec3::new(-3.0, -1.0, -3.0)).unwrap();
    let digest = object_digest("polygon.v1", &encode_polygon(&other).unwrap());
    rewrite(&p, &[&other], |kind, m| {
        if kind == "part.v1" && m["label"] == "Plate" {
            m["refs"]["surface"] = json!(digest);
            m["refs"].as_object_mut().unwrap().remove("attributes");
        }
    });
    let r = load(&p).unwrap();
    assert!(r.document.live_of(id(&doc, "Plate")).is_none());
    assert_eq!(encode_polygon(mesh(&r.document, "Plate")).unwrap(), encode_polygon(&other).unwrap());
    assert!(r.warnings.iter().any(|w| w == "another program has edited 'Plate'; its live boolean has ended"), "{:?}", r.warnings);

    // Only what goes with the polygons.
    let mut colored = doc.clone();
    let shape = colored.shape_of(id(&doc, "Plate")).unwrap().id;
    let live = colored.live_of(id(&doc, "Plate")).cloned();
    let mut painted = (**mesh(&doc, "Plate")).clone();
    painted.set_material(painted.faces()[0].id, 3).unwrap();
    colored.set_mesh(shape, painted, None).unwrap();
    colored.set_live(shape, live);
    let p = saved(&dir, &colored);
    assert!(part(&p, "Plate")["refs"].get("attributes").is_some());
    edit_part(&p, "Plate", |m| m["boolean"]["result_attributes"] = json!("0".repeat(64)));
    assert!(load(&p).unwrap().warnings.iter().any(|w| w.starts_with("another program has edited 'Plate'")));

    // It deleted a cutter.
    let p = path();
    edit_nodes(&p, |n| n.retain(|n| n["label"] != "Pin"));
    ended(&load(&p).unwrap(), &doc, "a cutter of 'Plate' is gone; its live boolean has ended and the cut stays");

    // It moved a cutter, or the target.
    for (name, x) in [("Pin", 1.0), ("Plate", -1.0)] {
        let p = path();
        edit_nodes(&p, |n| {
            let n = node(n, name).as_object_mut().unwrap();
            n["matrix"][12] = json!(n["matrix"][12].as_f64().unwrap() + x);
            n.remove("channels");
        });
        let r = load(&p).unwrap();
        assert!(r.warnings.iter().any(|w| w.contains("'Plate' is out of date and is computed again")), "{:?}", r.warnings);
        assert_eq!(r.document.live_state(id(&doc, "Plate")), Some(LiveState::Working), "{name}");
        let mut e = Engine::new(r.document);
        e.finish(None);
        assert_eq!(e.document().live_state(id(&doc, "Plate")), Some(LiveState::Current));
        assert!(mesh(e.document(), "Plate") != mesh(&doc, "Plate"));
    }

    // It edited a cutter, which has a live boolean itself.
    let p = path();
    let digest = object_digest("polygon.v1", &encode_polygon(&cube(2.0)).unwrap());
    rewrite(&p, &[&cube(2.0)], |kind, m| {
        if kind == "part.v1" && m["label"] == "Pin" {
            m["refs"]["surface"] = json!(digest);
            m["refs"].as_object_mut().unwrap().remove("attributes");
        }
    });
    let r = load(&p).unwrap();
    assert!(r.document.live_of(id(&doc, "Pin")).is_none());
    for w in ["another program has edited 'Pin'", "the live boolean of 'Plate' is out of date"] {
        assert!(r.warnings.iter().any(|x| x.starts_with(w)), "{:?}", r.warnings);
    }
    let mut e = Engine::new(r.document);
    e.finish(None);
    assert!((volume(e.document(), "Plate") - 12.0).abs() < 0.2, "{}", volume(e.document(), "Plate"));

    // It put the target below its cutter and moved both. Nothing has changed between them.
    let p = path();
    edit_nodes(&p, |n| {
        for name in ["Plate", "Pin", "Drill"] {
            let n = node(n, name).as_object_mut().unwrap();
            n["matrix"][13] = json!(n["matrix"][13].as_f64().unwrap() + 1024.0);
            n.remove("channels");
        }
    });
    let r = load(&p).unwrap();
    all_current(&r.document);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn cuts_in_a_ring_end() {
    let dir = tempfile::tempdir().unwrap();
    let doc = engine().committed().doc.clone();
    let path = saved(&dir, &doc);
    let plate = json!(id(&doc, "Plate"));
    edit_part(&path, "Pin", |m| m["boolean"]["steps"][0]["node"] = plate.clone());
    let r = load(&path).unwrap();
    assert!(r.document.live_report().is_empty());
    let rings = r.warnings.iter().filter(|w| w.contains("is cut by itself in the end")).count();
    assert_eq!(rings, 2, "{:?}", r.warnings);
    assert!(mesh(&r.document, "Pin") == mesh(&doc, "Pin"));
    // Shorter still.
    let path = saved(&dir, &doc);
    edit_part(&path, "Plate", |m| m["boolean"]["steps"][0]["node"] = plate.clone());
    ended(&load(&path).unwrap(), &doc, "'Plate' is cut by itself in the end");
}

/// What is only cut by something in a ring is not in it. Its cutter is an ordinary mesh then.
#[test]
fn a_cut_by_something_in_a_ring_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine();
    run(&mut e, "create.box", &[], json!({"name": "Table", "width": 6, "height": 0.5, "depth": 6}));
    run(&mut e, "mesh.boolean_difference", &["Table", "Plate"], json!({"live": true}));
    let doc = e.committed().doc.clone();
    let path = saved(&dir, &doc);
    let plate = json!(id(&doc, "Plate"));
    edit_part(&path, "Pin", |m| m["boolean"]["steps"][0]["node"] = plate.clone());
    let r = load(&path).unwrap();
    let rings: Vec<&String> = r.warnings.iter().filter(|w| w.contains("is cut by itself in the end")).collect();
    assert!(rings.len() == 2 && !rings.iter().any(|w| w.contains("'Table'")), "{rings:?}");
    let report = r.document.live_report();
    assert_eq!(report.iter().map(|r| r.target).collect::<Vec<_>>(), [id(&doc, "Table")]);
    let mut opened = Engine::new(r.document);
    opened.finish(None);
    assert_eq!(opened.document().live_state(id(&doc, "Table")), Some(LiveState::Current));
    assert!((volume(opened.document(), "Table") - volume(&doc, "Table")).abs() < 1e-9);
}

/// Of a later version, or nonsense: the mesh is there, and the fields stay for whoever understands them.
#[test]
fn what_cannot_be_read_leaves_an_ordinary_mesh_and_stays_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let doc = engine().committed().doc.clone();
    type Edit = Box<dyn Fn(&mut Map<String, Value>)>;
    let mut cases: Vec<(&str, Edit, &str)> = Vec::new();
    let mut set = |at: &'static str, v: Value, why| {
        cases.push((at, Box::new(move |m| *m["boolean"].pointer_mut(at).unwrap() = v.clone()), why));
    };
    set("/version", json!(2), "version 2 is not known");
    set("/version", json!("1"), "version \"1\" is not known");
    set("/target", json!(7), "'target' is not text");
    set("/target", json!("x"), "'target'");
    set("/result", json!("abc"), "'result' is not a digest");
    set("/result_attributes", json!(1), "'result_attributes' is not text");
    set("/steps", json!([]), "it has no steps");
    set("/steps", json!({}), "'steps' is not a list");
    set("/steps/0", json!(null), "a step is not an object");
    set("/steps/0/kind", json!("xor"), "'kind'");
    set("/steps/0/node", json!(""), "'node'");
    set("/steps/0/surface", json!("../x"), "'surface' is not a digest");
    set("/steps/0/matrix", json!([1, 2, 3]), "'matrix' does not have 16 finite numbers");
    set("/steps/0/matrix", json!([1, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]), "'matrix' is not an affine placement");
    let twice = |m: &mut Map<String, Value>| {
        let step = m["boolean"]["steps"][0].clone();
        m["boolean"]["steps"].as_array_mut().unwrap().push(step);
    };
    cases.push(("twice", Box::new(twice), "a cutter is there twice"));
    cases.push(("text", Box::new(|m| m["boolean"] = json!("yes")), "it is not an object"));
    let no_base = |m: &mut Map<String, Value>| drop(m["refs"].as_object_mut().unwrap().remove("boolean_base"));
    cases.push(("base", Box::new(no_base), "there is no reference 'boolean_base'"));
    for (at, edit, why) in &cases {
        let path = saved(&dir, &doc);
        edit_part(&path, "Plate", edit);
        let want = part(&path, "Plate");
        let r = load(&path).unwrap_or_else(|e| panic!("{at}: {e}"));
        ended(&r, &doc, "the live boolean of 'Plate' cannot be read, so it is an ordinary mesh: ");
        assert!(r.warnings.iter().any(|w| w.contains(why)), "{at}: {:?}", r.warnings);
        // Also when the record has to be written anew.
        let mut d = r.document;
        let shape = d.shape_of(id(&d, "Plate")).unwrap().id;
        let same = (**mesh(&d, "Plate")).clone();
        d.set_mesh(shape, same, None).unwrap();
        let have = part(&saved(&dir, &d), "Plate");
        assert_eq!((&have["boolean"], &have["refs"]), (&want["boolean"], &want["refs"]), "{at}");
    }
    // A mesh that is something else.
    let path = saved(&dir, &doc);
    let scene = part(&path, "Drill")["refs"]["surface"].clone();
    edit_part(&path, "Plate", |m| m["refs"]["boolean_base_attributes"] = scene.clone());
    assert!(load(&path).is_ok());
    // The faces of a cut are only a help.
    for bad in [json!([[5, 1]]), json!("all"), json!([[0, u64::MAX], [3, 4]])] {
        let path = saved(&dir, &doc);
        edit_part(&path, "Plate", |m| m["cut_faces"] = bad.clone());
        let r = load(&path).unwrap();
        all_current(&r.document);
        assert!(r.document.shape_of(id(&doc, "Plate")).unwrap().cut_faces.is_empty());
    }
    let path = saved(&dir, &doc);
    edit_part(&path, "Plate", |m| m["cut_faces"] = json!([[0, u64::MAX]]));
    let d = load(&path).unwrap().document;
    assert_eq!(d.shape_of(id(&d, "Plate")).unwrap().cut_faces.len(), mesh(&d, "Plate").faces().len());
}

/// Creation inputs of a later version are lost with a word, as those of ordinary meshes.
#[test]
fn unknown_creation_inputs_do_not_end_it() {
    let dir = tempfile::tempdir().unwrap();
    let doc = engine().committed().doc.clone();
    let path = saved(&dir, &doc);
    edit_part(&path, "Plate", |m| m["boolean"]["primitive"] = json!({"type": "gear", "teeth": 12}));
    let r = load(&path).unwrap();
    all_current(&r.document);
    assert_eq!(r.warnings, ["the creation inputs of 'Plate' are not known to this version"]);
}

/// Baked, the file has nothing of it any more but the faces of the cut.
#[test]
fn a_baked_boolean_leaves_no_trace() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = engine();
    let path = saved(&dir, &e.committed().doc);
    e = Engine::new(load(&path).unwrap().document);
    run(&mut e, "mesh.boolean_bake", &["Plate"], json!({"cutters": "delete"}));
    let path = saved(&dir, &e.committed().doc);
    let p = part(&path, "Plate");
    assert!(p.get("boolean").is_none() && p.get("cut_faces").is_some() && p["refs"].as_object().unwrap().len() <= 2, "{p}");
    let r = load(&path).unwrap();
    assert!(r.warnings.is_empty() && !r.document.shape_of(id(&r.document, "Plate")).unwrap().cut_faces.is_empty());
}

fn write(doc: &Document, scope: &ExportScope) -> Result<(Vec<String>, String), StoreError> {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("a.obj");
    let r = export_obj(doc, scope, &to, &ObjOptions { unit: LengthUnit::M, up: UpAxis::Y })?;
    let text = std::fs::read_to_string(&to).unwrap();
    Ok((r.warnings, text.lines().filter(|l| l.starts_with("o ")).collect::<Vec<_>>().join(" ")))
}

#[test]
fn only_the_result_is_exported() {
    let mut e = engine();
    run(&mut e, "create.box", &[], json!({"name": "Other"}));
    let doc = e.committed().doc.clone();
    let left = |n: &str| vec![format!("{n} left out")];
    assert_eq!(write(&doc, &ExportScope::Scene).unwrap(), (left("2 cutters of live booleans were"), "o Plate o Other".into()));
    // Not even when they are chosen by name: the result has them already.
    let nodes = |names: &[&str]| ExportScope::Nodes(names.iter().map(|n| id(&doc, n)).collect());
    let one = write(&doc, &nodes(&["Plate", "Drill"])).unwrap();
    assert_eq!(one, (left("1 cutter of a live boolean was"), "o Plate".into()));
    let e2 = write(&doc, &nodes(&["Pin"])).unwrap_err().to_string();
    assert!(e2.contains("there are only cutters of live booleans; choose what they cut, or bake it first"), "{e2}");
    // An old result is not exported as if it were the present one.
    e.hold_work(true);
    let far = Targets { nodes: vec!["Pin".into()], ..Targets::default() };
    let Value::Object(p) = json!({"translate": [1, 0, 0]}) else { unreachable!() };
    e.start(&CommandCall { command: "transform.set".into(), params: p, targets: Some(far) }).unwrap();
    let why = write(&e.committed().doc, &ExportScope::Scene).unwrap_err().to_string();
    assert!(why.contains("'Plate': it is still being cut"), "{why}");
    assert!(write(&e.committed().doc, &nodes(&["Other"])).is_ok(), "the rest can be");
    e.cancel_work();
    let why = write(&e.committed().doc, &nodes(&["Plate"])).unwrap_err().to_string();
    assert!(why.contains("'Plate': it does not show its present cutters (it was cancelled; Update Booleans or the next change computes it again); correct that or bake it"), "{why}");
}
