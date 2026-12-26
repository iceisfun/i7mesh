mod common;
use common::*;
use mesh_core::{Axis, ComponentId, DAffine3, DVec3, EdgeId, FaceId, VertexId};
use mesh_ops::*;
use mesh_topology::{IssueKind, PolyMesh};

fn across(axis: Axis, offset: f64, weld: Option<f64>) -> Mirror {
    Mirror { axis, offset, weld }
}

#[test]
fn mirror_welds_a_half_into_a_whole() {
    let m = boxed(1.0, 1.0, 1.0, [2, 1, 1]);
    let right: Vec<ComponentId> = m.faces().iter().filter(|f| m.face_center(f).x > 0.1).map(|f| f.id.into()).collect();
    let half = delete_components(&m, &right).unwrap().mesh;
    let r = mirror(&half, &across(Axis::X, 0.0, Some(1e-5))).unwrap();
    solid(&half, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.faces().len(), r.select.len()), (12, 10, 5));
    assert!(near(r.mesh.stats().signed_volume, 1.0));

    // A solid that stands on the plane: the shared wall goes.
    let c = cube();
    let r = mirror(&c, &across(Axis::Y, -0.5, Some(1e-5))).unwrap();
    solid(&c, &r, 2);
    assert!(near(r.mesh.stats().signed_volume, 2.0) && r.mesh.faces().len() == 10 && r.diagnostics.len() == 1);

    let apart = mirror(&c, &across(Axis::Z, 2.0, None)).unwrap();
    solid(&c, &apart, 4);
    assert_eq!(apart.mesh.stats().shells, 2);
    assert!(near(apart.mesh.bounds().max.z, 4.5) && near(apart.mesh.stats().signed_volume, 2.0));
    assert_eq!(apart.mesh.edges().iter().filter(|e| e.hard).count(), 24);
    let missed = mirror(&c, &across(Axis::Z, 2.0, Some(1e-5))).unwrap();
    assert!(missed.diagnostics[0].message.contains("nothing was welded"));
}

#[test]
fn a_seam_within_the_distance_closes_exactly() {
    let mut m = plane(2);
    let edge: Vec<VertexId> = m.vertices().iter().filter(|v| v.position.x > 0.9).map(|v| v.id).collect();
    m.set_position(edge[0], m.position(edge[0]).unwrap() + DVec3::X * 1e-6).unwrap();
    let r = mirror(&m, &across(Axis::X, 1.0, Some(1e-5))).unwrap();
    sound(&m, &r);
    assert_eq!(r.mesh.vertices().len(), 15);
    assert_eq!(r.mesh.position(edge[0]).unwrap().x, 1.0);
}

#[test]
fn combine_and_separate_are_opposites() {
    let (a, b) = (cube(), cylinder(8, 1));
    let flip = DAffine3::from_scale(DVec3::new(-2.0, 1.0, 1.0));
    let (m, maps) = combine(&[(&a, DAffine3::from_translation(DVec3::X * 5.0)), (&b, flip)]).unwrap();
    m.check().unwrap();
    let s = m.stats();
    assert!(s.closed && s.shells == 2 && s.euler == 4);
    assert!(near(s.signed_volume, 1.0 + 2.0 * b.stats().signed_volume), "a mirrored part keeps its outside");
    for (part, map) in [&a, &b].into_iter().zip(&maps) {
        for c in mesh_core::ComponentKind::ALL.iter().flat_map(|k| part.component_ids(*k)) {
            assert_eq!(map.resolve(c, &m).len(), 1);
        }
    }
    let e = b.edges().iter().find(|e| e.hard).unwrap();
    assert!(m.edge(maps[1].edges[&e.id][0]).unwrap().hard);
    assert_eq!(b.edge(e.id).unwrap().v.map(|v| maps[1].vertices[&v][0]), m.edge(maps[1].edges[&e.id][0]).unwrap().v);

    let parts = separate(&m).unwrap();
    assert_eq!(parts.iter().map(|p| p.faces().len()).collect::<Vec<_>>(), [6, 10]);
    assert!(parts.iter().all(|p| p.stats().closed && p.marks() == m.marks()));
    assert_eq!(parts[1].faces()[0].id, maps[1].faces[&b.faces()[0].id][0]);
    assert!(combine(&[(&a, DAffine3::IDENTITY)]).is_err());
    assert!(combine(&[(&a, DAffine3::IDENTITY), (&b, DAffine3::from_scale(DVec3::new(1.0, 0.0, 1.0)))]).is_err());
    assert!(separate(&PolyMesh::new()).is_err());
}

#[test]
fn merging_by_distance() {
    // Every face of a box on its own, then welded again.
    let m = cube();
    let faces: Vec<FaceId> = m.faces().iter().map(|f| f.id).collect();
    let loose = detach_faces(&m, &faces, false).unwrap().mesh;
    assert_eq!(loose.vertices().len(), 24);
    for distance in [0.0, 1e-6, 0.4] {
        let r = merge_vertices(&loose, &[], distance).unwrap();
        solid(&loose, &r, 2);
        assert_eq!((r.mesh.vertices().len(), r.mesh.edges().len(), r.select.len()), (8, 12, 8));
        assert!(r.mesh.edges().iter().all(|e| e.hard));
        assert_eq!(r.mesh.bounds(), m.bounds(), "coinciding vertices do not move");
        for v in loose.vertices() {
            let ComponentId::Vertex(now) = r.map.resolve(v.id.into(), &r.mesh)[0] else { panic!() };
            assert_eq!(r.mesh.position(now), Some(v.position));
        }
    }
    let same = merge_vertices(&m, &[], 0.5).unwrap();
    assert!(same.mesh == m && same.diagnostics.len() == 1);
    assert!(merge_vertices(&m, &[], -1.0).is_err());
    // A selection limits it.
    let first: Vec<VertexId> = loose.vertices().iter().take(3).map(|v| v.id).collect();
    assert!(merge_vertices(&loose, &first, 1e-6).unwrap().mesh.vertices().len() >= 22);
}

#[test]
fn a_chain_of_close_vertices_does_not_melt() {
    let n = 21;
    let p: Vec<DVec3> = (0..2 * n).map(|k| DVec3::new((k % n) as f64, 0.0, -((k / n) as f64) * 50.0)).collect();
    let quads: Vec<Vec<usize>> = (0..n - 1).map(|i| vec![i, i + 1, i + 1 + n, i + n]).collect();
    let m = PolyMesh::from_polygons(&p, &quads).unwrap();
    let r = merge_vertices(&m, &[], 1.5).unwrap();
    sound(&m, &r);
    assert_eq!(r.mesh.vertices().len(), 22, "pairs, not one point");
    assert!(r.diagnostics.iter().any(|d| d.message.contains("collapsed")));
}

#[test]
fn merging_together_and_what_it_reports() {
    let m = cube();
    let top: Vec<VertexId> = m.vertices().iter().filter(|v| v.position.y > 0.0).map(|v| v.id).collect();
    for (target, x) in [(MergeTarget::Center, 0.0), (MergeTarget::First, m.position(top[0]).unwrap().x)] {
        let r = merge_to(&m, &top, target).unwrap();
        solid(&m, &r, 2);
        assert_eq!((r.mesh.vertices().len(), r.mesh.faces().len()), (5, 5));
        assert_eq!(r.mesh.position(top[0]).unwrap().x, x);
    }
    let r = merge_to(&m, &top, MergeTarget::Last).unwrap();
    assert_eq!(r.select, [top[3].into()]);
    assert_eq!(r.mesh.position(top[3]), m.position(top[3]));
    assert!(merge_to(&m, &top[..1], MergeTarget::Center).is_err());

    // Opposite corners of a face: it folds shut.
    let p = plane(2);
    let f = p.faces()[0].outer();
    let r = merge_to(&p, &[f[0].vertex, f[2].vertex], MergeTarget::Center).unwrap();
    r.mesh.check().unwrap();
    assert_eq!(r.mesh.faces().len(), 3);

    // Two cubes welded face to face keep the wall between them: that is said, not hidden.
    let (two, _) = combine(&[(&m, DAffine3::IDENTITY), (&m, DAffine3::from_translation(DVec3::X))]).unwrap();
    let r = merge_vertices(&two, &[], 1e-6).unwrap();
    r.mesh.check().unwrap();
    assert!(r.diagnostics.iter().any(|d| d.message.contains("more than two faces") && d.at.len() == 4));
}

#[test]
fn an_outline_pinched_by_a_weld_is_divided() {
    // An hourglass: welding its waist leaves two triangles.
    let p = [(-1., -1.), (1., -1.), (0.1, 0.), (1., 1.), (-1., 1.), (-0.1, 0.)].map(|(x, y)| DVec3::new(x, y, 0.0));
    let m = PolyMesh::from_polygons(&p, &[vec![0, 1, 2, 3, 4, 5]]).unwrap();
    let r = merge_vertices(&m, &[], 0.3).unwrap();
    r.mesh.check().unwrap();
    assert_eq!((r.mesh.faces().len(), r.mesh.vertices().len()), (2, 5));
    assert_eq!(r.map.faces[&FaceId(1)].len(), 2);
    assert!(near(r.mesh.stats().area, 2.0));
}

#[test]
fn subdivision_keeps_the_topology_and_rounds() {
    let m = cube();
    let mut volume = 1.0;
    for levels in 1..=4 {
        let r = subdivide(&m, levels).unwrap();
        solid(&m, &r, 2);
        assert_eq!(r.mesh.faces().len(), 6 * 4usize.pow(levels));
        let s = r.mesh.stats();
        assert!(s.signed_volume < volume && s.signed_volume > 0.3);
        volume = s.signed_volume;
        assert!(r.map.faces.values().all(|l| l.len() == 4usize.pow(levels)));
        assert!(r.map.edges.values().all(|l| l.len() == 2usize.pow(levels)));
        assert!(r.mesh.bounds().center().length() < 1e-12);
    }
    let p = uv_from_above(plane(3));
    let r = subdivide(&p, 2).unwrap();
    sound(&p, &r);
    assert!(near(r.mesh.stats().area, 9.0), "a flat square stays one, corners included");
    let t = Primitive::Torus { radius: 1.0, section_radius: 0.3, segments: 8, sides: 6 }.build().unwrap();
    solid(&t, &subdivide(&t, 1).unwrap(), 0);
    solid(&cylinder(9, 1), &subdivide(&cylinder(9, 1), 2).unwrap(), 2);
    assert!(subdivide(&m, 0).is_err());
    let big = Primitive::Plane { width: 1.0, depth: 1.0, sub_width: 1000, sub_depth: 100 }.build().unwrap();
    assert!(subdivide(&big, 6).unwrap_err().to_string().contains("limit"));
}

#[test]
fn cleanup_removes_only_what_is_broken() {
    let m = cube();
    let clean = cleanup(&m, 1e-7).unwrap();
    assert!(clean.mesh == m);
    let p = plane(2);
    assert!(cleanup(&p, 1e-7).unwrap().mesh == p, "borders are not findings");

    let mut messy = split_edges(&m, &[m.edges()[0].id], &SplitEdges { ratio: 1e-9, count: 1 }).unwrap().mesh;
    messy.add_vertex(DVec3::splat(9.0));
    let (a, b) = (messy.add_vertex(DVec3::splat(7.0)), messy.add_vertex(DVec3::splat(8.0)));
    messy.ensure_edge(a, b).unwrap();
    let r = cleanup(&messy, 1e-7).unwrap();
    solid(&messy, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.edges().len(), r.diagnostics.len()), (8, 12, 3));
}

#[test]
fn a_flat_triangle_hands_its_vertex_over() {
    // The front of a tetrahedron-like solid with a needle along one edge: 0-1 has the point 4 on it.
    let p = [DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z, DVec3::new(0.5, 0.0, 0.0)];
    let m =
        PolyMesh::from_polygons(&p, &[vec![0, 2, 1], vec![0, 1, 4], vec![0, 4, 3], vec![4, 1, 3], vec![0, 3, 2], vec![1, 2, 3]])
            .unwrap();
    assert!(m.stats().closed && m.validate().iter().any(|i| i.kind == IssueKind::ZeroAreaFace));
    let r = cleanup(&m, 1e-9).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.faces().len(), r.mesh.vertices().len()), (5, 5));
    assert!(near(r.mesh.stats().signed_volume, m.stats().signed_volume));
}

/// A small generator, so that the test is the same everywhere.
struct Dice(u64);
impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
    fn pick<T: Copy>(&mut self, all: &[T], n: usize) -> Vec<T> {
        (0..n).map(|_| all[self.roll(all.len())]).collect()
    }
}

/// Long random editing sessions: whatever is refused changes nothing, whatever works leaves a closed
/// consistent surface with the same Euler characteristic, and the map accounts for every component.
/// `I7MESH_SEEDS=5000` runs more of them.
#[test]
fn random_editing_never_breaks_a_solid() {
    let starts = [
        cube(),
        boxed(1.0, 2.0, 1.0, [2, 3, 2]),
        cylinder(9, 2),
        Primitive::Sphere { radius: 1.0, segments: 7, rings: 5 }.build().unwrap(),
        Primitive::Torus { radius: 1.0, section_radius: 0.4, segments: 7, sides: 5 }.build().unwrap(),
        Primitive::Pipe { radius: 1.0, thickness: 0.3, height: 1.0, segments: 8, sub_height: 1 }.build().unwrap(),
        Primitive::Icosphere { radius: 1.0, subdivisions: 1 }.build().unwrap(),
    ];
    let mut done = std::collections::BTreeMap::<&str, usize>::new();
    let mut refused = 0;
    for seed in 1..=std::env::var("I7MESH_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(60u64) {
        let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut m = starts[dice.roll(starts.len())].clone();
        let euler = m.stats().euler;
        for _ in 0..25 {
            let faces: Vec<FaceId> = m.faces().iter().map(|f| f.id).collect();
            let edges: Vec<EdgeId> = m.edges().iter().map(|e| e.id).collect();
            let vertices: Vec<VertexId> = m.vertices().iter().map(|v| v.id).collect();
            if faces.len() > 1500 {
                break;
            }
            let n = 1 + dice.roll(4);
            let (some_faces, some_edges, some_vertices) = (dice.pick(&faces, n), dice.pick(&edges, n), dice.pick(&vertices, n));
            let small = 0.002 * (1 + dice.roll(20)) as f64;
            let count = 1 + dice.roll(3) as u32;
            let keep_together = dice.roll(2) == 0;
            let of = |e: &[EdgeId]| e.iter().map(|e| ComponentId::from(*e)).collect::<Vec<_>>();
            let (name, r) = match dice.roll(15) {
                0 | 1 => {
                    let distance = small * if dice.roll(3) == 0 { -1.0 } else { 3.0 };
                    let x = ExtrudeFaces { distance, offset: small * 0.5, divisions: count, keep_together, direction: None };
                    ("extrude", extrude_faces(&m, &some_faces, &x))
                }
                2 => ("inset", inset_faces(&m, &some_faces, &InsetFaces { amount: small, keep_together })),
                3 | 4 => ("bevel", bevel_edges(&m, &some_edges, &BevelEdges { width: small, segments: count })),
                5 => ("bevel vertices", bevel_vertices(&m, &some_vertices, small)),
                6 => ("loop", insert_edge_loop(&m, some_edges[0], &InsertEdgeLoop { ratio: 0.4, count })),
                7 => ("split", split_edges(&m, &some_edges, &SplitEdges { ratio: 0.3, count })),
                8 => ("poke", poke_faces(&m, &some_faces, small)),
                9 => ("triangulate", triangulate_faces(&m, &some_faces)),
                10 => ("quadrangulate", quadrangulate_faces(&m, &[], 0.5)),
                11 => ("collapse", collapse_edges(&m, &some_edges[..1])),
                12 => ("dissolve", dissolve(&m, &of(&some_edges[..1]), keep_together)),
                13 => ("connect", connect(&m, &of(&some_edges), count)),
                _ => ("dissolve vertex", dissolve(&m, &[some_vertices[0].into()], keep_together)),
            };
            let Ok(r) = r else {
                refused += 1;
                continue;
            };
            *done.entry(name).or_default() += 1;
            r.mesh.check().unwrap_or_else(|e| panic!("seed {seed}, {name}: {e}"));
            let s = r.mesh.stats();
            assert!(s.closed, "seed {seed}: {name} opened the surface: {s:?}");
            assert_eq!(s.euler, euler, "seed {seed}: {name}");
            assert!(r.select.iter().all(|c| r.mesh.contains(*c)), "seed {seed}: {name}");
            // An edge that is neither there nor mapped was really taken away.
            if matches!(name, "extrude" | "inset" | "loop" | "split" | "poke" | "triangulate" | "connect" | "bevel vertices") {
                for c in mesh_core::ComponentKind::ALL.iter().flat_map(|k| m.component_ids(*k)) {
                    assert!(!r.map.resolve(c, &r.mesh).is_empty(), "seed {seed}: {name} lost {c:?}");
                }
            }
            m = r.mesh;
        }
    }
    println!("{done:?}, {refused} refused");
    assert!(done.len() == 13 && done.values().all(|n| *n >= 10), "{done:?}, {refused} refused");
}
