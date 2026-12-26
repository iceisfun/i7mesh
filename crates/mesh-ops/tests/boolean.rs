//! Union, difference and intersection against volumes known from geometry, and what they promise about
//! faces, ids, uvs and hard edges.

mod common;
use common::*;
use mesh_core::{ComponentId, DAffine3, DMat3, DVec3, EdgeId, FaceId};
use mesh_ops::*;
use mesh_topology::{IssueKind, PolyMesh, rim};
use std::collections::{BTreeSet, HashMap};
use std::f64::consts::TAU;

const KINDS: [BooleanKind; 3] = [BooleanKind::Union, BooleanKind::Difference, BooleanKind::Intersection];

fn at(x: f64, y: f64, z: f64) -> DAffine3 {
    DAffine3::from_translation(DVec3::new(x, y, z))
}
fn moved(m: &PolyMesh, by: &DAffine3) -> PolyMesh {
    let mut m = m.clone();
    m.transform(by);
    m
}
fn message(r: Result<BooleanOutput, OpError>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(o) => panic!("accepted: {:?}", o.mesh.stats()),
    }
}
/// Area of a regular polygon with `n` corners at distance `r`.
fn ngon(r: f64, n: u32) -> f64 {
    0.5 * f64::from(n) * r * r * (TAU / f64::from(n)).sin()
}
fn cyl(radius: f64, height: f64, segments: u32) -> PolyMesh {
    Primitive::Cylinder { radius, height, segments, sub_height: 1, cap_rings: 1 }.build().unwrap()
}

/// Everything a result promises, whatever went in.
#[track_caller]
fn check(a: &PolyMesh, b: &PolyMesh, o: &BooleanOutput) {
    let m = &o.mesh;
    m.check().unwrap();
    let s = m.stats();
    assert!(s.closed, "{s:?}");
    let odd: Vec<_> = m.validate().into_iter().filter(|i| i.kind != IssueKind::BowtieVertex).collect();
    assert!(odd.is_empty(), "{odd:?}");
    assert!(m.faces().iter().all(|f| f.loops.len() == 1));
    // Ids of the first mesh go on; none is used again for something else.
    let marks = a.marks();
    for v in m.vertices() {
        let was = a.position(v.id);
        assert!(was == Some(v.position) || (was.is_none() && v.id.0 >= marks.vertex), "vertex {}", v.id);
    }
    for f in m.faces() {
        match a.face(f.id) {
            Some(old) => assert!(a.face_normal(old).abs_diff_eq(m.face_normal(f), 1e-5), "face {} turned", f.id),
            None => assert!(f.id.0 >= marks.face),
        }
    }
    for (map, old) in o.maps.iter().zip([a, b]) {
        assert!(map.vertices.values().flatten().all(|v| m.vertex(*v).is_some()));
        assert!(map.edges.values().flatten().all(|e| m.edge(*e).is_some()));
        assert!(map.faces.values().flatten().all(|f| m.face(*f).is_some()));
        assert!(map.faces.keys().all(|f| old.face(*f).is_some()));
    }
    // Every face comes from exactly one source face.
    let mut from: HashMap<FaceId, usize> = HashMap::new();
    o.maps.iter().flat_map(|m| m.faces.values().flatten()).for_each(|f| *from.entry(*f).or_default() += 1);
    for f in m.faces() {
        let kept = a.face(f.id).is_some() && !o.maps[0].faces.contains_key(&f.id);
        assert_eq!(from.get(&f.id).copied().unwrap_or(0) + usize::from(kept), 1, "face {}", f.id);
    }
    let b_ids = b.component_ids(mesh_core::ComponentKind::Vertex).len();
    assert_eq!(o.maps[1].vertices.len(), b_ids, "every vertex of the second mesh is accounted for");
}

/// Runs one, checks it and compares the volume.
#[track_caller]
fn run(a: &PolyMesh, b: &PolyMesh, by: &DAffine3, kind: BooleanKind, volume: f64) -> BooleanOutput {
    let o = boolean(a, b, by, kind).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
    check(a, b, &o);
    let s = o.mesh.stats();
    let scale = a.stats().signed_volume.abs();
    assert!((s.signed_volume - volume).abs() <= 1e-7 * scale, "{kind:?}: volume {} instead of {volume}", s.signed_volume);
    let again = boolean(a, b, by, kind).unwrap();
    assert!(again.mesh == o.mesh && again.maps == o.maps, "the same input gives the same result");
    o
}

/// All three, by the volumes of the operands and of what they share. Returns the results; `None` where
/// nothing would be left.
#[track_caller]
fn all(a: &PolyMesh, b: &PolyMesh, by: &DAffine3, shared: f64) -> [Option<BooleanOutput>; 3] {
    let (x, y) = (a.stats().signed_volume, moved(b, by).stats().signed_volume);
    let volumes = [x + y - shared, x - shared, shared];
    [0, 1, 2].map(|i| {
        if volumes[i] < 1e-12 * x {
            assert!(message(boolean(a, b, by, KINDS[i])).contains("Nothing would be left"));
            return None;
        }
        Some(run(a, b, by, KINDS[i], volumes[i]))
    })
}
fn shape(o: &Option<BooleanOutput>) -> (usize, i64, usize) {
    let s = o.as_ref().unwrap().mesh.stats();
    (s.faces, s.euler, s.shells)
}

#[test]
fn boxes_in_every_position() {
    let (a, half) = (cube(), boxed(0.5, 0.5, 0.5, [1, 1, 1]));
    // Corner in corner: three faces of each lose a square.
    let r = all(&a, &a, &at(0.5, 0.5, 0.5), 0.125);
    assert_eq!([0, 1, 2].map(|i| shape(&r[i])), [(12, 2, 1), (9, 2, 1), (6, 2, 1)]);
    // With two common planes.
    let r = all(&a, &a, &at(0.5, 0.0, 0.0), 0.5);
    assert_eq!([1, 2].map(|i| shape(&r[i])), [(6, 2, 1), (6, 2, 1)]);
    // Face on face, whole and in part.
    let r = all(&a, &a, &at(1.0, 0.0, 0.0), 0.0);
    assert_eq!((shape(&r[0]), shape(&r[1])), ((10, 2, 1), (6, 2, 1)));
    assert!(r[1].as_ref().unwrap().mesh == a, "touching does not change the first");
    let r = all(&a, &half, &at(0.75, 0.0, 0.0), 0.0);
    // The face under the small box has a hole, so it is two.
    assert_eq!((shape(&r[0]), shape(&r[1])), ((5 + 2 + 5, 2, 1), (6, 2, 1)));
    let grid = boxed(1.0, 1.0, 1.0, [2, 2, 2]);
    for by in [at(1.0, 0.0, 0.0), at(0.75, 0.1, 0.2)] {
        let r = all(&grid, &half, &(by * DAffine3::from_rotation_x(0.3)), 0.0);
        assert!(r[1].as_ref().is_none_or(|o| o.mesh == grid), "nor do edges under the second mesh go");
    }
    // Along an edge, at a corner, apart: two parts that stay closed on their own.
    for by in [at(1.0, 1.0, 0.0), at(1.0, 1.0, 1.0), at(3.0, 0.0, 0.0)] {
        let r = all(&a, &a, &by, 0.0);
        assert_eq!((shape(&r[0]), shape(&r[1])), ((12, 4, 2), (6, 2, 1)));
        assert!(r[1].as_ref().unwrap().mesh == a);
        assert!(r[1].as_ref().unwrap().diagnostics[0].message.contains("do not overlap"));
        assert!(r[0].as_ref().unwrap().diagnostics[0].message.contains("share no volume"));
    }
    // The same twice.
    let r = all(&a, &a, &DAffine3::IDENTITY, 1.0);
    assert_eq!((shape(&r[0]), shape(&r[2])), ((6, 2, 1), (6, 2, 1)));
    // One in the other: a cavity.
    let r = all(&a, &half, &DAffine3::IDENTITY, 0.125);
    assert_eq!([0, 1, 2].map(|i| shape(&r[i])), [(6, 2, 1), (12, 4, 2), (6, 2, 1)]);
    // And flush with one side: a pocket.
    let r = all(&a, &half, &at(0.0, 0.25, 0.0), 0.125);
    assert_eq!([0, 1, 2].map(|i| shape(&r[i])), [(6, 2, 1), (5 + 2 + 5, 2, 1), (6, 2, 1)]);
}

/// A plate of 100 x 8 x 60 with a cutter of four cylinders.
fn plate_and_drill(depth: f64, segments: u32) -> (PolyMesh, PolyMesh) {
    let pin = cyl(4.0, depth, segments);
    let pins = [(-40., -20.), (40., -20.), (40., 20.), (-40., 20.)].map(|(x, z)| (&pin, at(x, 0.0, z)));
    (boxed(100.0, 8.0, 60.0, [1, 1, 1]), combine(&pins).unwrap().0)
}

#[test]
fn a_plate_with_four_drilled_holes_and_a_beveled_rim() {
    let n = 32;
    // Through and beyond, and exactly flush.
    for depth in [10.0, 8.0] {
        let (plate, drill) = plate_and_drill(depth, n);
        let o = run(&plate, &drill, &DAffine3::IDENTITY, BooleanKind::Difference, 48000.0 - 4.0 * 8.0 * ngon(4.0, n));
        let s = o.mesh.stats();
        assert_eq!((s.euler, s.shells), (2 - 2 * 4, 1), "four tunnels");
        // The sides are as before, the walls are whole quads, and both big faces are in a few pieces.
        assert_eq!(facing(&o.mesh, DVec3::X).len(), 1);
        let (top, bottom) = (facing(&o.mesh, DVec3::Y).len(), facing(&o.mesh, -DVec3::Y).len());
        assert!((2..=5).contains(&top) && (2..=5).contains(&bottom), "{top} and {bottom} pieces");
        assert_eq!(s.faces, 4 + top + bottom + 4 * n as usize);
        assert_eq!(s.vertices, 8 + 4 * 2 * n as usize, "no vertex but corners and rims");
        let walls = o.mesh.faces().iter().filter(|f| o.mesh.face_normal(f).y.abs() < 0.5);
        assert!(walls.into_iter().all(|f| f.outer().len() == 4));

        // The rim of one hole as a loop, then a chamfer all around.
        let on_rim = |p: DVec3| p.y > 3.9 && (p - DVec3::new(-40.0, 4.0, -20.0)).length() < 4.1;
        let rim: Vec<EdgeId> =
            (o.mesh.edges().iter()).filter(|e| e.v.iter().all(|v| on_rim(o.mesh.position(*v).unwrap()))).map(|e| e.id).collect();
        assert_eq!(rim.len(), n as usize);
        assert!(rim.iter().all(|e| o.mesh.edge(*e).unwrap().hard), "a drilled rim is a hard edge");
        for segments in [1, 3] {
            let b = bevel_edges(&o.mesh, &rim, &BevelEdges { width: 0.5, segments }).unwrap();
            sound(&o.mesh, &b);
            let t = b.mesh.stats();
            assert!(t.closed && t.euler == -6, "{t:?}");
            if segments == 1 {
                // A chamfer between regular outlines: its walls stand 0.5 further out at the top.
                let inner = 4.0 * (TAU / f64::from(2 * n)).cos();
                let ring = |k: f64| ngon(4.0 * (inner + k) / inner, n);
                let removed = 0.5 / 3.0 * (ring(0.0) + ring(0.5) + (ring(0.0) * ring(0.5)).sqrt()) - 0.5 * ring(0.0);
                assert!(
                    (s.signed_volume - t.signed_volume - removed).abs() < 1e-6,
                    "{removed} {}",
                    s.signed_volume - t.signed_volume
                );
            }
        }
    }
}

/// All edges with both ends where `on` says, each of which has to lead to all of them, in order.
#[track_caller]
fn check_rim(m: &PolyMesh, count: std::ops::RangeInclusive<usize>, on: impl Fn(DVec3) -> bool) -> Vec<EdgeId> {
    let at = |v| m.position(v).unwrap();
    let mut all: Vec<EdgeId> = m.edges().iter().filter(|e| e.v.iter().all(|v| on(at(*v)))).map(|e| e.id).collect();
    assert!(count.contains(&all.len()), "{}", all.len());
    all.sort_unstable();
    for e in &all {
        let mut found = rim(m, *e).unwrap_or_else(|why| panic!("edge {e}: {why}"));
        let ends = |i: usize| m.edge(found[i % found.len()]).unwrap().v;
        assert!((0..found.len()).all(|i| ends(i).iter().any(|v| ends(i + 1).contains(v))), "{found:?}");
        found.sort_unstable();
        assert_eq!(found, all, "from edge {e}");
    }
    all
}

#[test]
fn any_edge_of_a_rim_leads_to_all_of_it() {
    let plate = boxed(60.0, 10.0, 60.0, [1, 1, 1]);
    let round = |x: f64, z: f64| move |p: DVec3| (p.x - x).hypot(p.z - z) < 5.0 + 1e-6;
    // Walls that count as smooth and walls that do not, through one face and through several.
    for plate in [&plate, &boxed(60.0, 10.0, 60.0, [2, 1, 2])] {
        for n in [5, 8, 16, 32] {
            for x in [0.0, 13.0] {
                let o = boolean(plate, &cyl(5.0, 30.0, n), &at(x, 0.0, 13.0), BooleanKind::Difference).unwrap().mesh;
                for y in [5.0, -5.0] {
                    // The seams of a divided plate cut some of the sides in two.
                    check_rim(&o, n as usize..=n as usize + 4, |p| p.y == y && round(x, 13.0)(p));
                }
            }
        }
    }
    // Blind: the rim on top and the edge of the bottom of the hole. As a boss: its foot and its end.
    for kind in [BooleanKind::Difference, BooleanKind::Union] {
        let o = boolean(&plate, &cyl(5.0, 6.0, 16), &at(0.0, 5.0, 0.0), kind).unwrap().mesh;
        for y in [5.0, if kind == BooleanKind::Union { 8.0 } else { 2.0 }] {
            check_rim(&o, 16..=16, |p| p.y == y && round(0.0, 0.0)(p));
        }
    }
    // Square, where hard edges fork in every corner, and beveled in one go.
    let square = boxed(8.0, 30.0, 8.0, [1, 1, 1]);
    let o = boolean(&plate, &square, &at(3.0, 0.0, 0.0), BooleanKind::Difference).unwrap().mesh;
    let all = check_rim(&o, 4..=4, |p| p.y == 5.0 && p.z.abs() < 5.0);
    let b = bevel_edges(&o, &all, &BevelEdges { width: 1.0, segments: 1 }).unwrap();
    // Four walls that lean out by 1 at the top: a prism along each side and a pyramid in each corner.
    let cut = o.stats().signed_volume - b.mesh.stats().signed_volume;
    assert!(b.mesh.stats().closed && near(cut, 4.0 * 8.0 * 0.5 + 4.0 / 3.0), "{cut}");
    // Through the wall of a drum there is no flat surface to go around.
    let drum = cyl(20.0, 40.0, 24);
    let o = boolean(
        &drum,
        &cyl(5.0, 30.0, 16),
        &(at(20.0, 0.0, 0.0) * DAffine3::from_rotation_z(TAU / 4.0)),
        BooleanKind::Difference,
    );
    let o = o.unwrap().mesh;
    let count = |m: &PolyMesh| {
        let near_axis = |p: DVec3| p.y.hypot(p.z) < 5.0 + 1e-6 && p.x > 15.0;
        m.edges().iter().find(|e| e.v.iter().all(|v| near_axis(m.position(*v).unwrap()))).map(|e| rim(m, e.id).unwrap().len())
    };
    assert!(count(&o).is_some_and(|n| n >= 16), "{:?}", count(&o));
}

#[test]
fn what_is_on_no_rim_says_why() {
    let why = |m: &PolyMesh, e: EdgeId| rim(m, e).unwrap_err().to_string();
    let a = cube();
    assert!(a.edges().iter().all(|e| why(&a, e.id).contains("end alike")));
    let grid = boxed(1.0, 1.0, 1.0, [2, 2, 2]);
    let seam = edge_at(&grid, DVec3::new(0.0, 0.5, 0.0), DVec3::new(0.5, 0.5, 0.0));
    assert!(why(&grid, seam).contains("flat at this edge"));
    let sheet = plane(1);
    assert!(why(&sheet, sheet.edges()[0].id).contains("Border"));
    assert!(rim(&a, EdgeId(999)).is_err());
}

/// Rounding from matrices must not leave skins or slivers: the same number of faces in any pose.
#[test]
fn flush_faces_stay_flush_when_everything_is_turned() {
    let (plate, drill) = plate_and_drill(8.0, 24);
    let volume = 48000.0 - 4.0 * 8.0 * ngon(4.0, 24);
    let straight = run(&plate, &drill, &DAffine3::IDENTITY, BooleanKind::Difference, volume);
    let count = |o: &BooleanOutput| (o.mesh.stats().faces, o.mesh.stats().vertices, o.mesh.stats().euler);
    for (i, scale) in [(1.0, 1.0), (2.0, 0.001), (3.0, 0.0254)] {
        let turn = DMat3::from_euler(mesh_core::EulerRot::XYZ, 0.3 * i, 0.7 * i, 0.11 * i);
        let pose = DAffine3::from_mat3_translation(turn * scale, DVec3::new(3.0, -5.0, 7.0) * i);
        // The plate in place and the drill brought to it: rounding in the matrix only.
        let there = moved(&drill, &pose);
        let o = run(&plate, &there, &pose.inverse(), BooleanKind::Difference, volume);
        assert_eq!(count(&o), count(&straight));
        // Both with the pose in their vertices, as after freezing.
        let o = run(&moved(&plate, &pose), &there, &DAffine3::IDENTITY, BooleanKind::Difference, volume * scale.powi(3));
        assert_eq!(count(&o), count(&straight));
        // The holes filled again with the same pins: nothing is left of them but seams.
        let plugged = run(&o.mesh, &there, &DAffine3::IDENTITY, BooleanKind::Union, 48000.0 * scale.powi(3));
        assert_eq!((plugged.mesh.stats().euler, plugged.mesh.stats().shells), (2, 1));
    }
}

#[test]
fn round_things_meet() {
    // Two crossing bars and a ball with a bore.
    let bar = cyl(1.0, 6.0, 24);
    let across = DAffine3::from_rotation_z(TAU / 4.0);
    let [u, d, i] = all(&bar, &bar, &across, shared_volume(&bar, &bar, &across)).map(Option::unwrap);
    assert_eq!([&u, &d, &i].map(|o| o.mesh.stats().euler), [2, 4, 2]);
    let ball = Primitive::Sphere { radius: 2.0, segments: 32, rings: 16 }.build().unwrap();
    let o = boolean(&ball, &bar, &DAffine3::IDENTITY, BooleanKind::Difference).unwrap();
    check(&ball, &bar, &o);
    assert_eq!((o.mesh.stats().euler, o.mesh.stats().shells), (0, 1));
    // Faces away from the bore are the ones they were.
    let kept = ball.faces().iter().filter(|f| o.mesh.face(f.id) == Some(*f)).count();
    assert!(kept > 300, "{kept}");
}

/// By the other two results, which is a check of all three together.
fn shared_volume(a: &PolyMesh, b: &PolyMesh, by: &DAffine3) -> f64 {
    let union = boolean(a, b, by, BooleanKind::Union).unwrap().mesh.stats().signed_volume;
    a.stats().signed_volume + b.stats().signed_volume - union
}

#[test]
fn ids_and_maps_follow_a_documented_rule() {
    let a = boxed(2.0, 1.0, 2.0, [2, 1, 2]);
    // A corner cut out of one of the four squares on top.
    let b = cube();
    let o = run(&a, &b, &at(1.0, 0.5, 1.0), BooleanKind::Difference, 4.0 - 0.125);
    let m = &o.mesh;
    let top = facing(&a, DVec3::Y);
    let cut: Vec<FaceId> = top.iter().copied().filter(|f| m.face(*f) != a.face(*f)).collect();
    assert_eq!(cut.len(), 1);
    assert!(m.face(cut[0]).is_some() && !o.maps[0].faces.contains_key(&cut[0]), "a face with a corner missing keeps its id");
    // Untouched parts are the same down to their corners.
    let same = a.faces().iter().filter(|f| m.face(f.id) == Some(*f)).count();
    assert_eq!(same, a.faces().len() - 3);
    // The shortened edges lead to what is left of them.
    let corner = vertex_at(&a, DVec3::new(1.0, 0.5, 1.0));
    let ends: Vec<_> = a.edges().iter().filter(|e| e.v.contains(&corner)).collect();
    assert_eq!(ends.len(), 3);
    for e in ends {
        assert!(m.edge(e.id).is_none());
        let [piece] = o.maps[0].edges[&e.id][..] else { panic!() };
        assert_eq!(m.edge(piece).unwrap().hard, e.hard);
    }
    assert!(m.vertex(corner).is_none());
    // The three walls of the notch come from the second mesh.
    let walls: Vec<FaceId> = o.maps[1].faces.values().flatten().copied().collect();
    assert_eq!(walls.len(), 3);
    assert!(walls.iter().all(|f| f.0 >= a.marks().face));
    // A slot through the middle leaves two pieces; the larger one is still the face.
    let bar = boxed(0.5, 3.0, 4.0, [1, 1, 1]);
    let a = boxed(3.0, 1.0, 1.0, [1, 1, 1]);
    let o = run(&a, &bar, &at(0.5, 0.0, 0.0), BooleanKind::Difference, 2.5);
    let top = facing(&a, DVec3::Y)[0];
    let pieces = &o.maps[0].faces[&top];
    assert_eq!((pieces.len(), pieces[0]), (2, top));
    let size = |f: &FaceId| o.mesh.face_area_vector(o.mesh.face(*f).unwrap()).length();
    assert!(near(size(&pieces[0]), 1.75) && near(size(&pieces[1]), 0.75));
    assert_eq!(o.mesh.stats().shells, 2);
}

#[test]
fn uvs_materials_and_hard_edges_come_along() {
    let mut a = uv_from_above(boxed(4.0, 1.0, 4.0, [2, 1, 2]));
    let mut b = uv_from_above(cyl(0.7, 2.0, 24));
    for f in a.faces().to_vec() {
        a.set_material(f.id, 1).unwrap();
    }
    for f in b.faces().to_vec() {
        b.set_material(f.id, 2).unwrap();
    }
    // Soft where it was made soft, though it is sharp.
    let rim = edge_at(&a, DVec3::new(-2.0, 0.5, 2.0), DVec3::new(0.0, 0.5, 2.0));
    a.set_hard(rim, false).unwrap();
    let o = run(&a, &b, &DAffine3::IDENTITY, BooleanKind::Difference, 16.0 - ngon(0.7, 24));
    uvs_follow_positions(&o.mesh);
    for f in o.mesh.faces() {
        assert_eq!(
            f.material,
            if a.face(f.id).is_some() || o.maps[0].faces.values().flatten().any(|p| *p == f.id) { 1 } else { 2 }
        );
    }
    let hard = |e: EdgeId| o.mesh.edge(e).unwrap().hard;
    assert!(!hard(rim));
    let position = |v| o.mesh.position(v).unwrap();
    for e in o.mesh.edges() {
        let [p, q] = e.v.map(position);
        let on_hole = |p: DVec3| p.x.hypot(p.z) < 0.71;
        match (on_hole(p), on_hole(q)) {
            (true, true) => assert_eq!(e.hard, p.y == q.y, "rims are hard, the round wall is smooth"),
            (false, false) => assert_eq!(Some(e.hard), a.edge(e.id).map(|e| e.hard)),
            _ => assert!(!e.hard, "a cut in a flat face shows no crease"),
        }
    }
    // Without uvs on one side, those of the other stay.
    let mut bare = cyl(0.7, 2.0, 24);
    let corners: Vec<_> = bare.faces().iter().flat_map(|f| f.corners().map(|c| (f.id, c.id))).collect();
    corners.into_iter().for_each(|(f, c)| bare.set_uv(f, c, None).unwrap());
    let o = boolean(&a, &bare, &DAffine3::IDENTITY, BooleanKind::Union).unwrap();
    let walls: BTreeSet<FaceId> = o.maps[1].faces.values().flatten().copied().collect();
    for f in o.mesh.faces() {
        assert!(f.corners().all(|c| c.uv.is_some() != walls.contains(&f.id)));
    }
}

#[test]
fn faces_that_are_not_flat_survive_where_nothing_happens_to_them() {
    let mut a = boxed(2.0, 2.0, 2.0, [1, 1, 1]);
    let corner = vertex_at(&a, DVec3::ONE);
    a.set_position(corner, DVec3::new(1.4, 1.2, 1.3)).unwrap();
    // A notch in the corner opposite of the one that was pulled.
    let o = boolean(&a, &cube(), &at(-1.0, -1.0, -1.0), BooleanKind::Difference).unwrap();
    check(&a, &cube(), &o);
    assert!((o.mesh.stats().signed_volume - (a.stats().signed_volume - 0.125)).abs() < 1e-9);
    assert_eq!(a.faces().iter().filter(|f| o.mesh.face(f.id) == Some(*f)).count(), 3);
    // One in the pulled corner cuts bent faces along their diagonals at most.
    let o = boolean(&a, &cube(), &at(1.2, 1.2, 1.2), BooleanKind::Difference).unwrap();
    assert!(o.mesh.stats().closed && o.mesh.stats().faces <= 3 + 3 + 6 + 3, "{:?}", o.mesh.stats());
}

#[test]
fn a_vertex_put_on_an_edge_stays() {
    let a = cube();
    let e = edge_at(&a, DVec3::new(-0.5, 0.5, 0.5), DVec3::new(0.5, 0.5, 0.5));
    let a = split_edges(&a, &[e], &SplitEdges { count: 2, ratio: 0.5 }).unwrap().mesh;
    let o = run(&a, &cube(), &at(-0.5, -0.5, -0.5), BooleanKind::Difference, 0.875);
    assert!(a.vertices().iter().filter(|v| v.position.y > 0.4).all(|v| o.mesh.vertex(v.id).is_some()));
}

#[test]
fn what_is_not_solid_is_refused_with_the_reason() {
    let (a, sheet) = (cube(), plane(1));
    let by = DAffine3::IDENTITY;
    for kind in KINDS {
        assert!(message(boolean(&a, &sheet, &by, kind)).starts_with("The second mesh is not closed: 4 edges"));
    }
    let mut open = cube();
    open.remove_face(FaceId(1)).unwrap();
    match boolean(&open, &a, &by, BooleanKind::Union) {
        Err(OpError::Unsupported { message, at }) => {
            assert!(message.contains("not closed: 4 edges") && message.contains("Fill Holes"), "{message}");
            assert!(at.len() == 4 && at.iter().all(|c| matches!(c, ComponentId::Edge(_))));
        }
        other => panic!("{other:?}"),
    }
    let mut clash = cube();
    clash.flip_face(FaceId(2)).unwrap();
    assert!(message(boolean(&a, &clash, &by, BooleanKind::Union)).contains("no clear outside"));
    assert!(message(boolean(&a, &PolyMesh::new(), &by, BooleanKind::Union)).contains("has no faces"));
    let flat = DAffine3::from_scale(DVec3::new(1.0, 0.0, 1.0));
    assert!(message(boolean(&a, &a, &flat, BooleanKind::Union)).contains("transform"));
    assert!(
        message(boolean(&a, &moved(&a, &DAffine3::from_scale(DVec3::splat(2.0))), &by, BooleanKind::Difference))
            .contains("inside what is cut away")
    );
}

#[test]
fn inside_out_and_self_crossing_meshes_are_understood() {
    let a = cube();
    let mut inverted = cube();
    inverted.faces().to_vec().iter().for_each(|f| inverted.flip_face(f.id).unwrap());
    let by = at(0.5, 0.5, 0.5);
    let o = boolean(&a, &inverted, &by, BooleanKind::Difference).unwrap();
    assert!(near(o.mesh.stats().signed_volume, 0.875) && o.diagnostics[0].message.contains("inside out"));
    let o = boolean(&inverted, &a, &by, BooleanKind::Union).unwrap();
    assert!(o.mesh.stats().closed && near(o.mesh.stats().signed_volume, 1.875), "{:?}", o.mesh.stats());
    // Mirrored by its transform is not inside out.
    let mirror = by * DAffine3::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    let o = run(&a, &a, &mirror, BooleanKind::Difference, 0.875);
    assert!(o.diagnostics.is_empty());

    // Two overlapping boxes in one mesh, cut across both.
    let (crossed, _) = combine(&[(&a, DAffine3::IDENTITY), (&a, by)]).unwrap();
    let slab = boxed(8.0, 1.0, 8.0, [1, 1, 1]);
    let o = boolean(&crossed, &slab, &at(0.0, 0.75, 0.0), BooleanKind::Difference).unwrap();
    check(&crossed, &slab, &o);
    let s = o.mesh.stats();
    // Below 0.25 all of the first (0.75) and a quarter of the second, less what they share there.
    assert!(near(s.signed_volume, 0.75 + 0.25 - 0.25 * 0.25), "{}", s.signed_volume);
    assert!(o.diagnostics.iter().any(|d| d.message.contains("runs through itself")));
}

fn reversed(m: &PolyMesh) -> PolyMesh {
    let mut m = m.clone();
    m.faces().to_vec().iter().for_each(|f| m.flip_face(f.id).unwrap());
    m
}

/// Whose the common surface is does not depend on which way the faces were wound.
#[test]
fn an_inside_out_mesh_gives_the_same_faces() {
    let (a, half) = (cube(), at(0.5, 0.0, 0.0));
    let (right, wrong) = (boxed(1.0, 1.0, 1.0, [1, 1, 1]), reversed(&cube()));
    for kind in KINDS {
        for by in [half, at(1.0, 0.0, 0.0), at(0.75, 0.25, 0.0), at(0.3, 0.0, 0.0) * DAffine3::from_rotation_x(0.4)] {
            let Ok(expected) = boolean(&a, &right, &by, kind) else { continue };
            for (x, y) in [(&a, &wrong), (&wrong, &right), (&wrong, &wrong)] {
                let o = boolean(x, y, &by, kind).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
                let count = |o: &BooleanOutput| (o.mesh.stats().vertices, o.mesh.stats().edges, o.mesh.stats().faces);
                assert_eq!(count(&o), count(&expected), "{kind:?}");
                assert!(o.mesh.stats().closed && near(o.mesh.stats().signed_volume, expected.mesh.stats().signed_volume));
                assert!(o.diagnostics.iter().any(|d| d.message.contains("inside out")));
            }
        }
    }
    // A cavity is wound inward and is not turned.
    let hollow = boolean(&a, &boxed(0.5, 0.5, 0.5, [1, 1, 1]), &DAffine3::IDENTITY, BooleanKind::Difference).unwrap().mesh;
    let o = boolean(&hollow, &a, &half, BooleanKind::Union).unwrap();
    assert!(o.diagnostics.is_empty() && near(o.mesh.stats().signed_volume, 1.5 - 0.0625), "{:?}", o.mesh.stats());
}

/// The faces that every face of the first mesh became cover all of it that is not inside the second.
#[test]
fn a_common_surface_keeps_the_faces_of_the_first() {
    let (fine, coarse) = (boxed(1.0, 1.0, 1.0, [4, 4, 4]), cube());
    for (a, b) in [(&fine, &coarse), (&coarse, &fine), (&fine, &fine)] {
        for x in [0.6, -0.6, 0.0] {
            let o = run(a, b, &at(x, 0.0, 0.0), BooleanKind::Union, 1.0 + f64::abs(x));
            // The four sides along x, and the end that is not covered.
            for f in a.faces().iter().filter(|f| x == 0.0 || a.face_normal(f).x * x < 0.5) {
                let own = vec![f.id];
                let parts = o.maps[0].faces.get(&f.id).unwrap_or(&own);
                let size: f64 = parts.iter().map(|p| o.mesh.face_area_vector(o.mesh.face(*p).unwrap()).length()).sum();
                assert!(near(size, a.face_area_vector(f).length()), "face {} at {x}", f.id);
            }
        }
        // Pushed against the first from any side, a cut takes nothing away and leaves its faces alone.
        for axis in [DVec3::X, DVec3::Y, DVec3::Z, DVec3::NEG_X, DVec3::NEG_Y, DVec3::NEG_Z] {
            let o = run(a, b, &DAffine3::from_translation(axis), BooleanKind::Difference, 1.0);
            assert!(o.mesh == *a, "{axis}");
        }
    }
}

#[test]
fn a_dense_mesh_and_its_copy_in_place_do_not_take_much_longer_than_apart() {
    let m = Primitive::Sphere { radius: 1.0, segments: 100, rings: 50 }.build().unwrap();
    let time = |by: DAffine3| {
        let start = std::time::Instant::now();
        let o = boolean(&m, &m, &by, BooleanKind::Union).unwrap();
        (start.elapsed(), o)
    };
    // The exact engine takes more than thirty times as long here.
    let (apart, _) = time(at(0.4, 0.3, 0.2));
    let (same, o) = time(DAffine3::IDENTITY);
    assert!(o.mesh == m);
    assert!(same < 15 * apart, "{same:?}, {apart:?} apart");
}

#[test]
fn between_very_dense_meshes_a_common_surface_may_go_to_the_second_which_is_said() {
    let m = boxed(1.0, 1.0, 1.0, [30, 30, 30]);
    let o = boolean(&m, &cube(), &at(0.51, 0.0, 0.0), BooleanKind::Union).unwrap();
    assert!(o.diagnostics.is_empty(), "small enough for the exact engine: {:?}", o.diagnostics);
    // Edges of both meshes lie across each other on four sides.
    let o = boolean(&m, &m, &at(0.51, 0.0, 0.0), BooleanKind::Union).unwrap();
    assert!(o.diagnostics[0].warning && o.diagnostics[0].message.contains("replace some"), "{:?}", o.diagnostics);
    check(&m, &m, &o);
    assert!(near(o.mesh.stats().signed_volume, 1.51));
}

#[test]
fn notes_name_what_is_the_case() {
    let a = cube();
    let note = |b: &PolyMesh, by, kind| boolean(&a, b, &by, kind).unwrap().diagnostics[0].message.clone();
    // Along an edge, at a corner, apart.
    for by in [at(1.0, 1.0, 0.0), at(1.0, 1.0, 1.0), at(3.0, 0.0, 0.0)] {
        assert_eq!(note(&a, by, BooleanKind::Union), "The meshes share no volume; the result has separate parts");
    }
    let small = boxed(0.5, 0.5, 0.5, [1, 1, 1]);
    assert_eq!(
        note(&small, DAffine3::IDENTITY, BooleanKind::Union),
        "Nothing was added: the second mesh lies inside the first mesh"
    );
}

#[test]
fn a_chain_of_cuts_stays_clean() {
    // Slots of every angle through a disc, one after the other, all with both ends flush.
    let mut m = cyl(10.0, 2.0, 48);
    let slot = boxed(24.0, 2.0, 1.0, [1, 1, 1]);
    for i in 0..6 {
        let by = DAffine3::from_rotation_y(TAU / 12.0 * f64::from(i));
        let o = boolean(&m, &slot, &by, BooleanKind::Difference).unwrap_or_else(|e| panic!("cut {i}: {e}"));
        check(&m, &slot, &o);
        m = o.mesh;
    }
    assert_eq!((m.stats().shells, m.stats().euler), (12, 24));
    // And back together.
    for i in 0..6 {
        let by = DAffine3::from_rotation_y(TAU / 12.0 * f64::from(i));
        let o = boolean(&m, &slot, &by, BooleanKind::Union).unwrap_or_else(|e| panic!("slot {i}: {e}"));
        check(&m, &slot, &o);
        m = o.mesh;
    }
    assert_eq!(m.stats().shells, 1);
}

/// Shapes and places from a coarse set, so that most pairs share planes, edges and corners. The three
/// volumes have to agree with each other and with the operands. `I7MESH_CASES` sets how many to try.
#[test]
fn many_random_pairs_agree_in_volume() {
    let cases: u32 = std::env::var("I7MESH_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut roll = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % n
    };
    let parts = [
        cube(),
        boxed(2.0, 1.0, 0.5, [2, 1, 1]),
        boxed(1.0, 1.0, 1.0, [2, 2, 2]),
        cyl(0.5, 1.0, 12),
        cyl(0.5, 2.0, 7),
        Primitive::Sphere { radius: 0.75, segments: 12, rings: 8 }.build().unwrap(),
        Primitive::Cone { radius: 0.75, height: 1.5, segments: 8, sub_height: 1, cap_rings: 1 }.build().unwrap(),
        Primitive::Torus { radius: 0.75, section_radius: 0.25, segments: 12, sides: 8 }.build().unwrap(),
        Primitive::Pipe { radius: 0.75, thickness: 0.25, height: 1.0, segments: 12, sub_height: 1 }.build().unwrap(),
    ];
    let mut problems = Vec::new();
    let mut last: Option<PolyMesh> = None;
    let mut refused = 0;
    for case in 0..cases {
        // Now and then what the one before left, for cuts into cut faces.
        let (mut a, b) = (parts[roll(9) as usize].clone(), parts[roll(9) as usize].clone());
        if let Some(m) = last.take().filter(|m| roll(2) == 0 && m.faces().len() < 400) {
            a = m;
        }
        let angle = |r: u64| [0.0, 0.0, 0.0, TAU / 4.0, TAU / 8.0, TAU / 12.0, 0.37][r as usize];
        let step = |r: u64| r as f64 * 0.25 - 1.0;
        let by = DAffine3::from_translation(DVec3::new(step(roll(9)), step(roll(9)), step(roll(9))))
            * DAffine3::from_rotation_y(angle(roll(7)))
            * DAffine3::from_rotation_x(angle(roll(7)));
        // Sometimes both in another frame, with the rounding that brings.
        let pose = DAffine3::from_rotation_translation(
            mesh_core::DQuat::from_rotation_y(0.4) * mesh_core::DQuat::from_rotation_x(1.1),
            DVec3::new(3.1, 0.7, -5.3),
        );
        let a_pose = if roll(2) == 0 { DAffine3::IDENTITY } else { pose };
        a.transform(&a_pose);
        let by = a_pose * by;
        let (x, y) = (a.stats().signed_volume, b.stats().signed_volume);
        let mut volume = [0.0; 3];
        let before = refused;
        for (i, kind) in KINDS.into_iter().enumerate() {
            match boolean(&a, &b, &by, kind) {
                Ok(o) => {
                    let odd = o.mesh.validate().into_iter().find(|i| i.kind != IssueKind::BowtieVertex);
                    if odd.is_some() || !o.mesh.stats().closed {
                        problems.push(format!("{case} {kind:?}: {odd:?}"));
                    }
                    volume[i] = o.mesh.stats().signed_volume;
                    if i as u64 == roll(3) {
                        last = Some(moved(&o.mesh, &(a_pose.inverse())));
                    }
                }
                Err(e) if e.to_string().contains("Nothing would be left") => {}
                // The check of the kernel's work caught something, instead of handing it on.
                Err(e) if e.to_string().contains("solid kernel cannot") => refused += 1,
                Err(e) => problems.push(format!("{case} {kind:?}: {e}")),
            }
        }
        let [u, d, i] = volume;
        if refused == before && ((u + i - x - y).abs() > 1e-6 || (d + i - x).abs() > 1e-6) {
            problems.push(format!("{case}: {volume:?} from {x} and {y}"));
        }
    }
    assert!(refused * 1000 <= cases, "{refused} refused of {cases}");
    assert!(problems.is_empty(), "{} of {cases}:\n{}", problems.len(), problems.join("\n"));
}
