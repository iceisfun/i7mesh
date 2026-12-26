//! Prints how long the common operations take on a dense mesh; run it by hand:
//! `cargo test -p mesh-ops --release --test speed -- --ignored --nocapture`.
use mesh_core::FaceId;
use mesh_ops::*;
use std::time::Instant;

#[test]
#[ignore = "a measurement, not a check"]
fn dense_mesh() {
    let time = |what: &str, f: &mut dyn FnMut() -> usize| {
        let start = Instant::now();
        let n = f();
        println!("{what:<28} {:>8.1} ms, {n} faces", start.elapsed().as_secs_f64() * 1e3);
    };
    let sphere = Primitive::Sphere { radius: 1.0, segments: 400, rings: 250 };
    time("sphere", &mut || sphere.build().unwrap().faces().len());
    time("icosphere 7", &mut || Primitive::Icosphere { radius: 1.0, subdivisions: 7 }.build().unwrap().faces().len());
    let m = sphere.build().unwrap();
    time("adjacency", &mut || m.adjacency().vertex_faces(m.vertices()[0].id).len());
    let (one, half): (Vec<FaceId>, Vec<FaceId>) =
        (vec![m.faces()[50_000].id], m.faces().iter().filter(|f| m.face_center(f).y > 0.0).map(|f| f.id).collect());
    let x = ExtrudeFaces { distance: 0.01, offset: 0.0, divisions: 1, keep_together: true, direction: None };
    time("extrude one face", &mut || extrude_faces(&m, &one, &x).unwrap().mesh.faces().len());
    time("extrude half", &mut || extrude_faces(&m, &half, &x).unwrap().mesh.faces().len());
    let e = m.edges()[100_000].id;
    let b = BevelEdges { width: 1e-4, segments: 1 };
    time("bevel one edge", &mut || bevel_edges(&m, &[e], &b).unwrap().mesh.faces().len());
    let l = InsertEdgeLoop { ratio: 0.5, count: 1 };
    time("insert loop", &mut || insert_edge_loop(&m, e, &l).unwrap().mesh.faces().len());
    time("merge", &mut || merge_vertices(&m, &[], 1e-6).unwrap().mesh.faces().len());
    time("triangulate", &mut || triangulate_faces(&m, &[]).unwrap().mesh.faces().len());
    time("smooth", &mut || subdivide(&m, 1).unwrap().mesh.faces().len());
    time("smooth again", &mut || subdivide(&m, 1).unwrap().mesh.faces().len());
    let by = mesh_core::DAffine3::from_translation(mesh_core::DVec3::new(0.4, 0.3, 0.2));
    time("union of two spheres", &mut || boolean(&m, &m, &by, BooleanKind::Union).unwrap().mesh.faces().len());
    let pin = Primitive::Cylinder { radius: 0.2, height: 3.0, segments: 64, sub_height: 1, cap_rings: 1 }.build().unwrap();
    let here = mesh_core::DAffine3::IDENTITY;
    time("drill a sphere", &mut || boolean(&m, &pin, &here, BooleanKind::Difference).unwrap().mesh.faces().len());
    time("union with a copy in place", &mut || boolean(&m, &m, &here, BooleanKind::Union).unwrap().mesh.faces().len());
    let disc = Primitive::Disc { radius: 1.0, segments: 500 }.build().unwrap();
    time("triangulate a 500-gon", &mut || triangulate_faces(&disc, &[]).unwrap().mesh.faces().len());
}
