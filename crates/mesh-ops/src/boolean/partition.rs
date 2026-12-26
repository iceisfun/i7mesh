//! Cuts a flat region with holes into polygons without. A face of this program is one outline, so a
//! plate with drilled holes needs a few cuts between its outlines; these are chosen to be short, to
//! leave a hole on opposite sides, and not to meet at one corner.

use super::kernel;
use mesh_core::DVec2;
use std::collections::{BTreeMap, HashMap, HashSet};

type Edge = [usize; 2];

fn edge(a: usize, b: usize) -> Edge {
    [a.min(b), a.max(b)]
}

fn area(a: DVec2, b: DVec2, c: DVec2) -> f64 {
    (b - a).perp_dot(c - a)
}

/// Twice the signed area.
pub(super) fn loop_area(l: &[DVec2]) -> f64 {
    (1..l.len().saturating_sub(1)).map(|i| area(l[0], l[i], l[i + 1])).sum()
}

/// The polygons over the corners of the loops, by vertex. A vertex may occur more than once, where the
/// region touches itself, but in each polygon only once. `None` when the region defeats the
/// triangulation.
pub(super) fn split(loops: &[Vec<usize>], place: impl Fn(usize) -> DVec2, tolerance: f64) -> Option<Vec<Vec<usize>>> {
    let flat: Vec<Vec<DVec2>> = loops.iter().map(|l| l.iter().map(|v| place(*v)).collect()).collect();
    let corner: Vec<usize> = loops.iter().flatten().copied().collect();
    let p: HashMap<usize, DVec2> = corner.iter().map(|v| (*v, place(*v))).collect();
    let mut triangles: Vec<[usize; 3]> =
        kernel::triangulate(&flat, tolerance).into_iter().map(|t| t.map(|i| corner[i])).collect();
    // Where the region touches itself, triangles can lie between two corners at the same vertex.
    triangles.retain(|[a, b, c]| a != b && b != c && c != a);
    let whole: f64 = flat.iter().map(|l| loop_area(l)).sum();
    let covered: f64 = triangles.iter().map(|t| area(p[&t[0]], p[&t[1]], p[&t[2]]).abs()).sum();
    if triangles.is_empty() || (covered - whole).abs() > 1e-9 * whole.abs() {
        return None;
    }
    let sides_of = |l: &[usize]| (0..l.len()).map(|i| edge(l[i], l[(i + 1) % l.len()])).collect::<Vec<_>>();
    let rim: HashSet<Edge> = loops.iter().flat_map(|l| sides_of(l)).collect();
    flip(&mut triangles, &p, &rim);

    // Take cuts away, the least useful first, as long as what they joined is a proper polygon.
    let mut sides: BTreeMap<Edge, Vec<usize>> = BTreeMap::new();
    for (t, tri) in triangles.iter().enumerate() {
        for i in 0..3 {
            sides.entry(edge(tri[i], tri[(i + 1) % 3])).or_default().push(t);
        }
    }
    let cuts: Vec<Edge> = sides.iter().filter(|(e, s)| s.len() == 2 && !rim.contains(*e)).map(|(e, _)| *e).collect();
    let keep = wanted(loops, &cuts, &p);
    let length = |e: &Edge| p[&e[0]].distance(p[&e[1]]);
    let mut order = cuts;
    order.sort_by(|a, b| {
        let rank = |e: &Edge| keep.iter().position(|k| k == e).unwrap_or(usize::MAX);
        rank(b).cmp(&rank(a)).then(length(b).total_cmp(&length(a))).then(a.cmp(b))
    });
    let mut owner: Vec<usize> = (0..triangles.len()).collect();
    let mut polygons: Vec<Vec<usize>> = triangles.iter().map(|t| t.to_vec()).collect();
    loop {
        let before = order.len();
        order.retain(|e| {
            let [a, b] = [0, 1].map(|i| root(&owner, sides[e][i]));
            if a == b {
                return false;
            }
            let Some(joined) = join(&polygons[a], &polygons[b]) else { return true };
            polygons[a] = joined;
            polygons[b] = Vec::new();
            owner[b] = a;
            false
        });
        if order.len() == before {
            break;
        }
    }
    polygons.retain(|l| !l.is_empty());
    Some(polygons)
}

/// Better triangles over the same corners of one flat outline. Those of the display may have no area
/// where corners lie on a line, and the kernel does not take that well.
pub(super) fn improve(triangles: &mut [[usize; 3]], outline: &[DVec2]) {
    let p: HashMap<usize, DVec2> = outline.iter().copied().enumerate().collect();
    let rim = (0..outline.len()).map(|i| edge(i, (i + 1) % outline.len())).collect();
    flip(triangles, &p, &rim);
}

fn root(owner: &[usize], mut i: usize) -> usize {
    while owner[i] != i {
        i = owner[i];
    }
    i
}

/// Two polygons as one, if they meet in a single run of edges and no vertex comes twice.
fn join(a: &[usize], b: &[usize]) -> Option<Vec<usize>> {
    let (n, m) = (a.len(), b.len());
    let at: HashMap<usize, usize> = b.iter().enumerate().map(|(i, v)| (*v, i)).collect();
    // Edge i of `a`, walked the other way round in `b`.
    let shared = |i: usize| matches!((at.get(&a[i % n]), at.get(&a[(i + 1) % n])), (Some(x), Some(y)) if (y + 1) % m == *x);
    let start = (0..n).find(|i| shared(*i) && !shared(i + n - 1))?;
    let run = (0..n).take_while(|k| shared(start + k)).count();
    let (from, to) = (a[start], a[(start + run) % n]);
    let mut out: Vec<usize> = (0..=n - run).map(|k| a[(start + run + k) % n]).collect();
    debug_assert_eq!((out.first(), out.last()), (Some(&to), Some(&from)));
    let first = at[&from];
    out.extend((1..m - run).map(|k| b[(first + k) % m]));
    let mut seen = HashSet::new();
    (out.len() >= 3 && out.iter().all(|i| seen.insert(*i))).then_some(out)
}

/// For every hole the shortest cut to another outline and a second one that leaves from the far side;
/// the most wanted first.
fn wanted(loops: &[Vec<usize>], cuts: &[Edge], p: &HashMap<usize, DVec2>) -> Vec<Edge> {
    let mut out: Vec<Edge> = Vec::new();
    let mut taken: HashSet<usize> = HashSet::new();
    for l in loops {
        let outline: Vec<DVec2> = l.iter().map(|v| p[v]).collect();
        if loop_area(&outline) >= 0.0 {
            continue;
        }
        let own: HashSet<usize> = l.iter().copied().collect();
        let middle = outline.iter().sum::<DVec2>() / l.len() as f64;
        // The end on this hole, its direction from the middle, the cut.
        let mut leaving: Vec<(usize, DVec2, Edge)> = Vec::new();
        for e in cuts.iter().filter(|e| own.contains(&e[0]) != own.contains(&e[1])) {
            let on = if own.contains(&e[0]) { e[0] } else { e[1] };
            leaving.push((on, (p[&on] - middle).normalize_or_zero(), *e));
        }
        let length = |e: &Edge| p[&e[0]].distance(p[&e[1]]);
        let free = |e: &Edge, taken: &HashSet<usize>| if e.iter().any(|v| taken.contains(v)) { 4.0 } else { 1.0 };
        let mut pick = |cost: &dyn Fn(&(usize, DVec2, Edge)) -> f64| {
            let c = leaving.iter().map(|c| (cost(c) * free(&c.2, &taken), c)).min_by(|a, b| {
                // Equal but for rounding: the lower corner, so that turning a part changes little.
                let close = (a.0 - b.0).abs() <= 1e-9 * a.0.abs();
                if close { a.1.2.cmp(&b.1.2) } else { a.0.total_cmp(&b.0) }
            });
            let c = *c?.1;
            taken.extend(c.2);
            if !out.contains(&c.2) {
                out.push(c.2);
            }
            Some(c)
        };
        let Some((_, one, e)) = pick(&|c| length(&c.2)) else { continue };
        // Cuts already made from this hole's neighbours count as well as any.
        pick(&|c| if c.2 == e { f64::MAX / 8.0 } else { length(&c.2) / (0.5 * (1.0 - one.dot(c.1))).powi(2).max(1e-6) });
    }
    out
}

/// Turns diagonals until no triangle is needlessly thin (the Delaunay condition).
fn flip(triangles: &mut [[usize; 3]], p: &HashMap<usize, DVec2>, rim: &HashSet<Edge>) {
    let mut sides: HashMap<Edge, Vec<usize>> = HashMap::new();
    for (t, tri) in triangles.iter().enumerate() {
        for i in 0..3 {
            sides.entry(edge(tri[i], tri[(i + 1) % 3])).or_default().push(t);
        }
    }
    let mut todo: Vec<Edge> = sides.keys().copied().filter(|e| !rim.contains(e)).collect();
    todo.sort_unstable();
    // It ends by itself; rounding could make it circle.
    let mut left = 50 * triangles.len();
    while let Some(e) = todo.pop() {
        let Some([s, t]) = sides.get(&e).and_then(|s| <[usize; 2]>::try_from(s.as_slice()).ok()) else { continue };
        let across = |t: usize| triangles[t].iter().copied().find(|v| !e.contains(v));
        let (Some(c), Some(d)) = (across(s), across(t)) else { continue };
        // Triangle s is a, b, c in order, triangle t is b, a, d.
        let i = triangles[s].iter().position(|v| *v == c).unwrap_or(0);
        let (a, b) = (triangles[s][(i + 1) % 3], triangles[s][(i + 2) % 3]);
        let angle = |x: usize, y: usize, z: usize| {
            let (u, v) = (p[&y] - p[&x], p[&z] - p[&x]);
            u.perp_dot(v).abs().atan2(u.dot(v))
        };
        if left == 0 || c == d || angle(c, a, b) + angle(d, a, b) <= std::f64::consts::PI + 1e-9 {
            continue;
        }
        let scale = p[&c].distance_squared(p[&d]).max(p[&a].distance_squared(p[&b]));
        if area(p[&a], p[&d], p[&c]) <= 1e-12 * scale
            || area(p[&d], p[&b], p[&c]) <= 1e-12 * scale
            || sides.contains_key(&edge(c, d))
        {
            continue;
        }
        left -= 1;
        triangles[s] = [a, d, c];
        triangles[t] = [d, b, c];
        sides.remove(&e);
        sides.insert(edge(c, d), vec![s, t]);
        for (x, y, old, new) in [(a, d, t, s), (b, c, s, t)] {
            for k in sides.entry(edge(x, y)).or_default().iter_mut().filter(|k| **k == old) {
                *k = new;
            }
        }
        todo.extend([edge(a, d), edge(d, b), edge(b, c), edge(c, a)].into_iter().filter(|e| !rim.contains(e)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(c: (f64, f64), r: f64, n: usize, inward: bool) -> Vec<DVec2> {
        let at = |i: usize| DVec2::new(c.0, c.1) + r * DVec2::from_angle(std::f64::consts::TAU * i as f64 / n as f64);
        let l = (0..n).map(at);
        if inward { l.rev().collect() } else { l.collect() }
    }

    fn cut(loops: &[Vec<DVec2>]) -> Vec<Vec<usize>> {
        let p: Vec<DVec2> = loops.iter().flatten().copied().collect();
        let mut n = 0;
        let ids: Vec<Vec<usize>> = (loops.iter())
            .map(|l| {
                n += l.len();
                (n - l.len()..n).collect()
            })
            .collect();
        let out = split(&ids, |i| p[i], 1e-9).unwrap();
        let shape = |l: &Vec<usize>| l.iter().map(|i| p[*i]).collect::<Vec<_>>();
        assert!(out.iter().all(|l| crate::work::is_simple(&shape(l))));
        let (all, whole): (f64, f64) = (out.iter().map(|l| loop_area(&shape(l))).sum(), loops.iter().map(|l| loop_area(l)).sum());
        assert!((all - whole).abs() < 1e-9 * whole, "{all} {whole}");
        out
    }

    #[test]
    fn a_ring_is_halved() {
        let out = cut(&[ring((0., 0.), 2.0, 32, false), ring((0., 0.), 1.0, 32, true)]);
        assert_eq!(out.iter().map(Vec::len).collect::<Vec<_>>(), [34, 34]);
    }

    #[test]
    fn holes_get_two_short_cuts_each_at_most() {
        let plate = vec![DVec2::new(0., 0.), DVec2::new(100., 0.), DVec2::new(100., 60.), DVec2::new(0., 60.)];
        let mut loops = vec![plate];
        for c in [(10., 10.), (90., 10.), (90., 50.), (10., 50.), (50., 30.)] {
            loops.push(ring(c, 4.0, 24, true));
        }
        let out = cut(&loops);
        assert!((2..=6).contains(&out.len()), "{}", out.len());
        // No corner of a hole has two cuts.
        let mut uses = HashMap::new();
        out.iter().flatten().for_each(|v| *uses.entry(*v).or_insert(0) += 1);
        assert!(uses.iter().all(|(v, n)| *v < 4 || *n <= 2), "{uses:?}");
    }

    #[test]
    fn a_region_that_touches_itself_is_taken_apart() {
        // Two squares that share corner 2.
        let p = [(0., 0.), (1., 0.), (1., 1.), (2., 1.), (2., 2.), (1., 2.), (0., 1.)].map(DVec2::from);
        let out = split(&[vec![0, 1, 2, 3, 4, 5, 2, 6]], |i| p[i], 1e-9).unwrap();
        let mut sizes: Vec<_> = out.iter().map(Vec::len).collect();
        sizes.sort_unstable();
        assert_eq!(sizes, [4, 4]);
    }
}
