use crate::wgpu::{self, util::DeviceExt};
use crate::{
    DisplaySettings, GridSettings, OverlayPrim, Palette, Projection, Shading, SmoothPreview, View, ViewTarget, marks, normals,
};
use bytemuck::{Pod, Zeroable};
use mesh_core::{Aabb, ComponentId, DAffine3, DMat4, DVec3, NodeId};
use mesh_scene::{Document, Material, Payload, SelectMode, Selection, SelectionItem};
use mesh_topology::{PolyMesh, triangulate_face};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TriVertex {
    position: [f32; 3],
    normal: [f32; 3],
    color: [u8; 4],
}

/// A segment, or a point when both ends are equal. Width in points.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct LineInstance {
    pub a: [f32; 3],
    pub width: f32,
    pub b: [f32; 3],
    pub color: [u8; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DrawUniform {
    clip: [f32; 16],
    normal: [f32; 16],
    tint: [f32; 4],
    viewport: [f32; 4],
    flags: [f32; 4],
    extra: [f32; 4],
}

/// Everything one pane shows in one frame.
#[derive(Clone, Copy)]
pub struct FrameInput<'a> {
    pub document: &'a Document,
    pub selection: &'a Selection,
    pub view: &'a View,
    pub display: &'a DisplaySettings,
    pub grid: &'a GridSettings,
    pub palette: &'a Palette,
    pub hover: Option<SelectionItem>,
    /// Drawn last, over everything.
    pub overlay: &'a [OverlayPrim],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStats {
    pub objects: usize,
    pub triangles: usize,
    pub draws: usize,
    /// Objects shown as their cage although the smooth preview is on, because they cannot be
    /// subdivided or are too large for it.
    pub unsmoothed: usize,
}

struct Buffer {
    buffer: wgpu::Buffer,
    count: u32,
}

struct GpuMesh {
    /// Keeps the address used as the cache key alive.
    _mesh: Arc<PolyMesh>,
    materials: Arc<Vec<Material>>,
    triangles: Option<Buffer>,
    edges: Option<Buffer>,
    points: Option<Buffer>,
    bounds: Aabb,
    last_used: u64,
}

/// About how far apart the edges of a mesh are on screen, in points. Dense wires are drawn fainter,
/// or a small object would be nothing but its wire.
fn edge_spacing(view: &View, bounds: &Aabb, edges: u32) -> f64 {
    let across = bounds.size().length() / view.units_per_point(bounds.center());
    across / f64::from(edges.max(1)).sqrt()
}

/// The subdivided surface of a cage.
struct Preview {
    /// Keeps the address used as the cache key alive.
    _cage: Arc<PolyMesh>,
    smooth: Option<Arc<PolyMesh>>,
    last_used: u64,
}

/// Uploads and previews not needed for this many renders are dropped. Every step of a drag makes new
/// meshes, so this must stay small; all shown meshes count as used, also those out of view.
const KEEP: u64 = 8;

/// One mesh on screen.
struct Shown {
    depth: f64,
    node: NodeId,
    cage: usize,
    /// The cage, or its smooth preview.
    surface: usize,
    world: DAffine3,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pipe {
    Opaque,
    /// Blended, depth tested, no depth write.
    Glaze,
    Line,
    /// On top of everything.
    OverlayTriangle,
    OverlayLine,
}

enum Source {
    Triangles(usize),
    Edges(usize),
    Points(usize),
    Transient(Buffer),
}

struct Command {
    pipe: Pipe,
    source: Source,
    uniform: u32,
}

/// Draws panes. One instance per device; it caches uploaded meshes across panes and frames.
pub struct ViewportRenderer {
    layout: wgpu::BindGroupLayout,
    opaque: wgpu::RenderPipeline,
    glaze: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    overlay_triangle: wgpu::RenderPipeline,
    overlay_line: wgpu::RenderPipeline,
    uniform_stride: u32,
    meshes: HashMap<usize, GpuMesh>,
    previews: HashMap<usize, Preview>,
    frame: u64,
}

impl ViewportRenderer {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewport"),
            source: wgpu::ShaderSource::Wgsl(include_str!("viewport.wgsl").into()),
        });
        let size = size_of::<DrawUniform>() as u64;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("viewport draw"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(size),
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewport"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let make = |label, line: bool, write: bool, on_top: bool| {
            let tri_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4];
            let line_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x3, 3 => Unorm8x4];
            let buffer = if line {
                wgpu::VertexBufferLayout {
                    array_stride: size_of::<LineInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &line_attributes,
                }
            } else {
                wgpu::VertexBufferLayout {
                    array_stride: size_of::<TriVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &tri_attributes,
                }
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(if line { "line_vertex" } else { "tri_vertex" }),
                    compilation_options: Default::default(),
                    buffers: &[Some(buffer)],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: ViewTarget::DEPTH,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(if on_top { wgpu::CompareFunction::Always } else { wgpu::CompareFunction::GreaterEqual }),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: ViewTarget::SAMPLES, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(if line { "line_fragment" } else { "tri_fragment" }),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: ViewTarget::COLOR,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        ViewportRenderer {
            opaque: make("opaque", false, true, false),
            glaze: make("glaze", false, false, false),
            line: make("line", true, false, false),
            overlay_triangle: make("overlay triangle", false, false, true),
            overlay_line: make("overlay line", true, false, true),
            uniform_stride: (size as u32).next_multiple_of(device.limits().min_uniform_buffer_offset_alignment),
            layout,
            meshes: HashMap::new(),
            previews: HashMap::new(),
            frame: 0,
        }
    }

    /// Draws one pane and submits the work. The result is in `target.view()`.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &ViewTarget,
        input: &FrameInput<'_>,
    ) -> RenderStats {
        self.frame += 1;
        let mut b = Batch::new(input, target.size());
        let mut stats = RenderStats::default();
        let sel = input.selection;
        let p = input.palette;
        let solid = input.display.shading != Shading::Wireframe;
        let component_mode = sel.mode != SelectMode::Object;

        let xray = solid && input.display.xray;
        // Selecting a group lights up everything in it.
        let lit: HashSet<NodeId> = sel.objects().iter().flat_map(|n| input.document.subtree(*n)).collect();

        let mut shown = Vec::new();
        for (_, node) in input.document.walk().into_iter().filter(|(_, n)| input.document.is_shown(n.id)) {
            let Some(mesh) = input.document.mesh_of(node.id) else { continue };
            let materials = &input.document.materials;
            let cage = self.upload(device, mesh, materials);
            let mut surface = cage;
            if input.display.smooth_preview != SmoothPreview::Off {
                match self.preview(mesh) {
                    Some(smooth) => surface = self.upload(device, &smooth, materials),
                    None => stats.unsmoothed += 1,
                }
            }
            let world = input.document.world_matrix(node.id);
            // The smooth surface stays within the bounds of its cage.
            let bounds = self.meshes[&cage].bounds.transformed(&world);
            if in_view(input.view, &bounds) {
                let depth = input.view.projector().depth(bounds.center());
                shown.push(Shown { depth, node: node.id, cage, surface, world });
            }
        }
        if xray {
            // Blended surfaces do not write depth: far ones first.
            shown.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        }
        // In a parallel view the grid is a backdrop, wherever the objects are; under x-ray surfaces
        // it has to come first to shine through. Lines write no depth, so surfaces cover it.
        let backdrop = xray || matches!(input.view.camera.projection, Projection::Orthographic { .. });
        if backdrop {
            b.grid(device);
        }
        for Shown { surface: key, world, .. } in &shown {
            stats.objects += 1;
            if solid && let Some(t) = &self.meshes[key].triangles {
                stats.triangles += t.count as usize / 3;
                let u = b.node_uniform(world, [0.0; 4], Bias::None, true);
                if xray {
                    b.uniforms[u as usize].extra[0] = XRAY_OPACITY;
                }
                b.push(if xray { Pipe::Glaze } else { Pipe::Opaque }, Source::Triangles(*key), u);
            }
        }
        if !backdrop {
            b.grid(device);
        }
        // Lines after all surfaces, so that x-ray surfaces do not wash them out, and after the grid,
        // so that it does not cut them into dashes.
        for Shown { node, cage, surface, world, .. } in &shown {
            let edited = component_mode && sel.objects().contains(node);
            let selected = lit.contains(node);
            let hovered = input.hover.is_some_and(|h| h.node == *node && h.component.is_none());
            let wire = if edited {
                Some(p.cage)
            } else if hovered && !component_mode {
                Some(p.hover)
            } else if selected && !component_mode {
                Some(if sel.active_object() == Some(*node) { p.active } else { p.selected })
            } else {
                let cage_shown = input.display.smooth_preview == SmoothPreview::CageAndSmooth;
                (!solid || xray || input.display.wire_overlay || cage_shown).then_some(p.wire)
            };
            // Components always belong to the cage, so an edited object shows it over any preview.
            let key = if edited || input.display.smooth_preview != SmoothPreview::Smooth { cage } else { surface };
            let gpu = &self.meshes[key];
            if let (Some(color), true) = (wire, gpu.edges.is_some()) {
                let u = b.node_uniform(world, [color[0], color[1], color[2], 1.0], Bias::Line, false);
                let gap = edge_spacing(input.view, &gpu.bounds.transformed(world), gpu.edges.as_ref().map_or(0, |e| e.count));
                let extra = &mut b.uniforms[u as usize].extra;
                extra[0] = ((gap - 1.5) / 6.0).clamp(0.3, 1.0) as f32;
                if !component_mode && (hovered || selected) {
                    extra[1] = 0.8 * extra[0];
                }
                b.push(Pipe::Line, Source::Edges(*key), u);
            }
            if sel.mode == SelectMode::Vertex && edited && gpu.points.is_some() {
                let u = b.node_uniform(world, [p.vertex[0], p.vertex[1], p.vertex[2], 1.0], Bias::Point, false);
                b.push(Pipe::Line, Source::Points(*key), u);
            }
        }
        let mut datums = Vec::new();
        for node in input.document.nodes().filter(|n| n.payload == Payload::Datum && input.document.is_shown(n.id)) {
            let hovered = input.hover.is_some_and(|h| h.node == node.id);
            let color = if hovered {
                Some(p.hover)
            } else if lit.contains(&node.id) {
                Some(if sel.active_object() == Some(node.id) { p.active } else { p.selected })
            } else {
                None
            };
            marks::datum(input, node.id, color, &mut datums);
        }
        let u = b.world_uniform(Bias::Line);
        b.push_lines(device, Pipe::Line, &datums, u);
        for (node, set) in sel.by_node().into_iter().filter(|_| component_mode) {
            b.components(device, node, &set, Marking { face: p.selected_face, line: p.selected, grow: 0.0 });
        }
        if let Some(SelectionItem { node, component: Some(c) }) = input.hover {
            let face = [p.hover[0], p.hover[1], p.hover[2], 0.25];
            b.components(device, node, &[c], Marking { face, line: p.hover, grow: 1.5 });
        }
        b.overlay(device, input.overlay);
        if input.display.show_view_axes {
            let u = b.screen_uniform();
            b.push_lines(device, Pipe::OverlayLine, &marks::view_axes(input), u);
        }

        self.submit(device, queue, target, &b, p);
        stats.draws = b.commands.len();
        let frame = self.frame;
        self.meshes.retain(|_, m| frame - m.last_used < KEEP);
        self.previews.retain(|_, p| frame - p.last_used < KEEP);
        stats
    }

    fn submit(&self, device: &wgpu::Device, queue: &wgpu::Queue, target: &ViewTarget, b: &Batch<'_>, palette: &Palette) {
        let stride = self.uniform_stride as usize;
        let mut bytes = vec![0u8; stride * b.uniforms.len().max(1)];
        for (slot, u) in bytes.chunks_exact_mut(stride).zip(&b.uniforms) {
            slot[..size_of::<DrawUniform>()].copy_from_slice(bytemuck::bytes_of(u));
        }
        let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("viewport uniforms"),
            contents: &bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewport uniforms"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniforms,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<DrawUniform>() as u64),
                }),
            }],
        });
        let [r, g, bl] = palette.background.map(f64::from);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("viewport") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.msaa_view,
                    depth_slice: None,
                    resolve_target: Some(&target.color_view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b: bl, a: 1.0 }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            for c in &b.commands {
                pass.set_pipeline(match c.pipe {
                    Pipe::Opaque => &self.opaque,
                    Pipe::Glaze => &self.glaze,
                    Pipe::Line => &self.line,
                    Pipe::OverlayTriangle => &self.overlay_triangle,
                    Pipe::OverlayLine => &self.overlay_line,
                });
                let buffer = match &c.source {
                    Source::Triangles(k) => self.meshes[k].triangles.as_ref(),
                    Source::Edges(k) => self.meshes[k].edges.as_ref(),
                    Source::Points(k) => self.meshes[k].points.as_ref(),
                    Source::Transient(b) => Some(b),
                };
                let Some(buffer) = buffer else { continue };
                pass.set_bind_group(0, &bind, &[c.uniform * self.uniform_stride]);
                pass.set_vertex_buffer(0, buffer.buffer.slice(..));
                match c.pipe {
                    Pipe::Line | Pipe::OverlayLine => pass.draw(0..6, 0..buffer.count),
                    _ => pass.draw(0..buffer.count, 0..1),
                }
            }
        }
        queue.submit([encoder.finish()]);
    }

    /// The smooth surface of a cage, or `None` when it has none that can be shown.
    fn preview(&mut self, cage: &Arc<PolyMesh>) -> Option<Arc<PolyMesh>> {
        let frame = self.frame;
        let p = self.previews.entry(Arc::as_ptr(cage) as usize).or_insert_with(|| {
            // Interactive edits recompute this for every step.
            let corners: usize = cage.faces().iter().map(|f| f.corners().count()).sum();
            let levels = match corners {
                0..=2_000 => 3,
                2_001..=50_000 => 2,
                50_001..=800_000 => 1,
                _ => 0,
            };
            let smooth = (levels > 0).then(|| mesh_ops::subdivide(cage, levels).ok()).flatten();
            let smooth = smooth.map(|r| {
                // The preview is round all over: subdivision has already rounded the hard edges.
                let mut mesh = r.mesh;
                let hard: Vec<_> = mesh.edges().iter().filter(|e| e.hard).map(|e| e.id).collect();
                hard.into_iter().for_each(|e| drop(mesh.set_hard(e, false)));
                Arc::new(mesh)
            });
            Preview { _cage: cage.clone(), smooth, last_used: frame }
        });
        p.last_used = frame;
        p.smooth.clone()
    }

    fn upload(&mut self, device: &wgpu::Device, mesh: &Arc<PolyMesh>, materials: &Arc<Vec<Material>>) -> usize {
        let key = Arc::as_ptr(mesh) as usize;
        let frame = self.frame;
        if let Some(m) = self.meshes.get_mut(&key).filter(|m| m.materials == *materials) {
            m.last_used = frame;
            return key;
        }
        let at = |v| f32x3(mesh.position(v).unwrap_or(DVec3::ZERO));
        let mut triangles = Vec::new();
        let normals = normals::corner_normals(mesh);
        let mut first = 0;
        for f in mesh.faces() {
            let slot = materials.iter().find(|m| m.slot == f.material).or(materials.first());
            let c = slot.map_or([0.6; 3], |m| m.color);
            let color = rgba8([c[0], c[1], c[2], 1.0]);
            let corner = |i: usize| TriVertex { position: at(f.outer()[i].vertex), normal: normals[first + i], color };
            triangles.extend(triangulate_face(mesh, f).into_iter().flatten().map(corner));
            first += f.corners().count();
        }
        let white = [255; 4];
        let edges: Vec<_> =
            mesh.edges().iter().map(|e| LineInstance { a: at(e.v[0]), width: 1.2, b: at(e.v[1]), color: white }).collect();
        let points: Vec<_> = mesh
            .vertices()
            .iter()
            .map(|v| LineInstance { a: f32x3(v.position), width: 5.0, b: f32x3(v.position), color: white })
            .collect();
        let gpu = GpuMesh {
            _mesh: mesh.clone(),
            materials: materials.clone(),
            triangles: upload(device, &triangles),
            edges: upload(device, &edges),
            points: upload(device, &points),
            bounds: mesh.bounds(),
            last_used: frame,
        };
        self.meshes.insert(key, gpu);
        key
    }
}

fn upload<T: Pod>(device: &wgpu::Device, data: &[T]) -> Option<Buffer> {
    (!data.is_empty()).then(|| Buffer {
        buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(data),
            usage: wgpu::BufferUsages::VERTEX,
        }),
        count: data.len() as u32,
    })
}

/// Flat-shaded triangles of one face in shape space.
fn face_triangles(mesh: &PolyMesh, id: mesh_core::FaceId, color: [u8; 4], out: &mut Vec<TriVertex>) {
    let Some(f) = mesh.face(id) else { return };
    let normal = f32x3(mesh.face_normal(f));
    let ring: Vec<[f32; 3]> = f.vertices().map(|v| f32x3(mesh.position(v).unwrap_or(DVec3::ZERO))).collect();
    for t in triangulate_face(mesh, f) {
        out.extend(t.map(|i| TriVertex { position: ring[i], normal, color }));
    }
}

/// Whether any of a world box can be on screen.
fn in_view(view: &View, bounds: &Aabb) -> bool {
    if bounds.is_empty() {
        return false;
    }
    let m = view.clip_from_relative();
    let eye = view.camera.eye();
    let corners = bounds.corners().map(|c| m * (c - eye).extend(1.0));
    // Reversed depth: 0 is far, w is near.
    let outside: [fn(&mesh_core::DVec4) -> bool; 6] =
        [|c| c.x < -c.w, |c| c.x > c.w, |c| c.y < -c.w, |c| c.y > c.w, |c| c.z < 0.0, |c| c.z > c.w];
    !outside.iter().any(|f| corners.iter().all(f))
}

pub(crate) fn f32x3(v: DVec3) -> [f32; 3] {
    [v.x as f32, v.y as f32, v.z as f32]
}

pub(crate) fn rgba8(c: [f32; 4]) -> [u8; 4] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Opacity of a surface in x-ray display.
const XRAY_OPACITY: f32 = 0.38;

/// How selected or hovered components are drawn.
struct Marking {
    face: [f32; 4],
    line: [f32; 4],
    /// Added to the widths, points.
    grow: f32,
}

#[derive(Clone, Copy)]
enum Bias {
    /// For the grid: a surface lying exactly on it covers it.
    Behind,
    None,
    Face,
    Line,
    Point,
}

struct Batch<'a> {
    input: &'a FrameInput<'a>,
    size: [u32; 2],
    uniforms: Vec<DrawUniform>,
    commands: Vec<Command>,
}

impl<'a> Batch<'a> {
    fn new(input: &'a FrameInput<'a>, size: [u32; 2]) -> Self {
        Batch { input, size, uniforms: Vec::new(), commands: Vec::new() }
    }

    fn uniform(&mut self, clip: DMat4, normal: DMat4, tint: [f32; 4], bias: Bias, lit: bool, mirrored: bool) -> u32 {
        let steps = match bias {
            // About two pixels deep: a wide line has the depth of its middle all across.
            Bias::Behind => -10.0,
            Bias::None => 0.0,
            Bias::Face => 1.0,
            Bias::Line => 2.0,
            Bias::Point => 3.0,
        };
        // Relative for the hyperbolic perspective depth, absolute for the linear orthographic one.
        let (rel, abs) = match self.input.view.camera.projection {
            Projection::Perspective { .. } => (steps * 4e-4, 0.0),
            Projection::Orthographic { .. } => (0.0, steps * 6e-7),
        };
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        self.uniforms.push(DrawUniform {
            clip: clip.to_cols_array().map(|v| v as f32),
            normal: normal.to_cols_array().map(|v| v as f32),
            tint,
            viewport: [self.size[0] as f32, self.size[1] as f32, rel, abs],
            flags: [
                flag(lit),
                flag(lit && self.input.display.backface_cull),
                flag(mirrored),
                self.input.view.pixels_per_point as f32,
            ],
            extra: [1.0, 0.0, 0.0, 0.0],
        });
        self.uniforms.len() as u32 - 1
    }

    fn node_uniform(&mut self, world: &DAffine3, tint: [f32; 4], bias: Bias, lit: bool) -> u32 {
        let clip = self.input.view.clip_from_local(world);
        let det = world.matrix3.determinant();
        // A flattened placement has no inverse; it is drawn unlit-looking rather than as NaN.
        let inverse = if det == 0.0 { mesh_core::DMat3::IDENTITY } else { world.matrix3.inverse().transpose() };
        let normal = self.input.view.camera.rotation_to_view() * DMat4::from_mat3(inverse);
        self.uniform(clip, normal, tint, bias, lit, det < 0.0)
    }

    /// For geometry given relative to the eye.
    fn world_uniform(&mut self, bias: Bias) -> u32 {
        self.uniform(self.input.view.clip_from_relative(), DMat4::IDENTITY, [0.0; 4], bias, false, false)
    }

    /// For geometry in points from the top-left corner of the pane.
    fn screen_uniform(&mut self) -> u32 {
        let s = self.input.view.size;
        let clip =
            DMat4::from_translation(DVec3::new(-1.0, 1.0, 0.5)) * DMat4::from_scale(DVec3::new(2.0 / s.x, -2.0 / s.y, 0.0));
        self.uniform(clip, DMat4::IDENTITY, [0.0; 4], Bias::None, false, false)
    }

    /// The grid with its labels, and the mark at the origin.
    fn grid(&mut self, device: &wgpu::Device) {
        let d = self.input.display;
        let mut lines = Vec::new();
        if self.input.grid.visible {
            marks::grid(self.input, &mut lines);
        }
        let u = self.world_uniform(Bias::Behind);
        self.push_lines(device, Pipe::Line, &lines, u);
        if d.show_origin {
            let u = self.world_uniform(Bias::Line);
            self.push_lines(device, Pipe::Line, &marks::origin(self.input), u);
        }
    }

    fn push(&mut self, pipe: Pipe, source: Source, uniform: u32) {
        self.commands.push(Command { pipe, source, uniform });
    }

    fn push_lines(&mut self, device: &wgpu::Device, pipe: Pipe, lines: &[LineInstance], uniform: u32) {
        if let Some(b) = upload(device, lines) {
            self.push(pipe, Source::Transient(b), uniform);
        }
    }

    fn components(&mut self, device: &wgpu::Device, node: NodeId, set: &[ComponentId], how: Marking) {
        let doc = self.input.document;
        let Some(mesh) = doc.mesh_of(node).filter(|_| doc.is_shown(node)) else { return };
        let world = doc.world_matrix(node);
        let at = |v| f32x3(mesh.position(v).unwrap_or(DVec3::ZERO));
        let color = rgba8(how.line);
        let line = |e: &mesh_topology::Edge, width: f32| LineInstance { a: at(e.v[0]), width, b: at(e.v[1]), color };
        let (mut triangles, mut lines, mut points) = (Vec::new(), Vec::new(), Vec::new());
        let mut outlined = HashSet::new();
        for c in set {
            match *c {
                ComponentId::Face(f) => {
                    face_triangles(mesh, f, rgba8(how.face), &mut triangles);
                    let edges = mesh.face(f).into_iter().flat_map(|f| f.corners()).map(|c| c.edge);
                    let new = edges.filter(|e| outlined.insert(*e)).filter_map(|e| mesh.edge(e));
                    lines.extend(new.map(|e| line(e, 1.6 + how.grow * 0.5)));
                }
                ComponentId::Edge(e) => lines.extend(mesh.edge(e).map(|e| line(e, 2.6 + how.grow))),
                ComponentId::Vertex(v) => {
                    points.extend(mesh.vertex(v).map(|v| LineInstance {
                        a: at(v.id),
                        width: 7.0 + how.grow,
                        b: at(v.id),
                        color,
                    }));
                }
            }
        }
        if let Some(b) = upload(device, &triangles) {
            let u = self.node_uniform(&world, [0.0; 4], Bias::Face, false);
            self.push(Pipe::Glaze, Source::Transient(b), u);
        }
        lines.extend(points);
        let u = self.node_uniform(&world, [0.0; 4], Bias::Point, false);
        self.push_lines(device, Pipe::Line, &lines, u);
    }

    fn overlay(&mut self, device: &wgpu::Device, prims: &[OverlayPrim]) {
        if prims.is_empty() {
            return;
        }
        let eye = self.input.view.camera.eye();
        let rel = |p: DVec3| f32x3(p - eye);
        let u = self.world_uniform(Bias::None);
        // Runs of one type keep the given drawing order.
        let mut lines: Vec<LineInstance> = Vec::new();
        let mut triangles: Vec<TriVertex> = Vec::new();
        for p in prims {
            match *p {
                OverlayPrim::Triangle { p, color } => {
                    self.push_lines(device, Pipe::OverlayLine, &std::mem::take(&mut lines), u);
                    triangles.extend(p.map(|p| TriVertex { position: rel(p), normal: [0.0; 3], color: rgba8(color) }));
                    continue;
                }
                OverlayPrim::Line { a, b, width, color } => {
                    lines.push(LineInstance { a: rel(a), width, b: rel(b), color: rgba8(color) });
                }
                OverlayPrim::Point { at, size, color } => {
                    lines.push(LineInstance { a: rel(at), width: size, b: rel(at), color: rgba8(color) });
                }
            }
            if let Some(b) = upload(device, &std::mem::take(&mut triangles)) {
                self.push(Pipe::OverlayTriangle, Source::Transient(b), u);
            }
        }
        if let Some(b) = upload(device, &triangles) {
            self.push(Pipe::OverlayTriangle, Source::Transient(b), u);
        }
        self.push_lines(device, Pipe::OverlayLine, &lines, u);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera, ViewPreset, read_rgba};
    use mesh_core::DVec2;
    use mesh_scene::{CommandCall, Engine};
    use serde_json::json;

    /// A device on the software rasteriser when there is one, so results do not depend on the GPU.
    fn device() -> (wgpu::Device, wgpu::Queue) {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let mut adapters = instance.enumerate_adapters(wgpu::Backends::PRIMARY).await;
            adapters.sort_by_key(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
            let adapter = adapters.first().expect("a wgpu adapter; llvmpipe is enough");
            adapter.request_device(&wgpu::DeviceDescriptor::default()).await.expect("a device")
        })
    }

    struct Rig {
        device: wgpu::Device,
        queue: wgpu::Queue,
        renderer: ViewportRenderer,
        engine: Engine,
    }

    impl Rig {
        fn new() -> Self {
            let (device, queue) = device();
            Rig { renderer: ViewportRenderer::new(&device), device, queue, engine: Engine::default() }
        }
        fn run(&mut self, id: &str, params: serde_json::Value) {
            let call = CommandCall { params: params.as_object().unwrap().clone(), ..CommandCall::new(id) };
            self.engine.run(&call).unwrap();
        }
        /// Pixel at a point of a 200 x 200 pane.
        fn shoot(
            &mut self,
            preset: ViewPreset,
            display: DisplaySettings,
            overlay: &[OverlayPrim],
        ) -> impl Fn(u32, u32) -> [u8; 3] + use<> {
            let view = View::new(Camera::new(preset), DVec2::splat(200.0), 1.0);
            let target = ViewTarget::new(&self.device, [200, 200]);
            let input = FrameInput {
                document: self.engine.document(),
                selection: self.engine.selection(),
                view: &view,
                display: &display,
                grid: &GridSettings::default(),
                palette: &Palette::default(),
                hover: None,
                overlay,
            };
            self.renderer.render(&self.device, &self.queue, &target, &input);
            let data = read_rgba(&self.device, &self.queue, target.texture()).unwrap();
            move |x, y| {
                let i = ((y * 200 + x) * 4) as usize;
                [data[i], data[i + 1], data[i + 2]]
            }
        }
    }

    fn near(a: [u8; 3], b: [f32; 4]) -> bool {
        let b = rgba8(b);
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3)
    }

    #[test]
    fn grid_axes_selection_and_overlay_show_up_where_they_should() {
        let mut r = Rig::new();
        let p = Palette::default();
        let bare = DisplaySettings::default();
        // 200 mm over 200 points, origin on the boundary of pixels 99 and 100.
        let px = r.shoot(ViewPreset::Front, bare, &[]);
        assert!(near(px(150, 100), p.axis_x) && near(px(100, 50), p.axis_y));

        r.run("create.box", json!({"width": 0.05, "height": 0.05, "depth": 0.05}));
        r.run("select.clear", json!({}));
        let px = r.shoot(ViewPreset::Front, bare, &[]);
        let body = px(110, 110);
        assert!(body[0].abs_diff(body[2]) < 20 && body[1] > 90, "lit neutral surface, got {body:?}");

        r.run("select.mode", json!({"mode": "face"}));
        r.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [1]}}));
        let px = r.shoot(ViewPreset::Front, bare, &[]);
        let glazed = px(110, 110);
        assert!(i32::from(glazed[0]) - i32::from(glazed[2]) > 50, "selected face is tinted, got {glazed:?}");

        let mark = [1.0, 0.0, 1.0, 1.0];
        let behind = DVec3::new(0.0, 0.0, -1.0);
        let px = r.shoot(ViewPreset::Front, bare, &[OverlayPrim::Point { at: behind, size: 10.0, color: mark }]);
        assert!(near(px(100, 100), mark) && near(px(103, 103), mark) && !near(px(110, 100), mark));
    }

    #[test]
    fn wireframe_and_culling() {
        let mut r = Rig::new();
        r.run("create.box", json!({"width": 0.05, "height": 0.05, "depth": 0.05}));
        r.run("mesh.reverse", json!({}));
        r.run("select.clear", json!({}));
        let empty = Rig::new().shoot(
            ViewPreset::Front,
            DisplaySettings { show_grid: false, show_axis_lines: false, ..Default::default() },
            &[],
        )(110, 110);
        let off = DisplaySettings { show_grid: false, show_axis_lines: false, ..Default::default() };
        let wire = r.shoot(ViewPreset::Front, DisplaySettings { shading: Shading::Wireframe, ..off }, &[]);
        assert_eq!(wire(110, 110), empty);
        assert_ne!((74..77).map(|x| wire(x, 110)).collect::<Vec<_>>(), vec![empty; 3]);
        // Inside out: the near face goes away and the far one faces us.
        let culled = r.shoot(ViewPreset::Front, DisplaySettings { backface_cull: true, ..off }, &[])(110, 110);
        let plain = r.shoot(ViewPreset::Front, off, &[])(110, 110);
        assert!(culled != empty && plain != empty && culled != plain, "{culled:?} {plain:?} {empty:?}");
    }

    #[test]
    fn perspective_draws_the_scene_far_from_the_origin() {
        let mut r = Rig::new();
        r.run("create.box", json!({"position": ["500 m", 0, 0]}));
        let bounds = r.engine.document().scene_bounds();
        let mut camera = Camera::new(ViewPreset::Perspective);
        camera.frame(&bounds, 1.0);
        let view = View::new(camera, DVec2::splat(200.0), 1.0);
        let target = ViewTarget::new(&r.device, [200, 200]);
        let input = FrameInput {
            document: r.engine.document(),
            selection: &Selection::default(),
            view: &view,
            display: &DisplaySettings { show_grid: false, show_axis_lines: false, ..Default::default() },
            grid: &GridSettings::default(),
            palette: &Palette::default(),
            hover: None,
            overlay: &[],
        };
        let stats = r.renderer.render(&r.device, &r.queue, &target, &input);
        assert_eq!((stats.objects, stats.triangles), (1, 12));
        let data = read_rgba(&r.device, &r.queue, target.texture()).unwrap();
        let background = &data[..3];
        let covered = data.as_chunks::<4>().0.iter().filter(|p| &p[..3] != background).count();
        assert!((6000..30000).contains(&covered), "{covered} pixels");
    }
}
