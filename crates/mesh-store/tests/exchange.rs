//! OBJ and STL.

mod common;
use common::*;
use mesh_core::{DVec3, EdgeId, FaceId, LengthUnit, NodeId, Transform};
use mesh_scene::{Document, Node, Payload, Shape};
use mesh_store::*;
use mesh_topology::PolyMesh;
use std::path::Path;

const MM: ObjOptions = ObjOptions { unit: LengthUnit::Mm, up: UpAxis::Y };
const BINARY: StlOptions = StlOptions { unit: LengthUnit::Mm, up: UpAxis::Y, ascii: false };

type Triangle = [DVec3; 3];

/// Normals and triangles of a binary STL, read from the definition of the format.
fn read_stl(path: &Path) -> Vec<(DVec3, Triangle)> {
    let d = std::fs::read(path).unwrap();
    assert!(!d.starts_with(b"solid"));
    let n = u32::from_le_bytes(d[80..84].try_into().unwrap()) as usize;
    assert_eq!(d.len(), 84 + 50 * n);
    let f = |b: &[u8]| f64::from(f32::from_le_bytes(b.try_into().unwrap()));
    let v = |b: &[u8]| DVec3::new(f(&b[0..4]), f(&b[4..8]), f(&b[8..12]));
    d[84..].chunks(50).map(|t| (v(&t[0..12]), [v(&t[12..24]), v(&t[24..36]), v(&t[36..48])])).collect()
}

fn volume(t: &[(DVec3, Triangle)]) -> f64 {
    t.iter().map(|(_, [a, b, c])| a.dot(b.cross(*c)) / 6.0).sum()
}

fn single(mesh: PolyMesh) -> (Document, NodeId) {
    let mut doc = Document::new();
    let s = doc.insert_shape(Shape::new("S", mesh));
    let n = doc.insert_node(Node::new("My part", Payload::Mesh(s))).unwrap();
    (doc, n)
}

#[test]
fn stl_of_the_fixture_has_the_measured_volume() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.stl");
    let doc = load(&fixture("unique.i7mesh")).unwrap().document;
    let r = export_stl(&doc, &ExportScope::Scene, &path, &BINARY).unwrap();
    assert_eq!((r.objects, r.vertices, r.faces, r.warnings.len()), (3, 384, 768, 0));
    assert_eq!(r.bytes, std::fs::metadata(&path).unwrap().len());
    let t = read_stl(&path);
    assert!((volume(&t) - (2.0 * 9545.34909 + 9516.605359)).abs() < 0.01, "{}", volume(&t));
    for (n, [a, b, c]) in &t {
        assert!((b - a).cross(c - a).normalize().dot(*n) > 0.999);
    }
    let one = export_stl(&doc, &ExportScope::Nodes(vec![doc.roots()[1]]), &path, &BINARY).unwrap();
    assert_eq!(one.objects, 1);
    assert!((volume(&read_stl(&path)) - 9516.605359).abs() < 0.01);
}

#[test]
fn mirrored_and_nested_placements_stay_right_side_out() {
    let dir = tempfile::tempdir().unwrap();
    let (stl, obj) = (dir.path().join("a.stl"), dir.path().join("a.obj"));
    let mut doc = Document::new();
    let mirror = Transform { scale: DVec3::new(-2.0, 1.0, 1.0), rotation: DVec3::new(0.3, 0.0, 0.8), ..Transform::IDENTITY };
    let g = doc.insert_node(Node { transform: mirror, ..Node::new("G", Payload::Group) }).unwrap();
    let mut mesh = cube(0.01);
    (1..=mesh.edges().len() as u64).for_each(|e| mesh.set_hard(EdgeId(e), true).unwrap());
    let s = doc.insert_shape(Shape::new("S", mesh));
    let t = Transform::from_translation(DVec3::new(0.0, 0.03, 0.0));
    doc.insert_node(Node { parent: Some(g), transform: t, ..Node::new("A", Payload::Mesh(s)) }).unwrap();

    let r = export_stl(&doc, &ExportScope::Scene, &stl, &BINARY).unwrap();
    assert!(r.warnings[0].contains("hierarchy"), "{:?}", r.warnings);
    assert!((volume(&read_stl(&stl)) - 2000.0).abs() < 0.01);

    export_obj(&doc, &ExportScope::Scene, &obj, &MM).unwrap();
    let back = import_obj(&obj, &ObjImportOptions { unit: LengthUnit::Mm }).unwrap();
    let m = &back.objects[0].mesh;
    assert!((m.stats().signed_volume - 2e-6).abs() < 1e-12);
    // Written normals agree with the winding.
    let text = std::fs::read_to_string(&obj).unwrap();
    let list = |k: &str| -> Vec<DVec3> {
        let lines = text.lines().filter_map(|l| l.strip_prefix(k)?.strip_prefix(' '));
        lines.map(|l| DVec3::from_slice(&l.split(' ').map(|x| x.parse().unwrap()).collect::<Vec<f64>>())).collect()
    };
    let (v, n) = (list("v"), list("vn"));
    for f in text.lines().filter_map(|l| l.strip_prefix("f ")) {
        let c: Vec<Vec<usize>> = f.split(' ').map(|w| w.split('/').map(|i| i.parse::<usize>().unwrap() - 1).collect()).collect();
        let face = (v[c[1][0]] - v[c[0][0]]).cross(v[c[2][0]] - v[c[1][0]]).normalize();
        assert!(c.iter().all(|c| n[c[2]].dot(face) > 0.999));
    }
}

#[test]
fn the_up_axis_turns_the_part_and_keeps_it_right_side_out() {
    let dir = tempfile::tempdir().unwrap();
    let (stl, obj) = (dir.path().join("a.stl"), dir.path().join("a.obj"));
    let (mut doc, n) = single(cube(0.01));
    let t = &mut doc.edit(n).unwrap().transform;
    (t.translation, t.scale) = (DVec3::new(0.001, 0.02, 0.003), DVec3::new(1.0, 3.0, 1.0));
    let up = UpAxis::Z;
    export_stl(&doc, &ExportScope::Scene, &stl, &BINARY).unwrap();
    let as_is = read_stl(&stl);
    export_stl(&doc, &ExportScope::Scene, &stl, &StlOptions { up, ..BINARY }).unwrap();
    let turned = read_stl(&stl);
    assert!((volume(&turned) - volume(&as_is)).abs() < 1e-3, "no mirror image");
    for ((n, a), (m, b)) in as_is.iter().zip(&turned) {
        let turn = |p: DVec3| DVec3::new(p.x, -p.z, p.y);
        assert!((turn(*n) - *m).length() < 1e-6);
        assert!(a.iter().zip(b).all(|(p, q)| (turn(*p) - *q).length() < 1e-4));
    }
    export_obj(&doc, &ExportScope::Scene, &obj, &ObjOptions { up, ..MM }).unwrap();
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(text.lines().nth(1).unwrap().ends_with("Z up"), "the file says so");
    let m = &import_obj(&obj, &ObjImportOptions { unit: LengthUnit::Mm }).unwrap().objects[0].mesh;
    let size = m.bounds().max - m.bounds().min;
    assert!((size - DVec3::new(0.01, 0.01, 0.03)).length() < 1e-9, "{size}");
}

#[test]
fn what_is_written_follows_the_scope() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.stl");
    let r = rich();
    // The group is hidden, so of the scene only the instance is shown.
    let shown = export_stl(&r.doc, &ExportScope::Scene, &path, &BINARY).unwrap();
    assert_eq!(shown.objects, 1);
    assert!(shown.warnings.iter().any(|w| w.contains("not a closed solid")), "{:?}", shown.warnings);
    // Named explicitly it is written, with everything below.
    assert_eq!(export_stl(&r.doc, &ExportScope::Nodes(vec![r.group, r.mesh]), &path, &BINARY).unwrap().objects, 2);
    let mut doc = r.doc.clone();
    doc.edit(r.mesh).unwrap().visible = false;
    let before = std::fs::read(&path).unwrap();
    let e = export_stl(&doc, &ExportScope::Nodes(vec![r.group]), &path, &BINARY).unwrap_err();
    assert!(matches!(e, StoreError::NothingToExport(_)));
    assert!(export_obj(&doc, &ExportScope::Nodes(vec![r.datum]), &path, &MM).is_err());
    assert!(export_obj(&doc, &ExportScope::Nodes(vec![NodeId::new()]), &path, &MM).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before, "a refused export writes nothing");
}

#[test]
fn stl_units_text_and_precision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.stl");
    let (mut doc, n) = single(cube(0.0254));
    let inch = StlOptions { unit: LengthUnit::In, up: UpAxis::Y, ascii: false };
    export_stl(&doc, &ExportScope::Scene, &path, &inch).unwrap();
    assert!((volume(&read_stl(&path)) - 1.0).abs() < 1e-6);

    export_stl(&doc, &ExportScope::Scene, &path, &StlOptions { unit: LengthUnit::Mm, up: UpAxis::Y, ascii: true }).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("solid ") && text.trim_end().lines().last().unwrap().starts_with("endsolid"));
    let p: Vec<DVec3> = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("vertex "))
        .map(|l| DVec3::from_slice(&l.split(' ').map(|x| x.parse().unwrap()).collect::<Vec<f64>>()))
        .collect();
    let v: f64 = p.chunks(3).map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
    assert!((v - 25.4f64.powi(3)).abs() < 0.01);

    doc.edit(n).unwrap().transform.translation.x = 500.0;
    let r = export_stl(&doc, &ExportScope::Scene, &path, &BINARY).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("far from the origin")), "{:?}", r.warnings);
    doc.edit(n).unwrap().transform.translation.x = 1e300;
    assert!(matches!(export_stl(&doc, &ExportScope::Scene, &path, &BINARY), Err(StoreError::CannotExport(_))));

    let mut inside_out = cube(0.01);
    (1..=inside_out.faces().len() as u64).for_each(|f| inside_out.flip_face(FaceId(f)).unwrap());
    let r = export_stl(&single(inside_out).0, &ExportScope::Scene, &path, &BINARY).unwrap();
    assert!(r.warnings[0].contains("inside out"));
}

#[test]
fn obj_round_trip_keeps_polygons_uvs_materials_and_hard_edges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.obj");
    let mut r = rich();
    r.doc.edit(r.group).unwrap().visible = true;
    r.doc.edit(r.group).unwrap().transform = Transform::IDENTITY;
    let shape = r.doc.node(r.mesh).unwrap().shape().unwrap();
    let mut mesh = (**r.doc.mesh_of(r.mesh).unwrap()).clone();
    let edges: Vec<EdgeId> = mesh.edges().iter().map(|e| e.id).collect();
    edges.into_iter().for_each(|e| mesh.set_hard(e, true).unwrap());
    r.doc.set_mesh(shape, mesh, None).unwrap();
    let want = export_obj(&r.doc, &ExportScope::Scene, &path, &MM).unwrap();
    assert_eq!(want.objects, 3);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\no Part\n") && text.contains("\no Part_2\n") && text.contains("\nv 10 10 "), "{text}");

    let back = import_obj(&path, &ObjImportOptions { unit: LengthUnit::Mm }).unwrap();
    assert_eq!(back.objects.len(), 3);
    assert_eq!(back.materials.len(), 2);
    let mut doc = Document::new();
    let ids = back.insert_into(&mut doc).unwrap();
    assert_eq!(ids.len(), 3);
    let names: Vec<&str> = doc.materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Default", "Rød_\u{1F534}_\"q\"_"]);
    let (a, b) = (r.doc.mesh_of(r.instance).unwrap(), doc.mesh_of(ids[0]).unwrap());
    assert_eq!(a.faces().len(), b.faces().len());
    let place = |m: &PolyMesh| m.vertices().iter().map(|v| v.position).collect::<Vec<_>>();
    assert_eq!(place(a), place(b));
    let uvs =
        |m: &PolyMesh| m.faces().iter().map(|f| f.outer().iter().map(|c| c.uv.is_some()).collect()).collect::<Vec<Vec<_>>>();
    assert_eq!(uvs(a), uvs(b));
    let hard = |m: &PolyMesh| -> Vec<_> { m.edges().iter().filter(|e| e.hard).map(|e| e.v.map(|v| m.position(v))).collect() };
    let plain = |m: &PolyMesh| m.faces().iter().map(|f| f.material != 0).collect::<Vec<_>>();
    assert_eq!(plain(a), plain(b));
    // Hardness is told by normals, so it is lost only between faces that lie in one plane.
    let folded = |m: &PolyMesh, e: &mesh_topology::Edge| {
        let adjacency = m.adjacency();
        let n: Vec<DVec3> = adjacency.edge_uses(e.id).iter().map(|u| m.face_normal(m.face(u.face).unwrap())).collect();
        n.len() == 2 && n[0].dot(n[1]) < 0.999
    };
    let expected: Vec<_> = a.edges().iter().filter(|e| e.hard && folded(a, e)).map(|e| e.v.map(|v| a.position(v))).collect();
    assert!(expected.iter().all(|e| hard(b).contains(e)));
    assert!(hard(b).iter().all(|e| hard(a).contains(e)));
}

fn import(text: &str) -> Result<ObjImport, StoreError> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("thing.obj");
    std::fs::write(&path, text).unwrap();
    import_obj(&path, &ObjImportOptions { unit: LengthUnit::M })
}

const QUAD: &str = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n";

#[test]
fn obj_dialects() {
    // Windows line ends, comments, continued lines, relative indices, extra numbers, old encodings.
    let mut text = b"# caf\xe9\r\nv 0 0 0 1.0\r\nv 1 0 0 0.5 0.5 0.5\r\nv 1 1 0\r\nv 0 1 0 # last\r\nvt 0.5\r\ng\r\nf -4/1 -3/1 \\\r\n -2/-1 -1/1\r\n".to_vec();
    text.extend(b"vp 1 2\nvp 3 4\ns 1\nmtllib x.mtl\nf 1 1 2\nf 1 2 3 1\nv 9 9 9\n");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("thing.obj");
    std::fs::write(&path, text).unwrap();
    let r = import_obj(&path, &ObjImportOptions { unit: LengthUnit::Mm }).unwrap();
    assert_eq!(r.objects.len(), 1);
    assert_eq!(r.objects[0].name, "thing");
    let m = &r.objects[0].mesh;
    assert_eq!((m.faces().len(), m.vertices().len()), (2, 4));
    assert_eq!(m.faces()[0].outer().len(), 4);
    assert_eq!(m.position(mesh_core::VertexId(2)), Some(DVec3::new(0.001, 0.0, 0.0)));
    let all = r.warnings.join("\n");
    assert!(all.contains("1 faces with repeated") && all.contains("1 vertices without") && all.contains("'vp'"), "{all}");
}

#[test]
fn groups_divide_objects_only_where_nothing_is_shared() {
    let more = "v 5 0 0\nv 6 0 0\nv 6 1 0\n";
    let r = import(&format!("{QUAD}{more}g a\nf 1 2 3\ng b\nf 1 3 4\ng c\nf 5 6 7\n")).unwrap();
    let names: Vec<_> = r.objects.iter().map(|o| (o.name.as_str(), o.mesh.faces().len())).collect();
    assert_eq!(names, [("a", 2), ("c", 1)]);
    let r = import(&format!("{QUAD}{more}o x\ng a\nf 1 2 3\ng b\nf 5 6 7\no y\nf 1 3 4\n")).unwrap();
    let names: Vec<_> = r.objects.iter().map(|o| (o.name.as_str(), o.mesh.faces().len())).collect();
    assert_eq!(names, [("x", 2), ("y", 1)]);
}

#[test]
fn bad_obj_files_are_refused_with_the_line() {
    let cases = [
        ("f 1 2 9\n", "line 5: there is no vertex 9"),
        ("f 1 2 0\n", "there is no vertex 0"),
        ("f 1 2 -5\n", "there is no vertex -5"),
        ("f 1 2 -9223372036854775808\n", "there is no vertex"),
        ("f 1 2 99999999999999999999\n", "not a corner"),
        ("f 1/1 2/1 3/1\n", "no texture coordinate 1"),
        ("vt 0 0\nvn 0 0 1\nf 1/1/1/1 2 3\n", "line 7: '1/1/1/1' is not a corner"),
        ("f 1 2 x\n", "'x' is not a corner"),
        ("f // 2 3\n", "not a corner"),
        ("v 1 2\n", "line 5: 3 numbers"),
        ("v nan 0 0\n", "not a finite number"),
        ("v 1e999 0 0\n", "not a finite number"),
        ("", "no faces"),
        ("f 1 2\n", "no faces"),
    ];
    for (text, want) in cases {
        let e = import(&format!("{QUAD}{text}")).unwrap_err().to_string();
        assert!(e.contains(want), "expected '{want}' in: {e}");
    }
    assert!(import_obj(Path::new("/nonexistent.obj"), &ObjImportOptions { unit: LengthUnit::Mm }).is_err());
    assert!(import("\0\u{1}\u{2}garbage \\\n\\\n\\").is_err());
    let ring: String = (1..=5000).map(|i| format!(" {i}")).collect();
    let points: String = (1..=5000).map(|i| format!("v {i} 0 0\n")).collect();
    let r = import(&format!("{points}f{ring}\nf 1 2 3\n")).unwrap();
    assert!(r.warnings[0].contains("more than 4096"));
}

#[test]
fn imported_names_fit_the_rules_for_names() {
    let r = import(&format!("{QUAD}o a/b\u{7}c\nf 1 2 3\no /\nf 1 3 4\n")).unwrap();
    let mut doc = Document::new();
    let made = r.insert_into(&mut doc).unwrap();
    let names: Vec<_> = made.iter().map(|n| doc.node(*n).unwrap().name.clone()).collect();
    assert_eq!(names.len(), 2);
    assert!(names.iter().all(|n| !n.is_empty() && !n.contains('/') && !n.chars().any(char::is_control)), "{names:?}");
    // A path leads to each of them.
    assert_ne!(names[0], names[1]);
}

#[test]
fn a_file_without_faces_says_what_is_missing() {
    let e = import("v 0 0 0\nv 1 0 0\n").unwrap_err();
    assert_eq!(e.to_string(), "nothing to import: the file has no faces");
}

#[test]
fn imported_objects_get_free_names_and_material_slots() {
    let r = import(&format!("{QUAD}o Box\nusemtl steel\nf 1 2 3\nusemtl\nf 1 3 4\n")).unwrap();
    let mut doc = Document::new();
    let a = r.clone().insert_into(&mut doc).unwrap()[0];
    let b = r.insert_into(&mut doc).unwrap()[0];
    assert_eq!(doc.node(a).unwrap().name, "Box");
    assert_ne!(doc.node(b).unwrap().name, "Box");
    let slots: Vec<u32> = doc.mesh_of(b).unwrap().faces().iter().map(|f| f.material).collect();
    assert_eq!(slots, [1, 0]);
    assert_eq!(doc.materials.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Default", "steel"]);
}
