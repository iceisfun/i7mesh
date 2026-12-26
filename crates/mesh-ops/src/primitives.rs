use crate::OpError;
use mesh_core::{Axis, DAffine3, DMat3, DVec2, DVec3, EdgeId, Support, VertexId};
use mesh_topology::PolyMesh;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// A parametric shape, centred on its local origin with its main axis along +Y. Lengths in metres.
///
/// Field names are the parameter names of the `create.*` commands and of the creation inputs in
/// the channel box; `shape.set_param` edits them by name.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Primitive {
    Box {
        width: f64,
        height: f64,
        depth: f64,
        sub_width: u32,
        sub_height: u32,
        sub_depth: u32,
    },
    /// In the XZ plane, facing +Y.
    Plane {
        width: f64,
        depth: f64,
        sub_width: u32,
        sub_depth: u32,
    },
    /// Quads with triangle fans at the poles.
    Sphere {
        radius: f64,
        segments: u32,
        rings: u32,
    },
    Icosphere {
        radius: f64,
        subdivisions: u32,
    },
    /// `cap_rings` 0 leaves the ends open, 1 makes one polygon per end, more adds rings of quads
    /// around a smaller polygon.
    Cylinder {
        radius: f64,
        height: f64,
        segments: u32,
        sub_height: u32,
        cap_rings: u32,
    },
    Cone {
        radius: f64,
        height: f64,
        segments: u32,
        sub_height: u32,
        cap_rings: u32,
    },
    Torus {
        radius: f64,
        section_radius: f64,
        segments: u32,
        sides: u32,
    },
    /// Outer radius and wall thickness; a closed solid with a bore.
    Pipe {
        radius: f64,
        thickness: f64,
        height: f64,
        segments: u32,
        sub_height: u32,
    },
    /// One regular polygon in the XZ plane, facing +Y.
    Disc {
        radius: f64,
        segments: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimitiveKind {
    Box,
    Plane,
    Sphere,
    Icosphere,
    Cylinder,
    Cone,
    Torus,
    Pipe,
    Disc,
}

impl PrimitiveKind {
    pub const ALL: [PrimitiveKind; 9] = [
        PrimitiveKind::Box,
        PrimitiveKind::Plane,
        PrimitiveKind::Sphere,
        PrimitiveKind::Icosphere,
        PrimitiveKind::Cylinder,
        PrimitiveKind::Cone,
        PrimitiveKind::Torus,
        PrimitiveKind::Pipe,
        PrimitiveKind::Disc,
    ];

    /// Used for node names: `Box1`.
    pub const fn label(self) -> &'static str {
        match self {
            PrimitiveKind::Box => "Box",
            PrimitiveKind::Plane => "Plane",
            PrimitiveKind::Sphere => "Sphere",
            PrimitiveKind::Icosphere => "Icosphere",
            PrimitiveKind::Cylinder => "Cylinder",
            PrimitiveKind::Cone => "Cone",
            PrimitiveKind::Torus => "Torus",
            PrimitiveKind::Pipe => "Pipe",
            PrimitiveKind::Disc => "Disc",
        }
    }
}

pub(crate) const fn support(kind: PrimitiveKind) -> Support {
    match kind {
        PrimitiveKind::Box
        | PrimitiveKind::Plane
        | PrimitiveKind::Sphere
        | PrimitiveKind::Icosphere
        | PrimitiveKind::Cylinder
        | PrimitiveKind::Cone
        | PrimitiveKind::Torus
        | PrimitiveKind::Pipe
        | PrimitiveKind::Disc => Support::Ready,
    }
}

/// A primitive and the axis it was built along. Kept with a shape until its mesh is edited
/// directly, which makes the parameters editable after creation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrimitiveSource {
    #[serde(flatten)]
    pub primitive: Primitive,
    pub axis: Axis,
}

impl PrimitiveSource {
    pub fn build(&self) -> Result<PolyMesh, OpError> {
        let mut mesh = self.primitive.build()?;
        // Proper rotations that carry +Y to the axis.
        let turn = match self.axis {
            Axis::Y => return Ok(mesh),
            Axis::X => DMat3::from_cols(DVec3::Y, DVec3::X, DVec3::NEG_Z),
            Axis::Z => DMat3::from_cols(DVec3::X, DVec3::Z, DVec3::NEG_Y),
        };
        mesh.transform(&DAffine3::from_mat3(turn));
        Ok(mesh)
    }
}

impl Primitive {
    pub const fn kind(&self) -> PrimitiveKind {
        match self {
            Primitive::Box { .. } => PrimitiveKind::Box,
            Primitive::Plane { .. } => PrimitiveKind::Plane,
            Primitive::Sphere { .. } => PrimitiveKind::Sphere,
            Primitive::Icosphere { .. } => PrimitiveKind::Icosphere,
            Primitive::Cylinder { .. } => PrimitiveKind::Cylinder,
            Primitive::Cone { .. } => PrimitiveKind::Cone,
            Primitive::Torus { .. } => PrimitiveKind::Torus,
            Primitive::Pipe { .. } => PrimitiveKind::Pipe,
            Primitive::Disc { .. } => PrimitiveKind::Disc,
        }
    }

    pub fn build(&self) -> Result<PolyMesh, OpError> {
        match *self {
            Primitive::Box { width, height, depth, sub_width, sub_height, sub_depth } => {
                build_box([width, height, depth], [sub_width, sub_height, sub_depth])
            }
            Primitive::Plane { width, depth, sub_width, sub_depth } => build_plane([width, depth], [sub_width, sub_depth]),
            Primitive::Sphere { radius, segments, rings } => build_sphere(radius, segments, rings),
            Primitive::Icosphere { radius, subdivisions } => build_icosphere(radius, subdivisions),
            Primitive::Cylinder { radius, height, segments, sub_height, cap_rings } => {
                build_cylinder(radius, height, segments, sub_height, cap_rings)
            }
            Primitive::Cone { radius, height, segments, sub_height, cap_rings } => {
                build_cone(radius, height, segments, sub_height, cap_rings)
            }
            Primitive::Torus { radius, section_radius, segments, sides } => build_torus(radius, section_radius, segments, sides),
            Primitive::Pipe { radius, thickness, height, segments, sub_height } => {
                build_pipe(radius, thickness, height, segments, sub_height)
            }
            Primitive::Disc { radius, segments } => {
                let mut l = Lathe::new(count("segments", segments, 3, 500)?);
                let rim = l.ring(length("radius", radius)?, 0.0);
                l.cap(&rim, 1.0, DVec2::splat(0.5), 0.5, true)?;
                Ok(l.mesh)
            }
        }
    }
}

fn length(name: &'static str, v: f64) -> Result<f64, OpError> {
    if v.is_finite() && v > 0.0 { Ok(v) } else { Err(OpError::bad(name, "must be greater than zero")) }
}

fn count(name: &'static str, v: u32, min: u32, max: u32) -> Result<u32, OpError> {
    if (min..=max).contains(&v) { Ok(v) } else { Err(OpError::bad(name, format!("must be between {min} and {max}"))) }
}

fn build_box(size: [f64; 3], sub: [u32; 3]) -> Result<PolyMesh, OpError> {
    let size = DVec3::new(length("width", size[0])?, length("height", size[1])?, length("depth", size[2])?);
    let sub = [count("sub_width", sub[0], 1, 500)?, count("sub_height", sub[1], 1, 500)?, count("sub_depth", sub[2], 1, 500)?];
    let mut mesh = PolyMesh::new();
    let mut points = HashMap::new();
    // Per side: the fixed axis, its sign, and the two running axes with u x v pointing outward.
    let sides = [(2, 1, 0, 1), (2, 0, 1, 0), (1, 1, 2, 0), (1, 0, 0, 2), (0, 1, 1, 2), (0, 0, 2, 1)];
    for (side, (fixed, high, u, v)) in sides.into_iter().enumerate() {
        // Each side has its own cell of a 3 x 2 uv layout.
        let cell = DVec2::new((side % 3) as f64 / 3.0, (side / 3) as f64 / 2.0);
        for j in 0..sub[v] {
            for i in 0..sub[u] {
                let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(a, b)| {
                    let mut grid = [0u32; 3];
                    grid[fixed] = high * sub[fixed];
                    grid[u] = a;
                    grid[v] = b;
                    let id = *points.entry(grid).or_insert_with(|| {
                        let t = DVec3::from_array(std::array::from_fn(|k| f64::from(grid[k]) / f64::from(sub[k]) - 0.5));
                        mesh.add_vertex(t * size)
                    });
                    let uv = DVec2::new(f64::from(a) / f64::from(sub[u]) / 3.0, f64::from(b) / f64::from(sub[v]) / 2.0);
                    (id, Some(cell + uv))
                });
                mesh.add_face_with(&corners, 0)?;
            }
        }
    }
    // The twelve edges of the solid break the smooth normals, whatever the subdivision.
    let grid: HashMap<VertexId, [u32; 3]> = points.into_iter().map(|(g, v)| (v, g)).collect();
    let on_two_sides = |[a, b]: [VertexId; 2]| {
        let (a, b) = (grid[&a], grid[&b]);
        (0..3).filter(|&k| a[k] == b[k] && (a[k] == 0 || a[k] == sub[k])).count() == 2
    };
    let hard: Vec<EdgeId> = mesh.edges().iter().filter(|e| on_two_sides(e.v)).map(|e| e.id).collect();
    for e in hard {
        mesh.set_hard(e, true)?;
    }
    Ok(mesh)
}

fn build_plane(size: [f64; 2], sub: [u32; 2]) -> Result<PolyMesh, OpError> {
    let (w, d) = (length("width", size[0])?, length("depth", size[1])?);
    let (nx, nz) = (count("sub_width", sub[0], 1, 1000)?, count("sub_depth", sub[1], 1, 1000)?);
    let mut mesh = PolyMesh::new();
    let at = |i: u32, j: u32| DVec2::new(f64::from(i) / f64::from(nx), f64::from(j) / f64::from(nz));
    // Rows from the front (+Z) to the back.
    let mut rows = Vec::new();
    for j in 0..=nz {
        let row = (0..=nx).map(|i| (at(i, j) - 0.5) * DVec2::new(w, -d));
        rows.push(row.map(|p| mesh.add_vertex(DVec3::new(p.x, 0.0, p.y))).collect::<Vec<_>>());
    }
    for j in 0..nz {
        for i in 0..nx {
            let quad = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            mesh.add_face_with(&quad.map(|(a, b)| (rows[b as usize][a as usize], Some(at(a, b)))), 0)?;
        }
    }
    Ok(mesh)
}

/// Cosine and sine of `i / n` of a turn, exact at the quarter turns and symmetric between them.
fn turn(i: u32, n: u32) -> DVec2 {
    let (quarter, rest) = (4 * i / n % 4, 4 * i % n);
    let (s, c) = if 2 * rest <= n {
        (f64::from(rest) / f64::from(n) * FRAC_PI_2).sin_cos()
    } else {
        let (c, s) = (f64::from(n - rest) / f64::from(n) * FRAC_PI_2).sin_cos();
        (s, c)
    };
    match quarter {
        0 => DVec2::new(c, s),
        1 => DVec2::new(-s, c),
        2 => DVec2::new(-c, -s),
        _ => DVec2::new(s, -c),
    }
}

/// Builds surfaces of revolution about +Y. A profile that goes from the bottom centre outward, up
/// and back inward has its outside on the right side of every band.
struct Lathe {
    mesh: PolyMesh,
    n: u32,
}

impl Lathe {
    fn new(n: u32) -> Self {
        Lathe { mesh: PolyMesh::new(), n }
    }

    /// Counter-clockwise seen from +Y, starting at +X.
    fn ring(&mut self, radius: f64, y: f64) -> Vec<VertexId> {
        (0..self.n)
            .map(|i| {
                let t = turn(i, self.n) * radius;
                self.mesh.add_vertex(DVec3::new(t.x, y, -t.y))
            })
            .collect()
    }

    /// Quads from ring `a` to the next ring `b` of the profile. `uv` gets the fraction of a turn
    /// (up to 1 at the seam) and whether the corner is on `b`.
    fn band(&mut self, a: &[VertexId], b: &[VertexId], uv: impl Fn(u32, bool) -> DVec2) -> Result<(), OpError> {
        for i in 0..self.n {
            let (k, next) = (i as usize, ((i + 1) % self.n) as usize);
            let quad = [
                (a[k], Some(uv(i, false))),
                (a[next], Some(uv(i + 1, false))),
                (b[next], Some(uv(i + 1, true))),
                (b[k], Some(uv(i, true))),
            ];
            self.mesh.add_face_with(&quad, 0)?;
        }
        Ok(())
    }

    /// Side of a body: the full turn is the full width of the rectangle `low..high`.
    fn wall(&mut self, a: &[VertexId], b: &[VertexId], low: f64, high: f64) -> Result<(), OpError> {
        let n = f64::from(self.n);
        self.band(a, b, |i, on_b| DVec2::new(f64::from(i) / n, if on_b { high } else { low }))
    }

    /// Triangles from a ring to a pole. `v` holds the uv heights of the ring and the pole.
    fn fan(&mut self, ring: &[VertexId], pole: VertexId, up: bool, v: [f64; 2]) -> Result<(), OpError> {
        let n = f64::from(self.n);
        for i in 0..self.n {
            let next = ((i + 1) % self.n) as usize;
            let a = (ring[i as usize], Some(DVec2::new(f64::from(i) / n, v[0])));
            let b = (ring[next], Some(DVec2::new(f64::from(i + 1) / n, v[0])));
            let top = (pole, Some(DVec2::new((f64::from(i) + 0.5) / n, v[1])));
            self.mesh.add_face_with(&if up { [a, b, top] } else { [b, a, top] }, 0)?;
        }
        Ok(())
    }

    /// One polygon over a ring. Seen from its own side the disc lies upright at `centre` in uv
    /// space; `fraction` is the size of this ring within the whole cap.
    fn cap(&mut self, ring: &[VertexId], fraction: f64, centre: DVec2, size: f64, up: bool) -> Result<(), OpError> {
        let mut outline: Vec<_> =
            (0..self.n).map(|i| (ring[i as usize], Some(centre + cap_uv(turn(i, self.n), up) * fraction * size))).collect();
        if !up {
            outline.reverse();
        }
        self.mesh.add_face_with(&outline, 0)?;
        Ok(())
    }

    /// A flat end: `rings - 1` bands of quads around one polygon. `rings` 0 leaves it open.
    fn flat_end(&mut self, rim: &[VertexId], radius: f64, y: f64, rings: u32, centre: DVec2, up: bool) -> Result<(), OpError> {
        const SIZE: f64 = 0.25;
        if rings == 0 {
            return Ok(());
        }
        let n = self.n;
        let mut outer = rim.to_vec();
        for k in (1..rings).rev() {
            let inner = self.ring(radius * f64::from(k) / f64::from(rings), y);
            let uv = |i: u32, inside: bool| {
                let f = f64::from(if inside { k } else { k + 1 }) / f64::from(rings);
                centre + cap_uv(turn(i % n, n), up) * f * SIZE
            };
            if up {
                self.band(&outer, &inner, uv)?;
            } else {
                self.band(&inner, &outer, |i, on_outer| uv(i, !on_outer))?;
            }
            outer = inner;
        }
        self.cap(&outer, 1.0 / f64::from(rings), centre, SIZE, up)
    }

    /// Smooth shading breaks at these closed rings.
    fn harden(&mut self, ring: &[VertexId]) -> Result<(), OpError> {
        for i in 0..ring.len() {
            if let Some(e) = self.mesh.edge_between(ring[i], ring[(i + 1) % ring.len()]) {
                self.mesh.set_hard(e, true)?;
            }
        }
        Ok(())
    }
}

/// The bottom is seen from below, where the turn runs the other way.
fn cap_uv(t: DVec2, up: bool) -> DVec2 {
    if up { t } else { DVec2::new(t.x, -t.y) }
}

fn build_sphere(radius: f64, segments: u32, rings: u32) -> Result<PolyMesh, OpError> {
    let r = length("radius", radius)?;
    let mut l = Lathe::new(count("segments", segments, 3, 500)?);
    let rings = count("rings", rings, 2, 500)?;
    let south = l.mesh.add_vertex(DVec3::new(0.0, -r, 0.0));
    let v = |j: u32| f64::from(j) / f64::from(rings);
    let mut below: Vec<VertexId> = Vec::new();
    for j in 1..rings {
        // From the south pole: half a turn over all rings.
        let t = turn(j, 2 * rings) * r;
        let ring = l.ring(t.y, -t.x);
        if j == 1 {
            l.fan(&ring, south, false, [v(1), 0.0])?;
        } else {
            l.wall(&below, &ring, v(j - 1), v(j))?;
        }
        below = ring;
    }
    let north = l.mesh.add_vertex(DVec3::new(0.0, r, 0.0));
    l.fan(&below, north, true, [v(rings - 1), 1.0])?;
    Ok(l.mesh)
}

const BOTTOM_UV: DVec2 = DVec2::new(0.25, 0.75);
const TOP_UV: DVec2 = DVec2::new(0.75, 0.75);

fn build_cylinder(radius: f64, height: f64, segments: u32, sub: u32, cap_rings: u32) -> Result<PolyMesh, OpError> {
    let (r, h) = (length("radius", radius)?, length("height", height)?);
    let mut l = Lathe::new(count("segments", segments, 3, 500)?);
    let (sub, caps) = (count("sub_height", sub, 1, 500)?, count("cap_rings", cap_rings, 0, 100)?);
    let rings: Vec<_> = (0..=sub).map(|j| l.ring(r, h * (f64::from(j) / f64::from(sub) - 0.5))).collect();
    // The side takes the lower half of the uv square, the ends a disc each above it.
    for (j, w) in rings.windows(2).enumerate() {
        l.wall(&w[0], &w[1], 0.5 * j as f64 / f64::from(sub), 0.5 * (j + 1) as f64 / f64::from(sub))?;
    }
    l.flat_end(&rings[0], r, -0.5 * h, caps, BOTTOM_UV, false)?;
    l.flat_end(&rings[sub as usize], r, 0.5 * h, caps, TOP_UV, true)?;
    if caps > 0 {
        l.harden(&rings[0])?;
        l.harden(&rings[sub as usize])?;
    }
    Ok(l.mesh)
}

fn build_cone(radius: f64, height: f64, segments: u32, sub: u32, cap_rings: u32) -> Result<PolyMesh, OpError> {
    let (r, h) = (length("radius", radius)?, length("height", height)?);
    let mut l = Lathe::new(count("segments", segments, 3, 500)?);
    let (sub, caps) = (count("sub_height", sub, 1, 500)?, count("cap_rings", cap_rings, 0, 100)?);
    let at = |j: u32| f64::from(j) / f64::from(sub);
    let rings: Vec<_> = (0..sub).map(|j| l.ring(r * (1.0 - at(j)), h * (at(j) - 0.5))).collect();
    for (j, w) in (0u32..).zip(rings.windows(2)) {
        l.wall(&w[0], &w[1], 0.5 * at(j), 0.5 * at(j + 1))?;
    }
    let apex = l.mesh.add_vertex(DVec3::new(0.0, 0.5 * h, 0.0));
    l.fan(&rings[sub as usize - 1], apex, true, [0.5 * at(sub - 1), 0.5])?;
    l.flat_end(&rings[0], r, -0.5 * h, caps, BOTTOM_UV, false)?;
    if caps > 0 {
        l.harden(&rings[0])?;
    }
    Ok(l.mesh)
}

fn build_torus(radius: f64, section: f64, segments: u32, sides: u32) -> Result<PolyMesh, OpError> {
    let (r, s) = (length("radius", radius)?, length("section_radius", section)?);
    if s >= r {
        return Err(OpError::bad("section_radius", "must be smaller than the radius, or the tube runs into itself"));
    }
    let mut l = Lathe::new(count("segments", segments, 3, 500)?);
    let sides = count("sides", sides, 3, 500)?;
    // Around the section from the outer equator upward.
    let rings: Vec<_> = (0..sides)
        .map(|j| {
            let t = turn(j, sides) * s;
            l.ring(r + t.x, t.y)
        })
        .collect();
    for j in 0..sides {
        let next = &rings[((j + 1) % sides) as usize];
        l.wall(&rings[j as usize], next, f64::from(j) / f64::from(sides), f64::from(j + 1) / f64::from(sides))?;
    }
    Ok(l.mesh)
}

fn build_pipe(radius: f64, thickness: f64, height: f64, segments: u32, sub: u32) -> Result<PolyMesh, OpError> {
    let (r, t, h) = (length("radius", radius)?, length("thickness", thickness)?, length("height", height)?);
    if t >= r {
        return Err(OpError::bad("thickness", "must be smaller than the radius"));
    }
    let mut l = Lathe::new(count("segments", segments, 3, 500)?);
    let sub = count("sub_height", sub, 1, 500)?;
    let at = |j: u32| f64::from(j) / f64::from(sub);
    let outer: Vec<_> = (0..=sub).map(|j| l.ring(r, h * (at(j) - 0.5))).collect();
    let inner: Vec<_> = (0..=sub).map(|j| l.ring(r - t, h * (at(j) - 0.5))).collect();
    let n = f64::from(l.n);
    // Outside, bore, and the two rims as strips in the quarters of the uv square.
    for j in 0..sub {
        let (k, v) = (j as usize, [0.25 * at(j), 0.25 * at(j + 1)]);
        l.wall(&outer[k], &outer[k + 1], v[0], v[1])?;
        l.band(&inner[k + 1], &inner[k], |i, low| DVec2::new(1.0 - f64::from(i) / n, 0.25 + if low { v[0] } else { v[1] }))?;
    }
    let last = sub as usize;
    l.wall(&inner[0], &outer[0], 0.5, 0.75)?;
    l.wall(&outer[last], &inner[last], 0.75, 1.0)?;
    for ring in [&outer[0], &outer[last], &inner[0], &inner[last]] {
        l.harden(ring)?;
    }
    Ok(l.mesh)
}

fn build_icosphere(radius: f64, subdivisions: u32) -> Result<PolyMesh, OpError> {
    let r = length("radius", radius)?;
    let levels = count("subdivisions", subdivisions, 0, 7)?;
    // Poles on the axis, and two rings of five at a height of 1 / sqrt(5).
    let (y, w) = (0.2f64.sqrt(), 0.8f64.sqrt());
    let mut points = vec![DVec3::NEG_Y];
    for (sign, shift) in [(-1.0, 0), (1.0, 1)] {
        points.extend((0..5).map(|i| {
            let t = turn(2 * i + shift, 10) * w;
            DVec3::new(t.x, sign * y, -t.y)
        }));
    }
    points.push(DVec3::Y);
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for i in 0..5 {
        let k = (i + 1) % 5;
        tris.extend([[1 + k, 1 + i, 0], [1 + i, 1 + k, 6 + i], [1 + k, 6 + k, 6 + i], [6 + i, 6 + k, 11]]);
    }
    for _ in 0..levels {
        let mut middle: HashMap<[usize; 2], usize> = HashMap::new();
        let mut mid = |a: usize, b: usize| {
            *middle.entry([a.min(b), a.max(b)]).or_insert_with(|| {
                points.push((points[a] + points[b]).normalize());
                points.len() - 1
            })
        };
        let mut next = Vec::with_capacity(tris.len() * 4);
        for [a, b, c] in tris {
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            next.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
        tris = next;
    }
    let mut mesh = PolyMesh::new();
    let ids: Vec<VertexId> = points.iter().map(|p| mesh.add_vertex(*p * r)).collect();
    for t in tris {
        // Longitude and latitude, unwrapped per face at the seam. A pole takes the longitude of the
        // middle of the opposite edge.
        let pole = |k: usize| points[k].x.hypot(points[k].z) < 1e-9;
        let mut u = t.map(|k| (-points[k].z).atan2(points[k].x).rem_euclid(TAU) / TAU);
        let ring = || (0..3).filter(|&i| !pole(t[i]));
        let high = ring().map(|i| u[i]).fold(0.0, f64::max);
        for i in ring() {
            if high - u[i] > 0.5 {
                u[i] += 1.0;
            }
        }
        if let Some(p) = (0..3).find(|&i| pole(t[i])) {
            u[p] = 0.5 * (u[(p + 1) % 3] + u[(p + 2) % 3]);
        }
        let v = t.map(|k| points[k].y.clamp(-1.0, 1.0).asin() / PI + 0.5);
        let corner = |i: usize| (ids[t[i]], Some(DVec2::new(u[i], v[i])));
        mesh.add_face_with(&[corner(0), corner(1), corner(2)], 0)?;
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_topology::IssueKind;

    fn the_box(sub: u32) -> Primitive {
        Primitive::Box { width: 2.0, height: 3.0, depth: 4.0, sub_width: sub, sub_height: 1, sub_depth: 1 }
    }

    #[test]
    fn box_is_closed_and_measures_right() {
        for (sub, faces) in [(1, 6), (3, 14)] {
            let m = the_box(sub).build().unwrap();
            m.check().unwrap();
            let s = m.stats();
            assert_eq!((s.faces, s.euler, s.closed, s.shells), (faces, 2, true, 1));
            assert!((s.signed_volume - 24.0).abs() < 1e-12);
            assert!(m.faces().iter().flat_map(|f| f.corners()).all(|c| c.uv.is_some()));
        }
    }

    #[test]
    fn axis_turns_the_shape_without_mirroring_it() {
        for (axis, size) in
            [(Axis::X, DVec3::new(3., 2., 4.)), (Axis::Y, DVec3::new(2., 3., 4.)), (Axis::Z, DVec3::new(2., 4., 3.))]
        {
            let m = PrimitiveSource { primitive: the_box(1), axis }.build().unwrap();
            assert!((m.bounds().size() - size).length() < 1e-12, "{axis:?}");
            assert!(m.stats().signed_volume > 0.0);
        }
    }

    #[test]
    fn bad_sizes_name_the_parameter() {
        let p = Primitive::Box { width: 0.0, height: 1.0, depth: 1.0, sub_width: 1, sub_height: 1, sub_depth: 1 };
        assert_eq!(p.build().unwrap_err().to_string(), "width must be greater than zero");
    }

    fn uv_area(f: &mesh_topology::Face) -> f64 {
        let uv: Vec<DVec2> = f.outer().iter().map(|c| c.uv.unwrap()).collect();
        (0..uv.len()).map(|i| uv[i].perp_dot(uv[(i + 1) % uv.len()])).sum::<f64>() * 0.5
    }

    /// (vertices, edges, faces, euler, closed) and the volume of the round solid it approaches.
    fn expect(p: Primitive, counts: (usize, usize, usize), closed: bool, volume: Option<f64>) {
        let m = p.build().unwrap();
        m.check().unwrap();
        let s = m.stats();
        assert_eq!((s.vertices, s.edges, s.faces, s.closed, s.shells), (counts.0, counts.1, counts.2, closed, 1), "{p:?}");
        assert!(m.validate().iter().all(|i| i.kind == IssueKind::OpenBorder), "{p:?}: {:?}", m.validate());
        assert_eq!(m.validate().is_empty(), closed);
        if let Some(v) = volume {
            assert!((s.signed_volume - v).abs() < 0.02 * v, "{p:?}: {} against {v}", s.signed_volume);
        }
        for f in m.faces() {
            assert!(uv_area(f) > 0.0, "{p:?}: face {} is mirrored in uv space", f.id);
            assert!(f.corners().all(|c| c.uv.is_some_and(|t| t.min_element() >= -1e-12 && t.y <= 1.0 + 1e-12)));
        }
    }

    #[test]
    fn round_primitives_are_sound() {
        let (radius, height) = (1.0, 2.0);
        let ball = Some(4.0 / 3.0 * PI);
        expect(Primitive::Sphere { radius, segments: 48, rings: 24 }, (2 + 23 * 48, 48 * (23 + 24), 48 * 24), true, ball);
        expect(Primitive::Sphere { radius, segments: 3, rings: 2 }, (5, 9, 6), true, None);
        expect(Primitive::Icosphere { radius, subdivisions: 0 }, (12, 30, 20), true, None);
        expect(Primitive::Icosphere { radius, subdivisions: 4 }, (2562, 7680, 5120), true, ball);
        let cylinder = |sub_height, cap_rings| Primitive::Cylinder { radius, height, segments: 40, sub_height, cap_rings };
        expect(cylinder(1, 1), (80, 120, 42), true, Some(2.0 * PI));
        expect(cylinder(3, 3), (160 + 160, 40 * 7 + 160 * 2, 120 + 160 + 2), true, Some(2.0 * PI));
        expect(cylinder(2, 0), (120, 200, 80), false, None);
        let cone = |sub_height, cap_rings| Primitive::Cone { radius, height, segments: 40, sub_height, cap_rings };
        expect(cone(1, 1), (41, 80, 41), true, Some(2.0 / 3.0 * PI));
        expect(cone(4, 2), (161 + 40, 320 + 80, 160 + 41), true, Some(2.0 / 3.0 * PI));
        expect(cone(1, 0), (41, 80, 40), false, None);
        let torus = Primitive::Torus { radius, section_radius: 0.25, segments: 48, sides: 24 };
        expect(torus, (1152, 2304, 1152), true, Some(2.0 * PI * PI * 0.0625));
        let pipe = Primitive::Pipe { radius, thickness: 0.25, height, segments: 40, sub_height: 2 };
        expect(pipe, (240, 480, 240), true, Some(2.0 * PI * (1.0 - 0.5625)));
        assert_eq!((torus.build().unwrap().stats().euler, pipe.build().unwrap().stats().euler), (0, 0));
    }

    #[test]
    fn sheets_face_up() {
        let plane = Primitive::Plane { width: 2.0, depth: 3.0, sub_width: 4, sub_depth: 5 };
        expect(plane, (30, 49, 20), false, None);
        let disc = Primitive::Disc { radius: 1.0, segments: 8 };
        expect(disc, (8, 8, 1), false, None);
        for p in [plane, disc] {
            let m = p.build().unwrap();
            assert!(m.faces().iter().all(|f| m.face_normal(f).abs_diff_eq(DVec3::Y, 1e-12)));
        }
        assert!((plane.build().unwrap().stats().area - 6.0).abs() < 1e-12);
    }

    #[test]
    fn rims_are_hard_and_round_sides_are_not() {
        let hard = |p: Primitive| p.build().unwrap().edges().iter().filter(|e| e.hard).count();
        assert_eq!((hard(the_box(1)), hard(the_box(3))), (12, 20));
        let cylinder = |cap_rings| Primitive::Cylinder { radius: 1.0, height: 1.0, segments: 8, sub_height: 2, cap_rings };
        assert_eq!((hard(cylinder(2)), hard(cylinder(0))), (16, 0));
        assert_eq!(hard(Primitive::Sphere { radius: 1.0, segments: 8, rings: 4 }), 0);
    }

    #[test]
    fn quarter_turns_are_exact() {
        let m = Primitive::Cylinder { radius: 0.01, height: 0.02, segments: 20, sub_height: 1, cap_rings: 1 }.build().unwrap();
        assert_eq!(m.bounds().size(), DVec3::splat(0.02));
        for n in [3, 8, 12, 20, 45] {
            for i in 0..n {
                let (t, a) = (turn(i, n), f64::from(i) / f64::from(n) * TAU);
                assert!(t.abs_diff_eq(DVec2::new(a.cos(), a.sin()), 1e-14), "{i}/{n}");
            }
        }
    }

    #[test]
    fn impossible_rounds_are_refused() {
        let torus = Primitive::Torus { radius: 1.0, section_radius: 1.0, segments: 8, sides: 8 };
        let pipe = Primitive::Pipe { radius: 1.0, thickness: 1.0, height: 1.0, segments: 8, sub_height: 1 };
        let flat = Primitive::Sphere { radius: 1.0, segments: 2, rings: 8 };
        for (p, name) in [(torus, "section_radius"), (pipe, "thickness"), (flat, "segments")] {
            assert!(matches!(p.build(), Err(OpError::BadParameter { name: n, .. }) if n == name));
        }
    }

    #[test]
    fn stored_form_is_flat() {
        let s = PrimitiveSource { primitive: Primitive::Disc { radius: 1.0, segments: 8 }, axis: Axis::Y };
        let v = serde_json::to_value(s).unwrap();
        assert_eq!(v, serde_json::json!({"kind": "disc", "radius": 1.0, "segments": 8, "axis": "y"}));
        assert_eq!(serde_json::from_value::<PrimitiveSource>(v).unwrap(), s);
    }
}
