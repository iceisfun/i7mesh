//! Loops, rings and rows by double click, the way a person picks them: real clicks in the panes, with
//! every tool. The rules are those of the classic polygon workflow; what the walkers do on odd
//! topology is tested in `mesh-topology`.

mod common;
use common::App;
use mesh_control::MeshDto;
use serde_json::json;

const MM: f64 = 0.001;
type P = [f64; 3];

/// One object with the pointer over its pane and a component mode on.
struct Bench {
    app: App,
    node: String,
    pane: &'static str,
    kind: &'static str,
    mesh: MeshDto,
}

impl Bench {
    /// `kind` is what gets picked; `pane` is where.
    fn new(command: &str, params: serde_json::Value, kind: &'static str, pane: &'static str) -> Self {
        let mut app = App::new();
        app.run(command, params);
        let node = app.selection().names[0].clone();
        Self::of(app, &node, kind, pane)
    }

    fn of(mut app: App, node: &str, kind: &'static str, pane: &'static str) -> Self {
        app.pointer(json!({"action": "move", "at": {"widget": format!("pane.{pane}")}}));
        app.run("view.frame_all", json!({"all_panes": true}));
        let mut b = Bench { mesh: app.mesh(node), app, node: node.into(), pane, kind };
        b.mode(kind);
        b
    }

    /// Six by six quads of 10 mm, seen from above. Lines and columns are counted from -3 to 3.
    fn grid(kind: &'static str) -> Self {
        let size = json!({"width": "60 mm", "depth": "60 mm", "sub_width": 6, "sub_depth": 6});
        Self::new("create.plane", size, kind, "top")
    }

    fn mode(&mut self, kind: &'static str) {
        self.app.key(["F9", "F10", "F11"][["vertex", "edge", "face"].iter().position(|k| *k == kind).unwrap()], &[]);
        self.kind = kind;
        self.app.run("select.clear", json!({}));
    }

    fn tool(&mut self, key: &str) {
        self.app.pointer(json!({"action": "move", "at": {"widget": format!("pane.{}", self.pane)}}));
        self.app.key(key, &[]);
    }

    fn vertex(&self, p: P) -> u64 {
        let far = |q: P| (0..3).map(|i| (p[i] * MM - q[i]).abs()).fold(0.0, f64::max);
        let v = self.mesh.vertices.iter().min_by(|a, b| far(a.position).total_cmp(&far(b.position))).unwrap();
        assert!(far(v.position) < 0.01 * MM, "no vertex at {p:?}");
        v.id
    }
    /// The edge between two places, in mm.
    fn edge(&self, a: P, b: P) -> u64 {
        let mut ends = [self.vertex(a), self.vertex(b)];
        ends.sort_unstable();
        self.mesh.edges.iter().find(|e| e.vertices == ends).unwrap_or_else(|| panic!("no edge {a:?} {b:?}")).id
    }
    fn face(&self, p: P) -> u64 {
        let far = |q: P| (0..3).map(|i| (p[i] * MM - q[i]).abs()).fold(0.0, f64::max);
        self.mesh.faces.iter().min_by(|a, b| far(a.center).total_cmp(&far(b.center))).unwrap().id
    }
    /// On the grid: the edge of line `z` that starts at column `x` and runs along the line.
    fn along(&self, x: i32, z: i32) -> u64 {
        let p = |x: i32| [f64::from(x) * 10.0, 0.0, f64::from(z) * 10.0];
        self.edge(p(x), p(x + 1))
    }
    /// On the grid: the quad right of column `x` and below line `z`.
    fn quad(&self, x: i32, z: i32) -> u64 {
        self.face([f64::from(x) * 10.0 + 5.0, 0.0, f64::from(z) * 10.0 + 5.0])
    }
    fn dot(&self, x: i32, z: i32) -> u64 {
        self.vertex([f64::from(x) * 10.0, 0.0, f64::from(z) * 10.0])
    }

    #[track_caller]
    fn act(&mut self, action: &str, id: u64, modifiers: &[&str]) -> Vec<u64> {
        let at = json!({"pane": self.pane, "node": self.node, self.kind: id});
        self.app.pointer(json!({"action": action, "at": at, "modifiers": modifiers}));
        self.picked()
    }
    #[track_caller]
    fn click(&mut self, id: u64, modifiers: &[&str]) -> Vec<u64> {
        self.act("click", id, modifiers)
    }
    #[track_caller]
    fn double(&mut self, id: u64, modifiers: &[&str]) -> Vec<u64> {
        self.act("double_click", id, modifiers)
    }
    fn picked(&mut self) -> Vec<u64> {
        sorted(self.app.selection().components.iter().map(|c| c.id))
    }
    fn message(&mut self) -> String {
        self.app.ui().status.message
    }
    fn picture(&mut self, name: &str) {
        if let Ok(dir) = std::env::var("I7MESH_PICTURES") {
            let at = json!({"widget": format!("pane.{}", self.pane), "path": format!("{dir}/{name}.png")});
            self.app.ok("screenshot", at);
        }
    }
}

fn sorted(ids: impl IntoIterator<Item = u64>) -> Vec<u64> {
    let mut all: Vec<u64> = ids.into_iter().collect();
    all.sort_unstable();
    all
}

const SHIFT: &[&str] = &["shift"];
const CTRL: &[&str] = &["ctrl"];

#[test]
fn a_double_click_takes_the_loop_of_an_edge() {
    let mut b = Bench::grid("edge");
    let line = sorted((-3..3).map(|x| b.along(x, 1)));
    assert_eq!(b.double(b.along(0, 1), &[]), line);
    // An open border is one loop, around its corners.
    assert_eq!(b.double(b.along(0, 3), &[]).len(), 24);
    // Shift adds a loop to the one that is there, also when both lie on one ring.
    let two = sorted([-1, 1].into_iter().flat_map(|z| (-3..3).map(move |x| (x, z))).map(|(x, z)| b.along(x, z)));
    b.double(b.along(0, 1), &[]);
    assert_eq!(b.double(b.along(0, -1), SHIFT), two);
    b.picture("two-loops");
    // Shift on a picked edge and Ctrl on any take the whole loop away.
    assert_eq!(b.double(b.along(0, -1), SHIFT), line);
    assert!(b.double(b.along(2, 1), CTRL).is_empty());
}

#[test]
fn shift_double_click_takes_the_part_of_a_loop_between_two_edges() {
    let mut b = Bench::grid("edge");
    b.click(b.along(-2, 1), &[]);
    let part = sorted((-2..=1).map(|x| b.along(x, 1)));
    assert_eq!(b.double(b.along(1, 1), SHIFT), part);
    b.picture("part-of-a-loop");
    // More parts can be added: the click before the double click says where the next one starts.
    b.click(b.along(-3, -1), SHIFT);
    let more = sorted(part.iter().copied().chain((-3..=-1).map(|x| b.along(x, -1))));
    assert_eq!(b.double(b.along(-1, -1), SHIFT), more);
    // The next edge of the loop only gives the direction: all of it.
    b.click(b.along(0, 0), &[]);
    assert_eq!(b.double(b.along(1, 0), SHIFT), sorted((-3..3).map(|x| b.along(x, 0))));
    // On a border: between the two, around the corner.
    let side = |b: &Bench, z: f64| b.edge([30.0, 0.0, z], [30.0, 0.0, z + 10.0]);
    b.click(b.along(1, 3), &[]);
    let corner = sorted([b.along(1, 3), b.along(2, 3), side(&b, 20.0), side(&b, 10.0)]);
    let end = side(&b, 10.0);
    assert_eq!(b.double(end, SHIFT), corner);
}

#[test]
fn shift_double_click_across_quads_takes_the_ring() {
    let mut b = Bench::grid("edge");
    b.click(b.along(0, -2), &[]);
    assert_eq!(b.double(b.along(0, 1), SHIFT), sorted((-2..=1).map(|z| b.along(0, z))), "between the two");
    b.click(b.along(0, 0), &[]);
    assert_eq!(b.double(b.along(0, 1), SHIFT), sorted((-3..=3).map(|z| b.along(0, z))), "one quad apart: all of it");
    b.picture("ring");
    // Not on a common loop or ring: the loop of the clicked one is added.
    let first = b.along(0, 0);
    b.click(first, &[]);
    assert_eq!(b.double(b.along(2, 1), SHIFT), sorted((-3..3).map(|x| b.along(x, 1)).chain([first])));
}

#[test]
fn shift_double_click_takes_rows_of_faces() {
    let mut b = Bench::grid("face");
    b.click(b.quad(0, 0), &[]);
    assert_eq!(b.double(b.quad(1, 0), SHIFT), sorted((-3..3).map(|x| b.quad(x, 0))), "a neighbour gives the direction");
    b.picture("face-loop");
    b.click(b.quad(0, 0), &[]);
    assert_eq!(b.double(b.quad(0, 1), SHIFT), sorted((-3..3).map(|z| b.quad(0, z))));
    b.click(b.quad(-2, 1), &[]);
    assert_eq!(b.double(b.quad(1, 1), SHIFT), sorted((-2..=1).map(|x| b.quad(x, 1))), "the faces between");
    // Another row on top of it.
    b.click(b.quad(0, -3), SHIFT);
    assert_eq!(b.double(b.quad(1, -3), SHIFT).len(), 4 + 6);
    // Faces in no common row stay two faces, and the status line says so.
    b.click(b.quad(0, 0), &[]);
    let two = sorted([b.quad(0, 0), b.quad(1, 1)]);
    assert_eq!(b.double(b.quad(1, 1), SHIFT), two);
    assert!(b.message().contains("row"), "{}", b.message());
    // Without a start it is the shell, as without Shift.
    b.app.run("select.clear", json!({}));
    assert_eq!(b.double(b.quad(1, 1), SHIFT).len(), 36);
    assert_eq!(b.double(b.quad(0, 0), &[]).len(), 36);
}

#[test]
fn shift_double_click_takes_rows_of_vertices() {
    let mut b = Bench::grid("vertex");
    b.click(b.dot(0, 1), &[]);
    assert_eq!(b.double(b.dot(1, 1), SHIFT), sorted((-3..=3).map(|x| b.dot(x, 1))));
    b.click(b.dot(-2, 1), &[]);
    assert_eq!(b.double(b.dot(1, 1), SHIFT), sorted((-2..=1).map(|x| b.dot(x, 1))));
    b.click(b.dot(0, 0), &[]);
    assert_eq!(b.double(b.dot(1, 2), SHIFT), sorted([b.dot(0, 0), b.dot(1, 2)]));
    assert_eq!(b.double(b.dot(1, 1), &[]).len(), 49, "the shell");
}

#[test]
fn ctrl_takes_a_part_of_a_loop_away() {
    let mut b = Bench::grid("edge");
    b.double(b.along(0, 1), &[]);
    b.click(b.along(-1, 1), CTRL);
    let rest = sorted([-3, -2, 2].map(|x| b.along(x, 1)));
    assert_eq!(b.double(b.along(1, 1), CTRL), rest);
    let mut b = Bench::grid("face");
    b.double(b.quad(0, 0), &[]);
    b.click(b.quad(-2, 0), CTRL);
    assert_eq!(b.double(b.quad(1, 0), CTRL).len(), 36 - 4);
    b.click(b.quad(0, 2), CTRL);
    assert_eq!(b.double(b.quad(1, 2), CTRL).len(), 36 - 4 - 6, "neighbours: the whole row");
}

/// The handles of a tool lie over what is selected, right where the second click has to go.
#[test]
fn every_tool_picks_the_same_loops() {
    for tool in ["Q", "W", "E", "R"] {
        let mut b = Bench::grid("edge");
        b.tool(tool);
        let before = b.app.content();
        let line = sorted((-3..3).map(|x| b.along(x, 0)));
        assert_eq!(b.double(b.along(0, 0), &[]), line, "{tool}");
        b.click(b.along(0, 0), &[]);
        // The edge that is already selected, under its own handles.
        assert_eq!(b.double(b.along(0, 0), &[]), line, "{tool}: again");
        b.app.run("select.clear", json!({}));
        b.click(b.along(-1, 0), &[]);
        assert_eq!(b.double(b.along(0, 0), SHIFT), line, "{tool}: next to it");
        b.app.run("select.clear", json!({}));
        b.click(b.along(0, -1), &[]);
        assert_eq!(b.double(b.along(0, 0), SHIFT).len(), 7, "{tool}: across");
        b.app.run("select.clear", json!({}));
        b.click(b.along(-3, 0), &[]);
        assert_eq!(b.double(b.along(-1, 0), SHIFT).len(), 3, "{tool}: apart");
        b.mode("face");
        b.click(b.quad(0, 0), &[]);
        assert_eq!(b.double(b.quad(1, 0), SHIFT).len(), 6, "{tool}: faces");
        b.mode("vertex");
        b.click(b.dot(0, 0), &[]);
        assert_eq!(b.double(b.dot(1, 0), SHIFT).len(), 7, "{tool}: vertices");
        assert_eq!(b.app.history().undo.len(), 1, "{tool}: picking is not an edit");
        assert!(b.app.content() == before, "{tool}: nothing moved");
        // A click with Shift goes through the handles as well.
        b.mode("edge");
        b.click(b.along(0, 0), &[]);
        assert!(b.click(b.along(0, 0), SHIFT).is_empty(), "{tool}");
    }
}

#[test]
fn a_plain_box_has_rings_and_no_loops() {
    let mut b = Bench::new("create.box", json!({}), "edge", "persp");
    // The front corner is at (10, 10, 10); all three edges there can be seen.
    let up = b.edge([10., -10., 10.], [10., 10., 10.]);
    let left = b.edge([-10., -10., 10.], [-10., 10., 10.]);
    assert_eq!(b.double(up, &[]), [up], "three edges meet in every corner");
    assert!(b.message().contains("four edges"), "{}", b.message());
    b.app.run("select.clear", json!({}));
    b.click(up, &[]);
    let ring = sorted([(10., 10.), (-10., 10.), (10., -10.), (-10., -10.)].map(|(x, z)| b.edge([x, -10., z], [x, 10., z])));
    assert_eq!(b.double(left, SHIFT), ring);
    // Four faces around.
    b.mode("face");
    let (front, right) = (b.face([0., 0., 10.]), b.face([10., 0., 0.]));
    b.click(front, &[]);
    assert_eq!(b.double(right, SHIFT), sorted([[0., 0., 10.], [10., 0., 0.], [0., 0., -10.], [-10., 0., 0.]].map(|p| b.face(p))));
}

#[test]
fn a_divided_box_has_loops_all_around() {
    let mut b = Bench::new("create.box", json!({"sub_width": 2, "sub_height": 2, "sub_depth": 2}), "edge", "persp");
    let middle = b.edge([0., 0., 10.], [10., 0., 10.]);
    assert_eq!(b.double(middle, &[]).len(), 8, "over four sides");
    let corner = b.edge([10., 0., 10.], [10., 10., 10.]);
    let whole = sorted([corner, b.edge([10., -10., 10.], [10., 0., 10.])]);
    assert_eq!(b.double(corner, &[]), whole, "from corner to corner");
}

#[test]
fn a_cylinder_has_loops_only_where_four_edges_meet() {
    let mut b = Bench::new("create.cylinder", json!({"segments": 8, "sub_height": 2}), "edge", "persp");
    let ring_at = |b: &Bench, y: f64| {
        let on = |v: &u64| b.mesh.vertices.iter().any(|p| p.id == *v && (p.position[1] - y * MM).abs() < 1e-9);
        let mut all: Vec<_> = b.mesh.edges.iter().filter(|e| e.vertices.iter().all(on)).cloned().collect();
        let front = |e: &mesh_control::MeshEdgeDto| -> f64 {
            e.vertices.iter().map(|v| b.mesh.vertices.iter().find(|p| p.id == *v).unwrap().position).map(|p| p[0] + p[2]).sum()
        };
        all.sort_by(|a, b| front(b).total_cmp(&front(a)));
        all.iter().map(|e| e.id).collect::<Vec<_>>()
    };
    let (rim, waist) = (ring_at(&b, 10.0), ring_at(&b, 0.0));
    assert_eq!(b.double(waist[0], &[]), sorted(waist.clone()));
    // One polygon closes the end, so three edges meet along the rim.
    assert_eq!(b.double(rim[0], &[]), [rim[0]]);
    assert!(b.message().contains("four edges"), "{}", b.message());
    // With another ring in the cap it is a loop.
    let mut b = Bench::new("create.cylinder", json!({"segments": 8, "cap_rings": 2}), "edge", "persp");
    let inner: Vec<u64> = b.app.face_towards(&b.node.clone(), [0.0, 1.0, 0.0]).vertices;
    let ends = |id: &u64| &b.mesh.edges.iter().find(|e| e.id == *id).unwrap().vertices;
    let rim: Vec<u64> = ring_at(&b, 10.0).into_iter().filter(|e| ends(e).iter().all(|v| !inner.contains(v))).collect();
    assert_eq!(rim.len(), 8);
    assert_eq!(b.double(rim[0], &[]), sorted(rim));
}

#[test]
fn a_sphere_has_circles_and_meridians() {
    let mut b = Bench::new("create.sphere", json!({"segments": 8, "rings": 6}), "edge", "front");
    let at = |deg: f64| [10.0 * deg.to_radians().sin(), 10.0 * deg.to_radians().cos()];
    // On the meridian that faces the front view.
    let point = |deg: f64| [0.0, at(deg)[1], at(deg)[0]];
    let equator = b.edge(point(90.0), [10.0 * 45f64.to_radians().sin(), 0.0, 10.0 * 45f64.to_radians().cos()]);
    assert_eq!(b.double(equator, &[]).len(), 8);
    let up = b.edge(point(60.0), point(90.0));
    assert_eq!(b.double(up, &[]).len(), 6, "from pole to pole and not beyond");
    // A row of faces ends before the triangles at the poles.
    b.mode("face");
    let (one, two) = (b.face([3., 2., 8.]), b.face([3., -2., 8.]));
    b.click(one, &[]);
    assert_eq!(b.double(two, SHIFT).len(), 4);
}

#[test]
fn a_torus_is_closed_both_ways() {
    let mut b = Bench::new("create.torus", json!({"segments": 12, "sides": 8}), "face", "top");
    let up: Vec<_> = b.mesh.faces.iter().filter(|f| f.normal[1] > 0.5).cloned().collect();
    let turn = |f: &mesh_control::MeshFaceDto| f.center[2].atan2(f.center[0]);
    let far = |f: &mesh_control::MeshFaceDto| f.center[0].hypot(f.center[2]);
    // Ordered around the axis, one row of them.
    let most = up.iter().map(far).fold(0.0, f64::max);
    let mut row: Vec<_> = up.iter().filter(|f| far(f) > most - 1e-6).collect();
    row.sort_by(|a, b| turn(a).total_cmp(&turn(b)));
    let row: Vec<u64> = row.iter().map(|f| f.id).collect();
    assert_eq!(row.len(), 12);
    b.click(row[0], &[]);
    assert_eq!(b.double(row[1], SHIFT), sorted(row.clone()));
    // The shorter way around.
    b.click(row[1], &[]);
    assert_eq!(b.double(row[10], SHIFT), sorted([row[1], row[0], row[11], row[10]]));
}

#[test]
fn extruded_and_inset_faces_keep_their_loops() {
    let mut app = App::new();
    app.run("create.box", json!({}));
    let top = app.face_towards("Box1", [0., 1., 0.]).id;
    app.run("select.set", json!({"items": {"nodes": ["Box1"], "faces": [top]}}));
    app.run("edit_mesh.extrude", json!({"distance": "10 mm"}));
    let mut b = Bench::of(app, "Box1", "edge", "persp");
    // Where the extrusion begins four edges meet, but the ends of its walls are corners again.
    let seam = b.edge([-10., 10., 10.], [10., 10., 10.]);
    assert_eq!(b.double(seam, &[]).len(), 4);
    let wall = b.edge([10., 10., 10.], [10., 20., 10.]);
    assert_eq!(b.double(wall, &[]).len(), 2);
    let top = b.edge([-10., 20., 10.], [10., 20., 10.]);
    assert_eq!(b.double(top, &[]), [top]);
    b.mode("face");
    let cap = b.app.face_towards("Box1", [0., 1., 0.]).id;
    b.click(cap, &[]);
    b.app.run("edit_mesh.inset", json!({"amount": "3 mm"}));
    b.mesh = b.app.mesh("Box1");
    b.mode("edge");
    assert_eq!(b.double(top, &[]).len(), 4, "the inset makes the outline a loop");
    b.picture("inset");
}

#[test]
fn the_menu_takes_loops_rings_and_rows() {
    let mut b = Bench::grid("edge");
    let items = |b: &mut Bench, item: &str| {
        b.app.clicks(&["menu.select", &format!("item.select.{item}")]);
        b.picked()
    };
    b.click(b.along(0, 1), &[]);
    assert_eq!(items(&mut b, "edge_loop"), sorted((-3..3).map(|x| b.along(x, 1))));
    b.click(b.along(0, 1), &[]);
    assert_eq!(items(&mut b, "edge_ring"), sorted((-3..=3).map(|z| b.along(0, z))));
    // One step at a time, and back.
    b.click(b.along(0, 1), &[]);
    assert_eq!(items(&mut b, "grow_loop"), sorted((-1..=1).map(|x| b.along(x, 1))));
    assert_eq!(items(&mut b, "grow_loop"), sorted((-2..=2).map(|x| b.along(x, 1))));
    assert_eq!(items(&mut b, "shrink_loop"), sorted((-1..=1).map(|x| b.along(x, 1))));
    b.tool("Q");
    b.app.key("Period", &["ctrl", "shift"]);
    assert_eq!(b.picked().len(), 5, "by key");
    b.app.key("Comma", &["ctrl", "shift"]);
    assert_eq!(b.picked().len(), 3);
    // Two edges: the part of the loop or ring between them.
    b.click(b.along(-2, 0), &[]);
    b.click(b.along(1, 0), SHIFT);
    assert_eq!(items(&mut b, "loop_between"), sorted((-2..=1).map(|x| b.along(x, 0))));
    b.mode("face");
    b.click(b.quad(0, 0), &[]);
    b.click(b.quad(1, 0), SHIFT);
    assert_eq!(items(&mut b, "grow_loop"), sorted((-1..=2).map(|x| b.quad(x, 0))));
    assert_eq!(items(&mut b, "shrink_loop"), sorted((0..=1).map(|x| b.quad(x, 0))));
    b.app.run("select.back", json!({}));
    b.click(b.quad(0, 0), &[]);
    b.click(b.quad(0, 1), SHIFT);
    assert_eq!(items(&mut b, "face_loop"), sorted((-3..3).map(|z| b.quad(0, z))));
}

/// Loops can be asked for from any kind of component, as conversions can.
#[test]
fn loops_of_faces_and_vertices() {
    let mut b = Bench::grid("face");
    b.click(b.quad(0, 0), &[]);
    b.app.clicks(&["menu.select", "item.select.edge_loop"]);
    assert_eq!((b.app.selection().mode.as_str(), b.picked().len()), ("edge", 24), "the four lines around it");
    b.mode("vertex");
    b.click(b.dot(0, 0), &[]);
    b.app.clicks(&["menu.select", "item.select.grow_loop"]);
    assert_eq!(b.app.ui().status.level, "error", "one vertex has no direction");
    b.click(b.dot(0, 1), SHIFT);
    b.app.clicks(&["menu.select", "item.select.vertex_loop"]);
    assert_eq!(b.picked(), sorted((-3..=3).map(|z| b.dot(0, z))));
    b.mode("edge");
    b.click(b.along(0, 0), &[]);
    b.app.clicks(&["menu.select", "item.select.face_loop"]);
    assert_eq!((b.app.selection().mode.as_str(), b.picked()), ("face", sorted((-3..3).map(|z| b.quad(0, z)))));
}

#[test]
fn a_new_loop_goes_where_the_ring_goes() {
    let mut b = Bench::new("create.box", json!({}), "edge", "persp");
    let up = b.edge([10., -10., 10.], [10., 10., 10.]);
    b.click(up, &[]);
    b.app.run("edit_mesh.insert_loop", json!({}));
    let new = b.picked();
    assert_eq!(new.len(), 4);
    b.mesh = b.app.mesh("Box1");
    b.app.run("select.clear", json!({}));
    let seen = b.edge([-10., 0., 10.], [10., 0., 10.]);
    assert_eq!(b.double(seen, &[]), new, "a double click finds what was inserted");
}

/// The first of the two clicks drops a component that is already picked. The row from the one before
/// is still what is meant, and nothing else may get lost.
#[test]
fn shift_double_click_on_a_picked_second_component_takes_the_row_as_well() {
    // Picked one after the other, then the double click on the second one.
    let mut b = Bench::grid("face");
    b.click(b.quad(0, 0), &[]);
    b.click(b.quad(1, 0), SHIFT);
    let row = sorted((-3..3).map(|x| b.quad(x, 0)));
    assert_eq!(b.double(b.quad(1, 0), SHIFT), row);
    // Once more changes nothing, and the status line tells how to drop it.
    assert_eq!(b.double(b.quad(1, 0), SHIFT), row);
    assert!(b.message().contains("already"), "{}", b.message());
    assert!(b.double(b.quad(1, 0), CTRL).is_empty());

    // Unrelated picks stay, with and without a row between the last two.
    for (last, count) in [((2, 1), 4), ((2, -3), 6)] {
        b.click(b.quad(-3, 2), &[]);
        for (x, z) in [(0, 0), (-1, -3), last] {
            b.click(b.quad(x, z), SHIFT);
        }
        let four = b.picked();
        assert_eq!(four.len(), 4);
        let now = b.double(b.quad(last.0, last.1), SHIFT);
        assert!(four.iter().all(|f| now.contains(f)), "{last:?}: {now:?}");
        assert_eq!(now.len(), count, "{last:?}: {}", b.message());
    }

    b.mode("edge");
    b.click(b.along(0, 1), &[]);
    b.click(b.along(1, 1), SHIFT);
    assert_eq!(b.double(b.along(1, 1), SHIFT), sorted((-3..3).map(|x| b.along(x, 1))));
    b.click(b.along(0, -2), &[]);
    b.click(b.along(0, 1), SHIFT);
    assert_eq!(b.double(b.along(0, 1), SHIFT), sorted((-2..=1).map(|z| b.along(0, z))));
    b.mode("vertex");
    b.click(b.dot(0, 1), &[]);
    b.click(b.dot(1, 1), SHIFT);
    assert_eq!(b.double(b.dot(1, 1), SHIFT), sorted((-3..=3).map(|x| b.dot(x, 1))));

    // The same component twice: its loop. A plain click has replaced the one before, so that is no start.
    b.mode("edge");
    b.click(b.along(0, -1), &[]);
    b.click(b.along(0, 1), &[]);
    let line = sorted((-3..3).map(|x| b.along(x, 1)));
    assert_eq!(b.double(b.along(0, 1), SHIFT), line);
    // A loop that is selected as a whole goes away, whatever was picked last.
    b.click(b.along(0, -1), SHIFT);
    assert_eq!(b.double(b.along(0, 1), SHIFT), [b.along(0, -1)]);
    assert_eq!(b.message(), "Deselect 6 items");
}

/// The edges of a plain box are loops of their own, and only two of them have a ring in common.
#[test]
fn shift_double_click_on_a_picked_edge_of_a_box_takes_the_ring() {
    let mut b = Bench::new("create.box", json!({}), "edge", "persp");
    let up = b.edge([10., -10., 10.], [10., 10., 10.]);
    let left = b.edge([-10., -10., 10.], [-10., 10., 10.]);
    b.click(up, &[]);
    b.click(left, SHIFT);
    assert_eq!(b.double(left, SHIFT).len(), 4, "{}", b.message());
}

#[test]
fn ctrl_double_click_on_a_dropped_second_component_drops_the_row() {
    let mut b = Bench::grid("face");
    b.double(b.quad(0, 0), &[]);
    b.click(b.quad(-2, 0), CTRL);
    b.click(b.quad(1, 0), CTRL);
    assert_eq!(b.double(b.quad(1, 0), CTRL).len(), 36 - 4);
}

/// People take up to half a second between the clicks.
#[test]
fn a_slow_double_click_is_still_one() {
    let mut b = Bench::grid("edge");
    let line = sorted((-3..3).map(|x| b.along(x, 1)));
    let (one, next) = (b.along(0, 1), b.along(1, 1));
    // The clicks are a little further apart than the pause, by the frames between them.
    let twice = |b: &mut Bench, id: u64, pause: f64, modifiers: &[&str]| {
        b.click(id, modifiers);
        let at = json!({"pane": "top", "node": b.node, "edge": id});
        b.app.pointer(json!({"action": "click", "at": at, "modifiers": modifiers, "pause": pause}));
        b.picked()
    };
    for pause in [0.0, 0.1, 0.2, 0.3, 0.38] {
        assert_eq!(twice(&mut b, one, pause, &[]), line, "{pause} s");
        b.click(one, &[]);
        assert_eq!(twice(&mut b, next, pause, SHIFT), line, "{pause} s, Shift on the neighbour");
    }
    assert_eq!(twice(&mut b, one, 0.5, &[]), [one], "two clicks");
    // It is a preference, and separate clicks of the protocol stay separate whatever it says.
    b.app.run("preferences.set", json!({"double_click_time": 0.9}));
    assert_eq!(twice(&mut b, one, 0.7, &[]), line);
    b.click(next, &[]);
    assert_eq!(b.click(next, &[]), [next]);
    b.app.run("preferences.set", json!({"double_click_time": 0.25}));
    assert_eq!(twice(&mut b, one, 0.25, &[]), [one]);
    assert!(b.app.call("ui.pointer", json!({"action": "click", "pause": -1})).is_err());
}

/// One end and then the other, without waiting: egui takes the three clicks for a triple one.
#[test]
fn a_double_click_right_after_a_click_elsewhere_counts() {
    let mut b = Bench::grid("edge");
    let line = sorted((-3..3).map(|x| b.along(x, 1)));
    let quick = |b: &mut Bench, id: u64, modifiers: &[&str]| {
        let at = json!({"pane": "top", "node": b.node, "edge": id});
        b.app.pointer(json!({"action": "double_click", "at": at, "modifiers": modifiers, "pause": 0.05}));
        b.picked()
    };
    let edge = b.along(0, 1);
    b.click(b.along(-2, 1), &[]);
    assert_eq!(quick(&mut b, edge, SHIFT), sorted((-2..=0).map(|x| b.along(x, 1))));
    b.click(b.along(0, 0), &[]);
    assert_eq!(quick(&mut b, edge, &[]), line);
    // A third click at once changes nothing.
    let at = json!({"pane": "top", "node": b.node, "edge": edge});
    b.app.pointer(json!({"action": "click", "at": at, "pause": 0.05}));
    assert_eq!(b.picked(), line);

    // The same for a row of the outliner and a button.
    let app = &mut b.app;
    app.run("select.mode", json!({"mode": "object"}));
    app.run("create.box", json!({}));
    app.click("outliner.Plane1");
    app.pointer(json!({"action": "double_click", "at": {"widget": "outliner.Box1"}, "pause": 0.05}));
    app.ok("ui.text", json!({"text": "Lid"}));
    app.key("Enter", &[]);
    app.node("Lid");
    app.click("outliner.Plane1");
    app.pointer(json!({"action": "double_click", "at": {"widget": "shelf.0.0"}, "pause": 0.05}));
    assert_eq!(app.ui().windows, ["options.create.box"]);
    app.click("options.create.box.close");
    assert_eq!(app.scene().nodes.len(), 2, "the box of the first click is taken back");
}

/// A double click that came too slowly was two clicks with Shift: on and off, or off and on. Trying
/// again has to work from either.
#[test]
fn a_missed_shift_double_click_can_be_repeated() {
    let mut b = Bench::grid("edge");
    let line = sorted((-3..3).map(|x| b.along(x, 1)));
    for clicks in 0..4 {
        b.click(b.along(0, 1), &[]);
        for _ in 0..clicks {
            b.click(b.along(1, 1), SHIFT);
        }
        assert_eq!(b.double(b.along(1, 1), SHIFT), line, "{clicks} clicks before");
    }
}
