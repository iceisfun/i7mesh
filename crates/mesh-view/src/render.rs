use crate::upload::{Buffer, GpuMesh, snorm, upload};
use crate::wgpu;
use crate::{DisplaySettings, GridSettings, OverlayPrim, Palette, Projection, Shading, SmoothPreview, View, ViewTarget, marks};
use bytemuck::{Pod, Zeroable};
use mesh_core::memory::Memory;
use mesh_core::{Aabb, ComponentId, DAffine3, DMat4, DVec3, NodeId};
use mesh_scene::{Document, Material, Payload, SelectMode, Selection, SelectionItem};
use mesh_topology::{PolyMesh, triangulate_face};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct TriVertex {
    pub position: [f32; 3],
    /// The last one is not used.
    pub normal: [i16; 4],
    pub color: [u8; 4],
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
    /// Objects shown as a box because the graphics device has no room for them.
    pub boxed: usize,
    /// Details of this many pixels may be missing, because the pane has more triangles than the device
    /// draws at once in good time. Up to 1 that is not to be seen.
    pub coarse: u32,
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
    /// The length in the shape that is one pixel on screen, where the object is nearest.
    pixel: f64,
    /// Of the surface, see [`GpuMesh::level`].
    level: usize,
    /// Cuts something in a live boolean: see-through, so that the cut can be seen.
    cutter: bool,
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
    /// A level of a mesh.
    Triangles(usize, usize),
    /// So many of its edges.
    Edges(usize, u32),
    /// So many of its points.
    Points(usize, u32),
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
    /// Triangles for one pane, beyond which it is drawn coarser.
    most: usize,
}

/// Vertices that go to the device in one piece. Windows takes the device away from a program when a piece runs
/// for two seconds; this is far below that, also on slow ones.
const PIECE: u32 = 6_000_000;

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
            let tri_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x4, 2 => Unorm8x4];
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
        let most = match device.adapter_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 12_000_000,
            wgpu::DeviceType::Cpu => 1_500_000,
            _ => 4_000_000,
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
            most,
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

        let cutters = input.document.cutters();
        let mut shown = Vec::new();
        for (_, node) in input.document.walk().into_iter().filter(|(_, n)| input.document.is_shown(n.id)) {
            let Some(mesh) = input.document.mesh_of(node.id) else { continue };
            let materials = &input.document.materials;
            let cage = self.keep(mesh, materials);
            let mut surface = cage;
            if input.display.smooth_preview != SmoothPreview::Off {
                let smooth = self.preview(mesh).map(|smooth| self.keep(&smooth, materials));
                match smooth.filter(|key| self.mesh(*key).has_surface(device)) {
                    Some(key) => surface = key,
                    None => stats.unsmoothed += 1,
                }
            }
            let world = input.document.world_matrix(node.id);
            // The smooth surface stays within the bounds of its cage.
            let bounds = self.meshes[&cage].bounds.transformed(&world);
            if in_view(input.view, &bounds) {
                let depth = input.view.projector().depth(bounds.center());
                let near = bounds.corners().map(|c| input.view.units_per_point(c)).into_iter().fold(f64::INFINITY, f64::min);
                let m = world.matrix3;
                let scale = [m.x_axis, m.y_axis, m.z_axis].map(DVec3::length).into_iter().fold(f64::MIN_POSITIVE, f64::max);
                let pixel = near / input.view.pixels_per_point / scale;
                shown.push(Shown {
                    depth,
                    node: node.id,
                    cage,
                    surface,
                    world,
                    pixel,
                    level: 0,
                    cutter: cutters.contains(&node.id),
                });
            }
        }
        if solid {
            stats.coarse = self.coarsen(device, &mut shown);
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
        // Copies in one place are common: a duplicate starts there. One of them hides the others.
        let mut drawn = HashSet::new();
        for Shown { surface: key, world, level, cutter, .. } in &shown {
            stats.objects += 1;
            if *cutter && !xray {
                continue;
            }
            if !solid || (!xray && !drawn.insert((*key, bits(world), [0; 3]))) {
                continue;
            }
            if !self.mesh(*key).has_surface(device) {
                stats.boxed += 1;
                let u = b.node_uniform(world, [0.0; 4], Bias::None, false);
                b.push_lines(device, Pipe::Line, &marks::box_lines(&self.meshes[key].bounds, rgba8(p.active)), u);
                continue;
            }
            let triangles = self.meshes[key].triangles(*level);
            if triangles > 0 {
                stats.triangles += triangles;
                let tint = if *cutter { cutter_tint(p) } else { [0.0; 4] };
                let u = b.node_uniform(world, tint, Bias::None, true);
                if xray {
                    b.uniforms[u as usize].extra[0] = if *cutter { CUTTER_OPACITY } else { XRAY_OPACITY };
                }
                b.push(if xray { Pipe::Glaze } else { Pipe::Opaque }, Source::Triangles(*key, *level), u);
            }
        }
        if !backdrop {
            b.grid(device);
        }
        // Cutters after everything they may be in front of, the far ones first.
        let mut glass: Vec<&Shown> = shown.iter().filter(|s| s.cutter && solid && !xray).collect();
        glass.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        for Shown { surface: key, world, level, .. } in glass {
            if !self.mesh(*key).has_surface(device) {
                stats.boxed += 1;
                let u = b.node_uniform(world, [0.0; 4], Bias::None, false);
                b.push_lines(device, Pipe::Line, &marks::box_lines(&self.meshes[key].bounds, rgba8(p.active)), u);
                continue;
            }
            let triangles = self.meshes[key].triangles(*level);
            if triangles > 0 {
                stats.triangles += triangles;
                // The wall of a hole lies exactly in the surface of its cutter.
                let u = b.node_uniform(world, cutter_tint(p), Bias::Face, true);
                b.uniforms[u as usize].extra[0] = CUTTER_OPACITY;
                b.push(Pipe::Glaze, Source::Triangles(*key, *level), u);
            }
        }
        // Lines after all surfaces, so that x-ray surfaces do not wash them out, and after the grid,
        // so that it does not cut them into dashes.
        let mut wires = Vec::new();
        for Shown { node, cage, surface, world, cutter, .. } in &shown {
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
            // Without lines the outline of something see-through is hard to make out.
            let faint = *cutter && wire.is_none();
            let wire = if faint { Some(p.hover) } else { wire };
            // Components always belong to the cage, so an edited object shows it over any preview.
            let key = if edited || input.display.smooth_preview != SmoothPreview::Smooth { cage } else { surface };
            let mut new = |c: &[f32; 4]| drawn.insert((*key, bits(world), [c[0], c[1], c[2]].map(|v| v.to_bits() | 1)));
            let edges = if wire.is_some() { self.mesh(*key).need_edges(device) } else { 0 };
            if let Some(color) = wire.filter(|c| edges > 0 && new(c)) {
                let u = b.node_uniform(world, [color[0], color[1], color[2], 1.0], Bias::Line, false);
                let gap = edge_spacing(input.view, &self.meshes[key].bounds.transformed(world), edges);
                let extra = &mut b.uniforms[u as usize].extra;
                // Below half a point they are no lines any more but a tint, and the shape has to show through.
                extra[0] = ((gap - 1.5) / 6.0).clamp(0.3, 1.0).min(gap.max(0.4) * 0.4) as f32;
                if faint {
                    extra[0] *= 0.35;
                }
                if !component_mode && (hovered || selected) {
                    extra[1] = 0.8 * extra[0];
                }
                // They cover everything long before they are this dense.
                let enough = (f64::from(edges) * (gap * gap * 6.0).min(1.0)).ceil() as u32;
                wires.push(b.commands.len());
                b.push(Pipe::Line, Source::Edges(*key, enough), u);
            }
            let points = if sel.mode == SelectMode::Vertex && edited { self.mesh(*key).need_points(device) } else { 0 };
            if points > 0 {
                let u = b.node_uniform(world, [p.vertex[0], p.vertex[1], p.vertex[2], 1.0], Bias::Point, false);
                // They are 5 wide and cover everything as well.
                let gap = edge_spacing(input.view, &self.meshes[key].bounds.transformed(world), points);
                let enough = (f64::from(points) * (gap * gap / 2.0).min(1.0)).ceil() as u32;
                wires.push(b.commands.len());
                b.push(Pipe::Line, Source::Points(*key, enough), u);
            }
        }
        // A line is two triangles.
        let lines: f64 = wires.iter().map(|i| f64::from(b.commands[*i].some())).sum();
        let part = self.most as f64 / 2.0 / lines.max(1.0);
        for i in wires.into_iter().filter(|_| part < 1.0) {
            if let Source::Edges(_, n) | Source::Points(_, n) = &mut b.commands[i].source {
                *n = (f64::from(*n) * part).ceil() as u32;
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
        // Without it the pane keeps its last picture.
        let Some(uniforms) = upload(device, &bytes, wgpu::BufferUsages::UNIFORM) else { return };
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("viewport uniforms"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniforms.buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(size_of::<DrawUniform>() as u64),
                }),
            }],
        });
        let [r, g, bl] = palette.background.map(f64::from);
        let mut parts = self.parts(&b.commands);
        let last = parts.pop().unwrap_or_default();
        let ends = parts.len();
        for (i, part) in parts.into_iter().chain([last]).enumerate() {
            // What was drawn has to last until the next piece goes on with it.
            let store = if i < ends { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard };
            let (color, depth) = if i == 0 {
                (wgpu::LoadOp::Clear(wgpu::Color { r, g, b: bl, a: 1.0 }), wgpu::LoadOp::Clear(0.0))
            } else {
                (wgpu::LoadOp::Load, wgpu::LoadOp::Load)
            };
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("viewport") });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.msaa_view,
                    depth_slice: None,
                    resolve_target: (i == ends).then_some(&target.color_view),
                    ops: wgpu::Operations { load: color, store },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations { load: depth, store }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            for (c, range) in part {
                pass.set_pipeline(match c.pipe {
                    Pipe::Opaque => &self.opaque,
                    Pipe::Glaze => &self.glaze,
                    Pipe::Line => &self.line,
                    Pipe::OverlayTriangle => &self.overlay_triangle,
                    Pipe::OverlayLine => &self.overlay_line,
                });
                pass.set_bind_group(0, &bind, &[c.uniform * self.uniform_stride]);
                let Some((buffer, indices)) = self.buffers(&c.source) else { continue };
                pass.set_vertex_buffer(0, buffer.buffer.slice(..));
                if let Some(i) = indices {
                    pass.set_index_buffer(i.buffer.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(range, 0, 0..1);
                } else if c.is_line() {
                    pass.draw(0..6, range);
                } else {
                    pass.draw(range, 0..1);
                }
            }
            drop(pass);
            queue.submit([encoder.finish()]);
        }
    }

    /// The commands in pieces that the device draws in good time, with what each draws of its lines or vertices.
    fn parts<'b>(&self, commands: &'b [Command]) -> Vec<Vec<(&'b Command, Range<u32>)>> {
        let mut parts = vec![Vec::new()];
        let mut left = PIECE;
        for c in commands {
            let Some((buffer, indices)) = self.buffers(&c.source) else { continue };
            let end = if c.some() > 0 { c.some() } else { indices.unwrap_or(buffer).count };
            // Six vertices make a line.
            let weight = if c.is_line() { 6 } else { 1 };
            let mut from = 0;
            while from < end {
                // Whole triangles.
                let n = (left / weight).next_multiple_of(3).min(end - from);
                if let Some(p) = parts.last_mut() {
                    p.push((c, from..from + n));
                }
                from += n;
                left = left.saturating_sub(n * weight);
                if left < 6 {
                    parts.push(Vec::new());
                    left = PIECE;
                }
            }
        }
        parts
    }

    /// Vertices or lines, and the indices if there are any.
    fn buffers<'b>(&'b self, source: &'b Source) -> Option<(&'b Buffer, Option<&'b Buffer>)> {
        match source {
            Source::Triangles(k, level) => self.meshes[k].indices(*level).map(|(v, i)| (v, Some(i))),
            Source::Edges(k, _) => Some((self.meshes[k].edges()?, None)),
            Source::Points(k, _) => Some((self.meshes[k].points()?, None)),
            Source::Transient(b) => Some((b, None)),
        }
    }

    /// Chooses the level of every surface: as fine as the pixels, or as coarse as it takes to have the pane drawn
    /// in good time. Returns the size of the details that may be missing, in pixels.
    fn coarsen(&mut self, device: &wgpu::Device, shown: &mut [Shown]) -> u32 {
        // Copies in one place are drawn once.
        let mut seen = HashSet::new();
        let first: Vec<bool> = shown.iter().map(|s| seen.insert((s.surface, bits(&s.world)))).collect();
        let mut detail = 1;
        loop {
            let mut total = 0;
            for (s, first) in shown.iter_mut().zip(&first) {
                let gpu = self.mesh(s.surface);
                if gpu.has_surface(device) {
                    s.level = gpu.level(device, s.pixel * f64::from(detail));
                    total += if *first { gpu.triangles(s.level) } else { 0 };
                }
            }
            if total <= self.most || detail >= 8 {
                return detail;
            }
            detail += 1;
        }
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
            // Only what surely fits: this comes unasked with every edit.
            let bytes = mesh_ops::subdivided_faces(cage, levels) as u64 * mesh_ops::FACE_BYTES;
            let fits = bytes < 16 << 20 || Memory::now().is_none_or(|m| bytes < m.to_spend());
            let smooth = (levels > 0 && fits).then(|| mesh_ops::subdivide(cage, levels).ok()).flatten();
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

    /// Remembers a mesh as used. What is needed of it goes to the device later.
    fn keep(&mut self, mesh: &Arc<PolyMesh>, materials: &Arc<Vec<Material>>) -> usize {
        let key = Arc::as_ptr(mesh) as usize;
        let frame = self.frame;
        match self.meshes.get_mut(&key).filter(|m| m.materials == *materials) {
            Some(m) => m.last_used = frame,
            None => drop(self.meshes.insert(key, GpuMesh::new(mesh.clone(), materials.clone(), frame))),
        }
        key
    }

    fn mesh(&mut self, key: usize) -> &mut GpuMesh {
        self.meshes.get_mut(&key).expect("every shown mesh was kept in this frame")
    }
}

impl Command {
    fn is_line(&self) -> bool {
        matches!(self.pipe, Pipe::Line | Pipe::OverlayLine)
    }

    /// For a part of the edges or points of a mesh, how many.
    fn some(&self) -> u32 {
        if let Source::Edges(_, n) | Source::Points(_, n) = self.source { n } else { 0 }
    }
}

/// A placement as something that can be looked up.
fn bits(world: &DAffine3) -> [u64; 12] {
    world.to_cols_array().map(f64::to_bits)
}

/// Flat-shaded triangles of one face in shape space.
fn face_triangles(mesh: &PolyMesh, id: mesh_core::FaceId, color: [u8; 4], out: &mut Vec<TriVertex>) {
    let Some(f) = mesh.face(id) else { return };
    let normal = snorm(f32x3(mesh.face_normal(f)));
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

/// Opacity of the cutters of live booleans, also in x-ray display. The front and the back of one add up.
const CUTTER_OPACITY: f32 = 0.2;

/// A hint of the colour of what the pointer is on, to tell them from the result.
fn cutter_tint(p: &Palette) -> [f32; 4] {
    [p.hover[0], p.hover[1], p.hover[2], 0.5]
}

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
        if let Some(b) = upload(device, lines, wgpu::BufferUsages::VERTEX) {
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
        if let Some(b) = upload(device, &triangles, wgpu::BufferUsages::VERTEX) {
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
                    triangles.extend(p.map(|p| TriVertex { position: rel(p), normal: [0; 4], color: rgba8(color) }));
                    continue;
                }
                OverlayPrim::Line { a, b, width, color } => {
                    lines.push(LineInstance { a: rel(a), width, b: rel(b), color: rgba8(color) });
                }
                OverlayPrim::Point { at, size, color } => {
                    lines.push(LineInstance { a: rel(at), width: size, b: rel(at), color: rgba8(color) });
                }
            }
            if let Some(b) = upload(device, &std::mem::take(&mut triangles), wgpu::BufferUsages::VERTEX) {
                self.push(Pipe::OverlayTriangle, Source::Transient(b), u);
            }
        }
        if let Some(b) = upload(device, &triangles, wgpu::BufferUsages::VERTEX) {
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
        device_with(wgpu::Limits::default())
    }

    fn device_with(required_limits: wgpu::Limits) -> (wgpu::Device, wgpu::Queue) {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let mut adapters = instance.enumerate_adapters(wgpu::Backends::PRIMARY).await;
            adapters.sort_by_key(|a| a.get_info().device_type != wgpu::DeviceType::Cpu);
            let adapter = adapters.first().expect("a wgpu adapter; llvmpipe is enough");
            adapter.request_device(&wgpu::DeviceDescriptor { required_limits, ..Default::default() }).await.expect("a device")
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
        /// One pane without anything but objects, and what was done for it.
        fn picture(&mut self, display: DisplaySettings) -> (Vec<u8>, RenderStats) {
            let view = View::new(Camera::new(ViewPreset::Front), DVec2::splat(200.0), 1.0);
            let target = ViewTarget::new(&self.device, [200, 200]);
            let input = FrameInput {
                document: self.engine.document(),
                selection: self.engine.selection(),
                view: &view,
                display: &DisplaySettings { show_grid: false, show_axis_lines: false, show_origin: false, ..display },
                grid: &GridSettings { visible: false, ..Default::default() },
                palette: &Palette::default(),
                hover: None,
                overlay: &[],
            };
            let stats = self.renderer.render(&self.device, &self.queue, &target, &input);
            (read_rgba(&self.device, &self.queue, target.texture()).unwrap(), stats)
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

    /// How many pixels differ clearly.
    fn different(a: &[u8], b: &[u8]) -> usize {
        a.as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 40))
            .count()
    }

    #[test]
    fn copies_in_one_place_are_drawn_once() {
        let mut r = Rig::new();
        r.run("create.sphere", json!({"radius": 0.05}));
        r.run("select.clear", json!({}));
        let plain = DisplaySettings::default();
        let (one, first) = r.picture(plain);
        for _ in 0..5 {
            r.run("select.set", json!({"items": {"nodes": ["Sphere1"]}}));
            r.run("edit.duplicate", json!({}));
        }
        r.run("select.clear", json!({}));
        let (six, stats) = r.picture(plain);
        assert_eq!((stats.objects, stats.triangles, stats.draws), (6, first.triangles, first.draws));
        assert!(one == six);
        // Through x-ray surfaces one sees how many there are.
        let xray = DisplaySettings { xray: true, ..plain };
        assert_eq!(r.picture(xray).1.triangles, 6 * first.triangles);
        assert_eq!(r.renderer.meshes.len(), 1);
    }

    #[test]
    fn a_dense_scene_is_drawn_coarser_and_in_pieces() {
        let mut r = Rig::new();
        r.run("create.sphere", json!({"radius": 0.05, "segments": 400, "rings": 400}));
        r.run("select.clear", json!({}));
        for display in [DisplaySettings::default(), DisplaySettings { shading: Shading::Wireframe, ..Default::default() }] {
            r.renderer.most = usize::MAX;
            let (fine, all) = r.picture(display);
            r.renderer.most = 30_000;
            let (coarse, less) = r.picture(display);
            if display.shading != Shading::Wireframe {
                assert!(less.triangles < 60_000 && less.triangles * 3 < all.triangles, "{less:?} {all:?}");
                assert!(less.coarse > 1 && all.coarse == 1);
            }
            // It looks the same.
            let n = different(&fine, &coarse);
            assert!(n < 200, "{n} pixels");
        }
        let key = *r.renderer.meshes.keys().next().unwrap();
        let edges = |n| [Command { pipe: Pipe::Line, source: Source::Edges(key, n), uniform: 0 }];
        assert_eq!(r.renderer.parts(&edges(100)).len(), 1);
        let many = edges(2_500_000);
        let parts = r.renderer.parts(&many);
        assert_eq!(
            parts.iter().map(|p| p.iter().map(|(_, r)| r.len()).sum()).collect::<Vec<usize>>(),
            [1_000_002, 1_000_002, 499_996]
        );
    }

    #[test]
    fn what_does_not_fit_on_the_device_is_a_box() {
        let mut r = Rig::new();
        let limits = wgpu::Limits { max_buffer_size: 1 << 20, ..Default::default() };
        (r.device, r.queue) = device_with(limits);
        r.renderer = ViewportRenderer::new(&r.device);
        r.run("create.sphere", json!({"radius": 0.05, "segments": 300, "rings": 300}));
        let (picture, stats) = r.picture(DisplaySettings::default());
        assert_eq!((stats.objects, stats.boxed, stats.triangles), (1, 1, 0));
        assert!(different(&picture, &picture[..4].repeat(200 * 200)) > 300);
        // A part of its edges fits.
        let (_, wire) = r.picture(DisplaySettings { shading: Shading::Wireframe, ..Default::default() });
        assert_eq!((wire.boxed, wire.draws > 0), (0, true));
    }
}
