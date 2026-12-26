//! Opening the reference files and round trips through save and load.

mod common;
use common::*;
use mesh_core::{DVec3, FaceId, LengthUnit, NodeId, VertexId};
use mesh_scene::{Document, Node, Payload, Pin, SelectionItem, Shape};
use mesh_store::{decode_polygon, encode_polygon, load, save};
use mesh_topology::PolyMesh;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

#[test]
fn both_fixtures_open_and_match_their_expected_numbers() {
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(fixture("expected.json")).unwrap()).unwrap();
    for (file, want) in expected.as_object().unwrap() {
        let r = load(&fixture(file)).unwrap();
        assert_eq!(r.warnings, Vec::<String>::new());
        let doc = &r.document;
        assert_eq!(doc.raw_objects.len() as u64, want["objects"].as_u64().unwrap());
        assert!(doc.raw_objects.contains_key(want["root"].as_str().unwrap()));
        let nodes: Vec<&Node> = doc.walk().into_iter().map(|(_, n)| n).collect();
        let want = want["occurrences"].as_array().unwrap();
        assert_eq!(nodes.len(), want.len());
        for (i, (n, want)) in nodes.iter().zip(want).enumerate() {
            assert_eq!(n.name, format!("Plate {}", i + 1));
            assert_eq!(n.pin.is_some(), want["pinned"].as_bool().unwrap());
            assert_eq!(n.transform.translation, DVec3::new([-0.06, 0.0, 0.06][i], 0.0, 0.0));
            let shape = doc.shape_of(n.id).unwrap();
            assert_eq!(shape.stored.as_ref().unwrap().part, want["part"].as_str().unwrap());
            let s = shape.mesh.stats();
            let counts = [s.vertices, s.edges, s.faces].map(|n| n as u64);
            assert_eq!(counts, ["vertices", "edges", "faces"].map(|k| want[k].as_u64().unwrap()));
            assert!(s.closed && s.euler == 0 && s.shells == 1);
            assert!((s.signed_volume * 1e9 - want["volume_mm3"].as_f64().unwrap()).abs() < 1e-6, "{}", s.signed_volume * 1e9);
            // The bore has flat sides, so it is narrowest at the middle of an edge.
            let middle = |v: [VertexId; 2]| (shape.mesh.position(v[0]).unwrap() + shape.mesh.position(v[1]).unwrap()) * 0.5;
            let radius = shape.mesh.edges().iter().map(|e| middle(e.v)).map(|p| p.x.hypot(p.z)).fold(f64::MAX, f64::min);
            assert!((radius * 2000.0 - want["minimum_bore_mm"].as_f64().unwrap()).abs() < 1e-9);
            assert_eq!(shape.meta["bore_mm"], want["minimum_bore_mm"]);
        }
    }
}

#[test]
fn fixture_polygons_encode_back_to_the_same_bytes() {
    for file in ["array.i7mesh", "unique.i7mesh"] {
        for (_, kind, data) in objects(&fixture(file)) {
            if kind == "polygon.v1" {
                assert!(encode_polygon(&decode_polygon(&data).unwrap()).unwrap() == data);
            }
        }
    }
}

#[test]
fn an_unchanged_fixture_keeps_every_record() {
    let dir = tempfile::tempdir().unwrap();
    for file in ["array.i7mesh", "unique.i7mesh"] {
        let to = dir.path().join(file);
        let report = save(&load(&fixture(file)).unwrap().document, &to).unwrap();
        assert_eq!(report.root, root(&fixture(file)));
        assert_eq!(objects(&to), objects(&fixture(file)));
        assert_eq!(report.bytes, std::fs::metadata(&to).unwrap().len());
    }
}

#[test]
fn an_edit_rewrites_only_what_it_touches() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("a.i7mesh");
    let mut doc = load(&fixture("unique.i7mesh")).unwrap().document;
    let ids: Vec<NodeId> = doc.roots().to_vec();
    doc.edit(ids[0]).unwrap().name = "Left".into();
    let shape = doc.editable_shape(ids[1]).unwrap();
    let mut mesh = (*doc.shape(shape).unwrap().mesh).clone();
    mesh.set_position(VertexId(1), DVec3::new(-0.021, 0.0, 0.0)).unwrap();
    doc.set_mesh(shape, mesh, None).unwrap();
    save(&doc, &to).unwrap();
    assert_same(&doc, &load(&to).unwrap().document);

    // The untouched part and its polygon are the same records; the edited part has new ones.
    let old: Vec<String> = objects(&fixture("array.i7mesh")).into_iter().filter(|o| o.1.starts_with('p')).map(|o| o.0).collect();
    let new = objects(&to);
    let has = |d: &str| new.iter().any(|o| o.0 == d);
    let shared: Vec<_> = old.iter().filter(|d| has(d)).collect();
    assert_eq!(shared.len(), 2);
    assert_eq!(new.len(), 6);
    let (a, b) = (json_of(&fixture("unique.i7mesh"), "scene.v1"), json_of(&to, "scene.v1"));
    assert_eq!(a["nodes"][2], b["nodes"][2]);
    assert_eq!(a["nodes"][0]["matrix"], b["nodes"][0]["matrix"]);
    assert_eq!(b["nodes"][0]["label"], "Left");
    let part = new.iter().filter(|o| o.1 == "part.v1").map(|o| serde_json::from_slice::<Value>(&o.2).unwrap());
    assert!(part.into_iter().any(|p| p["bore_mm"] == 4.2 && p["hole_axis"] == "+Y"), "extra fields stay");
}

#[test]
fn everything_in_a_document_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    // Windows allows no question mark in a name.
    let path = dir.path().join(if cfg!(windows) { "Zażółć 'x' %41.i7mesh" } else { "Zażółć 'x' %41?.i7mesh" });
    let r = rich();
    let first = save(&r.doc, &path).unwrap();
    assert_eq!(first.warnings, Vec::<String>::new());
    let back = load(&path).unwrap();
    assert_eq!(back.warnings, Vec::<String>::new());
    let back = back.document;
    assert_same(&r.doc, &back);

    let m = back.mesh_of(r.mesh).unwrap();
    assert!(Arc::ptr_eq(m, back.mesh_of(r.instance).unwrap()), "instances still share");
    assert_eq!(m.marks(), r.doc.mesh_of(r.mesh).unwrap().marks());
    assert!(m.marks().face > m.faces().last().unwrap().id.0 + 1, "the mark is above the ids in use");
    let t = |d: &Document| d.node(r.group).unwrap().transform;
    assert_eq!(t(&back).rotation.x.to_bits(), t(&r.doc).rotation.x.to_bits());
    let project = json_of(&path, "project.v1");
    assert_eq!(project["requires"], json!(["group-nodes.v1", "polygon.v1"]));

    // Saving what was loaded changes nothing, and neither does saving the original again.
    let again = dir.path().join("b.i7mesh");
    assert_eq!(save(&back, &again).unwrap().root, first.root);
    assert_eq!(objects(&again), objects(&path));
    assert_eq!(save(&r.doc, &again).unwrap().root, first.root);
}

#[test]
fn an_empty_document_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("e.i7mesh");
    let mut doc = Document::new();
    assert_eq!(save(&doc, &path).unwrap().objects, 2);
    assert_same(&doc, &load(&path).unwrap().document);
    // A shape without any geometry, and one with only loose parts.
    doc.materials = Arc::new(Vec::new());
    let mut loose = PolyMesh::new();
    let v = [0.0, 1.0, 2.0].map(|x| loose.add_vertex(DVec3::new(x, 0.0, 0.0)));
    loose.ensure_edge(v[0], v[1]).unwrap();
    for m in [PolyMesh::new(), loose] {
        let s = doc.insert_shape(Shape::new("S", m));
        doc.insert_node(Node::new("S", Payload::Mesh(s))).unwrap();
    }
    save(&doc, &path).unwrap();
    assert_same(&doc, &load(&path).unwrap().document);
}

#[test]
fn deleting_and_editing_after_load_leaves_no_stale_records() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.i7mesh");
    let r = rich();
    save(&r.doc, &path).unwrap();
    let mut doc = load(&path).unwrap().document;
    doc.remove_node(r.group).unwrap();
    // The set names nodes that are gone now.
    let report = save(&doc, &path).unwrap();
    assert_eq!(report.objects, 5, "project, scene, part, polygon, attributes");
    let back = load(&path).unwrap();
    assert_eq!(back.warnings, Vec::<String>::new());
    assert_eq!(back.document.node_count(), 1);
    assert!(back.document.sets["rim"].is_empty());
    let part = json_of(&path, "part.v1");
    assert!(part["refs"]["attributes"].is_string() && part["source"] == "baked");

    // Attributes go when there is nothing left to say.
    doc = back.document;
    let shape = doc.node(r.instance).unwrap().shape().unwrap();
    let plain = PolyMesh::from_polygons(&[DVec3::ZERO, DVec3::X, DVec3::Y], &[vec![0, 1, 2]]).unwrap();
    doc.set_mesh(shape, plain, None).unwrap();
    assert_eq!(save(&doc, &path).unwrap().objects, 4);
    assert_same(&doc, &load(&path).unwrap().document);
}

#[test]
fn records_and_fields_of_other_writers_survive_an_edit() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    let mut f = Forge::new()
        .edit("part", r#""refs":{"#, r#""density":7.8,"refs":{"thumb":"@thumb","#)
        .edit("scene", r#""parent":null"#, r#""mate":[1,2],"parent":null"#)
        .edit("scene", r#""refs":{"#, r#""camera":"far","refs":{"spare":"@note","#)
        .edit("project", r#""refs":{"#, r#""author":"x","refs":{"second":"@other","#);
    f.records.insert(0, ("pixels", "pixels.v3", vec![1, 2, 3]));
    f.records.insert(1, ("thumb", "image.v1", br#"{"refs":{"data":"@pixels"}}"#.to_vec()));
    f.records.insert(2, ("note", "note.v1", b"hello".to_vec()));
    f.records.insert(3, ("other", "scene.v1", br#"{"nodes":[],"refs":{},"scene_id":"x"}"#.to_vec()));
    f.write(&a);
    let r = load(&a).unwrap();
    assert_eq!(r.warnings.len(), 4, "{:?}", r.warnings);
    let mut doc = r.document;
    let id = doc.roots()[0];
    doc.edit(id).unwrap().name = "Renamed".into();
    let shape = doc.node(id).unwrap().shape().unwrap();
    doc.set_mesh(shape, cube(0.03), None).unwrap();
    doc.display_unit = LengthUnit::Cm;
    save(&doc, &b).unwrap();

    let new = objects(&b);
    for kind in ["pixels.v3", "image.v1", "note.v1"] {
        assert!(new.iter().any(|o| o.1 == kind), "{kind}");
    }
    let part = json_of(&b, "part.v1");
    assert!(part["density"] == 7.8 && part["refs"]["thumb"].is_string());
    let project = json_of(&b, "project.v1");
    assert!(project["author"] == "x" && project["refs"]["second"].is_string() && project["display"] == "cm");
    let main = project["refs"]["main"].as_str().unwrap();
    let scene: Value = serde_json::from_slice(&new.iter().find(|o| o.0 == main).unwrap().2).unwrap();
    assert!(scene["camera"] == "far" && scene["refs"]["spare"].is_string() && scene["refs"].get("p").is_none());
    assert_eq!(scene["nodes"][0]["mate"], json!([1, 2]));
    assert_eq!(scene["nodes"][0]["label"], "Renamed");
    assert_same(&doc, &load(&b).unwrap().document);
}

#[test]
fn two_revisions_of_one_part_can_be_in_a_scene() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    let second = r#"{"id":"fe28e8dc-2fcf-575f-ab95-594ec355e6de","label":"M","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,1,0,0,1],"parent":null,"part":"q","pin":null}"#;
    let mut f = Forge::new().edit("scene", r#""nodes":["#, &format!(r#""nodes":[{second},"#)).edit(
        "scene",
        r#""refs":{"#,
        r#""refs":{"q":"@newer","#,
    );
    let part = String::from_utf8(f.data("part").clone()).unwrap().replace(r#""P""#, r#""P2""#).into_bytes();
    f.records.insert(2, ("newer", "part.v1", part));
    f.write(&a);
    let doc = load(&a).unwrap().document;
    assert_eq!(doc.shapes().count(), 2);
    save(&doc, &b).unwrap();
    assert_eq!(objects(&a), objects(&b));
}

#[test]
fn a_pin_to_changed_geometry_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let mut doc = Document::new();
    let s = doc.insert_shape(Shape::new("S", cube(0.01)));
    let pin = Some(Pin { asset: uuid::Uuid::new_v4(), revision: "0".repeat(64) });
    let n = doc.insert_node(Node { pin, ..Node::new("Bolt", Payload::Mesh(s)) }).unwrap();
    let r = save(&doc, &path).unwrap();
    assert!(r.warnings[0].contains("Bolt"), "{:?}", r.warnings);
    assert_eq!(load(&path).unwrap().document.node(n).unwrap().pin, None);
}

#[test]
fn failed_saves_leave_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.i7mesh");
    let mut r = rich();
    save(&r.doc, &path).unwrap();
    let before = std::fs::read(&path).unwrap();
    let unharmed = |p: &Path| {
        assert!(std::fs::read(p).unwrap() == before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary file is left");
    };

    let mut bad = r.doc.clone();
    bad.edit(r.instance).unwrap().transform.translation.x = f64::NAN;
    let e = save(&bad, &path).unwrap_err().to_string();
    assert!(e.contains("'Part'"), "{e}");
    unharmed(&path);

    let mut mesh = (**r.doc.mesh_of(r.mesh).unwrap()).clone();
    let corner = mesh.faces()[0].outer()[0].id;
    mesh.set_uv(FaceId(1), corner, Some(mesh_core::DVec2::new(f64::INFINITY, 0.0))).unwrap();
    let shape = r.doc.node(r.mesh).unwrap().shape().unwrap();
    r.doc.set_mesh(shape, mesh, None).unwrap();
    let e = save(&r.doc, &path).unwrap_err().to_string();
    assert!(e.contains("uv of corner"), "{e}");
    unharmed(&path);
    assert!(save(&Document::new(), &dir.path().join("no/such/dir/x")).is_err());

    // Someone else is in the middle of writing the file.
    let journal = dir.path().join("a.i7mesh-journal");
    std::fs::write(&journal, "x").unwrap();
    assert!(save(&Document::new(), &path).unwrap_err().to_string().contains("another program"));
    assert!(load(&path).unwrap_err().to_string().contains("another program"));
    std::fs::remove_file(journal).unwrap();
    unharmed(&path);
}

#[test]
fn saved_selections_that_point_nowhere_are_reported_on_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let gone = SelectionItem::object(NodeId::new());
    let sets = format!(r#""sets":{{"s":[{},{{"node":"{NODE}"}}]}},"refs":{{"#, serde_json::to_string(&gone).unwrap());
    Forge::new().edit("scene", r#""refs":{"#, &sets).write(&path);
    let r = load(&path).unwrap();
    assert_eq!((r.warnings.len(), r.document.sets["s"].len()), (1, 1));
}

/// Written by one process, read by another one that shares nothing with it.
#[test]
fn python_reads_what_we_write() {
    let Ok(v) = std::process::Command::new("python3").arg("--version").output() else {
        eprintln!("skipped: there is no python3");
        return;
    };
    assert!(v.status.success());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.i7mesh");
    save(&rich().doc, &path).unwrap();
    let script = r#"
import hashlib, json, sqlite3, struct, sys
db = sqlite3.connect(sys.argv[1])
assert db.execute("pragma integrity_check").fetchone() == ("ok",)
assert db.execute("pragma application_id").fetchone() == (0x49374D48,)
objects = {d: (k, b) for d, k, b in db.execute("select digest, kind, data from objects")}
for d, (k, b) in objects.items():
    assert hashlib.sha256(b"i7mesh/v1\0" + k.encode() + b"\0" + b).hexdigest() == d
    if k in ("project.v1", "scene.v1", "part.v1"):
        assert json.dumps(json.loads(b), sort_keys=True, separators=(",", ":")).encode().count(b"\\u") == b.count(b"\\u")
doc, root = db.execute("select document_id, root from header").fetchone()
project = json.loads(objects[root][1])
scene = json.loads(objects[project["refs"][project["active"]]][1])
assert project["document_id"] == doc
print(len(scene["nodes"]), [n["label"] for n in scene["nodes"]])
"#;
    let out = std::process::Command::new("python3").args(["-I", "-c", script]).arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("5 ['Part', "));
}

/// Half a million corners. Guards against anything quadratic.
#[test]
fn a_large_mesh_is_saved_and_opened_in_reasonable_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a");
    let n = 350;
    let at = |i: usize, j: usize| j * (n + 1) + i;
    let points: Vec<DVec3> =
        (0..=n).flat_map(|j| (0..=n).map(move |i| DVec3::new(i as f64, ((i * j) as f64).sin(), j as f64) * 1e-3)).collect();
    let quads: Vec<Vec<usize>> =
        (0..n).flat_map(|j| (0..n).map(move |i| vec![at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)])).collect();
    let mut doc = Document::new();
    let s = doc.insert_shape(Shape::new("Terrain", PolyMesh::from_polygons(&points, &quads).unwrap()));
    doc.insert_node(Node::new("Terrain", Payload::Mesh(s))).unwrap();
    let start = std::time::Instant::now();
    save(&doc, &path).unwrap();
    let back = load(&path).unwrap().document;
    eprintln!("save and load: {:?}", start.elapsed());
    assert_same(&doc, &back);
    assert!(start.elapsed().as_secs() < 60);
}

#[test]
fn copies_share_their_mesh_again_after_loading() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("a.i7mesh");
    let mut doc = Document::new();
    let mut mesh = cube(0.02);
    // With an attributes record.
    let edge = mesh.edges()[0].id;
    mesh.set_hard(edge, true).unwrap();
    let mesh = Arc::new(mesh);
    for i in 0..3 {
        let shape = doc.insert_shape(Shape::new("Cube", mesh.clone()));
        doc.insert_node(Node::new(format!("Cube{i}"), Payload::Mesh(shape))).unwrap();
    }
    save(&doc, &to).unwrap();
    assert_eq!(objects(&to).iter().filter(|(_, kind, _)| kind == "polygon.v1").count(), 1);
    let back = load(&to).unwrap().document;
    assert_same(&doc, &back);
    let meshes: Vec<_> = back.shapes().map(|s| s.mesh.clone()).collect();
    assert_eq!(meshes.len(), 3);
    assert!(meshes.iter().all(|m| Arc::ptr_eq(m, &meshes[0])));
}
