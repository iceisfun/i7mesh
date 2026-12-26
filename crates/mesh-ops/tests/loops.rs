//! Edge loops, rings and rows on what the operations make. A loop goes on only through vertices with
//! four edges, a ring and a row of faces only through four-sided faces.

mod common;
use common::*;
use mesh_core::{ComponentId, DVec3, EdgeId};
use mesh_ops::*;
use mesh_topology::*;
use std::collections::{BTreeMap, HashSet};

/// How many edges have a loop, or a ring, of each length.
fn lengths(m: &PolyMesh, of: fn(&PolyMesh, EdgeId) -> Result<Vec<EdgeId>, TopoError>) -> Vec<(usize, usize)> {
    let mut all = BTreeMap::new();
    for e in m.edges() {
        let path = of(m, e.id).unwrap();
        assert!(path.contains(&e.id) && path.iter().collect::<HashSet<_>>().len() == path.len());
        *all.entry(path.len()).or_default() += 1;
    }
    all.into_iter().collect()
}
fn loops(m: &PolyMesh) -> Vec<(usize, usize)> {
    lengths(m, edge_loop)
}
fn rings(m: &PolyMesh) -> Vec<(usize, usize)> {
    lengths(m, edge_ring)
}

fn made(p: Primitive) -> PolyMesh {
    p.build().unwrap()
}
fn sphere(segments: u32, rings: u32) -> PolyMesh {
    made(Primitive::Sphere { radius: 1.0, segments, rings })
}
fn torus() -> PolyMesh {
    made(Primitive::Torus { radius: 1.0, section_radius: 0.3, segments: 12, sides: 8 })
}
fn capped(cap_rings: u32) -> PolyMesh {
    made(Primitive::Cylinder { radius: 1.0, height: 2.0, segments: 8, sub_height: 1, cap_rings })
}
fn raised(m: &PolyMesh) -> PolyMesh {
    let x = ExtrudeFaces { distance: 1.0, offset: 0.0, divisions: 1, keep_together: true, direction: None };
    extrude_faces(m, &facing(m, DVec3::Y), &x).unwrap().mesh
}
fn inset(m: &PolyMesh) -> PolyMesh {
    inset_faces(m, &facing(m, DVec3::Y), &InsetFaces { amount: 0.2, keep_together: true }).unwrap().mesh
}
fn rounded(edges: &[EdgeId], segments: u32) -> PolyMesh {
    bevel_edges(&cube(), edges, &BevelEdges { width: 0.2, segments }).unwrap().mesh
}

#[test]
fn loops_and_rings_of_primitives() {
    // Three edges in every corner: no loops, but the rings run around.
    assert_eq!((loops(&cube()), rings(&cube())), (vec![(1, 12)], vec![(4, 12)]));
    // The outline of the box is cut at its corners; the lines between them go all around.
    assert_eq!(loops(&boxed(1.0, 1.0, 1.0, [2, 2, 2])), [(2, 24), (8, 24)]);
    // Rims of one-polygon caps have three edges in every vertex, borders and cap rings do not.
    assert_eq!(loops(&capped(1)), [(1, 24)]);
    assert_eq!(rings(&capped(1)), [(2, 16), (8, 8)]);
    assert_eq!(loops(&cylinder(8, 2)), [(1, 16), (2, 16), (8, 8)]);
    assert_eq!(loops(&capped(0)), [(1, 8), (8, 16)]);
    // Both rims; the ring inside each cap has a one-polygon middle again.
    assert_eq!(loops(&capped(2)), [(1, 16), (3, 24), (8, 16)]);
    // Circles all around, meridians from pole to pole.
    assert_eq!(loops(&sphere(8, 6)), [(6, 48), (8, 40)]);
    // Rings end at the triangles of the poles.
    assert_eq!(rings(&sphere(8, 6)), [(1, 16), (5, 40), (8, 32)]);
    // With four edges in the pole the meridian goes on over it.
    assert_eq!(loops(&sphere(4, 4)), [(4, 12), (8, 16)]);
    assert_eq!(loops(&made(Primitive::Icosphere { radius: 1.0, subdivisions: 1 })), [(1, 120)]);
    assert_eq!((loops(&torus()), rings(&torus())), (vec![(8, 96), (12, 96)], vec![(8, 96), (12, 96)]));
    // The border is one loop.
    assert_eq!(loops(&plane(4)), [(4, 24), (16, 16)]);
}

#[test]
fn loops_after_modeling() {
    let tower = raised(&cube());
    assert_eq!((loops(&tower), rings(&tower)), (vec![(1, 8), (2, 8), (4, 4)], vec![(4, 8), (6, 12)]));
    // An inset puts a fourth edge into the corners around it.
    assert_eq!(loops(&inset(&cube())), [(1, 8), (2, 8), (4, 4)]);
    assert_eq!(loops(&inset(&cylinder(8, 1))), [(1, 16), (2, 16), (8, 8)]);
    // One beveled edge ends in two pentagons. Their outlines are no loops.
    let one = cube().edges()[0].id;
    assert_eq!(loops(&rounded(&[one], 1)), [(1, 15)]);
    assert_eq!(rings(&rounded(&[one], 1)), [(2, 10), (5, 5)]);
    assert_eq!(loops(&rounded(&cube().edges().iter().map(|e| e.id).collect::<Vec<_>>(), 1)), [(8, 48)]);
}

#[test]
fn loops_end_at_a_t_and_beside_a_hole() {
    let g = plane(4);
    let at = |x: f64, z: f64| DVec3::new(x, 0.0, z);
    let e = edge_at(&g, at(0., 0.), at(1., 0.));
    // Taking one edge out of the middle line leaves a T at both of its ends.
    let t = dissolve(&g, &[e.into()], true).unwrap().mesh;
    assert_eq!(edge_loop(&t, edge_at(&t, at(-1., 0.), at(0., 0.))).unwrap().len(), 2);
    assert_eq!(edge_loop(&t, edge_at(&t, at(0., 0.), at(0., 1.))).unwrap().len(), 2, "nor across the T");
    assert_eq!(edge_loop(&t, edge_at(&t, at(0., 1.), at(1., 1.))).unwrap().len(), 4, "the other lines are whole");
    // A vertex in the middle of an edge has two edges.
    let s = split_edges(&g, &[e], &SplitEdges { ratio: 0.5, count: 1 }).unwrap().mesh;
    assert_eq!(edge_loop(&s, edge_at(&s, at(0., 0.), at(0.5, 0.))).unwrap().len(), 3);
    // Around a missing face runs a border of its own.
    let hole = delete_components(&g, &[g.faces()[5].id.into()]).unwrap().mesh;
    let borders: Vec<_> = hole.edges().iter().map(|e| e.id).filter(|e| hole.adjacency().is_border(*e)).collect();
    let mut found: Vec<usize> = borders.iter().map(|e| edge_loop(&hole, *e).unwrap().len()).collect();
    found.sort_unstable();
    assert_eq!((found[0], found[3], found[4]), (4, 4, 16));
}

/// Whatever ring a new loop is cut through, a double click on one of its edges finds all of it.
#[test]
fn an_inserted_loop_is_a_loop() {
    let cases = [
        cube(),
        capped(1),
        capped(2),
        capped(0),
        sphere(8, 6),
        torus(),
        plane(3),
        raised(&cube()),
        inset(&cylinder(8, 1)),
        rounded(&[cube().edges()[0].id], 2),
    ];
    for m in &cases {
        for e in m.edges() {
            let ring = ring_quads(m, e.id).unwrap();
            let r = insert_edge_loop(m, e.id, &InsertEdgeLoop { ratio: 0.5, count: 1 });
            if ring.faces.is_empty() {
                assert!(r.is_err());
                continue;
            }
            let r = r.unwrap();
            sound(m, &r);
            let new = edge_ids(&r.select);
            assert_eq!(new.len(), ring.faces.len());
            let mut found = edge_loop(&r.mesh, new[0]).unwrap();
            found.sort();
            let mut new = new;
            new.sort();
            assert_eq!(found, new);
        }
    }
}

fn span(m: &PolyMesh, a: impl Into<ComponentId>, b: impl Into<ComponentId>) -> Option<(usize, bool)> {
    let (a, b) = (a.into(), b.into());
    let s = row_between(m, a, b).unwrap()?;
    assert!(s.items.contains(&a) && s.items.contains(&b));
    assert!(s.whole || (s.items[0] == a && *s.items.last().unwrap() == b), "in order");
    // The same from the other side.
    let back = row_between(m, b, a).unwrap().unwrap();
    assert_eq!((back.items.len(), back.whole), (s.items.len(), s.whole));
    Some((s.items.len(), s.whole))
}

#[test]
fn rows_between_edges() {
    let g = plane(6);
    let at = |x: i32, z: i32| DVec3::new(f64::from(x), 0.0, f64::from(z));
    let along = |x: i32, z: i32| edge_at(&g, at(x, z), at(x + 1, z));
    assert_eq!(span(&g, along(-2, 0), along(1, 0)), Some((4, false)), "the loop between them");
    assert_eq!(span(&g, along(-2, 0), along(-1, 0)), Some((6, true)), "a neighbour means all of the loop");
    assert_eq!(span(&g, along(0, -2), along(0, 1)), Some((4, false)), "the ring between them");
    assert_eq!(span(&g, along(0, 0), along(0, 1)), Some((7, true)), "across one quad: all of the ring");
    assert_eq!(span(&g, along(0, 0), along(1, 1)), None);
    assert_eq!(span(&g, along(0, 0), edge_at(&g, at(0, 0), at(0, 1))), None, "around a corner");
    assert_eq!(span(&g, along(2, 3), edge_at(&g, at(3, 3), at(3, 2))), Some((24, true)), "the border goes around corners");
    // Closed ones: the shorter way.
    let t = torus();
    let l = edge_loop(&t, t.edges()[0].id).unwrap();
    let n = l.len();
    assert_eq!(span(&t, l[0], l[n - 3]), Some((4, false)));
    assert_eq!(span(&t, l[0], l[n - 1]), Some((n, true)));
    // The four upright edges of a cube.
    let c = cube();
    let r = edge_ring(&c, c.edges()[0].id).unwrap();
    assert_eq!((span(&c, r[0], r[1]), span(&c, r[0], r[2])), (Some((4, true)), Some((3, false))));
    assert!(row_between(&c, r[0].into(), c.faces()[0].id.into()).is_err());
}

#[test]
fn rows_between_faces_and_vertices() {
    let g = plane(6);
    let face = |x: i32, z: i32| {
        let c = DVec3::new(f64::from(x) + 0.5, 0.0, f64::from(z) + 0.5);
        g.faces().iter().find(|f| g.face_center(f).distance(c) < 1e-9).unwrap().id
    };
    let dot = |x: i32, z: i32| vertex_at(&g, DVec3::new(f64::from(x), 0.0, f64::from(z)));
    assert_eq!(span(&g, face(0, 0), face(1, 0)), Some((6, true)));
    assert_eq!(span(&g, face(-3, 0), face(1, 0)), Some((5, false)));
    assert_eq!(span(&g, face(0, 0), face(1, 1)), None);
    assert_eq!(span(&g, dot(0, 0), dot(0, 1)), Some((7, true)));
    assert_eq!(span(&g, dot(-2, 1), dot(1, 1)), Some((4, false)));
    assert_eq!(span(&g, dot(0, 0), dot(1, 1)), None);

    let c = cube();
    let faces: Vec<_> = c.faces().iter().map(|f| f.id).collect();
    let others: Vec<_> = faces[1..].iter().filter_map(|f| span(&c, faces[0], *f)).collect();
    assert_eq!(others.iter().filter(|s| **s == (4, true)).count(), 4, "the neighbours");
    assert_eq!(others.iter().filter(|s| **s == (3, false)).count(), 1, "the one opposite");

    // The walls of a cylinder go around, and do not go on over the end. From the end down it is the
    // walls of that column; the end itself counts when it was asked for.
    let y = cylinder(8, 3);
    let top = facing(&y, DVec3::Y)[0];
    let bottom = facing(&y, -DVec3::Y)[0];
    let walls: Vec<_> = y.faces().iter().filter(|f| f.outer().len() == 4).map(|f| f.id).collect();
    let next = walls.iter().filter_map(|w| span(&y, top, *w)).filter(|s| s.1).collect::<Vec<_>>();
    assert_eq!(next, [(4, true); 8]);
    assert_eq!(span(&y, top, bottom), Some((5, false)));
    // Triangles have no rows.
    let i = made(Primitive::Icosphere { radius: 1.0, subdivisions: 0 });
    let far = i.faces().iter().filter(|f| span(&i, i.faces()[0].id, f.id).is_some_and(|s| s != (2, true))).count();
    assert_eq!(far, 0);
}

#[test]
fn growing_and_shrinking_along_a_loop() {
    let g = plane(6);
    let at = |x: i32, z: i32| DVec3::new(f64::from(x), 0.0, f64::from(z));
    let along = |x: i32, z: i32| ComponentId::from(edge_at(&g, at(x, z), at(x + 1, z)));
    let dot = |x: i32, z: i32| ComponentId::from(vertex_at(&g, at(x, z)));
    let same = |mut a: Vec<ComponentId>, mut b: Vec<ComponentId>| {
        a.sort();
        b.sort();
        assert_eq!(a, b);
    };
    let one = vec![along(0, 0)];
    let three = grow_row(&g, &one).unwrap();
    assert_eq!(three[0], one[0], "the old ones come first");
    same(three.clone(), vec![along(-1, 0), along(0, 0), along(1, 0)]);
    same(shrink_row(&g, &three).unwrap(), one.clone());
    // Two parallel edges grow two lines.
    assert_eq!(grow_row(&g, &[along(0, 0), along(0, 1)]).unwrap().len(), 6);
    // At the border there is nothing more.
    let line: Vec<_> = (-3..3).map(|x| along(x, 0)).collect();
    same(grow_row(&g, &line).unwrap(), line.clone());
    same(shrink_row(&g, &line).unwrap(), line[1..5].to_vec());
    // Vertices and faces need a second one for the direction, next to the first or farther along.
    same(grow_row(&g, &[dot(0, 0), dot(1, 0)]).unwrap(), (-1..=2).map(|x| dot(x, 0)).collect());
    same(shrink_row(&g, &(-1..=2).map(|x| dot(x, 0)).collect::<Vec<_>>()).unwrap(), vec![dot(0, 0), dot(1, 0)]);
    assert_eq!(grow_row(&g, &[dot(-1, 0), dot(1, 0)]).unwrap().len(), 5);
    assert!(matches!(grow_row(&g, &[dot(0, 0)]), Err(TopoError::NoResult(_))));
    assert!(matches!(shrink_row(&g, &[dot(0, 0)]), Err(TopoError::NoResult(_))));
    // Two short rows below each other grow along themselves only.
    let rows = [dot(0, -1), dot(1, -1), dot(0, 1), dot(1, 1)];
    assert_eq!(grow_row(&g, &rows).unwrap().len(), 8);
    // All around a closed loop there are no ends.
    let t = torus();
    let around: Vec<_> = edge_loop(&t, t.edges()[0].id).unwrap().into_iter().map(ComponentId::from).collect();
    same(grow_row(&t, &around).unwrap(), around.clone());
    same(shrink_row(&t, &around).unwrap(), around);
}
