//! Meshes in the memory of the graphics device: building what is drawn, and getting room for it.

use crate::normals;
use crate::render::{LineInstance, TriVertex, f32x3, rgba8};
use crate::wgpu;
use bytemuck::Pod;
use mesh_core::memory::Memory;
use mesh_core::{Aabb, DVec3};
use mesh_scene::Material;
use mesh_topology::{PolyMesh, triangulate_face};
use std::collections::HashMap;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

pub(crate) struct Buffer {
    pub buffer: wgpu::Buffer,
    /// Of the elements in it.
    pub count: u32,
}

/// Puts data on the device. `None` when there is none, or no room for it. What asks here has to go on without.
///
/// wgpu ends the program when a buffer cannot be made and nobody looks, so everything the size of which
/// depends on the scene goes through here.
pub(crate) fn upload<T: Pod>(device: &wgpu::Device, data: &[T], usage: wgpu::BufferUsages) -> Option<Buffer> {
    /// From this size on the other side of the ledger is looked at as well.
    const LARGE: u64 = 32 << 20;
    let bytes: &[u8] = bytemuck::cast_slice(data);
    let size = (bytes.len() as u64).next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT);
    let count = u32::try_from(data.len()).ok().filter(|n| *n > 0)?;
    if size > device.limits().max_buffer_size {
        return None;
    }
    // It passes through main memory, and stays there with many devices.
    if size >= LARGE && Memory::now().is_some_and(|m| m.to_spend() < 2 * size) {
        return None;
    }
    let make = |size, mapped_at_creation| {
        device.create_buffer(&wgpu::BufferDescriptor { label: Some("viewport"), size, usage, mapped_at_creation })
    };
    let scopes = [wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::Internal, wgpu::ErrorFilter::OutOfMemory]
        .map(|f| device.push_error_scope(f));
    let buffer = make(size, true);
    if size >= LARGE {
        // Something has to be left for the interface, which cannot do without.
        drop(make(LARGE, false));
    }
    // The last one opened closes first.
    let errors = scopes.into_iter().rev().map(|s| now(s.pop()).is_none_or(|e| e.is_some()));
    let failed = errors.filter(|failed| *failed).count() > 0;
    if failed {
        return None;
    }
    buffer.get_mapped_range_mut(..).ok()?.slice(..bytes.len()).copy_from_slice(bytes);
    buffer.unmap();
    Some(Buffer { buffer, count })
}

/// The result of a future that has it at once, as those of error scopes do.
fn now<T>(f: impl Future<Output = T>) -> Option<T> {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(t) => Some(t),
        Poll::Pending => None,
    }
}

/// Triangles that share their vertices.
pub(crate) struct Surface {
    vertices: Vec<TriVertex>,
    indices: Vec<u32>,
}

/// Meshes with fewer triangles are always drawn whole.
const DENSE: usize = 20_000;

impl Surface {
    fn new(mesh: &PolyMesh, materials: &[Material]) -> Self {
        const NONE: u32 = u32::MAX;
        let normals = normals::corner_normals(mesh);
        let mut vertices: Vec<TriVertex> = Vec::with_capacity(mesh.vertices().len());
        let mut indices = Vec::new();
        // What a vertex of the mesh has become so far: more than one where creases or materials meet.
        let mut newest = vec![NONE; mesh.vertices().len()];
        let mut older: Vec<u32> = Vec::with_capacity(mesh.vertices().len());
        let mut ring = Vec::new();
        let mut first = 0;
        for f in mesh.faces() {
            let slot = materials.iter().find(|m| m.slot == f.material).or(materials.first());
            let c = slot.map_or([0.6; 3], |m| m.color);
            let color = rgba8([c[0], c[1], c[2], 1.0]);
            ring.clear();
            for (corner, normal) in f.outer().iter().zip(&normals[first..]) {
                let at = mesh.vertices().binary_search_by_key(&corner.vertex, |v| v.id).unwrap_or(0);
                let normal = snorm(*normal);
                let mut i = newest[at];
                while i != NONE && (vertices[i as usize].normal, vertices[i as usize].color) != (normal, color) {
                    i = older[i as usize];
                }
                if i == NONE {
                    i = vertices.len() as u32;
                    vertices.push(TriVertex { position: f32x3(mesh.vertices()[at].position), normal, color });
                    older.push(newest[at]);
                    newest[at] = i;
                }
                ring.push(i);
            }
            indices.extend(triangulate_face(mesh, f).into_iter().flatten().map(|i| ring[i]));
            first += f.corners().count();
        }
        Surface { vertices, indices }
    }

    /// The triangles that are left when all vertices in one cell become one. The vertices stay where they are.
    fn coarser(&self, indices: &[u32], bounds: &Aabb, cells: u32) -> Vec<u32> {
        let low = bounds.min.as_vec3();
        let scale = cells as f32 / bounds.size().max_element() as f32;
        let mut cell_of: HashMap<[u32; 3], Vec<u32>> = HashMap::new();
        let mut now = vec![u32::MAX; self.vertices.len()];
        let mut out = Vec::new();
        for t in indices.as_chunks::<3>().0 {
            let t = t.map(|i| {
                if now[i as usize] == u32::MAX {
                    let v = &self.vertices[i as usize];
                    let at = |k: usize| ((v.position[k] - low[k]) * scale) as u32;
                    let met = cell_of.entry([at(0), at(1), at(2)]).or_default();
                    // Creases and borders of materials stay.
                    let like = |o: &&u32| {
                        let o = &self.vertices[**o as usize];
                        o.color == v.color && dot(o.normal, v.normal) > 0.5
                    };
                    now[i as usize] = met.iter().find(like).copied().unwrap_or_else(|| {
                        met.push(i);
                        i
                    });
                }
                now[i as usize]
            });
            if t[0] != t[1] && t[1] != t[2] && t[2] != t[0] {
                // One that was turned over would show the dark side of the surface.
                let [a, b, c] = t.map(|i| &self.vertices[i as usize]);
                let [p, q, r] = [a, b, c].map(|v| DVec3::from(v.position.map(f64::from)));
                let normal = |v: &TriVertex| DVec3::new(v.normal[0].into(), v.normal[1].into(), v.normal[2].into());
                let over = (q - p).cross(r - p).dot(normal(a) + normal(b) + normal(c)) < 0.0;
                out.extend(if over { [t[0], t[2], t[1]] } else { t });
            }
        }
        out
    }
}

pub(crate) fn snorm(n: [f32; 3]) -> [i16; 4] {
    let s = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
    [s(n[0]), s(n[1]), s(n[2]), 0]
}

fn dot(a: [i16; 4], b: [i16; 4]) -> f32 {
    a.iter().zip(b).map(|(a, b)| f32::from(*a) * f32::from(b)).sum::<f32>() / (32767.0 * 32767.0)
}

/// Something that is made when it is first needed. `Some(None)`: there is none, or it did not fit.
type Lazy<T> = Option<Option<T>>;

/// A coarser surface over the same vertices.
struct Level {
    /// Along the longest side of the bounds.
    cells: u32,
    indices: Buffer,
}

pub(crate) struct GpuMesh {
    /// Also keeps the address used as the cache key alive.
    mesh: Arc<PolyMesh>,
    pub materials: Arc<Vec<Material>>,
    surface: Lazy<(Buffer, Buffer)>,
    /// Kept for a dense mesh until its levels are made.
    dense: Option<Surface>,
    levels: Vec<Level>,
    edges: Lazy<Buffer>,
    points: Lazy<Buffer>,
    pub bounds: Aabb,
    pub last_used: u64,
}

impl GpuMesh {
    pub fn new(mesh: Arc<PolyMesh>, materials: Arc<Vec<Material>>, frame: u64) -> Self {
        let bounds = mesh.bounds();
        GpuMesh {
            mesh,
            materials,
            surface: None,
            dense: None,
            levels: Vec::new(),
            edges: None,
            points: None,
            bounds,
            last_used: frame,
        }
    }

    /// Whether the surface can be drawn. One without faces can.
    pub fn has_surface(&mut self, device: &wgpu::Device) -> bool {
        if self.surface.is_none() {
            let s = Surface::new(&self.mesh, &self.materials);
            let vertices = upload(device, &s.vertices, wgpu::BufferUsages::VERTEX);
            let made = vertices.and_then(|v| Some((v, upload(device, &s.indices, wgpu::BufferUsages::INDEX)?)));
            if made.is_some() && s.indices.len() / 3 >= DENSE {
                self.dense = Some(s);
            }
            self.surface = Some(made);
        }
        self.mesh.faces().is_empty() || self.triangles(0) > 0
    }

    /// The coarsest level of which the cells are no longer than this in the shape. 0 is the mesh itself.
    pub fn level(&mut self, device: &wgpu::Device, length: f64) -> usize {
        let side = self.bounds.size().max_element();
        if self.triangles(0) < DENSE || length * 1024.0 < side {
            return 0;
        }
        if let Some(s) = self.dense.take() {
            // A closed surface takes up about this many cells at least; more of them than triangles spare nothing.
            let useful = |cells: &u32| (cells * cells * 3) as usize <= s.indices.len() / 3;
            let mut finer = None;
            for cells in [1024, 512, 256, 128, 64].into_iter().filter(useful) {
                let from: &[u32] = finer.as_deref().unwrap_or(&s.indices);
                let indices = s.coarser(from, &self.bounds, cells);
                if indices.len() * 4 > from.len() * 3 {
                    continue;
                }
                let Some(b) = upload(device, &indices, wgpu::BufferUsages::INDEX) else { break };
                self.levels.push(Level { cells, indices: b });
                finer = Some(indices);
            }
        }
        self.levels.iter().rposition(|l| side / f64::from(l.cells) <= length).map_or(0, |i| i + 1)
    }

    pub fn triangles(&self, level: usize) -> usize {
        self.indices(level).map_or(0, |(_, i)| i.count as usize / 3)
    }

    /// Vertices and indices.
    pub fn indices(&self, level: usize) -> Option<(&Buffer, &Buffer)> {
        let (vertices, all) = self.surface.as_ref()?.as_ref()?;
        Some((vertices, if level == 0 { all } else { &self.levels.get(level - 1)?.indices }))
    }

    /// Any first part of the edges is spread evenly over the mesh, and so it is with the points.
    pub fn edges(&self) -> Option<&Buffer> {
        self.edges.as_ref()?.as_ref()
    }

    pub fn need_edges(&mut self, device: &wgpu::Device) -> u32 {
        let mesh = &self.mesh;
        let made = self.edges.get_or_insert_with(|| {
            let edges = mesh.edges();
            let at = |v| f32x3(mesh.position(v).unwrap_or(DVec3::ZERO));
            // Of a mesh that is too large, some of the edges.
            [1, 4, 16, 64].into_iter().find_map(|part| {
                let some = spread(edges.len()).take(edges.len() / part);
                let lines: Vec<_> = some
                    .map(|i| LineInstance { a: at(edges[i].v[0]), width: 1.2, b: at(edges[i].v[1]), color: [255; 4] })
                    .collect();
                upload(device, &lines, wgpu::BufferUsages::VERTEX)
            })
        });
        made.as_ref().map_or(0, |b| b.count)
    }

    pub fn points(&self) -> Option<&Buffer> {
        self.points.as_ref()?.as_ref()
    }

    pub fn need_points(&mut self, device: &wgpu::Device) -> u32 {
        let mesh = &self.mesh;
        let point = |p| LineInstance { a: p, width: 5.0, b: p, color: [255; 4] };
        let all = mesh.vertices();
        let make = || spread(all.len()).map(|i| point(f32x3(all[i].position))).collect::<Vec<_>>();
        let made = self.points.get_or_insert_with(|| upload(device, &make(), wgpu::BufferUsages::VERTEX));
        made.as_ref().map_or(0, |b| b.count)
    }
}

/// All numbers below `n`, in an order of which every beginning is spread evenly. In plain order for few.
fn spread(n: usize) -> impl Iterator<Item = usize> {
    let gcd = |mut a: usize, mut b: usize| {
        while b > 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let step = if n < DENSE { 1 } else { ((n as f64 * 0.618_034) as usize..).find(|s| gcd(*s, n) == 1).unwrap_or(1) };
    (0..n).scan(0, move |at, _| {
        let i = *at;
        *at = (i + step) % n;
        Some(i)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_ops::Primitive;

    #[test]
    fn a_beginning_is_spread_over_all() {
        for n in [0, 7, 20_000, 30_030] {
            let mut all: Vec<_> = spread(n).collect();
            all.sort_unstable();
            assert!(all.iter().copied().eq(0..n));
        }
        let mut some: Vec<_> = spread(100_000).take(1000).collect();
        some.sort_unstable();
        assert!(some.windows(2).all(|w| w[1] - w[0] < 300));
    }

    #[test]
    fn vertices_are_shared_where_the_surface_is_smooth() {
        let build = |p: Primitive| Surface::new(&p.build().unwrap(), &[]);
        let sphere = build(Primitive::Sphere { radius: 1.0, segments: 200, rings: 200 });
        assert_eq!((sphere.vertices.len(), sphere.indices.len()), (199 * 200 + 2, 3 * 2 * 199 * 200));
        let cube = build(Primitive::Box { width: 1.0, height: 1.0, depth: 1.0, sub_width: 1, sub_height: 1, sub_depth: 1 });
        assert_eq!((cube.vertices.len(), cube.indices.len()), (24, 36));

        let bounds = Aabb { min: DVec3::NEG_ONE, max: DVec3::ONE };
        let less = sphere.coarser(&sphere.indices, &bounds, 64);
        assert!(less.len() * 2 < sphere.indices.len() && less.len() > 30_000, "{}", less.len());
        // It is still closed: every side of a triangle is one of another as well.
        let mut sides: HashMap<(u32, u32), usize> = HashMap::new();
        for t in less.as_chunks::<3>().0 {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *sides.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        assert!(sides.values().all(|n| n % 2 == 0));
    }
}
