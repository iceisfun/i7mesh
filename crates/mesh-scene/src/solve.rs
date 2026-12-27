//! Work that would hold up the interface: what goes in, what comes out, and the thread that does it.
//!
//! A job depends on its [`Inputs`] and nothing else. Whoever needs a result asks with inputs, and one that is
//! done is used only where the inputs asked for now are the same. So nothing can be applied to a scene that
//! has changed meanwhile, whatever happened there.

use crate::CommandError;
use mesh_core::{DAffine3, FaceId};
use mesh_ops::{self as ops, BooleanKind, Diagnostic, IdMap, OpError, Watch};
use mesh_topology::PolyMesh;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// One mesh that is applied to the base.
#[derive(Clone, Debug)]
pub struct Step {
    pub mesh: Arc<PolyMesh>,
    pub to_base: DAffine3,
    pub kind: BooleanKind,
}

/// Everything that a boolean depends on: the target, and what is applied to it one after the other.
#[derive(Clone, Debug)]
pub struct Inputs {
    pub base: Arc<PolyMesh>,
    pub steps: Vec<Step>,
}

impl Inputs {
    /// Whether the two give the same result. Meshes are compared by identity. Matrices may differ by rounding:
    /// moving a group that holds all of the meshes changes nothing.
    pub fn same(&self, o: &Inputs) -> bool {
        let close = |a: &DAffine3, b: &DAffine3| {
            a.to_cols_array().iter().zip(b.to_cols_array()).all(|(a, b)| (a - b).abs() <= 1e-12 * (1.0 + a.abs()))
        };
        Arc::ptr_eq(&self.base, &o.base)
            && self.steps.len() == o.steps.len()
            && self
                .steps
                .iter()
                .zip(&o.steps)
                .all(|(a, b)| Arc::ptr_eq(&a.mesh, &b.mesh) && a.kind == b.kind && close(&a.to_base, &b.to_base))
    }

    /// Of all meshes together.
    pub(crate) fn faces(&self) -> usize {
        self.base.faces().len() + self.steps.iter().map(|s| s.mesh.faces().len()).sum::<usize>()
    }
}

/// The result. Texts say "the first mesh" and "the second mesh"; whoever shows them puts the names in.
#[derive(Clone, Debug)]
pub struct Solved {
    pub mesh: Arc<PolyMesh>,
    /// For every step what became of the components of the base so far and of the mesh applied to it, and the
    /// mesh after the step.
    pub maps: Vec<([IdMap; 2], Arc<PolyMesh>)>,
    /// The faces of the result that come from the meshes applied.
    pub cut: Arc<BTreeSet<FaceId>>,
    /// With the step.
    pub notes: Vec<(usize, Diagnostic)>,
}

/// Why there is no result.
#[derive(Clone, Debug)]
pub struct Problem {
    /// The step it is about; `None` for the base.
    pub step: Option<usize>,
    pub error: CommandError,
}

/// Does the work. `at` counts the steps that are done.
pub(crate) fn solve(i: &Inputs, watch: &Watch, at: &AtomicUsize) -> Result<Solved, Problem> {
    let failed = |step, text: String| Problem { step, error: CommandError::Failed(text) };
    // All of them first: with several it matters which one is meant.
    let all =
        std::iter::once((None, &i.base, "first")).chain(i.steps.iter().enumerate().map(|(k, s)| (Some(k), &s.mesh, "second")));
    for (step, mesh, name) in all {
        if watch.is_cancelled() {
            break;
        }
        if let Some(d) = ops::not_solid(mesh) {
            return Err(failed(step, format!("The {name} mesh {}", d.message)));
        }
    }
    let mut out = Solved { mesh: i.base.clone(), maps: Vec::new(), cut: Arc::default(), notes: Vec::new() };
    let mut cut: Vec<FaceId> = Vec::new();
    for (k, s) in i.steps.iter().enumerate() {
        at.store(k, Relaxed);
        let r = ops::boolean_watched(&out.mesh, &s.mesh, &s.to_base, s.kind, watch).map_err(|e| match e {
            OpError::Cancelled => Problem { step: Some(k), error: CommandError::Cancelled("Cancelled".into()) },
            e => failed(Some(k), e.to_string()),
        })?;
        let mesh = Arc::new(r.mesh);
        // A piece of a face from an earlier step is still one.
        cut = cut.iter().flat_map(|f| r.maps[0].faces.get(f).cloned().unwrap_or_else(|| vec![*f])).collect();
        cut.extend(r.maps[1].faces.values().flatten());
        cut.retain(|f| mesh.face(*f).is_some());
        out.notes.extend(r.diagnostics.into_iter().map(|d| (k, d)));
        out.maps.push((r.maps, mesh.clone()));
        out.mesh = mesh;
    }
    // Kept in the mesh, so the interface does not have to work it out.
    out.mesh.bounds();
    out.cut = Arc::new(cut.into_iter().collect());
    Ok(out)
}

type Answer = Arc<Result<Solved, Problem>>;

#[derive(Debug)]
struct Job {
    inputs: Arc<Inputs>,
    watch: Watch,
    at: Arc<AtomicUsize>,
    since: Instant,
    /// Closed without an answer when the thread broke down.
    answer: Receiver<Result<Solved, Problem>>,
}

/// Runs one job at a time on a thread of its own, and keeps the last results for as long as they may be asked for
/// again. A job that was cancelled has to end before the next one starts, so that two never need memory at the
/// same time.
#[derive(Debug, Default)]
pub(crate) struct Solver {
    running: Option<Job>,
    done: Vec<(Arc<Inputs>, Answer)>,
    /// Nothing starts while this is set.
    pub held: bool,
}

impl Solver {
    pub fn result(&self, i: &Inputs) -> Option<Answer> {
        self.done.iter().find(|(of, _)| of.same(i)).map(|(_, r)| r.clone())
    }

    /// The same, and forgets it.
    pub fn take(&mut self, i: &Inputs) -> Option<Answer> {
        let at = self.done.iter().position(|(of, _)| of.same(i))?;
        Some(self.done.remove(at).1)
    }

    /// One for a command that waits, one for a preview.
    fn put(&mut self, i: Arc<Inputs>, r: Result<Solved, Problem>) {
        self.done.retain(|(of, _)| !of.same(&i));
        if self.done.len() >= 2 {
            self.done.remove(0);
        }
        self.done.push((i, Arc::new(r)));
    }

    pub fn is_idle(&self) -> bool {
        self.running.is_none() && self.done.is_empty()
    }

    /// Steps done, progress of the present one, and the time since the start; `None` when this is not being worked on.
    pub fn progress(&self, i: &Inputs) -> Option<(usize, f32, Duration)> {
        let j = self.running.as_ref().filter(|j| !j.watch.is_cancelled() && j.inputs.same(i))?;
        Some((j.at.load(Relaxed), j.watch.progress(), j.since.elapsed()))
    }

    /// Waits for the job, at most so long. Whether it has ended, or there is none.
    pub fn wait(&mut self, limit: Duration) -> bool {
        let Some(j) = &self.running else { return true };
        let answer = match j.answer.recv_timeout(limit) {
            Ok(a) => a,
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => {
                let text = "This could not be computed because of a mistake in the program. Moving a mesh a little may help";
                Err(Problem { step: None, error: CommandError::Failed(text.into()) })
            }
        };
        if let Some(j) = self.running.take().filter(|j| !j.watch.is_cancelled()) {
            self.put(j.inputs, answer);
        }
        true
    }

    /// Cancels the job if none of these is what it works on, and forgets the last results unless `remember`.
    pub fn keep(&mut self, wanted: &[Arc<Inputs>], remember: bool) {
        if let Some(j) = self.running.as_ref().filter(|j| !wanted.iter().any(|w| w.same(&j.inputs))) {
            j.watch.cancel();
        }
        if !remember {
            self.done.clear();
        }
    }

    /// Cancels the job even if it is wanted.
    pub fn cancel(&self) {
        if let Some(j) = &self.running {
            j.watch.cancel();
        }
    }

    /// Starts a job unless one is running. `room` says whether there is memory for it; if not, that is the result.
    /// Whether something has happened.
    pub fn start(&mut self, inputs: &Arc<Inputs>, room: impl FnOnce() -> Result<(), CommandError>) -> bool {
        if self.held || self.running.is_some() {
            return false;
        }
        let mut fail = |error| self.put(inputs.clone(), Err(Problem { step: None, error }));
        if let Err(e) = room() {
            fail(e);
            return true;
        }
        let (watch, at) = (Watch::default(), Arc::<AtomicUsize>::default());
        let (tx, answer) = channel();
        let work = {
            let (inputs, watch, at) = (inputs.clone(), watch.clone(), at.clone());
            // Nobody may be there any more.
            move || drop(tx.send(solve(&inputs, &watch, &at)))
        };
        match std::thread::Builder::new().name("solve".into()).stack_size(64 << 20).spawn(work) {
            Ok(_) => self.running = Some(Job { inputs: inputs.clone(), watch, at, since: Instant::now(), answer }),
            Err(e) => fail(CommandError::Failed(format!("No thread could be started: {e}"))),
        }
        true
    }
}

impl Drop for Solver {
    /// Does not wait: the thread ends by itself.
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_core::DVec3;

    fn cube(size: f64) -> Arc<PolyMesh> {
        let p = ops::Primitive::Box { width: size, height: size, depth: size, sub_width: 1, sub_height: 1, sub_depth: 1 };
        Arc::new(p.build().unwrap())
    }
    fn step(mesh: &Arc<PolyMesh>, at: DVec3, kind: BooleanKind) -> Step {
        Step { mesh: mesh.clone(), to_base: DAffine3::from_translation(at), kind }
    }
    fn run(i: &Inputs) -> Result<Solved, Problem> {
        solve(i, &Watch::default(), &AtomicUsize::default())
    }

    #[test]
    fn inputs_differ_when_the_result_would() {
        let (a, b) = (cube(2.0), cube(1.0));
        let of = |at: DVec3, kind| Inputs { base: a.clone(), steps: vec![step(&b, at, kind)] };
        let one = of(DVec3::ONE, BooleanKind::Union);
        assert!(one.same(&one.clone()) && one.same(&of(DVec3::ONE * (1.0 + 1e-14), BooleanKind::Union)));
        assert!(!one.same(&of(DVec3::ONE * (1.0 + 1e-10), BooleanKind::Union)));
        assert!(!one.same(&of(DVec3::ONE, BooleanKind::Difference)));
        assert!(!one.same(&Inputs { steps: Vec::new(), ..one.clone() }));
        assert!(!one.same(&Inputs { base: cube(2.0), ..one.clone() }), "an equal mesh that somebody else made");
    }

    #[test]
    fn the_faces_that_were_cut_are_known_through_all_steps() {
        let (a, b) = (cube(2.0), cube(1.0));
        let cut =
            [step(&b, DVec3::splat(1.0), BooleanKind::Difference), step(&b, DVec3::new(0.3, 1.0, 1.0), BooleanKind::Difference)];
        let r = run(&Inputs { base: a.clone(), steps: cut.to_vec() }).unwrap();
        assert!((r.mesh.stats().signed_volume - 7.7).abs() < 1e-9, "{}", r.mesh.stats().signed_volume);
        assert_eq!(r.maps.len(), 2);
        // Those are the faces that do not lie on the outside of the first cube.
        let inside = r.mesh.faces().iter().filter(|f| r.mesh.face_center(f).abs().max_element() < 1.0 - 1e-9);
        assert_eq!(inside.map(|f| f.id).collect::<BTreeSet<_>>(), *r.cut);
        assert!(r.cut.len() > 3, "{:?}", r.cut);
    }

    #[test]
    fn the_first_open_mesh_is_named_before_anything_is_computed() {
        let mut open = (*cube(1.0)).clone();
        let f = open.faces()[0].id;
        open.remove_faces(|x| x.id == f);
        let steps = vec![
            step(&cube(1.0), DVec3::splat(9.0), BooleanKind::Intersection),
            step(&Arc::new(open), DVec3::ZERO, BooleanKind::Union),
        ];
        let e = run(&Inputs { base: cube(2.0), steps }).unwrap_err();
        assert!(e.step == Some(1) && e.error.to_string().starts_with("The second mesh is not closed"), "{e:?}");
    }
}
