use super::{
    ANY_COMPONENT, DocCommand, EDGES, FACES, VERTICES, VERTS_EDGES, doc, edges_of, edit, faces_of, on_components, verts_of,
};
use crate::{CommandError, Needs, ParamSpec};
use mesh_ops::{self as ops, Op, support};

const KEEP_TOGETHER: ParamSpec =
    ParamSpec::bool("keep_together", "Keep faces together", true).help("Treat connected faces as one region");
const TARGETS: &[&str] = &["center", "first", "last"];

pub(crate) const COMMANDS: &[DocCommand] = &[
    edit(
        doc("edit_mesh.extrude", "Extrude", "Pull the selected faces out with side walls")
            .needs(Needs::Components(FACES, 1))
            .params(&[
                ParamSpec::length("distance", "Thickness", 0.005),
                ParamSpec::length("offset", "Offset", 0.0),
                ParamSpec::integer("divisions", "Divisions", 1).range(1.0, 100.0),
                KEEP_TOGETHER,
            ])
            .repeatable()
            .support(|| support(Op::ExtrudeFaces)),
        |s, p| {
            let x = ops::ExtrudeFaces {
                distance: p.num("distance"),
                offset: p.num("offset"),
                divisions: p.count("divisions"),
                keep_together: p.flag("keep_together"),
                direction: None,
            };
            on_components(s, "Extrude", |m, set| ops::extrude_faces(m, &faces_of(set), &x))
        },
    ),
    edit(
        doc("edit_mesh.extrude_edges", "Extrude Edges", "Pull new faces out of the selected edges")
            .needs(Needs::Components(EDGES, 1))
            .params(&[
                ParamSpec::point("translate", "Translate", [0.0, 0.005, 0.0]).help("In the object's own axes"),
                ParamSpec::integer("divisions", "Divisions", 1).range(1.0, 100.0),
            ])
            .repeatable()
            .support(|| support(Op::ExtrudeEdges)),
        |s, p| {
            let (t, d) = (p.vec3("translate"), p.count("divisions"));
            on_components(s, "Extrude edges", |m, set| ops::extrude_edges(m, &edges_of(set), t, d))
        },
    ),
    edit(
        doc("edit_mesh.inset", "Inset", "Shrink the selected faces inside a border of new ones")
            .needs(Needs::Components(FACES, 1))
            .params(&[ParamSpec::length("amount", "Amount", 0.002).min(0.0), KEEP_TOGETHER])
            .repeatable()
            .support(|| support(Op::InsetFaces)),
        |s, p| {
            let x = ops::InsetFaces { amount: p.num("amount"), keep_together: p.flag("keep_together") };
            on_components(s, "Inset", |m, set| ops::inset_faces(m, &faces_of(set), &x))
        },
    ),
    edit(
        doc("edit_mesh.bevel", "Bevel", "Replace the selected edges or vertices by chamfer faces")
            .needs(Needs::Components(VERTS_EDGES, 1))
            .params(&[
                ParamSpec::length("width", "Width", 0.001).min(1e-9),
                ParamSpec::integer("segments", "Segments", 1).range(1.0, 50.0).help("Edges only"),
            ])
            .repeatable()
            .support(|| support(Op::BevelEdges).and(support(Op::BevelVertices))),
        |s, p| {
            let (width, segments) = (p.num("width"), p.count("segments"));
            on_components(s, "Bevel", |m, set| match verts_of(set) {
                v if v.is_empty() => ops::bevel_edges(m, &edges_of(set), &ops::BevelEdges { width, segments }),
                v => ops::bevel_vertices(m, &v, width),
            })
        },
    ),
    edit(
        doc("edit_mesh.bridge", "Bridge", "Join two open borders with new faces")
            .needs(Needs::Components(EDGES, 2))
            .params(&[
                ParamSpec::integer("divisions", "Divisions", 1).range(1.0, 100.0),
                ParamSpec::integer("twist", "Twist", 0).range(-1000.0, 1000.0).help("Shift which vertices are joined"),
            ])
            .repeatable()
            .support(|| support(Op::BridgeEdges)),
        |s, p| {
            let x = ops::BridgeEdges { divisions: p.count("divisions"), twist: p.int("twist") as i32 };
            on_components(s, "Bridge", |m, set| ops::bridge_edges(m, &edges_of(set), &x))
        },
    ),
    edit(
        doc("edit_mesh.fill_hole", "Fill Hole", "Close the borders of the selected open edges")
            .needs(Needs::Components(EDGES, 1))
            .repeatable()
            .support(|| support(Op::FillHoles)),
        |s, _| on_components(s, "Fill hole", |m, set| ops::fill_holes(m, &edges_of(set))),
    ),
    edit(
        doc("edit_mesh.split_edge", "Split Edge", "Add vertices on the selected edges")
            .needs(Needs::Components(EDGES, 1))
            .params(&[
                ParamSpec::number("ratio", "Position", 0.5).range(0.0, 1.0).help("Used for a single vertex"),
                ParamSpec::integer("count", "Vertices", 1).range(1.0, 100.0),
            ])
            .repeatable()
            .support(|| support(Op::SplitEdges)),
        |s, p| {
            let x = ops::SplitEdges { ratio: p.num("ratio"), count: p.count("count") };
            on_components(s, "Split edge", |m, set| ops::split_edges(m, &edges_of(set), &x))
        },
    ),
    edit(
        doc("edit_mesh.insert_loop", "Insert Edge Loop", "Cut a new loop across the ring of the selected edge")
            .needs(Needs::Components(EDGES, 1))
            .params(&[
                ParamSpec::number("ratio", "Position", 0.5).range(0.0, 1.0).help("Used for a single loop"),
                ParamSpec::integer("count", "Loops", 1).range(1.0, 100.0),
            ])
            .repeatable()
            .support(|| support(Op::InsertEdgeLoop)),
        |s, p| {
            let x = ops::InsertEdgeLoop { ratio: p.num("ratio"), count: p.count("count") };
            on_components(s, "Insert edge loop", |m, set| {
                let edges = edges_of(set);
                let seed = *edges.first().ok_or(ops::OpError::EmptyInput("select an edge"))?;
                // A whole ring, or a part of one, is as good as one of its edges.
                if edges.len() > 1 {
                    let ring = mesh_topology::edge_ring(m, seed)?;
                    if let Some(other) = edges.iter().find(|e| !ring.contains(e)) {
                        return Err(ops::OpError::Unsupported {
                            message: "The selected edges are not on one ring; select one edge of it".into(),
                            at: vec![(*other).into()],
                        });
                    }
                }
                ops::insert_edge_loop(m, seed, &x)
            })
        },
    ),
    edit(
        doc("edit_mesh.connect", "Connect", "Join the selected vertices, or the middles of the selected edges")
            .needs(Needs::Components(VERTS_EDGES, 2))
            .params(&[ParamSpec::integer("segments", "Segments", 1).range(1.0, 100.0)])
            .repeatable()
            .support(|| support(Op::Connect)),
        |s, p| on_components(s, "Connect", |m, set| ops::connect(m, set, p.count("segments"))),
    ),
    edit(
        doc("edit_mesh.poke", "Poke", "Split each selected face around a new centre vertex")
            .needs(Needs::Components(FACES, 1))
            .params(&[ParamSpec::length("height", "Height", 0.0)])
            .repeatable()
            .support(|| support(Op::PokeFaces)),
        |s, p| on_components(s, "Poke", |m, set| ops::poke_faces(m, &faces_of(set), p.num("height"))),
    ),
    edit(
        doc("edit_mesh.detach", "Detach", "Cut the selected faces loose inside the same mesh")
            .needs(Needs::Components(FACES, 1))
            .params(&[KEEP_TOGETHER])
            .support(|| support(Op::DetachFaces)),
        |s, p| on_components(s, "Detach", |m, set| ops::detach_faces(m, &faces_of(set), p.flag("keep_together"))),
    ),
    edit(
        doc("edit_mesh.merge", "Merge Vertices", "Weld the selected vertices that are closer than a distance")
            .needs(Needs::Components(ANY_COMPONENT, 1))
            .params(&[ParamSpec::length("distance", "Distance", 1e-5).min(0.0)])
            .repeatable()
            .support(|| support(Op::MergeVertices)),
        |s, p| {
            on_components(s, "Merge vertices", |m, set| {
                ops::merge_vertices(m, &mesh_topology::vertices_of(m, set.iter().copied()), p.num("distance"))
            })
        },
    ),
    edit(
        doc("edit_mesh.merge_to", "Merge Together", "Weld all selected vertices into one")
            .needs(Needs::Components(VERTICES, 2))
            .params(&[ParamSpec::choice("at", "At", TARGETS, "center")])
            .repeatable()
            .support(|| support(Op::MergeTo)),
        |s, p| {
            let to = match p.text("at") {
                "first" => ops::MergeTarget::First,
                "last" => ops::MergeTarget::Last,
                _ => ops::MergeTarget::Center,
            };
            on_components(s, "Merge together", |m, set| ops::merge_to(m, &verts_of(set), to))
        },
    ),
    edit(
        doc("edit_mesh.collapse", "Collapse", "Shrink the selected edges to points")
            .needs(Needs::Components(EDGES, 1))
            .repeatable()
            .support(|| support(Op::CollapseEdges)),
        |s, _| on_components(s, "Collapse", |m, set| ops::collapse_edges(m, &edges_of(set))),
    ),
    edit(
        doc("edit_mesh.dissolve", "Dissolve", "Remove the selected edges or vertices and join the faces around them")
            .needs(Needs::Components(VERTS_EDGES, 1))
            .params(&[ParamSpec::bool("clean", "Remove leftover vertices", true)])
            .repeatable()
            .support(|| support(Op::Dissolve)),
        |s, p| on_components(s, "Dissolve", |m, set| ops::dissolve(m, set, p.flag("clean"))),
    ),
    edit(
        doc("edit_mesh.slide_edge", "Slide Edge", "Move the selected loop along the edges beside it")
            .needs(Needs::Components(EDGES, 1))
            .params(&[ParamSpec::number("factor", "Position", 0.0).range(-1.0, 1.0)])
            .support(|| support(Op::SlideEdges)),
        |s, p| on_components(s, "Slide edge", |m, set| ops::slide_edges(m, &edges_of(set), p.num("factor"))),
    ),
    edit(
        doc("edit_mesh.cut", "Cut", "Cut across faces along a list of points")
            .needs(Needs::Meshes(1))
            .params(&[ParamSpec::json("path", "Path")
                .help("Stops: {\"vertex\": id}, {\"edge\": {\"edge\": id, \"t\": 0.5}}, {\"face\": {\"face\": id, \"position\": [x, y, z]}}")
                .required()
                .per_call()])
            .support(|| support(Op::CutPath)),
        |s, p| {
            let path: Vec<ops::CutPoint> = serde_json::from_value(p.get("path").cloned().unwrap_or_default())
                .map_err(|e| CommandError::BadParameter { name: "path".into(), problem: e.to_string() })?;
            super::on_meshes(s, "Cut", |m, _| ops::cut_path(m, &path))
        },
    ),
    edit(
        doc("edit_mesh.harden", "Harden Edges", "Break the smooth shading at the selected edges")
            .needs(Needs::Components(EDGES, 1))
            .support(|| support(Op::EdgeHardness)),
        |s, _| on_components(s, "Harden edges", |m, set| ops::set_edge_hardness(m, &edges_of(set), true)),
    ),
    edit(
        doc("edit_mesh.soften", "Soften Edges", "Shade smoothly across the selected edges")
            .needs(Needs::Components(EDGES, 1))
            .support(|| support(Op::EdgeHardness)),
        |s, _| on_components(s, "Soften edges", |m, set| ops::set_edge_hardness(m, &edges_of(set), false)),
    ),
];
