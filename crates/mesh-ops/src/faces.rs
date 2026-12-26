use crate::work::{
    Flat, Groups, Stop, at, contains, crease, finish, finite, keeps_shape, largest, lerp_uv, mm, opposite_uses, plain_face,
    plain_faces, refuse, reloop, split_all, split_face, stops, unchanged, unique, uv_at, whole,
};
use crate::{IdMap, OpError, OpOutput, OpResult, require};
use mesh_core::{ComponentId, DVec2, DVec3, EdgeId, FaceId, VertexId};
use mesh_topology::{Face, PolyMesh, TopoError, triangulate_face};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtrudeFaces {
    /// Along the region normal (or each face normal when individual), metres. May be negative.
    pub distance: f64,
    /// Moves the cap outline inward (positive) in its plane, metres.
    pub offset: f64,
    pub divisions: u32,
    /// Extrude connected faces as one region with walls only along its boundary.
    pub keep_together: bool,
    /// Replaces the normal; shape space, normalised by the operation.
    pub direction: Option<DVec3>,
}

/// Selected faces and the corners that stay together. Two corners at one vertex belong to the same
/// class when their faces are joined by an edge inside the region.
struct Regions<'a> {
    faces: Vec<&'a Face>,
    /// Class of every corner, per face.
    class_of: Vec<Vec<usize>>,
    classes: Vec<Class>,
    /// Edges between two faces of one region.
    inner: HashSet<EdgeId>,
    /// Connected region of every face.
    region_of: Vec<usize>,
}

struct Class {
    vertex: VertexId,
    /// No other corner uses the vertex.
    sole: bool,
    /// The outline of the region passes here.
    open: bool,
}

impl<'a> Regions<'a> {
    fn new(mesh: &'a PolyMesh, ids: &[FaceId], keep_together: bool) -> Result<Self, OpError> {
        let adj = mesh.adjacency();
        let faces = plain_faces(mesh, ids)?;
        let index: HashMap<FaceId, usize> = faces.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        let mut first_corner = Vec::with_capacity(faces.len());
        let mut total = 0;
        for f in &faces {
            first_corner.push(total);
            total += f.outer().len();
        }
        let mut corners = Groups::new(total);
        let mut regions = Groups::new(faces.len());
        let mut inner = HashSet::new();
        if keep_together {
            for (i, f) in faces.iter().enumerate() {
                for c in f.outer() {
                    let uses = adj.edge_uses(c.edge);
                    if uses.iter().filter(|u| index.contains_key(&u.face)).count() < 2 || inner.contains(&c.edge) {
                        continue;
                    }
                    let Some((a, b)) = opposite_uses(uses) else {
                        let why = "Faces that meet in this edge disagree on their outside, or are more than two; they cannot \
                                   move as one region";
                        return refuse(why, vec![c.edge.into()]);
                    };
                    let other = index[&if a == f.id { b } else { a }];
                    inner.insert(c.edge);
                    regions.join(i, other);
                    for v in mesh.edge(c.edge).into_iter().flat_map(|e| e.v) {
                        let corner = |k: usize| faces[k].outer().iter().position(|c| c.vertex == v).map(|n| first_corner[k] + n);
                        if let (Some(a), Some(b)) = (corner(i), corner(other)) {
                            corners.join(a, b);
                        }
                    }
                }
            }
        }
        let mut dense: HashMap<usize, usize> = HashMap::new();
        let mut classes: Vec<Class> = Vec::new();
        let mut size: Vec<usize> = Vec::new();
        let mut class_of = Vec::with_capacity(faces.len());
        for (i, f) in faces.iter().enumerate() {
            let mut of = Vec::with_capacity(f.outer().len());
            for (n, c) in f.outer().iter().enumerate() {
                let k = *dense.entry(corners.root(first_corner[i] + n)).or_insert_with(|| {
                    classes.push(Class { vertex: c.vertex, sole: false, open: false });
                    size.push(0);
                    classes.len() - 1
                });
                size[k] += 1;
                of.push(k);
            }
            for (n, c) in f.outer().iter().enumerate() {
                if !inner.contains(&c.edge) {
                    classes[of[n]].open = true;
                    classes[of[(n + 1) % of.len()]].open = true;
                }
            }
            class_of.push(of);
        }
        for (c, n) in classes.iter_mut().zip(size) {
            c.sole = adj.vertex_faces(c.vertex).len() == n;
        }
        let region_of = (0..faces.len()).map(|i| regions.root(i)).collect();
        Ok(Regions { faces, class_of, classes, inner, region_of })
    }

    /// Region outlines, as (face, corner that starts the edge).
    fn outline(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let corners = |(i, f): (usize, &&'a Face)| (0..f.outer().len()).map(move |n| (i, n)).collect::<Vec<_>>();
        self.faces.iter().enumerate().flat_map(corners).filter(|&(i, n)| !self.inner.contains(&self.faces[i].outer()[n].edge))
    }

    fn corner_class(&self, face: usize, corner: usize) -> usize {
        self.class_of[face][corner % self.class_of[face].len()]
    }

    /// Per class, how far it goes for an outline that moves inward by one metre. Points inside a
    /// region stay, and the others stay on the surface: see [`Regions::on_surface`].
    ///
    /// Also returns the points whose faces cannot all keep their plane.
    fn inward(&self, mesh: &PolyMesh) -> Result<(Vec<DVec3>, Vec<VertexId>), OpError> {
        /// Slope over which a face counts as bent; less cannot be seen.
        const BENT: f64 = 0.01;
        let mut sides: Vec<Vec<DVec3>> = vec![Vec::new(); self.classes.len()];
        for (i, n) in self.outline() {
            let f = self.faces[i];
            let p = |k: usize| mesh.position(f.outer()[k % f.outer().len()].vertex).unwrap_or_default();
            let into = mesh.face_normal(f).cross(p(n + 1) - p(n)).normalize_or_zero();
            if into == DVec3::ZERO {
                return refuse("A face without area or with a zero-length edge has no inside to move to", vec![f.id.into()]);
            }
            sides[self.corner_class(i, n)].push(into);
            sides[self.corner_class(i, n + 1)].push(into);
        }
        let mut corners: Vec<Vec<Corner>> = self.classes.iter().map(|_| Vec::new()).collect();
        for (f, of) in self.faces.iter().zip(&self.class_of) {
            let l = f.outer();
            for (n, k) in of.iter().enumerate().filter(|(_, k)| !sides[**k].is_empty()) {
                let at = mesh.position(l[n].vertex).unwrap_or_default();
                let before = (n + l.len() - 1) % l.len();
                let along = |other: usize, edge: EdgeId| {
                    let d = (mesh.position(l[other].vertex).unwrap_or_default() - at).normalize_or_zero();
                    (d, self.inner.contains(&edge))
                };
                corners[*k].push(Corner {
                    normal: mesh.face_normal(f),
                    next: along((n + 1) % l.len(), l[n].edge),
                    prev: along(before, l[before].edge),
                });
            }
        }
        let steps: Vec<DVec3> = (sides.iter().zip(&corners).zip(&self.classes))
            .map(|((s, corners), c)| match s[..] {
                [] => Ok(DVec3::ZERO),
                [a, b] => Self::on_surface([a, b], corners)
                    .map_or_else(|| refuse("The outline folds back on itself here", vec![c.vertex.into()]), Ok),
                _ => refuse("The outline folds back on itself here", vec![c.vertex.into()]),
            })
            .collect::<Result<_, _>>()?;
        let bends = |x: &DVec3, at: &[Corner]| at.iter().any(|c| c.normal.dot(*x).abs() > BENT * x.length());
        let bent = steps.iter().zip(&corners).zip(&self.classes).filter(|((x, at), _)| bends(x, at)).map(|(_, c)| c.vertex);
        let bent = unique(bent);
        Ok((steps, bent))
    }

    /// Where a point of the outline goes when its two edges move by one metre in the directions
    /// `sides`, from the point itself.
    ///
    /// - All faces here in one plane: where the two moved edges meet.
    /// - One crease: along that crease, which keeps every face in its plane. The border is even when
    ///   the crease meets both edges at the same angle, else as even as it can be.
    /// - More creases: no point keeps all planes. It goes to the place on the surface with the most
    ///   even border.
    fn on_surface(sides: [DVec3; 2], corners: &[Corner]) -> Option<DVec3> {
        /// Leaving the surface by this part of the way is not worth an uneven border.
        const FLAT: f64 = 1e-4;
        /// A border thinner than this part of the others is no border.
        const THIN: f64 = 0.05;
        let [a, b] = sides;
        let off = |x: DVec3| corners.iter().map(|c| c.normal.dot(x).powi(2)).sum::<f64>();
        let uneven = |x: DVec3| (a.dot(x) - 1.0).powi(2) + (b.dot(x) - 1.0).powi(2);
        let keeps_planes = |x: DVec3| corners.iter().all(|c| c.normal.dot(x).abs() <= FLAT * x.length());
        let meet = (a.dot(b) > 1e-9 - 1.0).then(|| (a + b) / (1.0 + a.dot(b)));
        if let Some(x) = meet.filter(|x| keeps_planes(*x)) {
            return Some(x);
        }
        // Along a line through the point, as far as makes the border most even.
        let slide = |d: DVec3| {
            let (p, q) = (a.dot(d), b.dot(d));
            (p + q > 0.0).then(|| d * ((p + q) / (p * p + q * q)))
        };
        let bordered = |x: &DVec3| a.dot(*x) >= THIN && b.dot(*x) >= THIN;
        let best =
            |all: &mut dyn Iterator<Item = DVec3>, cost: &dyn Fn(DVec3) -> f64| all.min_by(|x, y| cost(*x).total_cmp(&cost(*y)));
        let creases = || corners.iter().flat_map(|c| [c.next, c.prev]).filter(|(_, inner)| *inner).map(|(d, _)| d);
        // The two faces of a crease keep it as their edge, also when they are not quite flat.
        let only = creases().filter(|d| {
            let holds = |c: &Corner| c.next.0 == *d || c.prev.0 == *d || c.normal.dot(*d).abs() <= FLAT;
            corners.iter().all(holds)
        });
        if let Some(x) = best(&mut only.filter_map(slide).filter(bordered), &uneven) {
            return Some(x);
        }
        let inside = corners.iter().filter_map(|c| {
            let (p, q) = (a.reject_from_normalized(c.normal), b.reject_from_normalized(c.normal));
            let (pp, qq, pq) = (p.length_squared(), q.length_squared(), p.dot(q));
            let area = pp * qq - pq * pq;
            let x = if area > 1e-9 { Some((p * (qq - pq) + q * (pp - pq)) / area) } else { slide((p + q).normalize_or_zero()) };
            x.filter(|x| c.covers(*x))
        });
        best(&mut inside.chain(creases().filter_map(slide)).filter(bordered), &|x| uneven(x) + off(x)).or(meet)
    }

    /// Faces that would turn over or run into themselves when the outline moves inward by `amount`.
    fn broken_by(&self, mesh: &PolyMesh, inward: &[DVec3], amount: f64) -> Vec<FaceId> {
        let broken = |(i, f): &(usize, &&Face)| {
            let old = mesh.face_positions(f);
            let new: Vec<Vec<DVec3>> =
                old.iter().enumerate().map(|(n, p)| vec![*p + inward[self.class_of[*i][n]] * amount]).collect();
            !keeps_shape(&old, &new, mesh.face_normal(f))
        };
        self.faces.iter().enumerate().filter(broken).map(|(_, f)| f.id).collect()
    }
}

/// The corner of a face at a point of the outline.
struct Corner {
    normal: DVec3,
    /// Directions of the edges that leave and arrive, and whether they are inside the region.
    next: (DVec3, bool),
    prev: (DVec3, bool),
}

impl Corner {
    /// Whether a step in the plane of the face goes into it.
    fn covers(&self, x: DVec3) -> bool {
        let turn = |d: DVec3| {
            let t = self.normal.dot(self.next.0.cross(d)).atan2(self.next.0.dot(d));
            if t < -1e-9 { t + std::f64::consts::TAU } else { t }
        };
        turn(x) <= turn(self.prev.0) + 1e-9
    }
}

/// The moved caps keep the original face ids and are the suggested selection.
pub fn extrude_faces(mesh: &PolyMesh, faces: &[FaceId], p: &ExtrudeFaces) -> OpResult {
    let (mut r, walls) = extrude(mesh, faces, p, "Offset")?;
    let new: Vec<FaceId> = walls.into_iter().chain(r.select.iter().filter_map(face_id)).collect();
    crease(mesh, &mut r, &new)?;
    Ok(r)
}

fn face_id(c: &ComponentId) -> Option<FaceId> {
    if let ComponentId::Face(f) = c { Some(*f) } else { None }
}

/// The result and the walls it made.
fn extrude(mesh: &PolyMesh, faces: &[FaceId], p: &ExtrudeFaces, offset_name: &str) -> Result<(OpOutput, Vec<FaceId>), OpError> {
    require(mesh, faces, "select faces")?;
    let (distance, offset) = (finite("distance", p.distance)?, finite("offset", p.offset)?);
    let divisions = whole("divisions", p.divisions, 1000)?;
    let direction = match p.direction {
        Some(d) if !d.is_finite() || d.length_squared() == 0.0 => return Err(OpError::bad("direction", "has no length")),
        d => d.map(DVec3::normalize),
    };
    let r = Regions::new(mesh, faces, p.keep_together)?;

    let mut has_outline = vec![false; r.faces.len()];
    r.outline().for_each(|(i, _)| has_outline[r.region_of[i]] = true);
    let covered: Vec<_> = (0..r.faces.len()).filter(|i| !has_outline[r.region_of[*i]]).map(|i| r.faces[i].id.into()).collect();
    if !covered.is_empty() {
        let why =
            "The selected faces cover a whole closed shell, so there is no outline to build on; turn off Keep faces together";
        return refuse(why, covered);
    }

    // One travel direction per region.
    let mut normal = vec![(DVec3::ZERO, 0.0); r.faces.len()];
    for (i, f) in r.faces.iter().enumerate() {
        let a = mesh.face_area_vector(f);
        normal[r.region_of[i]].0 += a;
        normal[r.region_of[i]].1 += a.length();
    }
    let mut travel = vec![DVec3::ZERO; r.classes.len()];
    if distance != 0.0 {
        for (i, f) in r.faces.iter().enumerate() {
            let (sum, area) = normal[r.region_of[i]];
            let n = match direction {
                Some(d) => d,
                None if sum.length() > 1e-6 * area => sum.normalize(),
                None => {
                    let why = "These faces have no common direction to extrude along; turn off Keep faces together";
                    return refuse(why, vec![f.id.into()]);
                }
            };
            r.class_of[i].iter().for_each(|c| travel[*c] = n * distance);
        }
    }
    let (mut inward, mut bent) = (vec![DVec3::ZERO; r.classes.len()], Vec::new());
    if offset != 0.0 {
        (inward, bent) = r.inward(mesh)?;
        let broken = r.broken_by(mesh, &inward, offset);
        if !broken.is_empty() {
            let most = largest(offset.abs(), |x| r.broken_by(mesh, &inward, x.copysign(offset)).is_empty());
            let why = format!("{offset_name} is too large for {} selected face(s); the limit is {}", broken.len(), mm(most));
            return refuse(why, at(&broken));
        }
    }

    let mut out = mesh.clone();
    let mut map = IdMap::default();
    // Vertices of every class from the base to the cap.
    let mut layers: Vec<Vec<VertexId>> = Vec::with_capacity(r.classes.len());
    for (k, c) in r.classes.iter().enumerate() {
        let base = mesh.position(c.vertex).unwrap_or_default();
        let shift = inward[k] * offset + travel[k];
        layers.push(if c.open {
            let up = (1..=divisions).map(|d| out.add_vertex(base + shift * (f64::from(d) / f64::from(divisions))));
            std::iter::once(c.vertex).chain(up).collect()
        } else if c.sole {
            out.set_position(c.vertex, base + shift)?;
            vec![c.vertex]
        } else {
            vec![out.add_vertex(base + shift)]
        });
    }
    let mut cap_uv: Vec<Vec<Option<DVec2>>> = Vec::with_capacity(r.faces.len());
    for (i, f) in r.faces.iter().enumerate() {
        let uv: Vec<_> = (f.outer().iter().enumerate())
            .map(|(n, c)| match inward[r.class_of[i][n]] * offset {
                DVec3::ZERO => c.uv,
                w => uv_at(mesh, f, mesh.position(c.vertex).unwrap_or_default() + w),
            })
            .collect();
        let cap: Vec<Vec<Stop>> = uv
            .iter()
            .enumerate()
            .map(|(n, uv)| layers[r.class_of[i][n]].last().map(|v| (*v, *uv)).into_iter().collect())
            .collect();
        reloop(&mut out, &mut map, f, &cap)?;
        cap_uv.push(uv);
    }
    let mut walls = Vec::new();
    for (i, n) in r.outline() {
        let f = r.faces[i];
        let m = (n + 1) % f.outer().len();
        let (a, b) = (&layers[r.class_of[i][n]], &layers[r.class_of[i][m]]);
        let uv = |corner: usize, d: usize| lerp_uv(f.outer()[corner].uv, cap_uv[i][corner], d as f64 / f64::from(divisions));
        for d in 0..divisions as usize {
            let quad = [(a[d], uv(n, d)), (b[d], uv(m, d)), (b[d + 1], uv(m, d + 1)), (a[d + 1], uv(n, d + 1))];
            walls.push(out.add_face_with(&quad, f.material)?);
        }
    }
    let select = r.faces.iter().map(|f| f.id.into()).collect();
    let done = finish(mesh, out, map, select)?;
    // Faces that travel leave the surface anyway.
    if distance != 0.0 || bent.is_empty() {
        return Ok((done, walls));
    }
    let places = mesh_core::ComponentKind::Vertex.count_label(bent.len());
    let what = format!("The surface changes a little at {places} where more than two slopes meet");
    let still = bent.into_iter().filter(|v| done.mesh.vertex(*v).is_some()).map(ComponentId::from).collect();
    Ok((done.with_note(what, still), walls))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InsetFaces {
    pub amount: f64,
    pub keep_together: bool,
}

/// The inner faces keep the original ids and are the suggested selection. An amount that would
/// invert a face is an error naming the face, never a silently smaller inset.
pub fn inset_faces(mesh: &PolyMesh, faces: &[FaceId], p: &InsetFaces) -> OpResult {
    if !(p.amount.is_finite() && p.amount >= 0.0) {
        return Err(OpError::bad("amount", "must not be negative"));
    }
    let x = ExtrudeFaces { distance: 0.0, offset: p.amount, divisions: 1, keep_together: p.keep_together, direction: None };
    Ok(extrude(mesh, faces, &x, "Amount")?.0)
}

/// A fan around a new centre vertex, raised along the face normal by `height` metres. The first
/// triangle keeps the id of the face.
pub fn poke_faces(mesh: &PolyMesh, faces: &[FaceId], height: f64) -> OpResult {
    require(mesh, faces, "select faces")?;
    let height = finite("height", height)?;
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut select = Vec::new();
    for f in plain_faces(mesh, faces)? {
        let (centre, normal) = (mesh.face_center(f), mesh.face_normal(f));
        let p = mesh.face_positions(f);
        let n = p.len();
        if (0..n).any(|i| (p[i] - centre).cross(p[(i + 1) % n] - centre).dot(normal) <= 0.0) {
            return refuse("The centre of this face does not see all of its edges; split the face first", vec![f.id.into()]);
        }
        let hub = (out.add_vertex(centre + normal * height), uv_at(mesh, f, centre));
        let ring = stops(f);
        let parts = map.faces.entry(f.id).or_default();
        for i in 0..n {
            let tri = [ring[i], ring[(i + 1) % n], hub];
            parts.push(if i == 0 {
                out.set_face_loop(f.id, &tri)?;
                f.id
            } else {
                out.add_face_with(&tri, f.material)?
            });
        }
        select.extend(at(parts));
    }
    finish(mesh, out, map, select)
}

/// Gives the faces their own copy of the boundary vertices, inside the same mesh.
pub fn detach_faces(mesh: &PolyMesh, faces: &[FaceId], keep_together: bool) -> OpResult {
    require(mesh, faces, "select faces")?;
    let r = Regions::new(mesh, faces, keep_together)?;
    let adj = mesh.adjacency();
    let chosen: HashSet<FaceId> = r.faces.iter().map(|f| f.id).collect();
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    // When no other face needs the old vertex, the first class keeps it.
    let mut free: HashSet<VertexId> =
        r.classes.iter().map(|c| c.vertex).filter(|v| adj.vertex_faces(*v).iter().all(|f| chosen.contains(f))).collect();
    let mut own = Vec::with_capacity(r.classes.len());
    for c in &r.classes {
        own.push(if c.sole || free.remove(&c.vertex) {
            c.vertex
        } else {
            out.add_vertex(mesh.position(c.vertex).unwrap_or_default())
        });
    }
    if r.classes.iter().zip(&own).all(|(c, v)| c.vertex == *v) {
        return Ok(unchanged(mesh, "These faces are separate already"));
    }
    for (i, f) in r.faces.iter().enumerate() {
        let lists: Vec<Vec<Stop>> = f.outer().iter().enumerate().map(|(n, c)| vec![(own[r.class_of[i][n]], c.uv)]).collect();
        reloop(&mut out, &mut map, f, &lists)?;
    }
    finish(mesh, out, map, at(&unique(faces.iter().copied())))
}

/// The faces as a mesh of their own, and what is left (or the unchanged input when `duplicate`).
/// Components keep their ids in both.
pub fn extract_faces(mesh: &PolyMesh, faces: &[FaceId], duplicate: bool) -> Result<(OpOutput, PolyMesh), OpError> {
    require(mesh, faces, "select faces")?;
    let chosen: HashSet<FaceId> = faces.iter().copied().collect();
    let mut part = mesh.clone();
    part.remove_faces(|f| !chosen.contains(&f.id));
    part.remove_unused(|_| true);
    let rest = if duplicate { mesh.clone() } else { crate::delete_components(mesh, &at(faces))?.mesh };
    Ok((OpOutput::new(part, IdMap::default(), at(&unique(faces.iter().copied()))), rest))
}

/// Reverses the winding. An empty list means the whole mesh.
pub fn reverse_faces(mesh: &PolyMesh, faces: &[FaceId]) -> OpResult {
    let all: Vec<FaceId>;
    let faces = if faces.is_empty() {
        all = mesh.faces().iter().map(|f| f.id).collect();
        &all
    } else {
        faces
    };
    require(mesh, faces, "the mesh has no faces")?;
    let mut out = mesh.clone();
    for f in faces {
        out.flip_face(*f)?;
    }
    Ok(OpOutput::new(out, IdMap::default(), faces.iter().map(|f| (*f).into()).collect()))
}

/// An empty list means the whole mesh. The first triangle keeps the id of the face.
pub fn triangulate_faces(mesh: &PolyMesh, faces: &[FaceId]) -> OpResult {
    let all: Vec<FaceId>;
    let faces = if faces.is_empty() {
        all = mesh.faces().iter().map(|f| f.id).collect();
        &all
    } else {
        faces
    };
    require(mesh, faces, "the mesh has no faces")?;
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut select: Vec<ComponentId> = Vec::new();
    for f in plain_faces(mesh, faces)? {
        select.push(f.id.into());
        let ring = stops(f);
        if ring.len() == 3 {
            continue;
        }
        let parts = map.faces.entry(f.id).or_default();
        for (i, t) in triangulate_face(mesh, f).into_iter().enumerate() {
            let tri = t.map(|k| ring[k]);
            if i == 0 {
                out.set_face_loop(f.id, &tri)?;
                parts.push(f.id);
            } else {
                let new = out.add_face_with(&tri, f.material)?;
                parts.push(new);
                select.push(new.into());
            }
        }
    }
    if map.faces.is_empty() {
        return Ok(unchanged(mesh, "All faces are triangles already"));
    }
    finish(mesh, out, map, select)
}

/// Joins triangle pairs whose normals differ by at most `max_angle` radians, the squarest first. An
/// empty list means the whole mesh. Hard edges, uv seams and material borders stay, and so does a
/// pair that would not make a convex quad.
pub fn quadrangulate_faces(mesh: &PolyMesh, faces: &[FaceId], max_angle: f64) -> OpResult {
    mesh.require(faces.iter().map(|f| ComponentId::from(*f)))?;
    if !(0.0..=std::f64::consts::PI).contains(&max_angle) {
        return Err(OpError::bad("max_angle", "must be between 0 and 180 degrees"));
    }
    let chosen: HashSet<FaceId> = faces.iter().copied().collect();
    let adj = mesh.adjacency();
    let triangle = |id: FaceId| {
        let f = mesh.face(id)?;
        (f.loops.len() == 1 && f.outer().len() == 3 && (chosen.is_empty() || chosen.contains(&id))).then_some(f)
    };
    let quad = |e: &mesh_topology::Edge| -> Option<(f64, FaceId, FaceId, [Stop; 4])> {
        let (a, b) = opposite_uses(adj.edge_uses(e.id)).filter(|_| !e.hard)?;
        let (a, b) = (triangle(a.min(b))?, triangle(a.max(b))?);
        let bent = mesh.face_normal(a).dot(mesh.face_normal(b)).clamp(-1.0, 1.0).acos();
        if a.material != b.material || bent > max_angle + 1e-9 {
            return None;
        }
        // From the edge on: p -> q -> x in one face, q -> p -> y in the other.
        let from = |f: &Face| {
            let i = f.outer().iter().position(|c| c.edge == e.id)?;
            Some([0, 1, 2].map(|k| f.outer()[(i + k) % 3]).map(|c| (c.vertex, c.uv)))
        };
        let ([p, q, x], [q2, p2, y]) = (from(a)?, from(b)?);
        if p != p2 || q != q2 || x.0 == y.0 {
            return None;
        }
        let ring = [x, p, y, q];
        let at = ring.map(|s| mesh.position(s.0).unwrap_or_default());
        let normal = mesh.face_area_vector(a) + mesh.face_area_vector(b);
        let mut skew = 0.0;
        for i in 0..4 {
            let (into, out) = (at[i] - at[(i + 3) % 4], at[(i + 1) % 4] - at[i]);
            if into.cross(out).dot(normal) <= 1e-9 * into.length() * out.length() * normal.length() {
                return None;
            }
            skew += into.normalize().dot(out.normalize()).abs();
        }
        Some((skew, a.id, b.id, ring))
    };
    let mut pairs: Vec<_> = mesh.edges().iter().filter_map(quad).collect();
    // Stable, so equally good pairs are taken in edge order.
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut used = HashSet::new();
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let mut gone = HashSet::new();
    let mut select = Vec::new();
    for (_, a, b, ring) in pairs {
        if used.contains(&a) || used.contains(&b) {
            continue;
        }
        used.extend([a, b]);
        gone.insert(b);
        out.set_face_loop(a, &ring)?;
        map.faces.insert(b, vec![a]);
        select.push(a.into());
    }
    if select.is_empty() {
        return Ok(unchanged(mesh, "No two triangles here make a quad within that angle"));
    }
    out.remove_faces(|f| gone.contains(&f.id));
    finish(mesh, out, map, select)
}

/// One stop of a cut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutPoint {
    Vertex(VertexId),
    /// `t` runs from `edge.v[0]` to `edge.v[1]`.
    Edge {
        edge: EdgeId,
        t: f64,
    },
    /// A new vertex inside the face; not allowed as the first or last stop.
    Face {
        face: FaceId,
        position: DVec3,
    },
}

/// Cuts along the stops. Consecutive stops must share a face, and the ends must be on edges or
/// vertices. The new edges are selected.
pub fn cut_path(mesh: &PolyMesh, path: &[CutPoint]) -> OpResult {
    if path.len() < 2 {
        return Err(OpError::EmptyInput("a cut needs two points"));
    }
    // First the points on edges, so that every stop outside a face is a vertex.
    let mut cuts: BTreeMap<EdgeId, Vec<f64>> = BTreeMap::new();
    for p in path {
        match *p {
            CutPoint::Vertex(v) => mesh.require([v.into()])?,
            CutPoint::Face { face, position } => {
                plain_face(mesh, face)?;
                if !position.is_finite() {
                    return Err(OpError::bad("path", "has a position that is not a number"));
                }
            }
            CutPoint::Edge { edge, t } => {
                mesh.require([edge.into()])?;
                if !(0.0..=1.0).contains(&t) {
                    return Err(OpError::bad("path", "has an edge position outside 0 to 1"));
                }
                if t > 0.0 && t < 1.0 {
                    cuts.entry(edge).or_default().push(t);
                }
            }
        }
    }
    for t in cuts.values_mut() {
        t.sort_by(f64::total_cmp);
        t.dedup();
    }
    let mut out = mesh.clone();
    let mut map = IdMap::default();
    let added = split_all(mesh, &mut out, &mut map, &cuts)?;
    // What each original face has been cut into so far.
    let mut parts: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    let mut select: Vec<ComponentId> = Vec::new();
    let mut from: Option<VertexId> = None;
    let mut between: Vec<(FaceId, DVec3)> = Vec::new();
    for p in path {
        let to = match *p {
            CutPoint::Face { face, position } => {
                if from.is_none() {
                    return refuse("A cut starts and ends on an edge or a vertex", vec![face.into()]);
                }
                between.push((face, position));
                continue;
            }
            CutPoint::Vertex(v) => v,
            CutPoint::Edge { edge, t } => {
                let ends = mesh.edge(edge).map(|e| e.v).ok_or(TopoError::Missing(edge.into()))?;
                match cuts.get(&edge).and_then(|l| l.iter().position(|x| *x == t)) {
                    Some(i) => added[&edge][i],
                    None => ends[usize::from(t == 1.0)],
                }
            }
        };
        if let Some(a) = from {
            cut_segment(mesh, &mut out, &mut parts, a, to, &between, &mut select)?;
        }
        from = Some(to);
        between.clear();
    }
    if let Some((face, _)) = between.first() {
        return refuse("A cut starts and ends on an edge or a vertex", vec![(*face).into()]);
    }
    map.faces.extend(parts);
    finish(mesh, out, map, unique(select))
}

/// One piece of a cut, from vertex `a` to vertex `b` through one original face.
fn cut_segment(
    mesh: &PolyMesh,
    out: &mut PolyMesh,
    parts: &mut BTreeMap<FaceId, Vec<FaceId>>,
    a: VertexId,
    b: VertexId,
    between: &[(FaceId, DVec3)],
    select: &mut Vec<ComponentId>,
) -> Result<(), OpError> {
    let known = |v: &VertexId| mesh.vertex(*v).is_some();
    let ends = || [a, b].iter().filter(|v| known(v)).map(|v| (*v).into()).collect::<Vec<ComponentId>>();
    if a == b {
        return refuse("Two stops of the cut fall on the same vertex", ends());
    }
    if between.is_empty()
        && let Some(e) = out.edge_between(a, b)
    {
        // Along an edge there is nothing to cut.
        select.push(e.into());
        return Ok(());
    }
    // Original faces and their parts whose outline has both ends.
    let has = |f: &Face, v: VertexId| f.loops.len() == 1 && f.outer().iter().any(|c| c.vertex == v);
    let both = |f: &&Face| has(f, a) && has(f, b);
    let origin: HashMap<FaceId, FaceId> = parts.iter().flat_map(|(o, l)| l.iter().map(|p| (*p, *o))).collect();
    let source = |f: FaceId| origin.get(&f).copied().unwrap_or(f);
    let candidates: Vec<FaceId> = match between {
        [] => out.faces().iter().filter(both).map(|f| f.id).collect(),
        [(face, _), rest @ ..] => {
            if let Some((other, _)) = rest.iter().find(|(f, _)| f != face) {
                return refuse("Stops inside different faces need one on the edge between them", at(&[*face, *other]));
            }
            out.faces().iter().filter(both).map(|f| f.id).filter(|f| source(*f) == *face).collect()
        }
    };
    let mut reason = None;
    for f in candidates {
        let Some(face) = out.face(f).cloned() else { continue };
        let original = mesh.face(source(f)).unwrap_or(&face);
        if let Some(flat) = Flat::of(out, &face) {
            let outline = flat.all(&out.face_positions(&face));
            if between.iter().any(|(_, p)| !contains(&outline, flat.at(*p))) {
                continue;
            }
        }
        let mut trial = out.clone();
        let inner: Vec<Stop> = between.iter().map(|(_, p)| (trial.add_vertex(*p), uv_at(mesh, original, *p))).collect();
        match split_face(&mut trial, f, a, b, &inner) {
            Ok(new) => {
                parts.entry(original.id).or_insert_with(|| vec![original.id]).push(new);
                let chain: Vec<VertexId> = std::iter::once(a).chain(inner.iter().map(|s| s.0)).chain([b]).collect();
                select.extend(chain.windows(2).filter_map(|w| trial.edge_between(w[0], w[1])).map(ComponentId::from));
                *out = trial;
                return Ok(());
            }
            Err(e) => reason = Some(e),
        }
    }
    match reason {
        Some(e) => Err(e),
        None => refuse("Two stops of the cut do not share a face", ends()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Primitive;

    #[test]
    fn reversing_a_box_negates_its_volume() {
        let m =
            Primitive::Box { width: 1.0, height: 1.0, depth: 1.0, sub_width: 1, sub_height: 1, sub_depth: 1 }.build().unwrap();
        let r = reverse_faces(&m, &[]).unwrap();
        assert!((r.mesh.stats().signed_volume + 1.0).abs() < 1e-12);
        assert_eq!(r.select.len(), 6);
        assert!((m.stats().signed_volume - 1.0).abs() < 1e-12);
    }
}
