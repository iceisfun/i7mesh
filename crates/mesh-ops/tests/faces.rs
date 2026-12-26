mod common;
use common::*;
use mesh_core::{ComponentId, DVec3, FaceId};
use mesh_ops::*;
use mesh_topology::{Convert, PolyMesh, convert, perimeter_edges};

fn up(distance: f64) -> ExtrudeFaces {
    ExtrudeFaces { distance, offset: 0.0, divisions: 1, keep_together: true, direction: None }
}

#[test]
fn extrude_one_face_and_repeat() {
    let m = cube();
    let top = facing(&m, DVec3::Y);
    let r = extrude_faces(&m, &top, &up(0.5)).unwrap();
    solid(&m, &r, 2);
    assert_eq!((r.mesh.vertices().len(), r.mesh.edges().len(), r.mesh.faces().len()), (12, 20, 10));
    assert!(near(r.mesh.stats().signed_volume, 1.5));
    assert_eq!(face_ids(&r.select), top, "the cap keeps the id");
    // Repeating continues from the selected cap.
    let again = extrude_faces(&r.mesh, &face_ids(&r.select), &up(0.5)).unwrap();
    solid(&r.mesh, &again, 2);
    assert!(near(again.mesh.stats().signed_volume, 2.0) && near(again.mesh.bounds().max.y, 1.5));
    assert!(near(m.stats().signed_volume, 1.0), "the input is untouched");
}

#[test]
fn extrude_two_faces_together_or_apart() {
    let m = boxed(2.0, 1.0, 1.0, [2, 1, 1]);
    let top = facing(&m, DVec3::Y);
    assert_eq!(top.len(), 2);
    let r = extrude_faces(&m, &top, &up(1.0)).unwrap();
    solid(&m, &r, 2);
    assert_eq!(r.mesh.faces().len(), 10 + 6, "walls only around the region");
    assert!(near(r.mesh.stats().signed_volume, 4.0));
    // The edge between the caps moved with them and is found through the map.
    let middle = edge_at(&m, DVec3::new(0.0, 0.5, 0.5), DVec3::new(0.0, 0.5, -0.5));
    let moved = r.map.resolve(middle.into(), &r.mesh);
    assert!(matches!(moved[..], [ComponentId::Edge(e)] if near(r.mesh.position(r.mesh.edge(e).unwrap().v[0]).unwrap().y, 1.5)));

    let apart = extrude_faces(&m, &top, &ExtrudeFaces { keep_together: false, offset: 0.1, ..up(1.0) }).unwrap();
    solid(&m, &apart, 2);
    assert_eq!(apart.mesh.faces().len(), 10 + 8);
}

#[test]
fn extrude_around_a_corner_a_ring_and_an_inner_vertex() {
    let m = cube();
    let two = [facing(&m, DVec3::Y)[0], facing(&m, DVec3::X)[0]];
    let r = extrude_faces(&m, &two, &up(0.2)).unwrap();
    solid(&m, &r, 2);
    // The region moves along its common direction, without tearing.
    assert!(near(r.mesh.bounds().max.y, 0.5 + 0.2 / 2f64.sqrt()));

    // A ring of faces has two outlines.
    let p = plane(3);
    let ring: Vec<FaceId> = p.faces().iter().filter(|f| p.face_center(f).length() > 0.1).map(|f| f.id).collect();
    let r = extrude_faces(&p, &ring, &up(1.0)).unwrap();
    sound(&p, &r);
    assert_eq!((ring.len(), r.mesh.faces().len()), (8, 9 + 12 + 4));

    // 2 x 2 faces: the vertex in the middle keeps its id and moves.
    let p = plane(2);
    let all: Vec<FaceId> = p.faces().iter().map(|f| f.id).collect();
    let hub = vertex_at(&p, DVec3::ZERO);
    let r = extrude_faces(&p, &all, &up(1.0)).unwrap();
    sound(&p, &r);
    assert_eq!(r.mesh.position(hub), Some(DVec3::Y));
    assert_eq!((r.mesh.vertices().len(), r.mesh.stats().border_edges), (9 + 8, 8));
}

#[test]
fn faces_that_touch_in_a_point_get_their_own_corners() {
    let p = plane(2);
    let across: Vec<FaceId> = p.faces().iter().filter(|f| p.face_center(f).x * p.face_center(f).z > 0.0).map(|f| f.id).collect();
    let r = extrude_faces(&p, &across, &up(1.0)).unwrap();
    sound(&p, &r);
    assert_eq!((across.len(), r.mesh.vertices().len()), (2, 9 + 8));
}

#[test]
fn extrude_with_divisions_offset_and_negative_distance() {
    let m = cube();
    let top = facing(&m, DVec3::Y);
    let r = extrude_faces(&m, &top, &ExtrudeFaces { offset: 0.25, divisions: 4, ..up(1.0) }).unwrap();
    solid(&m, &r, 2);
    assert_eq!(r.mesh.faces().len(), 6 + 16);
    // A frustum from 1 x 1 to 0.5 x 0.5.
    assert!(near(r.mesh.stats().signed_volume, 1.0 + (1.0 + 0.25 + 0.5) / 3.0));
    let pocket = extrude_faces(&m, &top, &ExtrudeFaces { offset: 0.25, ..up(0.0) }).unwrap();
    let r = extrude_faces(&pocket.mesh, &top, &up(-0.5)).unwrap();
    solid(&pocket.mesh, &r, 2);
    assert!(near(r.mesh.stats().signed_volume, 1.0 - 0.125));
    let along = extrude_faces(&m, &top, &ExtrudeFaces { direction: Some(DVec3::new(3.0, 4.0, 0.0)), ..up(1.0) }).unwrap();
    solid(&m, &along, 2);
    assert!(near(along.mesh.bounds().max.x, 1.1) && near(along.mesh.bounds().max.y, 1.3));
}

#[test]
fn a_drag_can_start_at_zero() {
    let m = cube();
    let r = extrude_faces(&m, &facing(&m, DVec3::Y), &up(0.0)).unwrap();
    r.mesh.check().unwrap();
    assert_eq!(r.mesh.faces().len(), 10);
    assert!(r.mesh.stats().closed);
    inset_faces(&m, &facing(&m, DVec3::Y), &InsetFaces { amount: 0.0, keep_together: true }).unwrap().mesh.check().unwrap();
}

#[test]
fn extrude_refuses_what_it_cannot_do() {
    let m = cube();
    let all: Vec<FaceId> = m.faces().iter().map(|f| f.id).collect();
    let (why, at) = refusal(extrude_faces(&m, &all, &up(1.0)));
    assert!(why.contains("whole closed shell") && at.len() == 6);
    let apart = extrude_faces(&m, &all, &ExtrudeFaces { keep_together: false, ..up(1.0) }).unwrap();
    solid(&m, &apart, 2);
    assert_eq!(apart.mesh.faces().len(), 30);

    let mut flipped = plane(2);
    flipped.flip_face(FaceId(1)).unwrap();
    let ids: Vec<FaceId> = flipped.faces().iter().map(|f| f.id).collect();
    assert!(refusal(extrude_faces(&flipped, &ids, &up(1.0))).0.contains("disagree"));

    let top = facing(&m, DVec3::Y);
    assert!(matches!(extrude_faces(&m, &[], &up(1.0)), Err(OpError::EmptyInput(_))));
    assert!(extrude_faces(&m, &[FaceId(99)], &up(1.0)).is_err());
    assert!(extrude_faces(&m, &top, &up(f64::NAN)).is_err());
    assert!(extrude_faces(&m, &top, &ExtrudeFaces { divisions: 0, ..up(1.0) }).is_err());
    assert!(extrude_faces(&m, &top, &ExtrudeFaces { direction: Some(DVec3::ZERO), ..up(1.0) }).is_err());
}

#[test]
fn extruded_edges_are_hard_where_they_crease() {
    let p = plane(3);
    let middle = p.faces().iter().find(|f| p.face_center(f).length() < 0.1).unwrap().id;
    let r = extrude_faces(&p, &[middle], &up(1.0)).unwrap();
    assert_eq!(r.mesh.edges().iter().filter(|e| e.hard).count(), 12);
    let flat = inset_faces(&p, &[middle], &InsetFaces { amount: 0.2, keep_together: true }).unwrap();
    assert_eq!(flat.mesh.edges().iter().filter(|e| e.hard).count(), 0);
}

#[test]
fn inset_keeps_a_border_of_even_width() {
    let m = uv_from_above(boxed(2.0, 1.0, 1.0, [1, 1, 1]));
    let top = facing(&m, DVec3::Y);
    let r = inset_faces(&m, &top, &InsetFaces { amount: 0.2, keep_together: true }).unwrap();
    solid(&m, &r, 2);
    uvs_follow_positions(&r.mesh);
    let area = r.mesh.face_area_vector(r.mesh.face(top[0]).unwrap()).length();
    assert!(near(area, 1.6 * 0.6));
    assert!(near(r.mesh.stats().signed_volume, 2.0));

    let wide = boxed(2.0, 1.0, 1.0, [2, 1, 1]);
    let top = facing(&wide, DVec3::Y);
    let area = |keep_together| {
        let r = inset_faces(&wide, &top, &InsetFaces { amount: 0.1, keep_together }).unwrap();
        solid(&wide, &r, 2);
        top.iter().map(|f| r.mesh.face_area_vector(r.mesh.face(*f).unwrap()).length()).sum::<f64>()
    };
    assert!(near(area(true), 1.8 * 0.8) && near(area(false), 2.0 * 0.64));
}

#[test]
fn an_inset_that_is_too_large_names_the_face_and_the_limit() {
    let m = boxed(2.0, 1.0, 0.01, [1, 1, 1]);
    let top = facing(&m, DVec3::Y);
    let (why, at) = refusal(inset_faces(&m, &top, &InsetFaces { amount: 0.006, keep_together: true }));
    assert!(why.contains("4.999 mm"), "{why}");
    assert_eq!(at, [top[0].into()]);
    inset_faces(&m, &top, &InsetFaces { amount: 0.004999, keep_together: true }).unwrap();
    assert!(inset_faces(&m, &top, &InsetFaces { amount: -0.1, keep_together: true }).is_err());
}

/// An L-shaped prism: a reflex corner that an inset must respect.
fn ell() -> PolyMesh {
    let outline = [(0., 0.), (3., 0.), (3., 1.), (1., 1.), (1., 3.), (0., 3.)];
    let p: Vec<DVec3> = outline.iter().map(|(x, z)| DVec3::new(*x, 0.0, -*z)).collect();
    let m = PolyMesh::from_polygons(&p, &[(0..6).collect()]).unwrap();
    let r = extrude_faces(&m, &[FaceId(1)], &up(1.0)).unwrap();
    let r = fill_holes(&r.mesh, &[]).unwrap();
    assert!(r.mesh.stats().closed && near(r.mesh.stats().signed_volume, 5.0));
    r.mesh
}

#[test]
fn concave_faces_inset_and_limit() {
    let m = ell();
    let top = facing(&m, DVec3::Y);
    let r = inset_faces(&m, &top, &InsetFaces { amount: 0.25, keep_together: true }).unwrap();
    solid(&m, &r, 2);
    let area = r.mesh.face_area_vector(r.mesh.face(top[0]).unwrap()).length();
    assert!(near(area, 2.5 * 0.5 + 0.5 * 2.0));
    assert!(refusal(inset_faces(&m, &top, &InsetFaces { amount: 0.6, keep_together: true })).0.contains("499.999 mm"));
}

#[test]
fn poke_makes_a_fan() {
    let m = uv_from_above(cube());
    let top = facing(&m, DVec3::Y);
    let r = poke_faces(&m, &top, 0.5).unwrap();
    solid(&m, &r, 2);
    uvs_follow_positions(&r.mesh);
    assert_eq!((r.select.len(), r.map.faces[&top[0]].len(), r.map.faces[&top[0]][0]), (4, 4, top[0]));
    assert!(near(r.mesh.stats().signed_volume, 1.0 + 0.5 / 3.0));
    let l = ell();
    assert_eq!(refusal(poke_faces(&l, &facing(&l, DVec3::Y), 0.0)).1.len(), 1);
}

#[test]
fn detach_and_extract() {
    let m = boxed(2.0, 1.0, 1.0, [2, 1, 1]);
    let top = facing(&m, DVec3::Y);
    let r = detach_faces(&m, &top, true).unwrap();
    sound(&m, &r);
    let s = r.mesh.stats();
    assert_eq!((s.shells, s.border_edges, s.vertices), (2, 12, 12 + 6));
    let s = detach_faces(&m, &top, false).unwrap().mesh.stats();
    assert_eq!((s.shells, s.vertices), (3, 12 + 8));
    // Every face on its own: nothing is left at the old corners but the first of them.
    let all: Vec<FaceId> = m.faces().iter().map(|f| f.id).collect();
    let s = detach_faces(&m, &all, false).unwrap().mesh.stats();
    assert_eq!((s.shells, s.vertices), (10, 40));
    let same = detach_faces(&m, &all, true).unwrap();
    assert!(same.mesh == m && same.diagnostics.len() == 1);

    let (part, rest) = extract_faces(&m, &top, false).unwrap();
    assert_eq!((part.mesh.faces().len(), part.mesh.vertices().len()), (2, 6));
    assert_eq!((rest.faces().len(), rest.vertices().len()), (8, 12));
    assert_eq!(part.mesh.marks(), m.marks(), "ids stay unique across both");
    assert!(extract_faces(&m, &top, true).unwrap().1 == m);
}

#[test]
fn triangles_and_back() {
    let m = uv_from_above(boxed(2.0, 1.0, 1.0, [4, 2, 2]));
    let t = triangulate_faces(&m, &[]).unwrap();
    solid(&m, &t, 2);
    uvs_follow_positions(&t.mesh);
    assert_eq!(t.mesh.faces().len(), 2 * m.faces().len());
    assert!(near(t.mesh.stats().signed_volume, 2.0));
    let q = quadrangulate_faces(&t.mesh, &[], 0.1).unwrap();
    solid(&t.mesh, &q, 2);
    assert_eq!(q.mesh.stats().corners, m.stats().corners);
    uvs_follow_positions(&q.mesh);
    assert_eq!(triangulate_faces(&t.mesh, &[]).unwrap().diagnostics.len(), 1);

    // Pairs do not close over a crease, a seam or a material border.
    let c = triangulate_faces(&cube(), &[]).unwrap().mesh;
    assert_eq!(quadrangulate_faces(&c, &[], 3.0).unwrap().mesh.faces().len(), 6);
    let mut two = triangulate_faces(&plane(1), &[]).unwrap().mesh;
    two.set_material(FaceId(1), 1).unwrap();
    assert!(quadrangulate_faces(&two, &[], 1.0).unwrap().mesh == two);

    let cap = cylinder(40, 1);
    let r = triangulate_faces(&cap, &facing(&cap, DVec3::Y)).unwrap();
    solid(&cap, &r, 2);
    assert_eq!(r.select.len(), 38);
}

#[test]
fn cut_across_faces_and_through_one() {
    let m = uv_from_above(plane(2));
    let e = |a: (f64, f64), b: (f64, f64)| edge_at(&m, DVec3::new(a.0, 0.0, a.1), DVec3::new(b.0, 0.0, b.1));
    let left = CutPoint::Edge { edge: e((-1., -1.), (-1., 0.)), t: 0.5 };
    let middle = CutPoint::Edge { edge: e((0., -1.), (0., 0.)), t: 0.5 };
    let right = CutPoint::Edge { edge: e((1., -1.), (1., 0.)), t: 0.5 };
    let r = cut_path(&m, &[left, middle, right]).unwrap();
    sound(&m, &r);
    uvs_follow_positions(&r.mesh);
    assert_eq!((r.mesh.faces().len(), r.mesh.vertices().len(), r.select.len()), (6, 12, 2));
    assert!(near(r.mesh.stats().area, 4.0));

    // A pocket: in through one edge, around inside the face, out through the same edge.
    let face = m.faces().iter().find(|f| m.face_center(f).abs_diff_eq(DVec3::new(-0.5, 0.0, -0.5), 1e-9)).unwrap().id;
    let inside = |x, z| CutPoint::Face { face, position: DVec3::new(x, 0.0, z) };
    let edge = e((-1., -1.), (-1., 0.));
    let path = [CutPoint::Edge { edge, t: 0.25 }, inside(-0.5, -0.25), inside(-0.5, -0.75), CutPoint::Edge { edge, t: 0.75 }];
    let r = cut_path(&m, &path).unwrap();
    sound(&m, &r);
    uvs_follow_positions(&r.mesh);
    assert_eq!((r.mesh.faces().len(), r.select.len(), r.map.faces[&face].len()), (5, 3, 2));

    // Corner to corner twice through one face, over a vertex.
    let v = |x, z| CutPoint::Vertex(vertex_at(&m, DVec3::new(x, 0.0, z)));
    let r = cut_path(&m, &[v(-1., -1.), v(0., 0.), v(1., 1.)]).unwrap();
    sound(&m, &r);
    assert_eq!((r.mesh.faces().len(), r.mesh.vertices().len()), (6, 9));
    assert!(refusal(cut_path(&m, &[v(-1., -1.), v(1., 1.)])).0.contains("do not share a face"));
    assert!(refusal(cut_path(&m, &[v(-1., -1.), inside(-0.5, -0.5)])).0.contains("starts and ends"));
    assert!(cut_path(&m, &[v(0., 0.)]).is_err());
}

#[test]
fn regions_of_a_sphere_extrude_cleanly() {
    let m = Primitive::Sphere { radius: 1.0, segments: 16, rings: 8 }.build().unwrap();
    let pole = [vertex_at(&m, DVec3::Y).into()];
    let cap = convert(&m, &pole, mesh_core::ComponentKind::Face, Convert::Touched).unwrap();
    let cap = face_ids(&cap);
    let rim = perimeter_edges(&m, &cap).unwrap().len();
    for keep_together in [true, false] {
        let r = extrude_faces(&m, &cap, &ExtrudeFaces { distance: 0.3, offset: 0.02, keep_together, ..up(0.0) }).unwrap();
        solid(&m, &r, 2);
        assert_eq!(r.mesh.faces().len(), m.faces().len() + if keep_together { rim } else { 3 * cap.len() });
    }
}

/// Distance of a point from the surface of a mesh.
fn off_surface(m: &PolyMesh, p: DVec3) -> f64 {
    let mut best = f64::INFINITY;
    for f in m.faces() {
        let at = m.face_positions(f);
        for t in mesh_topology::triangulate_face(m, f) {
            let [a, b, c] = t.map(|i| at[i]);
            let n = (b - a).cross(c - a).normalize();
            let inside = [(a, b), (b, c), (c, a)].iter().all(|(a, b)| (*b - *a).cross(p - *a).dot(n) >= -1e-12);
            if inside {
                best = best.min((p - a).dot(n).abs());
            }
            for (a, b) in [(a, b), (b, c), (c, a)] {
                let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                best = best.min(p.distance(a.lerp(b, t)));
            }
        }
    }
    best
}

/// An inset, with every new vertex on the old surface.
fn inset_on_surface(m: &PolyMesh, faces: &[FaceId], amount: f64) -> OpOutput {
    let r = inset_faces(m, faces, &InsetFaces { amount, keep_together: true }).unwrap();
    solid(m, &r, 2);
    for v in r.mesh.vertices().iter().filter(|v| m.vertex(v.id).is_none()) {
        assert!(off_surface(m, v.position) < 1e-9, "vertex {} at {}", v.id, v.position);
    }
    r
}

/// The two faces of the edge between these points.
fn beside(m: &PolyMesh, a: DVec3, b: DVec3) -> Vec<FaceId> {
    m.adjacency().edge_uses(edge_at(m, a, b)).iter().map(|u| u.face).collect()
}

/// The same volume, and every old face still in its plane.
fn same_solid(m: &PolyMesh, r: &OpOutput) {
    assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
    assert!(near(r.mesh.stats().signed_volume, m.stats().signed_volume), "{:?}", r.mesh.stats());
    for f in m.faces() {
        assert!(r.mesh.face_normal(r.mesh.face(f.id).unwrap()).abs_diff_eq(m.face_normal(f), 1e-9), "face {}", f.id);
    }
}

#[test]
fn an_inset_over_one_crease_changes_no_plane() {
    // Two sides of a cone: the border meets at the apex.
    let cone = Primitive::Cone { radius: 1.0, height: 2.0, segments: 6, sub_height: 1, cap_rings: 1 }.build().unwrap();
    let apex = DVec3::Y;
    let foot = cone.vertices().iter().find(|v| v.position.y < 0.0).unwrap().position;
    let sides = beside(&cone, apex, foot);
    let r = inset_on_surface(&cone, &sides, 0.1);
    same_solid(&cone, &r);
    // The outline is 0.1 away from the old one everywhere.
    let hub = r.mesh.vertices().iter().filter(|v| cone.vertex(v.id).is_none()).map(|v| v.position);
    let top = hub.max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    for f in &sides {
        let p = cone.face_positions(cone.face(*f).unwrap());
        let other = *p.iter().find(|p| p.y < 0.0 && !p.abs_diff_eq(foot, 1e-9)).unwrap();
        let along = (other - apex).normalize();
        assert!(near((top - apex).reject_from_normalized(along).length(), 0.1), "{top}");
    }

    // The base and a side meet their crease at different angles: still no plane changes.
    let next = cone.vertices().iter().filter(|v| v.position.y < 0.0 && v.position != foot);
    let next = next.min_by(|a, b| a.position.distance(foot).total_cmp(&b.position.distance(foot))).unwrap().position;
    same_solid(&cone, &inset_on_surface(&cone, &beside(&cone, foot, next), 0.05));

    // Neighbours on a hipped roof.
    let house = poke_faces(&cube(), &facing(&cube(), DVec3::Y), 0.4).unwrap().mesh;
    let roof = beside(&house, DVec3::Y * 0.9, DVec3::splat(0.5));
    let r = inset_on_surface(&house, &roof, 0.05);
    same_solid(&house, &r);
    let x = ExtrudeFaces { offset: 0.05, ..up(0.0) };
    assert!(near(extrude_faces(&house, &roof, &x).unwrap().mesh.stats().signed_volume, r.mesh.stats().signed_volume));

    // Four faces around a vertex of a sphere: a crease at every point of the outline.
    let ball = Primitive::Sphere { radius: 1.0, segments: 8, rings: 5 }.build().unwrap();
    let v = ball.vertices().iter().find(|v| (0.1..0.9).contains(&v.position.y)).unwrap().id;
    let four = face_ids(&convert(&ball, &[v.into()], mesh_core::ComponentKind::Face, Convert::Touched).unwrap());
    assert_eq!(four.len(), 4);
    same_solid(&ball, &inset_on_surface(&ball, &four, 0.03));
}

#[test]
fn an_inset_over_several_creases_stays_on_the_surface() {
    // Three sides of a cone, and three of the four faces around a vertex of a sphere.
    let cone = Primitive::Cone { radius: 1.0, height: 2.0, segments: 6, sub_height: 1, cap_rings: 1 }.build().unwrap();
    let mut sides: Vec<FaceId> = cone.faces().iter().filter(|f| cone.face_normal(f).y > 0.0).map(|f| f.id).collect();
    sides.truncate(3);
    let r = inset_on_surface(&cone, &sides, 0.05);
    // One vertex cannot stay in three planes. That is said, with the place.
    assert!((r.mesh.stats().signed_volume / cone.stats().signed_volume - 1.0).abs() < 0.01);
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!((r.diagnostics[0].at.as_slice(), r.diagnostics[0].warning), (&[vertex_at(&cone, DVec3::Y).into()][..], false));
    let ball = Primitive::Sphere { radius: 1.0, segments: 16, rings: 8 }.build().unwrap();
    let v = ball.vertices().iter().find(|v| (0.1..0.9).contains(&v.position.y)).unwrap().id;
    let mut three = face_ids(&convert(&ball, &[v.into()], mesh_core::ComponentKind::Face, Convert::Touched).unwrap());
    three.pop();
    inset_on_surface(&ball, &three, 0.05);
    // Faces that are not quite flat themselves.
    let soft = subdivide(&cube(), 2).unwrap().mesh;
    let v = soft.vertices().iter().find(|v| soft.adjacency().vertex_faces(v.id).len() == 4 && v.position.y > 0.2).unwrap().id;
    let mut some = face_ids(&convert(&soft, &[v.into()], mesh_core::ComponentKind::Face, Convert::Touched).unwrap());
    for _ in 0..2 {
        let r = inset_faces(&soft, &some, &InsetFaces { amount: 0.01, keep_together: true }).unwrap();
        solid(&soft, &r, 2);
        assert!((r.mesh.stats().signed_volume / soft.stats().signed_volume - 1.0).abs() < 1e-3);
        some.pop();
    }
}

#[test]
fn a_flat_region_keeps_an_even_border_at_every_corner() {
    // Three of four squares: an L whose inner corner has edges on both sides.
    let p = plane(2);
    let ell: Vec<FaceId> = p.faces().iter().map(|f| f.id).take(3).collect();
    let r = inset_faces(&p, &ell, &InsetFaces { amount: 0.1, keep_together: true }).unwrap();
    sound(&p, &r);
    let area: f64 = ell.iter().map(|f| r.mesh.face_area_vector(r.mesh.face(*f).unwrap()).length()).sum();
    assert!(near(area, 1.8 * 1.8 - 1.0), "{area}");
}
