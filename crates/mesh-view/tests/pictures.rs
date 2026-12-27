//! What a pane looks like and what a pointer finds in it, on every kind of adapter of the machine.
//!
//! Each test runs on the software rasteriser and on a hardware GPU when there is one. Set
//! `I7MESH_PICTURES=/some/dir` to keep the pictures.

use mesh_core::{Axis, ComponentId, ComponentKind, DMat3, DVec2, DVec3, NodeId};
use mesh_scene::{CommandCall, Engine, SelectMode, Selection, SelectionItem};
use mesh_view::wgpu;
use mesh_view::*;
use serde_json::{Value, json};

struct Gpu {
    name: &'static str,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpus() -> Vec<Gpu> {
    pollster::block_on(async {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let mut out: Vec<Gpu> = Vec::new();
        for a in instance.enumerate_adapters(wgpu::Backends::PRIMARY).await {
            let name = if a.get_info().device_type == wgpu::DeviceType::Cpu { "software" } else { "hardware" };
            if out.iter().any(|g| g.name == name) {
                continue;
            }
            // A busy or sleeping GPU is no reason to fail, a missing software adapter shows below.
            if let Ok((device, queue)) = a.request_device(&wgpu::DeviceDescriptor::default()).await {
                out.push(Gpu { name, device, queue });
            }
        }
        assert!(!out.is_empty(), "a wgpu adapter is needed; llvmpipe is enough");
        out
    })
}

struct Picture {
    width: u32,
    scale: f64,
    data: Vec<u8>,
}

impl Picture {
    /// Colour at a point of the pane.
    fn at(&self, p: DVec2) -> [u8; 3] {
        let (x, y) = ((p.x * self.scale) as u32, (p.y * self.scale) as u32);
        let i = ((y * self.width + x) * 4) as usize;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
    fn different(&self, o: &Picture) -> usize {
        self.data.as_chunks::<4>().0.iter().zip(o.data.as_chunks::<4>().0).filter(|(a, b)| a != b).count()
    }
    fn has(&self, around: DVec2, reach: i32, want: impl Fn([u8; 3]) -> bool) -> bool {
        (-reach..=reach).any(|x| (-reach..=reach).any(|y| want(self.at(around + DVec2::new(x.into(), y.into())))))
    }
}

struct Pane {
    engine: Engine,
    view: View,
    display: DisplaySettings,
    grid: GridSettings,
    hover: Option<SelectionItem>,
    overlay: Vec<OverlayPrim>,
}

impl Pane {
    fn new(preset: ViewPreset) -> Self {
        Pane {
            engine: Engine::default(),
            view: View::new(Camera::new(preset), DVec2::new(480.0, 400.0), 1.0),
            display: DisplaySettings::default(),
            grid: GridSettings::default(),
            hover: None,
            overlay: Vec::new(),
        }
    }
    #[track_caller]
    fn run(&mut self, id: &str, params: Value) -> Option<NodeId> {
        let call = CommandCall { params: params.as_object().unwrap().clone(), ..CommandCall::new(id) };
        self.engine.run(&call).unwrap().created.first().copied()
    }
    fn box_at(&mut self, at: [f64; 3], size: f64) -> NodeId {
        self.run("create.box", json!({"position": at, "width": size, "height": size, "depth": size})).unwrap()
    }
    fn shoot(&self, gpu: &Gpu, name: &str) -> Picture {
        let pixels = self.view.size * self.view.pixels_per_point;
        let target = ViewTarget::new(&gpu.device, [pixels.x as u32, pixels.y as u32]);
        let input = FrameInput {
            document: self.engine.document(),
            selection: self.engine.selection(),
            view: &self.view,
            display: &self.display,
            grid: &self.grid,
            palette: &Palette::default(),
            hover: self.hover,
            overlay: &self.overlay,
        };
        ViewportRenderer::new(&gpu.device).render(&gpu.device, &gpu.queue, &target, &input);
        let data = read_rgba(&gpu.device, &gpu.queue, target.texture()).unwrap();
        let [width, height] = target.size();
        if let Some(dir) = std::env::var_os("I7MESH_PICTURES") {
            let path = std::path::Path::new(&dir).join(format!("{name}-{}.png", gpu.name));
            image::save_buffer(path, &data, width, height, image::ExtendedColorType::Rgba8).unwrap();
        }
        Picture { width, scale: self.view.pixels_per_point, data }
    }
    fn at(&self, p: [f64; 3]) -> DVec2 {
        self.view.project(p.into()).unwrap().pos
    }
}

/// Clearly more of the first channel than of the second.
fn more(c: [u8; 3], a: usize, b: usize) -> bool {
    i32::from(c[a]) - i32::from(c[b]) > 60
}

#[test]
fn the_empty_pane_shows_grid_origin_and_orientation() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Perspective);
        p.grid.show_labels = true;
        let full = p.shoot(&gpu, "empty");
        assert!(full.has(p.at([0.06, 0.0, 0.0]), 1, |c| more(c, 0, 2)), "the X axis is red");
        assert!(full.has(p.at([0.0, 0.0, 0.06]), 1, |c| more(c, 2, 0)), "the Z axis is blue");
        let up = p.view.units_per_point(DVec3::ZERO) * 15.0;
        assert!(full.has(p.at([0.0, up, 0.0]), 1, |c| more(c, 1, 2)), "the origin mark has a green Y");
        // Corner axes: 22 points long, 42 from the corner.
        let corner = DVec2::new(42.0, 400.0 - 42.0);
        let y = -p.view.camera.up().y * 12.0;
        assert!(full.has(corner + DVec2::new(0.0, y), 1, |c| more(c, 1, 2)));

        p.grid.show_labels = false;
        let labels = full.different(&p.shoot(&gpu, "empty-no-labels"));
        assert!((100..6000).contains(&labels), "{labels}");
        p.display.show_view_axes = false;
        p.display.show_origin = false;
        p.grid.visible = false;
        let bare = p.shoot(&gpu, "bare");
        let first = bare.at(DVec2::ZERO);
        assert!(bare.data.as_chunks::<4>().0.iter().all(|c| c[..3] == first), "nothing else is drawn");
    }
}

#[test]
fn minor_grid_lines_fade_out_when_they_crowd() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Top);
        p.display.show_view_axes = false;
        let contrast = |p: &Pane| {
            let shot = p.shoot(&gpu, "grid-density");
            // Between two major lines, across the minor ones.
            let major = p.view.units_per_point(DVec3::ZERO).recip() * 0.01;
            let row = (2..major as i32 - 2).map(|i| shot.at(DVec2::new(240.0 + major + f64::from(i), 200.0 + major * 0.5))[0]);
            let row: Vec<u8> = row.collect();
            row.iter().max().unwrap() - row.iter().min().unwrap()
        };
        p.view.camera.dolly(0.3);
        assert!(contrast(&p) > 10);
        p.view.camera.dolly(2.0 / 0.3);
        assert!(contrast(&p) <= 3, "a plain field between the major lines");
    }
}

#[test]
fn every_standard_view_names_its_axes() {
    for gpu in gpus() {
        for (preset, right, up) in [(ViewPreset::Top, 0, 2), (ViewPreset::Front, 0, 1), (ViewPreset::Side, 2, 1)] {
            let mut p = Pane::new(preset);
            p.box_at([0.0, 0.0, 0.0], 0.03);
            p.run("select.clear", json!({}));
            let shot = p.shoot(&gpu, &format!("view-{preset:?}"));
            let c = DVec2::new(240.0, 200.0);
            let color = |axis: usize| move |c: [u8; 3]| (0..3).filter(|i| *i != axis).all(|i| c[axis] > c[i].saturating_add(20));
            assert!(shot.has(c + DVec2::new(120.0, 0.0), 1, color(right)), "{preset:?} right");
            assert!(shot.has(c - DVec2::new(0.0, 120.0), 1, color(up)), "{preset:?} up");
        }
    }
}

#[test]
fn shading_modes_and_xray() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Front);
        p.display.show_grid = false;
        p.display.show_axis_lines = false;
        p.display.show_origin = false;
        p.box_at([0.0, 0.0, 0.0], 0.06);
        p.box_at([0.0, 0.0, -0.1], 0.02);
        p.run("select.clear", json!({}));
        // 2 points per mm: the near box covers 180..300 x 140..260, the far one 220..260 x 180..220.
        let (centre, face, edge, hidden) =
            (DVec2::new(240.5, 200.5), DVec2::new(200.5, 160.5), DVec2::new(180.0, 200.0), DVec2::new(220.0, 200.0));
        let background = p.shoot(&gpu, "xray-none").at(DVec2::splat(5.0));
        let solid = p.shoot(&gpu, "solid");
        assert_eq!(solid.at(face), solid.at(centre), "one flat face");
        assert_eq!(solid.at(hidden), solid.at(face));

        p.display.wire_overlay = true;
        let wired = p.shoot(&gpu, "wire-on-shaded");
        assert!(wired.has(edge, 1, |c| c[0] < 80) && !solid.has(edge, 1, |c| c[0] < 45));
        assert!(!wired.has(hidden, 2, |c| c[0] < 80), "hidden edges stay hidden");
        assert_eq!(wired.at(centre), solid.at(centre), "no triangulation diagonals");

        p.display.wire_overlay = false;
        p.display.shading = Shading::Wireframe;
        let wire = p.shoot(&gpu, "wireframe");
        assert_eq!((wire.at(centre), wire.at(face)), (background, background));
        assert!(wire.has(hidden, 1, |c| c[0] < 45), "wireframe shows what is behind");

        p.display.shading = Shading::Solid;
        p.display.xray = true;
        let xray = p.shoot(&gpu, "xray");
        let (one, two) = (xray.at(face), xray.at(centre));
        assert!(background[0] < one[0] && one[0] < solid.at(face)[0], "see-through: {background:?} {one:?}");
        assert!(two[0] > one[0], "the far box shows through: {two:?} over {one:?}");
        assert!(xray.has(hidden, 1, |c| c[0] < 80), "and its edges");
    }
}

#[test]
fn hover_and_selection_are_distinct() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Front);
        p.display.show_grid = false;
        p.display.show_axis_lines = false;
        p.display.show_origin = false;
        let a = p.box_at([-0.04, 0.0, 0.0], 0.03);
        let b = p.box_at([0.02, 0.0, 0.0], 0.03);
        let orange = |c: [u8; 3]| more(c, 0, 2);
        let cyan = |c: [u8; 3]| more(c, 2, 0);
        let (left, right) = (DVec2::new(190.0, 200.0), DVec2::new(250.0, 200.0));
        p.hover = Some(SelectionItem::object(a));
        let shot = p.shoot(&gpu, "objects");
        assert!(shot.has(left, 2, cyan) && !shot.has(left, 2, orange), "hovered");
        assert!(shot.has(right, 2, orange) && !shot.has(right, 2, cyan), "selected");

        p.run("select.mode", json!({"mode": "vertex"}));
        let mesh = p.engine.document().mesh_of(b).unwrap().clone();
        let near = |k: usize| mesh.vertices().iter().filter(|v| v.position.z > 0.0).nth(k).unwrap();
        let place = |v: DVec3| p.at((v + DVec3::new(0.02, 0.0, 0.0)).to_array());
        let (first, second, plain) = (place(near(0).position), place(near(1).position), place(near(2).position));
        let id = |k: usize| near(k).id;
        p.hover = Some(SelectionItem::component(b, id(1).into()));
        p.run("select.set", json!({"items": {"nodes": [b], "vertices": [id(0)]}}));
        let shot = p.shoot(&gpu, "vertices");
        assert!(orange(shot.at(first)) && cyan(shot.at(second)) && shot.at(plain)[0] < 60);

        for (kind, name) in [(ComponentKind::Edge, "edge"), (ComponentKind::Face, "face")] {
            p.hover = None;
            p.run("select.mode", json!({"mode": name}));
            let filter = PickFilter::new(SelectMode::of(kind));
            let at = if kind == ComponentKind::Edge { right } else { DVec2::new(280.0, 200.0) };
            let hit = pick_at(&p.view, p.engine.document(), &filter, at)[0];
            assert_eq!(hit.item.node, b);
            p.hover = Some(hit.item);
            let before = p.shoot(&gpu, &format!("{name}-hover")).at(at);
            p.hover = None;
            let Some(ComponentId::Edge(mesh_core::EdgeId(n)) | ComponentId::Face(mesh_core::FaceId(n))) = hit.item.component
            else {
                panic!("{hit:?}")
            };
            p.run("select.set", json!({"items": {"nodes": [b], format!("{name}s"): [n]}}));
            let after = p.shoot(&gpu, &format!("{name}-selected")).at(at);
            assert!(before[2] > before[0] && orange(after), "{name}: {before:?} {after:?}");
        }
    }
}

#[test]
fn manipulators_are_drawn_on_top_where_they_are_grabbed() {
    for gpu in gpus() {
        for (kind, name) in [(GizmoKind::Move, "move"), (GizmoKind::Rotate, "rotate"), (GizmoKind::Scale, "scale")] {
            let mut p = Pane::new(ViewPreset::Perspective);
            p.box_at([0.0, 0.0, 0.0], 0.05);
            let plain = p.shoot(&gpu, &format!("gizmo-{name}-none"));
            let g = Gizmo { kind, origin: DVec3::ZERO, basis: DMat3::IDENTITY, size: Gizmo::DEFAULT_SIZE };
            p.overlay = g.geometry(&p.view, None, None);
            let shot = p.shoot(&gpu, &format!("gizmo-{name}"));
            for (axis, channel, other) in [(Axis::X, 0, 2), (Axis::Y, 1, 2), (Axis::Z, 2, 0)] {
                let h = Handle::Axis(axis);
                let at = g.handle_anchor(&p.view, h).unwrap();
                assert!(shot.has(at, 1, |c| more(c, channel, other)), "{name} {axis:?} at {at}: {:?}", shot.at(at));
                p.overlay = g.geometry(&p.view, Some(h), None);
                let hot = p.shoot(&gpu, &format!("gizmo-{name}-hot-{axis:?}"));
                assert!(hot.has(at, 1, |c| more(c, 0, 2) && more(c, 1, 2)), "a hovered handle is yellow");
            }
            assert!(shot.different(&plain) > 500);

            let h = Handle::Axis(Axis::Y);
            let at = g.handle_anchor(&p.view, h).unwrap();
            let mut drag = g.begin_drag(&p.view, h, at).unwrap();
            let snap = SnapSettings { move_step: Some(0.01), to_grid: true, ..SnapSettings::default() };
            let d = drag.update(&p.view, at + DVec2::new(12.0, -47.0), &snap).unwrap();
            p.overlay = drag.guide(&p.view);
            p.overlay.extend(drag.gizmo(&d).geometry(&p.view, None, Some(h)));
            assert!(p.shoot(&gpu, &format!("gizmo-{name}-drag")).different(&shot) > 300);
        }
    }
}

#[test]
fn smooth_surfaces_blend_and_boxes_stay_flat() {
    for gpu in gpus() {
        // A 24-sided tube, seen from the front.
        let mut p = Pane::new(ViewPreset::Front);
        p.display.show_grid = false;
        p.display.show_axis_lines = false;
        p.display.show_origin = false;
        let points: Vec<DVec3> = (0..48)
            .map(|i| {
                let (s, c) = (f64::from(i / 2) / 24.0 * std::f64::consts::TAU).sin_cos();
                DVec3::new(s * 0.05, if i % 2 == 0 { -0.05 } else { 0.05 }, c * 0.05)
            })
            .collect();
        let quads: Vec<Vec<usize>> = (0..24).map(|i| [2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1].map(|k| k % 48).to_vec()).collect();
        let mesh = mesh_topology::PolyMesh::from_polygons(&points, &quads).unwrap();
        let mut doc = mesh_scene::Document::new();
        let shape = doc.insert_shape(mesh_scene::Shape::new("Tube", mesh));
        doc.insert_node(mesh_scene::Node::new("Tube", mesh_scene::Payload::Mesh(shape))).unwrap();
        p.engine.load_document(doc, false);
        // Across one facet and its neighbour the shade changes in small steps only.
        let row = |s: &Picture| (180..300).map(|x| i32::from(s.at(DVec2::new(x.into(), 200.0))[0])).collect::<Vec<_>>();
        let steps = |r: Vec<i32>| r.windows(2).map(|w| (w[0] - w[1]).abs()).max().unwrap();
        let smooth = steps(row(&p.shoot(&gpu, "tube-smooth")));
        p.run("select.set", json!({"items": {"nodes": ["Tube"]}}));
        p.run("select.mode", json!({"mode": "edge"}));
        p.run("select.all", json!({}));
        p.run("edit_mesh.harden", json!({}));
        p.run("select.clear", json!({}));
        p.run("select.mode", json!({"mode": "object"}));
        p.run("select.clear", json!({}));
        let hard = steps(row(&p.shoot(&gpu, "tube-hard")));
        assert!(smooth <= 3 && hard >= 5, "{smooth} {hard}");
    }
}

#[test]
fn datums_groups_and_high_density_screens() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Front);
        p.display.show_origin = false;
        p.view.pixels_per_point = 2.0;
        let d = p.run("create.datum", json!({"position": [0.05, 0.0, 0.0]})).unwrap();
        let at = p.at([0.05, 0.0, 0.0]);
        let shot = p.shoot(&gpu, "datum");
        assert_eq!(shot.width, 960);
        assert!(shot.has(at - DVec2::new(0.0, 14.0), 1, |c| more(c, 0, 2)), "a selected datum is highlighted");
        let hits = pick_at(&p.view, p.engine.document(), &PickFilter::new(SelectMode::Object), at + DVec2::splat(2.0));
        assert_eq!(hits[0].item, SelectionItem::object(d));

        let child = p.box_at([-0.05, 0.0, 0.0], 0.02);
        p.run("select.set", json!({"items": [{"nodes": [child]}, {"nodes": [d]}]}));
        p.run("edit.parent", json!({}));
        p.run("select.set", json!({"items": {"nodes": [d]}}));
        let corner = p.at([-0.06, 0.0, 0.01]);
        assert!(p.shoot(&gpu, "parent").has(corner, 1, |c| more(c, 0, 2)), "what hangs below the selection lights up");
    }
}

#[test]
fn framing_brings_everything_into_view_in_every_pane() {
    for gpu in gpus() {
        for preset in ViewPreset::ALL {
            let mut p = Pane::new(preset);
            p.display.show_grid = false;
            p.display.show_axis_lines = false;
            p.display.show_origin = false;
            p.display.show_view_axes = false;
            let empty = p.shoot(&gpu, "frame-empty");
            p.box_at([3.0, 1.0, -2.0], 0.8);
            p.run("select.clear", json!({}));
            assert_eq!(p.shoot(&gpu, "frame-before").different(&empty), 0, "{preset:?}: out of view, and culled");
            let bounds = p.engine.document().scene_bounds();
            let aspect = p.view.aspect();
            p.view.camera.frame(&bounds, aspect);
            let framed = p.shoot(&gpu, &format!("frame-{preset:?}"));
            let covered = framed.different(&empty) as f64 / (480.0 * 400.0);
            assert!((0.15..0.8).contains(&covered), "{preset:?} {covered}");
            // Nothing touches the border.
            let row = |y: u32| (0..480).all(|x| framed.at(DVec2::new(x.into(), y.into())) == empty.at(DVec2::ZERO));
            assert!(row(0) && row(399));
        }
    }
}

#[test]
fn the_marquee_agrees_with_the_picture() {
    // Every face the renderer shows in a rectangle is selected, and no other: hide all others and
    // compare. The picture is the reference for the CPU buffer.
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Perspective);
        p.display =
            DisplaySettings { show_grid: false, show_axis_lines: false, show_origin: false, show_view_axes: false, ..p.display };
        for i in 0..5 {
            let t = f64::from(i);
            p.box_at([t * 0.013 - 0.03, (t * 1.7).sin() * 0.02, (t * 2.3).cos() * 0.04], 0.025);
        }
        let nodes: Vec<NodeId> = p.engine.document().nodes().map(|n| n.id).collect();
        p.run("select.clear", json!({}));
        let filter = PickFilter::new(SelectMode::Face);
        let found = pick_rect(&p.view, p.engine.document(), &filter, DVec2::ZERO, p.view.size).unwrap();
        let mut shown = 0;
        for n in nodes {
            for f in p.engine.document().mesh_of(n).unwrap().component_ids(ComponentKind::Face) {
                p.hover = None;
                let before = p.shoot(&gpu, "marquee");
                p.hover = Some(SelectionItem::component(n, f));
                let after = p.shoot(&gpu, "marquee-face");
                // The fill, not the outline: the outline of a hidden neighbour can show at an edge.
                let inside = |q: DVec2| pick_at(&p.view, p.engine.document(), &filter, q).first().map(|h| h.item) == p.hover;
                let visible = (0..480 * 400).step_by(7).map(|i| DVec2::new((i % 480) as f64 + 0.5, (i / 480) as f64 + 0.5));
                let visible = visible.filter(|q| before.at(*q) != after.at(*q)).any(inside);
                if visible {
                    assert!(found.contains(&SelectionItem::component(n, f)), "{f:?} shows but was not found");
                    shown += 1;
                }
            }
        }
        assert!(shown >= 8 && found.len() <= shown + 1, "{} found, {shown} shown", found.len());
    }
}

#[test]
fn an_empty_selection_and_document_draw_without_complaint() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Side);
        p.view = View::new(p.view.camera, DVec2::ONE, 1.0);
        p.overlay = vec![OverlayPrim::Line { a: DVec3::ZERO, b: DVec3::ZERO, width: 0.0, color: [1.0; 4] }];
        assert_eq!(p.shoot(&gpu, "tiny").data.len(), 4);
        assert!(p.engine.selection() == &Selection::default());
    }
}

#[test]
fn the_grid_is_a_backdrop_in_parallel_views() {
    for gpu in gpus() {
        // Seen from +X, the box lies behind the plane of the grid.
        let mut p = Pane::new(ViewPreset::Side);
        p.box_at([-0.05, 0.0, 0.0], 0.06);
        p.run("select.clear", json!({}));
        let shot = p.shoot(&gpu, "backdrop");
        let color = shot.at(DVec2::new(240.0, 200.0));
        let same = (190..290).all(|x| (150..250).all(|y| shot.at(DVec2::new(x.into(), y.into())) == color));
        assert!(same, "no grid line crosses the face");
    }
}

#[test]
fn the_smooth_preview_rounds_the_picture_and_leaves_the_mesh_alone() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Front);
        p.display.show_grid = false;
        p.display.show_axis_lines = false;
        p.display.show_origin = false;
        p.box_at([0.0, 0.0, 0.0], 0.08);
        p.run("select.clear", json!({}));
        let background = p.shoot(&gpu, "smooth-off").at(DVec2::splat(5.0));
        // Just inside a corner of the cage.
        let (corner, centre) = (DVec2::new(166.0, 126.0), DVec2::new(240.0, 200.0));
        assert_ne!(p.shoot(&gpu, "smooth-off").at(corner), background);
        p.display.smooth_preview = SmoothPreview::Smooth;
        let smooth = p.shoot(&gpu, "smooth-only");
        assert!(smooth.at(corner) == background && smooth.at(centre) != background, "rounded off");
        p.display.smooth_preview = SmoothPreview::CageAndSmooth;
        let both = p.shoot(&gpu, "smooth-cage");
        assert!(both.at(corner) == background && both.has(DVec2::new(160.0, 200.0), 1, |c| c != background), "in its cage");
        assert_eq!(
            p.engine.document().nodes().filter_map(|n| p.engine.document().mesh_of(n.id)).next().unwrap().faces().len(),
            6
        );
    }
}

#[test]
fn a_surface_lying_on_the_grid_covers_it() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Perspective);
        p.display.show_origin = false;
        p.box_at([0.0, -0.02, 0.0], 0.04); // Its top is the plane of the grid.
        p.run("select.clear", json!({}));
        let shot = p.shoot(&gpu, "on-grid");
        let color = shot.at(p.at([0.003, 0.0, 0.003]));
        for i in -9..=9 {
            for k in -9..=9 {
                let at = p.at([f64::from(i) * 0.002, 0.0, f64::from(k) * 0.002]);
                assert_eq!(shot.at(at), color, "{i} {k}");
            }
        }
    }
}

#[test]
fn grid_lines_and_axis_lines_are_drawn_independently_in_every_view() {
    for gpu in gpus() {
        for preset in ViewPreset::ALL {
            let mut p = Pane::new(preset);
            p.display = DisplaySettings { show_origin: false, show_view_axes: false, ..p.display };
            let (u, v) = preset.grid_axes();
            // Between two lines of the other direction, on an axis and on another major line.
            let on_u = p.at((u * 0.025).into());
            let on_v = p.at((v * 0.025).into());
            let on_line = p.at((u * 0.025 + v * 0.02).into());
            let mut shoot = |lines, axes| {
                p.display.show_grid = lines;
                p.display.show_axis_lines = axes;
                p.shoot(&gpu, &format!("lines-{lines}-axes-{axes}-{preset:?}"))
            };
            let none = shoot(false, false);
            let bare = none.at(DVec2::ZERO);
            assert!(none.data.as_chunks::<4>().0.iter().all(|c| c[..3] == bare), "{preset:?}: nothing is left");
            let coloured = |c: [u8; 3]| c.iter().max().unwrap() - c.iter().min().unwrap() > 60;
            let drawn = |c: [u8; 3]| (0..3).any(|i| c[i].abs_diff(bare[i]) > 25);
            for (lines, axes) in [(true, true), (true, false), (false, true)] {
                let shot = shoot(lines, axes);
                let what = format!("{preset:?}: lines {lines}, axes {axes}");
                assert_eq!(shot.has(on_u, 1, coloured), axes, "{what}");
                assert_eq!(shot.has(on_v, 1, coloured), axes, "{what}");
                assert!(shot.has(on_u, 1, drawn) && shot.has(on_v, 1, drawn), "{what}: the grid has no gap at 0");
                assert_eq!(shot.has(on_line, 1, drawn), lines, "{what}");
            }
        }
    }
}

#[test]
fn cutters_of_live_booleans_are_see_through() {
    for gpu in gpus() {
        let mut p = Pane::new(ViewPreset::Front);
        p.grid.visible = false;
        (p.display.show_grid, p.display.show_axis_lines, p.display.show_origin) = (false, false, false);
        let plate = p.run("create.box", json!({"width": 0.06, "height": 0.06, "depth": 0.01})).unwrap();
        let pin = p.run("create.box", json!({"width": 0.02, "height": 0.02, "depth": 0.05})).unwrap();
        let far = p.run("create.box", json!({"width": 0.01, "height": 0.01, "depth": 0.01, "position": [0, 0, -0.05]})).unwrap();
        let (hole, beside, body) = (p.at([0.008, 0.008, 0.0]), p.at([0.0, 0.0, 0.0]), p.at([0.02, 0.02, 0.0]));
        p.run("select.clear", json!({}));
        let solid = p.shoot(&gpu, "cutter-before");
        assert_eq!(solid.at(hole), solid.at(beside));
        let call = CommandCall::new("mesh.boolean_difference").with("live", true);
        p.engine.run(&call.on(mesh_scene::Targets::nodes([plate, pin]))).unwrap();
        p.run("select.clear", json!({}));
        let glass = p.shoot(&gpu, "cutter-live");
        let sum = |c: [u8; 3]| c.iter().map(|v| i32::from(*v)).sum::<i32>();
        let background = sum(glass.at(DVec2::splat(3.0)));
        // Behind the pin there is nothing at one place and a small box at the other.
        assert!(sum(glass.at(hole)) > background + 10 && sum(glass.at(hole)) < sum(solid.at(hole)) - 60, "a tint");
        assert!(sum(glass.at(beside)) > sum(glass.at(hole)) + 60, "one sees what is behind it");
        assert_eq!(glass.at(body), solid.at(body));

        // The wall of the hole lies in the surface of the pin. Neither shows through the other in patches: the
        // colour changes little from one point to the next.
        p.view = View::new(Camera::new(ViewPreset::Perspective), DVec2::new(480.0, 400.0), 1.0);
        p.engine.run(&CommandCall::new("edit.delete").on(mesh_scene::Targets::nodes([far]))).unwrap();
        let slanted = p.shoot(&gpu, "cutter-slanted");
        let wall = [[-0.01, 0.004, 0.003], [-0.01, -0.004, 0.003]].map(|w| p.at(w));
        let steps: Vec<i32> = (0..20).map(|i| sum(slanted.at(wall[0].lerp(wall[1], f64::from(i) / 19.0)))).collect();
        assert!(steps.windows(2).all(|s| s[0].abs_diff(s[1]) < 12), "{steps:?}");
        p.display.xray = true;
        assert!(slanted.different(&p.shoot(&gpu, "cutter-xray")) > 1000);
    }
}
