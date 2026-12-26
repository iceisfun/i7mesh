#![allow(dead_code, reason = "each test program uses a part of this")]

use mesh_core::{Axis, DVec3, EdgeId, FaceId, LengthUnit, NodeId, Transform};
use mesh_ops::{Primitive, PrimitiveSource};
use mesh_scene::{Document, Material, Node, Payload, SelectionItem, Shape};
use mesh_store::object_digest;
use mesh_topology::PolyMesh;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(name)
}

pub fn open(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

/// digest, kind, data; in digest order.
pub fn objects(path: &Path) -> Vec<(String, String, Vec<u8>)> {
    let db = open(path);
    let mut q = db.prepare("SELECT digest, kind, data FROM objects ORDER BY digest").unwrap();
    q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
}

pub fn root(path: &Path) -> String {
    open(path).query_row("SELECT root FROM header", [], |r| r.get(0)).unwrap()
}

/// The one JSON record of a kind.
pub fn json_of(path: &Path, kind: &str) -> Value {
    let all: Vec<_> = objects(path).into_iter().filter(|o| o.1 == kind).collect();
    assert_eq!(all.len(), 1, "{kind}");
    serde_json::from_slice(&all[0].2).unwrap()
}

pub fn box_source(size: f64) -> PrimitiveSource {
    let primitive = Primitive::Box { width: size, height: size, depth: size, sub_width: 2, sub_height: 1, sub_depth: 1 };
    PrimitiveSource { primitive, axis: Axis::Z }
}

pub fn cube(size: f64) -> PolyMesh {
    box_source(size).build().unwrap()
}

/// A container with full control over its content, the way a hostile or foreign writer has it.
/// References between records are written as `@alias` and replaced by digests.
pub struct Forge {
    pub records: Vec<(&'static str, &'static str, Vec<u8>)>,
    pub document_id: String,
}

pub const DOC: &str = "da00f22a-1108-5534-b34d-6441b5d14857";
pub const NODE: &str = "fae9b7b3-c998-5f09-b037-941a83576e29";

impl Forge {
    /// Records from the leaves up to `project`.
    pub fn new() -> Self {
        let surface = mesh_store::encode_polygon(&cube(0.02)).unwrap();
        let part = br#"{"label":"P","refs":{"surface":"@surface"},"shape_id":"489dfc85-fac2-59c6-8635-ed4b2486c464"}"#;
        let scene = format!(
            r#"{{"nodes":[{{"id":"{NODE}","label":"N","matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1],"parent":null,"part":"p","pin":null}}],"refs":{{"p":"@part"}},"scene_id":"2c705cbe-5375-5b7e-bf03-7d11d669398a"}}"#
        );
        let project = format!(
            r#"{{"active":"main","axis":"RH_Y_UP","display":"mm","document_id":"{DOC}","length":"m","refs":{{"main":"@scene"}},"requires":["polygon.v1"]}}"#
        );
        Forge {
            records: vec![
                ("surface", "polygon.v1", surface),
                ("part", "part.v1", part.to_vec()),
                ("scene", "scene.v1", scene.into_bytes()),
                ("project", "project.v1", project.into_bytes()),
            ],
            document_id: DOC.into(),
        }
    }

    pub fn data(&mut self, alias: &str) -> &mut Vec<u8> {
        &mut self.records.iter_mut().find(|r| r.0 == alias).unwrap().2
    }

    /// Replaces text in a JSON record.
    #[track_caller]
    pub fn edit(mut self, alias: &str, from: &str, to: &str) -> Self {
        let text = String::from_utf8(self.data(alias).clone()).unwrap();
        assert!(text.contains(from), "{from} is not in {text}");
        *self.data(alias) = text.replacen(from, to, 1).into_bytes();
        self
    }

    pub fn write(&self, path: &Path) {
        let _ = std::fs::remove_file(path);
        let db = Connection::open(path).unwrap();
        db.execute_batch(&std::fs::read_to_string(fixture("schema.sql")).unwrap()).unwrap();
        let mut digests: Vec<(&str, String)> = Vec::new();
        for (alias, kind, data) in &self.records {
            let mut data = data.clone();
            if data.first() == Some(&b'{') {
                let mut text = String::from_utf8(data).unwrap();
                for (a, d) in &digests {
                    text = text.replace(&format!("\"@{a}\""), &format!("\"{d}\""));
                }
                data = text.into_bytes();
            }
            let digest = object_digest(kind, &data);
            db.execute(
                "INSERT INTO objects VALUES (?1, ?2, 'raw', ?3, ?4)",
                rusqlite::params![digest, kind, data.len() as i64, data],
            )
            .unwrap();
            digests.push((alias, digest));
        }
        let root = &digests.last().unwrap().1;
        db.execute("INSERT INTO header VALUES (1, ?1, ?2)", [&self.document_id, root]).unwrap();
    }
}

pub struct Rich {
    pub doc: Document,
    pub group: NodeId,
    pub mesh: NodeId,
    pub instance: NodeId,
    pub datum: NodeId,
}

/// Uses everything a document can hold.
pub fn rich() -> Rich {
    let mut doc = Document::new();
    doc.display_unit = LengthUnit::In;
    doc.materials = Arc::new(vec![
        Material { slot: 0, name: "Default".into(), color: [0.62, 0.64, 0.67] },
        Material { slot: 7, name: "Rød \u{1F534} \"q\"\\".into(), color: [0.9, 0.1, 1.0 / 3.0] },
    ]);
    let group = Node {
        transform: Transform {
            translation: DVec3::new(0.1 + 0.2, -1e-17, 1.0 / 3.0),
            // More than a full turn and a pivot: neither is in the matrix.
            rotation: DVec3::new(7.5, -0.7, 1.9),
            scale: DVec3::new(-1.0, 2.0, 0.3),
            shear: DVec3::new(0.2, 0.0, -0.4),
            pivot: DVec3::new(0.5, 0.25, -1.0),
        },
        visible: false,
        ..Node::new("Grüppe", Payload::Group)
    };
    let group = doc.insert_node(group).unwrap();

    let mut mesh = cube(0.02);
    mesh.set_hard(EdgeId(3), true).unwrap();
    mesh.set_material(FaceId(2), 7).unwrap();
    let c = mesh.faces()[1].outer()[0].id;
    mesh.set_uv(FaceId(2), c, None).unwrap();
    // Leaves gaps and high-water marks above the ids in use.
    mesh.remove_face(FaceId(10)).unwrap();
    mesh.remove_face(FaceId(4)).unwrap();
    mesh.remove_unused(|_| true);
    let shape = doc.insert_shape(Shape::new("Edited", mesh));
    let plain = Shape { source: Some(box_source(0.05)), ..Shape::new("Box", cube(0.05)) };
    let plain = doc.insert_shape(plain);

    let child = |name: &str, payload| Node { parent: Some(group), ..Node::new(name, payload) };
    let datum = doc.insert_node(child("Frame", Payload::Datum)).unwrap();
    let mesh = doc.insert_node(Node { locked: true, ..child("Part", Payload::Mesh(shape)) }).unwrap();
    let instance = doc.insert_node(Node::new("Part", Payload::Mesh(shape))).unwrap();
    doc.insert_node(Node { parent: Some(mesh), ..Node::new("Below", Payload::Mesh(plain)) }).unwrap();
    // Order that neither ids nor names would give.
    doc.reparent(mesh, Some(group), Some(0), false).unwrap();
    doc.reparent(instance, None, Some(0), false).unwrap();
    let sets = [("rim".to_owned(), vec![SelectionItem::component(mesh, EdgeId(3).into()), SelectionItem::object(datum)])];
    doc.sets = Arc::new(sets.into_iter().collect());
    Rich { doc, group, mesh, instance, datum }
}

#[track_caller]
pub fn assert_same(a: &Document, b: &Document) {
    assert_eq!((a.id, a.scene_id, a.display_unit), (b.id, b.scene_id, b.display_unit));
    assert_eq!(a.materials, b.materials);
    assert_eq!(a.sets, b.sets);
    assert_eq!(a.roots(), b.roots());
    assert_eq!(a.nodes().collect::<Vec<_>>(), b.nodes().collect::<Vec<_>>());
    let shapes = |d: &Document| d.shapes().cloned().collect::<Vec<_>>();
    let (a, b) = (shapes(a), shapes(b));
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(&b) {
        assert_eq!((a.id, &a.label, a.source), (b.id, &b.label, b.source));
        assert!(a.mesh == b.mesh, "mesh of {}", a.label);
    }
}
