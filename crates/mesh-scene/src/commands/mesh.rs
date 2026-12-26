use super::{AXES, DocCommand, doc, edit, faces_of, on_faces_or_meshes, on_meshes};
use crate::{CommandOutcome, Needs, ParamSpec};
use mesh_core::Axis;
use mesh_ops::{self as ops, Op, support};
use serde_json::json;

pub(crate) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("mesh.mirror", "Mirror", "Add a mirrored copy to the mesh")
            .needs(Needs::Meshes(1))
            .params(&[
                ParamSpec::choice("axis", "Axis", AXES, "x"),
                ParamSpec::length("offset", "Plane position", 0.0),
                ParamSpec::bool("weld", "Weld the seam", true),
                ParamSpec::length("weld_distance", "Weld distance", 1e-5).min(0.0),
            ])
            .repeatable()
            .support(|| support(Op::Mirror)),
        |s, p| {
            let axis = Axis::ALL[AXES.iter().position(|a| *a == p.text("axis")).unwrap_or(0)];
            let weld = p.flag("weld").then(|| p.num("weld_distance"));
            let m = ops::Mirror { axis, offset: p.num("offset"), weld };
            on_meshes(s, "Mirror", |mesh, _| ops::mirror(mesh, &m))
        },
    ),
    edit(
        doc("mesh.smooth", "Smooth", "Subdivide and round the mesh")
            .needs(Needs::Meshes(1))
            .params(&[ParamSpec::integer("levels", "Levels", 1).range(1.0, 4.0)])
            .repeatable()
            .support(|| support(Op::Subdivide)),
        |s, p| on_meshes(s, "Smooth", |mesh, _| ops::subdivide(mesh, p.count("levels"))),
    ),
    edit(
        doc("mesh.triangulate", "Triangulate", "Split the faces into triangles")
            .needs(Needs::Meshes(1))
            .support(|| support(Op::TriangulateFaces)),
        |s, _| on_faces_or_meshes(s, "Triangulate", |mesh, set| ops::triangulate_faces(mesh, &faces_of(set))),
    ),
    edit(
        doc("mesh.quadrangulate", "Quadrangulate", "Join triangle pairs into quads")
            .needs(Needs::Meshes(1))
            .params(&[ParamSpec::angle("max_angle", "Largest angle", 30.0).range(0.0, 180.0)])
            .support(|| support(Op::QuadrangulateFaces)),
        |s, p| {
            let a = p.radians("max_angle");
            on_faces_or_meshes(s, "Quadrangulate", |mesh, set| ops::quadrangulate_faces(mesh, &faces_of(set), a))
        },
    ),
    edit(
        doc("mesh.reverse", "Reverse Normals", "Turn the faces inside out")
            .needs(Needs::Meshes(1))
            .support(|| support(Op::ReverseFaces)),
        |s, _| on_faces_or_meshes(s, "Reverse normals", |mesh, set| ops::reverse_faces(mesh, &faces_of(set))),
    ),
    edit(
        doc("mesh.fill_holes", "Fill Holes", "Close every open border with one face")
            .needs(Needs::Meshes(1))
            .support(|| support(Op::FillHoles)),
        |s, _| on_meshes(s, "Fill holes", |mesh, _| ops::fill_holes(mesh, &[])),
    ),
    edit(
        doc("mesh.cleanup", "Clean Up", "Remove loose and zero-size parts; open borders stay")
            .needs(Needs::Meshes(1))
            .params(&[ParamSpec::length("distance", "Zero-length limit", 1e-7).min(0.0)])
            .support(|| support(Op::Cleanup)),
        |s, p| on_meshes(s, "Clean up", |mesh, _| ops::cleanup(mesh, p.num("distance"))),
    ),
    super::pick(
        doc("mesh.validate", "Check Mesh", "List open borders, bad winding and other findings").needs(Needs::Meshes(1)),
        |s, _| {
            let mut reports = Vec::new();
            let mut total = 0;
            for n in s.selection.objects() {
                if let (Some(mesh), Some(node)) = (s.doc.mesh_of(*n), s.doc.node(*n)) {
                    let issues = mesh.validate();
                    total += issues.len();
                    reports.push(json!({"node": n, "name": node.name, "stats": mesh.stats(), "issues": issues}));
                }
            }
            let message = if total == 0 { "No findings".to_owned() } else { format!("{total} finding(s)") };
            Ok(CommandOutcome { data: json!(reports), ..CommandOutcome::message(message) })
        },
    ),
];
