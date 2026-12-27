//! The solid kernel. This is the only file that names it: to use another one, provide [`solve`],
//! [`inside_out`] and [`triangulate`] with the same meaning. Why this one was chosen is in docs/ARCHITECTURE.md.

use super::BooleanKind;
use crate::watch::{Cancelled, Watch};
use manifold_rust::cancel::CancelToken;
use manifold_rust::linalg::Vec2;
use manifold_rust::manifold::Manifold;
use manifold_rust::polygon::triangulate_idx;
use manifold_rust::types::{BooleanEngine, Error, MeshGLP, OpType, PolyVert};
use mesh_core::{DVec2, DVec3};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How often a wait for the kernel looks whether it is still wanted.
const LOOK: Duration = Duration::from_millis(10);

/// Triangles, counter-clockwise from outside, each with a tag that the pieces cut from it inherit.
#[derive(Default)]
pub(super) struct Soup {
    pub positions: Vec<DVec3>,
    pub triangles: Vec<[usize; 3]>,
    pub tags: Vec<u32>,
}

pub(super) struct Solved {
    pub soup: Soup,
    pub volume: f64,
    /// The operand ran through itself; it was taken as everything it encloses.
    pub crossed: [bool; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Engine {
    /// Normally with floating point numbers. For input that they cannot handle it uses the exact one by itself.
    ///
    /// Where the operands have the same surface, it moves the second one by next to nothing along the axes and
    /// keeps what is outside then.
    Fast,
    /// The same, with the second operand moved the other way.
    FastMirrored,
    /// With rational numbers. Many times slower where surfaces coincide. It keeps the edges of both there.
    Exact,
}

#[derive(Debug)]
pub(super) enum Failure {
    NotClosed(usize),
    Cancelled,
    /// It took longer than it was given.
    TooSlow,
    /// The kernel broke, or gave up with this reason.
    Broken(String),
}

impl From<Cancelled> for Failure {
    fn from(_: Cancelled) -> Self {
        Failure::Cancelled
    }
}

/// `a` op `b`. Both must be closed, with the outside out ([`inside_out`]), and their tags must not overlap. The
/// same input always gives the same output. A crash of the kernel comes back as a failure, and so does taking longer
/// than `limit`.
pub(super) fn solve(
    a: &Soup,
    b: &Soup,
    kind: BooleanKind,
    engine: Engine,
    limit: Option<Duration>,
    watch: &Watch,
) -> Result<Solved, Failure> {
    if engine != Engine::FastMirrored {
        return guarded(watch, limit, |token| run(a, b, kind, engine, token));
    }
    let mut out = guarded(watch, limit, |token| run(&mirrored(a), &mirrored(b), kind, engine, token))?;
    out.soup = mirrored(&out.soup);
    Ok(out)
}

/// Through the origin.
fn mirrored(s: &Soup) -> Soup {
    Soup {
        // Adding zero turns -0 into 0.
        positions: s.positions.iter().map(|p| DVec3::ZERO - *p + DVec3::ZERO).collect(),
        triangles: s.triangles.iter().map(|[a, b, c]| [*a, *c, *b]).collect(),
        tags: s.tags.clone(),
    }
}

/// Runs `f` where a crash can do no harm, and stops it when the watch says so.
fn guarded<T: Send>(
    watch: &Watch,
    limit: Option<Duration>,
    f: impl FnOnce(&CancelToken) -> Result<T, Failure> + Send,
) -> Result<T, Failure> {
    let token = CancelToken::new();
    std::thread::scope(|scope| {
        let (done, wait) = mpsc::channel::<()>();
        let work = std::thread::Builder::new().name("boolean".into()).stack_size(64 << 20);
        let work = work.spawn_scoped(scope, || {
            // Dropped at the end, also by a panic, which ends the wait below.
            let _done = done;
            f(&token)
        });
        let work = work.map_err(|e| Failure::Broken(e.to_string()))?;
        let began = Instant::now();
        let mut late = false;
        while wait.recv_timeout(LOOK) == Err(mpsc::RecvTimeoutError::Timeout) {
            late = late || limit.is_some_and(|l| began.elapsed() > l);
            if late || watch.is_cancelled() {
                token.cancel();
            }
        }
        match work.join().unwrap_or_else(|_| Err(Failure::Broken("internal error".into()))) {
            Err(Failure::Cancelled) if !watch.is_cancelled() => Err(Failure::TooSlow),
            r => r,
        }
    })
}

fn run(a: &Soup, b: &Soup, kind: BooleanKind, engine: Engine, token: &CancelToken) -> Result<Solved, Failure> {
    // The kernel cannot be stopped in these.
    let go_on = || if token.is_cancelled() { Err(Failure::Cancelled) } else { Ok(()) };
    let a = import(a, 0)?;
    go_on()?;
    let b = import(b, 1)?;
    let mut crossed = [false; 2];
    for (m, crossed) in [&a, &b].into_iter().zip(&mut crossed) {
        go_on()?;
        *crossed = m.has_self_intersections();
    }
    go_on()?;
    let op = match kind {
        BooleanKind::Union => OpType::Add,
        BooleanKind::Difference => OpType::Subtract,
        BooleanKind::Intersection => OpType::Intersect,
    };
    let engine = if engine == Engine::Exact { BooleanEngine::Robust } else { BooleanEngine::Auto };
    let r = a.boolean_with_engine_and_token(&b, op, engine, Some(token));
    accept(&r, 0)?;
    let out: MeshGLP<f64, u32> = r.get_mesh_glp(-1);
    // Vertices are repeated for each operand; the merge lists join them again.
    let stride = out.num_prop as usize;
    let count = out.vert_properties.len() / stride.max(1);
    let mut target: Vec<usize> = (0..count).collect();
    for (from, to) in out.merge_from_vert.iter().zip(&out.merge_to_vert) {
        target[*from as usize] = *to as usize;
    }
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut soup = Soup { tags: out.face_id, ..Soup::default() };
    for t in out.tri_verts.as_chunks::<3>().0 {
        soup.triangles.push([t[0], t[1], t[2]].map(|v| {
            let v = target[v as usize];
            *index.entry(v).or_insert_with(|| {
                let p = &out.vert_properties[v * stride..];
                soup.positions.push(DVec3::new(p[0], p[1], p[2]));
                soup.positions.len() - 1
            })
        }));
    }
    if soup.tags.len() != soup.triangles.len() {
        return Err(Failure::Broken("faces were lost".into()));
    }
    Ok(Solved { volume: r.volume(), soup, crossed })
}

fn accept(m: &Manifold, operand: usize) -> Result<(), Failure> {
    match m.status() {
        Error::NoError => Ok(()),
        Error::NotClosed | Error::NotManifold => Err(Failure::NotClosed(operand)),
        Error::Cancelled => Err(Failure::Cancelled),
        other => Err(Failure::Broken(other.to_str().to_lowercase())),
    }
}

fn import(s: &Soup, operand: usize) -> Result<Manifold, Failure> {
    let mesh = MeshGLP::<f64, u32> {
        num_prop: 3,
        vert_properties: s.positions.iter().flat_map(|p| p.to_array()).collect(),
        tri_verts: s.triangles.iter().flatten().map(|i| *i as u32).collect(),
        face_id: s.tags.clone(),
        ..MeshGLP::default()
    };
    let m = Manifold::from_mesh_glp_robust(&mesh);
    accept(&m, operand)?;
    Ok(m)
}

/// What faces the wrong way in an operand.
#[derive(Default)]
pub(super) struct InsideOut {
    pub tags: HashSet<u32>,
    /// It makes a difference to what the operand encloses.
    pub matters: bool,
}

/// Finds the parts whose outside is in. A cavity is wound inward too and is right as it is.
pub(super) fn inside_out(s: &Soup, operand: usize, watch: &Watch) -> Result<InsideOut, Failure> {
    let parts = part_volumes(s);
    if parts.iter().all(|v| *v >= 0.0) {
        return Ok(InsideOut::default());
    }
    guarded(watch, None, |token| {
        let m = import(s, operand)?.repair_orientation_with_token(Some(token));
        accept(&m, operand)?;
        let out: MeshGLP<f64, u32> = m.get_mesh_glp(-1);
        // Only whole parts are turned, so the sum over a tag tells.
        let mut sums: HashMap<u32, [DVec3; 2]> = HashMap::new();
        let mut add = |tag: u32, i: usize, [a, b, c]: [DVec3; 3]| sums.entry(tag).or_default()[i] += (b - a).cross(c - a);
        for (t, tag) in s.triangles.iter().zip(&s.tags) {
            add(*tag, 0, t.map(|v| s.positions[v]));
        }
        let at = |v: u32| DVec3::from_slice(&out.vert_properties[v as usize * out.num_prop as usize..]);
        for (t, tag) in out.tri_verts.as_chunks::<3>().0.iter().zip(&out.face_id) {
            add(*tag, 1, t.map(at));
        }
        let tags = sums.into_iter().filter(|(_, [was, is])| was.dot(*is) < 0.0).map(|(tag, _)| tag).collect();
        let (all, size): (f64, f64) = (parts.iter().sum(), parts.iter().map(|v| v.abs()).sum());
        Ok(InsideOut { tags, matters: (m.volume() - all).abs() > 1e-6 * size })
    })
}

/// The signed volume of every connected part.
fn part_volumes(s: &Soup) -> Vec<f64> {
    let mut groups = crate::work::Groups::new(s.positions.len());
    for [a, b, c] in &s.triangles {
        groups.join(*a, *b);
        groups.join(*b, *c);
    }
    let mut volume: BTreeMap<usize, f64> = BTreeMap::new();
    for t in &s.triangles {
        let root = groups.root(t[0]);
        let o = s.positions[root];
        let [a, b, c] = t.map(|i| s.positions[i] - o);
        *volume.entry(root).or_default() += a.dot(b.cross(c)) / 6.0;
    }
    volume.into_values().collect()
}

/// Triangles over the corners of a flat region: the outline counter-clockwise, holes clockwise. The
/// indices count through all loops in order. Empty when the kernel cannot do it.
pub(super) fn triangulate(loops: &[Vec<DVec2>], tolerance: f64) -> Vec<[usize; 3]> {
    let mut idx = -1;
    let mut corner = |p: &DVec2| {
        idx += 1;
        PolyVert { pos: Vec2::new(p.x, p.y), idx }
    };
    let polygons = loops.iter().map(|l| l.iter().map(&mut corner).collect()).collect();
    let run = std::panic::AssertUnwindSafe(|| triangulate_idx(&polygons, tolerance, false));
    let out = std::panic::catch_unwind(run).unwrap_or_default();
    out.iter().map(|t| [t.x, t.y, t.z].map(|i| i as usize)).collect()
}
