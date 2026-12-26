//! Times picking on a large mesh: `cargo run --release -p mesh-view --example pick_speed [quads per side]`.

use mesh_core::{DVec2, DVec3};
use mesh_scene::{Document, Node, Payload, SelectMode, Selection, Shape};
use mesh_topology::PolyMesh;
use mesh_view::{Camera, PickFilter, SnapKind, View, ViewPreset, pick_at, pick_rect, snap_at};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(316);
    let at = |i: usize| i as f64 / n as f64;
    let points: Vec<DVec3> = (0..=n)
        .flat_map(|y| (0..=n).map(move |x| (at(x), at(y))))
        .map(|(x, y)| DVec3::new(x, 0.05 * (x * 19.0).sin() * (y * 17.0).cos(), y))
        .collect();
    let quads: Vec<Vec<usize>> =
        (0..n * n).map(|i| (i / n) * (n + 1) + i % n).map(|a| vec![a, a + n + 1, a + n + 2, a + 1]).collect();
    let mesh = PolyMesh::from_polygons(&points, &quads).expect("a valid sheet");
    let mut doc = Document::new();
    let shape = doc.insert_shape(Shape::new("Sheet", mesh));
    doc.insert_node(Node::new("Sheet", Payload::Mesh(shape))).expect("a new node");
    let mut camera = Camera::new(ViewPreset::Perspective);
    let size = DVec2::new(1600.0, 1000.0);
    camera.frame(&doc.scene_bounds(), size.x / size.y);
    let view = View::new(camera, size, 1.0);
    let middle = size * 0.5;

    let time = |name: &str, f: &mut dyn FnMut() -> usize| {
        let start = Instant::now();
        let found = black_box(f());
        println!("{name:<28} {:>9.2} ms  {found} found", start.elapsed().as_secs_f64() * 1e3);
    };
    println!("{} faces", n * n);
    for mode in [SelectMode::Object, SelectMode::Vertex, SelectMode::Edge, SelectMode::Face] {
        let f = PickFilter::new(mode);
        time(&format!("{} first pick", mode.label()), &mut || pick_at(&view, &doc, &f, middle).len());
        time(&format!("{} hover", mode.label()), &mut || pick_at(&view, &doc, &f, middle + 1.0).len());
        time(&format!("{} marquee", mode.label()), &mut || pick_rect(&view, &doc, &f, DVec2::ZERO, size).map_or(0, |r| r.len()));
    }
    time("vertex snap", &mut || {
        usize::from(snap_at(&view, &doc, SnapKind::Vertex, &Selection::default(), middle, 10.0).is_some())
    });
}
