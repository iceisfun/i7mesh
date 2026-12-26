mod common;
use common::*;
use mesh_core::{ComponentId, DVec3, EdgeId, VertexId};
use mesh_ops::*;
use mesh_topology::{PolyMesh, edge_loop};
use std::f64::consts::PI;

const H: f64 = 0.5;

fn bevel(m: &PolyMesh, edges: &[EdgeId], width: f64, segments: u32) -> OpResult {
    bevel_edges(m, edges, &BevelEdges { width, segments })
}
fn all_edges(m: &PolyMesh) -> Vec<EdgeId> {
    m.edges().iter().map(|e| e.id).collect()
}
fn rim(m: &PolyMesh, y: f64) -> Vec<EdgeId> {
    let on = |v: VertexId| near(m.position(v).unwrap().y, y);
    m.edges().iter().filter(|e| e.v.iter().all(|v| on(*v)) && e.hard).map(|e| e.id).collect()
}

#[test]
fn bevel_one_edge_of_a_box() {
    let m = cube();
    let e = edge_at(&m, DVec3::new(H, H, H), DVec3::new(H, H, -H));
    let w = 0.2;
    let r = bevel(&m, &[e], w, 1).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.edges().len(), r.mesh.faces().len()), (10, 15, 7));
    assert!(near(r.mesh.stats().signed_volume, 1.0 - w * w / 2.0));
    assert_eq!((r.select.len(), r.map.edges[&e].len()), (1, 2));
    assert!(m.faces().iter().all(|f| r.mesh.face(f.id).is_some()), "faces keep their ids");
    assert_eq!(r.mesh.edges().iter().filter(|e| e.hard).count(), 15);

    let round = bevel(&m, &[e], w, 8).unwrap();
    solid(&m, &round, 2);
    assert_eq!(round.mesh.faces().len(), 6 + 8);
    // Every point of the arc is `w` away from the axis of the rounding.
    let axis = |p: DVec3| ((p.x - (H - w)).powi(2) + (p.y - (H - w)).powi(2)).sqrt();
    for f in face_ids(&round.select) {
        assert!(round.mesh.face(f).unwrap().vertices().all(|v| near(axis(round.mesh.position(v).unwrap()), w)));
    }
    // Smooth across the rounding, creased where it ends.
    let arc_ends = round.mesh.edges().iter().filter(|e| e.hard).count();
    assert_eq!(arc_ends, 11 + 16);
}

#[test]
fn bevel_every_edge_of_a_box() {
    let m = cube();
    let w: f64 = 0.1;
    let r = bevel(&m, &all_edges(&m), w, 1).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.faces().len()), (24, 26));
    let volume = 1.0 - 6.0 * w * w * (1.0 - 2.0 * w) - 8.0 * 5.0 / 6.0 * w.powi(3);
    assert!(near(r.mesh.stats().signed_volume, volume));

    let round = bevel(&m, &all_edges(&m), w, 12).unwrap();
    solid(&m, &round, 2);
    let s = 1.0 - 2.0 * w;
    let ideal = s.powi(3) + 6.0 * s * s * w + 3.0 * PI * w * w * s + 4.0 / 3.0 * PI * w.powi(3);
    assert!((round.mesh.stats().signed_volume - ideal).abs() < 1e-3, "{} {ideal}", round.mesh.stats().signed_volume);
    // Nothing leaves the rounded box.
    for v in round.mesh.vertices() {
        let q = (v.position.abs() - DVec3::splat(H - w)).max(DVec3::ZERO);
        assert!(near(q.length(), w), "{}", v.position);
    }
}

#[test]
fn bevel_two_edges_meeting_in_a_corner() {
    let m = cube();
    let corner = DVec3::splat(H);
    let edges = [edge_at(&m, corner, DVec3::new(H, H, -H)), edge_at(&m, corner, DVec3::new(-H, H, H))];
    for segments in [1, 2, 5] {
        let r = bevel(&m, &edges, 0.1, segments).unwrap();
        solid(&m, &r, 2);
        assert_eq!(r.mesh.faces().len(), 6 + 2 * segments as usize, "the strips meet in one line, without a corner face");
    }
}

#[test]
fn bevel_a_rim_and_its_limit() {
    let n = 40;
    let m = cylinder(n, 2);
    let top = rim(&m, 1.0);
    assert_eq!(top.len(), 40);
    for segments in [1, 3] {
        let r = bevel(&m, &top, 0.2, segments).unwrap();
        solid(&m, &r, 2);
        assert_eq!(r.mesh.faces().len(), m.faces().len() + 40 * segments as usize);
        // The cap steps back by the width everywhere.
        let cap = r.mesh.face(facing(&r.mesh, DVec3::Y)[0]).unwrap();
        let p = r.mesh.face_positions(cap);
        let inner = ((p[0] + p[1]) * 0.5 - DVec3::Y).length();
        assert!(near(inner, (PI / f64::from(n)).cos() - 0.2));
    }
    // The wall below the rim is 1 high.
    let (why, at) = refusal(bevel(&m, &top, 1.5, 1));
    assert!(why.contains("largest valid width is 996.917 mm"), "{why}");
    assert_eq!(at.len(), 40);
    solid(&m, &bevel(&m, &top, 0.996917, 1).unwrap(), 2);
}

#[test]
fn bevel_limits_are_never_applied_silently() {
    let m = cube();
    let (why, at) = refusal(bevel(&m, &all_edges(&m), 0.6, 1));
    assert!(why.contains("499.999 mm") && at.len() == 8, "{why}");
    let e = m.edges()[0].id;
    assert!(refusal(bevel(&m, &[e], 1.0, 1)).0.contains("999.999 mm"));
    assert!(bevel(&m, &[e], 0.0, 1).is_err() && bevel(&m, &[e], f64::NAN, 1).is_err() && bevel(&m, &[e], 0.1, 0).is_err());
    let p = plane(2);
    let open = edge_at(&p, DVec3::new(-1., 0., -1.), DVec3::new(0., 0., -1.));
    assert_eq!(refusal(bevel(&p, &[open], 0.1, 1)).1, [open.into()]);
}

#[test]
fn bevel_inside_a_sheet() {
    let p = plane(4);
    let at = |x: f64, z: f64| DVec3::new(x, 0.0, z);
    // One edge in the middle: both ends keep their vertex and close with a triangle.
    let e = edge_at(&p, at(0., 0.), at(1., 0.));
    for segments in [1, 3] {
        let r = bevel(&p, &[e], 0.2, segments).unwrap();
        sound(&p, &r);
        assert!(near(r.mesh.stats().area, 16.0));
        assert_eq!(r.mesh.faces().len(), 16 + segments as usize + 2);
        assert!(r.mesh.vertex(vertex_at(&p, at(0., 0.))).is_some());
    }
    // A whole loop, border to border.
    let line = edge_loop(&p, e).unwrap();
    assert_eq!(line.len(), 4);
    let r = bevel(&p, &line, 0.2, 2).unwrap();
    sound(&p, &r);
    assert!(near(r.mesh.stats().area, 16.0) && r.mesh.faces().len() == 16 + 8);
    // A plus: four beveled edges in one vertex.
    let plus = [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)].map(|(x, z)| edge_at(&p, at(0., 0.), at(x, z)));
    let r = bevel(&p, &plus, 0.2, 1).unwrap();
    sound(&p, &r);
    assert!(near(r.mesh.stats().area, 16.0));
}

#[test]
fn bevel_keeps_uvs_where_they_are_continuous() {
    let m = uv_from_above(plane(2));
    let e = edge_at(&m, DVec3::ZERO, DVec3::X);
    let r = bevel(&m, &[e], 0.25, 2).unwrap();
    sound(&m, &r);
    uvs_follow_positions(&r.mesh);
    // The islands of a box do not touch, so its strips have no uv.
    let c = cube();
    let r = bevel(&c, &[c.edges()[0].id], 0.25, 1).unwrap();
    let strip = r.mesh.face(face_ids(&r.select)[0]).unwrap();
    assert!(strip.corners().all(|c| c.uv.is_none()));
}

#[test]
fn bevel_vertices_cuts_corners() {
    let m = cube();
    let all: Vec<VertexId> = m.vertices().iter().map(|v| v.id).collect();
    let r = bevel_vertices(&m, &all, 0.25).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.faces().len(), r.select.len()), (24, 14, 8));
    assert!(near(r.mesh.stats().signed_volume, 1.0 - 8.0 * 0.25f64.powi(3) / 6.0));
    let (why, at) = refusal(bevel_vertices(&m, &all, 0.5));
    assert!(why.contains("499.999 mm") && at.len() == 8);
    solid(&m, &bevel_vertices(&m, &all[..1], 0.75).unwrap(), 2);
    let p = plane(1);
    let r = bevel_vertices(&p, &[p.vertices()[0].id], 0.5).unwrap();
    sound(&p, &r);
    assert!(near(r.mesh.stats().area, 0.875) && r.mesh.faces().len() == 1);
}

#[test]
fn loops_are_inserted_across_a_ring() {
    let m = uv_from_above(cylinder(12, 1));
    let e = m.edges().iter().find(|e| {
        let [a, b] = e.v.map(|v| m.position(v).unwrap());
        (a.y - b.y).abs() > 1.0
    });
    let e = *e.unwrap();
    let r = insert_edge_loop(&m, e.id, &InsertEdgeLoop { ratio: 0.25, count: 1 }).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.faces().len(), r.select.len(), r.map.edges[&e.id].len()), (14 + 12, 12, 2));
    let [low, high] = e.v.map(|v| m.position(v).unwrap().y);
    for id in edge_ids(&r.select) {
        for v in r.mesh.edge(id).unwrap().v {
            assert!(near(r.mesh.position(v).unwrap().y, low + 0.25 * (high - low)), "from the lower to the higher vertex id");
        }
    }
    let mut whole = edge_loop(&r.mesh, edge_ids(&r.select)[0]).unwrap();
    let mut picked = edge_ids(&r.select);
    whole.sort();
    picked.sort();
    assert_eq!(whole, picked);
    let r = insert_edge_loop(&m, e.id, &InsertEdgeLoop { ratio: 0.5, count: 3 }).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.faces().len(), r.select.len()), (14 + 36, 36));
    assert!(near(r.mesh.stats().signed_volume, m.stats().signed_volume));
    assert!(insert_edge_loop(&m, e.id, &InsertEdgeLoop { ratio: 1.0, count: 1 }).is_err());
}

#[test]
fn an_open_loop_ends_in_the_next_face() {
    // From the pole triangles of a sphere the ring cannot go on; they become quads.
    let m = Primitive::Sphere { radius: 1.0, segments: 8, rings: 4 }.build().unwrap();
    let equator = m.edges().iter().find(|e| e.v.iter().all(|v| near(m.position(*v).unwrap().y, 0.0))).unwrap().id;
    let r = insert_edge_loop(&m, equator, &InsertEdgeLoop { ratio: 0.5, count: 1 }).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.select.len(), r.mesh.faces().len()), (2, m.faces().len() + 2));
    let spoke = edge_at(&m, DVec3::Y, m.position(m.vertices().iter().rev().nth(1).unwrap().id).unwrap());
    assert!(refusal(insert_edge_loop(&m, spoke, &InsertEdgeLoop { ratio: 0.5, count: 1 })).0.contains("no quad"));
    let p = uv_from_above(plane(3));
    let r = insert_edge_loop(&p, p.edges()[0].id, &InsertEdgeLoop { ratio: 0.3, count: 1 }).unwrap();
    sound(&p, &r);
    uvs_follow_positions(&r.mesh);
    assert_eq!(r.mesh.faces().len(), 12);
}

#[test]
fn split_and_connect() {
    let m = uv_from_above(cube());
    let e = m.edges()[0];
    let r = split_edges(&m, &[e.id], &SplitEdges { ratio: 0.25, count: 1 }).unwrap();
    solid(&m, &r, 2);
    let ComponentId::Vertex(v) = r.select[0] else { panic!() };
    let [a, b] = e.v.map(|v| m.position(v).unwrap());
    assert!(r.mesh.position(v).unwrap().abs_diff_eq(a.lerp(b, 0.25), 1e-12));
    assert!(r.map.edges[&e.id].iter().all(|p| r.mesh.edge(*p).unwrap().hard), "the pieces stay hard");
    let r = split_edges(&m, &all_edges(&m), &SplitEdges { ratio: 0.5, count: 3 }).unwrap();
    solid(&m, &r, 2);
    uvs_follow_positions(&r.mesh);
    assert_eq!(r.mesh.vertices().len(), 8 + 36);

    // Opposite edges of the top, one and three segments.
    let top = |z: f64| edge_at(&m, DVec3::new(-H, H, z), DVec3::new(H, H, z)).into();
    for segments in [1, 3] {
        let r = connect(&m, &[top(H), top(-H)], segments).unwrap();
        solid(&m, &r, 2);
        uvs_follow_positions(&r.mesh);
        assert_eq!((r.select.len(), r.mesh.faces().len()), (segments as usize, 6 + segments as usize));
        for e in edge_ids(&r.select) {
            let [a, b] = r.mesh.edge(e).unwrap().v.map(|v| r.mesh.position(v).unwrap());
            assert!(near(a.x, b.x), "the segments do not cross");
        }
    }
    // Two corners of a face, then all four edges of a face.
    let v = |x, z| vertex_at(&m, DVec3::new(x, H, z)).into();
    let r = connect(&m, &[v(-H, -H), v(H, H)], 1).unwrap();
    solid(&m, &r, 2);
    assert_eq!(r.mesh.faces().len(), 7);
    let side = |x: f64| edge_at(&m, DVec3::new(x, H, H), DVec3::new(x, H, -H)).into();
    let r = connect(&m, &[top(H), top(-H), side(H), side(-H)], 1).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.faces().len(), r.select.len()), (10, 4));
    refusal(connect(&m, &[v(-H, -H), v(H, -H)], 1));
}

#[test]
fn collapse_makes_one_vertex() {
    let m = cube();
    let e = m.edges()[0];
    let r = collapse_edges(&m, &[e.id]).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.faces().len()), (7, 6));
    let mid = (m.position(e.v[0]).unwrap() + m.position(e.v[1]).unwrap()) * 0.5;
    assert_eq!(r.mesh.position(e.v[0]), Some(mid));
    assert_eq!(r.map.resolve(e.v[1].into(), &r.mesh), [e.v[0].into()]);
    assert!(r.map.resolve(e.id.into(), &r.mesh).is_empty());
    // The rim of a cylinder closes to a cone.
    let c = cylinder(12, 1);
    let r = collapse_edges(&c, &rim(&c, 1.0)).unwrap();
    solid(&c, &r, 2);
    assert!(near(r.mesh.stats().signed_volume, c.stats().signed_volume / 3.0));
    assert!(refusal(collapse_edges(&m, &all_edges(&m))).0.contains("no faces"));
}

#[test]
fn dissolve_joins_faces() {
    let p = uv_from_above(plane(2));
    let inner = edge_at(&p, DVec3::ZERO, DVec3::X);
    let r = dissolve(&p, &[inner.into()], true).unwrap();
    sound(&p, &r);
    uvs_follow_positions(&r.mesh);
    // The border vertex at the end was only there for that edge; the hub still has three.
    assert_eq!((r.mesh.faces().len(), r.mesh.vertices().len()), (3, 8));
    assert_eq!(dissolve(&p, &[inner.into()], false).unwrap().mesh.vertices().len(), 9);
    let hub: ComponentId = vertex_at(&p, DVec3::ZERO).into();
    for (clean, left) in [(false, 8), (true, 4)] {
        let r = dissolve(&p, &[hub], clean).unwrap();
        sound(&p, &r);
        assert_eq!((r.mesh.faces().len(), r.mesh.vertices().len()), (1, left));
        assert!(near(r.mesh.stats().area, 4.0));
        assert_eq!(r.select, [ComponentId::Face(p.faces()[0].id)]);
        assert!(p.faces().iter().all(|f| r.map.resolve(f.id.into(), &r.mesh) == r.select));
    }

    // Inserting a loop and dissolving it with cleaning gives the old mesh back, up to ids.
    let c = cylinder(12, 1);
    let seed = c.edges().iter().find(|e| !e.hard).unwrap().id;
    let cut = insert_edge_loop(&c, seed, &InsertEdgeLoop { ratio: 0.3, count: 1 }).unwrap();
    let back = dissolve(&cut.mesh, &cut.select, true).unwrap();
    solid(&cut.mesh, &back, 2);
    assert_eq!((back.mesh.vertices().len(), back.mesh.edges().len(), back.mesh.faces().len()), (24, 36, 14));
    let piece = cut.map.edges[&seed][0];
    assert_eq!(back.map.resolve(piece.into(), &back.mesh).len(), 1, "both halves lead to the joined edge");

    // A vertex on an edge just leaves it.
    let m = cube();
    let split = split_edges(&m, &[m.edges()[0].id], &SplitEdges { ratio: 0.5, count: 1 }).unwrap();
    let r = dissolve(&split.mesh, &split.select, false).unwrap();
    solid(&split.mesh, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.faces().len()), (8, 6));
    assert!(r.mesh.edges().iter().all(|e| e.hard));
}

#[test]
fn dissolve_refuses_outlines_that_are_not_simple() {
    let p = plane(3);
    let middle = p.faces().iter().find(|f| p.face_center(f).length() < 0.1).unwrap().id;
    // All faces around the middle one: joined, they would be a ring.
    let around: Vec<ComponentId> = p
        .edges()
        .iter()
        .filter(|e| {
            let faces = p.adjacency().edge_uses(e.id).to_vec();
            faces.len() == 2 && faces.iter().all(|u| u.face != middle)
        })
        .map(|e| e.id.into())
        .collect();
    assert_eq!(around.len(), 8);
    refusal(dissolve(&p, &around, true));
    let c = cube();
    assert!(
        refusal(dissolve(&c, &all_edges(&c).into_iter().map(ComponentId::from).collect::<Vec<_>>(), true)).0.contains("whole")
    );
    let open = p.edges().iter().find(|e| p.adjacency().is_border(e.id)).unwrap().id;
    refusal(dissolve(&p, &[open.into()], true));
}

#[test]
fn slide_moves_a_loop_along_its_sides() {
    let p = uv_from_above(plane(4));
    let e = edge_at(&p, DVec3::ZERO, DVec3::X);
    let line = edge_loop(&p, e).unwrap();
    let z = |f: f64| {
        let r = slide_edges(&p, &line, f).unwrap();
        r.mesh.check().unwrap();
        uvs_follow_positions(&r.mesh);
        let z: Vec<f64> = line.iter().flat_map(|e| p.edge(*e).unwrap().v).map(|v| r.mesh.position(v).unwrap().z).collect();
        assert!(z.iter().all(|x| near(*x, z[0])), "{z:?}");
        z[0]
    };
    assert!(near(z(0.25), -z(-0.25)) && near(z(0.25).abs(), 0.25) && z(0.0) == 0.0);
    let c = cylinder(12, 2);
    let ring = c.edges().iter().find(|e| e.v.iter().all(|v| near(c.position(*v).unwrap().y, 0.0))).unwrap().id;
    let r = slide_edges(&c, &edge_loop(&c, ring).unwrap(), 0.5).unwrap();
    solid(&c, &r, 2);
    assert!(near(r.mesh.stats().signed_volume, c.stats().signed_volume));
    assert!(slide_edges(&p, &line, 1.5).is_err());
    assert_eq!(slide_edges(&p, &line, 1.0).unwrap().diagnostics.len(), 1);
}

#[test]
fn extrude_open_edges() {
    let p = plane(2);
    let border: Vec<EdgeId> = p.edges().iter().map(|e| e.id).filter(|e| p.adjacency().is_border(*e)).collect();
    let r = extrude_edges(&p, &border, DVec3::new(0.0, -1.0, 0.0), 2).unwrap();
    sound(&p, &r);
    let s = r.mesh.stats();
    assert_eq!((s.faces, s.border_edges, r.select.len()), (4 + 16, 8, 8));
    let closed = fill_holes(&r.mesh, &edge_ids(&r.select)).unwrap();
    solid(&r.mesh, &closed, 2);
    assert!(near(closed.mesh.stats().signed_volume, 4.0));
    let inner = edge_at(&p, DVec3::ZERO, DVec3::X);
    assert_eq!(refusal(extrude_edges(&p, &[inner], DVec3::Y, 1)).1, [inner.into()]);

    // Two faces that touch in one vertex: the strips stay apart there.
    let q = [DVec3::ZERO, DVec3::X, DVec3::Y, -DVec3::X, -DVec3::Y];
    let bow = PolyMesh::from_polygons(&q, &[vec![0, 1, 2], vec![0, 3, 4]]).unwrap();
    let r = extrude_edges(&bow, &all_edges(&bow), DVec3::Z, 1).unwrap();
    r.mesh.check().unwrap();
    assert_eq!(r.mesh.vertices().len(), 5 + 6);
}

#[test]
fn holes_are_filled() {
    let c = Primitive::Cylinder { radius: 1.0, height: 2.0, segments: 16, sub_height: 1, cap_rings: 0 }.build().unwrap();
    let r = fill_holes(&c, &[]).unwrap();
    solid(&c, &r, 2);
    assert_eq!((r.select.len(), r.mesh.edges().iter().filter(|e| e.hard).count()), (2, 32));
    let one = c.edges().iter().find(|e| c.adjacency().is_border(e.id)).unwrap().id;
    assert_eq!(fill_holes(&c, &[one]).unwrap().mesh.stats().border_edges, 16);
    let m = cube();
    let same = fill_holes(&m, &[]).unwrap();
    assert!(same.mesh == m && same.diagnostics.len() == 1);
    refusal(fill_holes(&m, &[m.edges()[0].id]));
}

#[test]
fn bridging_two_openings() {
    // Two boxes in one mesh with the facing sides removed.
    let m = cube();
    let (both, maps) =
        combine(&[(&m, mesh_core::DAffine3::IDENTITY), (&m, mesh_core::DAffine3::from_translation(DVec3::new(3.0, 0.0, 0.0)))])
            .unwrap();
    let side = |n: DVec3, part: usize| maps[part].faces[&facing(&m, n)[0]][0].into();
    let open = delete_components(&both, &[side(DVec3::X, 0), side(DVec3::NEG_X, 1)]).unwrap().mesh;
    let rims: Vec<EdgeId> = open.edges().iter().map(|e| e.id).filter(|e| open.adjacency().is_border(*e)).collect();
    assert_eq!(rims.len(), 8);
    let r = bridge_edges(&open, &rims, &BridgeEdges { divisions: 3, twist: 0 }).unwrap();
    solid(&open, &r, 2);
    assert_eq!((r.select.len(), r.mesh.stats().shells), (12, 1));
    assert!(near(r.mesh.stats().signed_volume, 4.0), "a straight tube: the nearest vertices are joined");
    let twisted = bridge_edges(&open, &rims, &BridgeEdges { divisions: 3, twist: 1 }).unwrap();
    solid(&open, &twisted, 2);
    assert!(twisted.mesh.stats().signed_volume < 3.9);

    // Two open strips.
    let (sheets, maps) = combine(&[
        (&plane(2), mesh_core::DAffine3::IDENTITY),
        (&plane(2), mesh_core::DAffine3::from_translation(DVec3::new(3.0, 0.0, 0.0))),
    ])
    .unwrap();
    let _ = maps;
    let on = |x: f64| {
        let at = move |v: VertexId, m: &PolyMesh| near(m.position(v).unwrap().x, x);
        sheets.edges().iter().filter(|e| e.v.iter().all(|v| at(*v, &sheets))).map(|e| e.id).collect::<Vec<_>>()
    };
    let gap = [on(1.0), on(2.0)].concat();
    let r = bridge_edges(&sheets, &gap, &BridgeEdges { divisions: 1, twist: 0 }).unwrap();
    sound(&sheets, &r);
    assert!(near(r.mesh.stats().area, 10.0));
    assert!(r.mesh.faces().iter().all(|f| r.mesh.face_normal(f).y > 0.99));
    assert!(refusal(bridge_edges(&sheets, &gap[..3], &BridgeEdges { divisions: 1, twist: 0 })).0.contains("do not match"));
    refusal(bridge_edges(&sheets, &on(1.0), &BridgeEdges { divisions: 1, twist: 0 }));
}
