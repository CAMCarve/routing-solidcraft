//! Computed toolpaths kept for a session, and the regeneration that computes them in the
//! background.
//!
//! A design saves toolpath definitions only (`doc`'s routing section); what they compute is a
//! derived cache, kept here per session and never saved. Each result is kept under the
//! fingerprint of the inputs it was computed from ([`crate::Fingerprint`]): a toolpath whose
//! saved fingerprint matches a kept result shows it without computing again, so undoing an edit
//! finds the result from before it. [`RoutingPaths::keep`] holds the [`KEPT_PER_TOOLPATH`] most
//! recent results of each toolpath.
//!
//! A [`Regeneration`] is the shared state of one background run: the queue's results as they
//! finish, a cancel flag the worker reads before each toolpath and during a 3D one, and whether it has finished.
//! The worker and the adoption (which writes a result's fingerprint into the design only if the
//! toolpath's inputs still match) are the command family's; this crate keeps the data.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::{Fingerprint, Op, ToolpathId};

/// How many results of one toolpath are kept: the current one and the few before it, for undo.
pub const KEPT_PER_TOOLPATH: usize = 4;

/// One kept result.
#[derive(Debug)]
struct Kept {
    id: ToolpathId,
    inputs: Fingerprint,
    ops: Arc<Vec<Op>>,
}

/// A session's computed toolpaths and its background regeneration, shared by the session's
/// copies (a command tried on a scratch copy keeps what it computed).
#[derive(Debug, Default)]
pub struct RoutingPaths {
    kept: Mutex<Vec<Kept>>,
    running: Mutex<Option<Arc<Regeneration>>>,
    computations: AtomicUsize,
}

impl RoutingPaths {
    /// The result toolpath `id` computed from `inputs`, when it is kept.
    pub fn get(&self, id: ToolpathId, inputs: &Fingerprint) -> Option<Arc<Vec<Op>>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.iter().find(|k| k.id == id && &k.inputs == inputs).map(|k| Arc::clone(&k.ops))
    }

    /// Keeps `ops` as toolpath `id`'s result from `inputs`, the most recent of its results; past
    /// [`KEPT_PER_TOOLPATH`] the oldest of them goes.
    pub fn keep(&self, id: ToolpathId, inputs: Fingerprint, ops: Arc<Vec<Op>>) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|k| !(k.id == id && k.inputs == inputs));
        kept.push(Kept { id, inputs, ops });
        let mine = kept.iter().filter(|k| k.id == id).count();
        if mine > KEPT_PER_TOOLPATH {
            let mut extra = mine - KEPT_PER_TOOLPATH;
            // Oldest first: the list is in the order results were kept.
            kept.retain(|k| {
                if k.id == id && extra > 0 {
                    extra -= 1;
                    false
                } else {
                    true
                }
            });
        }
    }

    /// Drops the results of toolpaths no longer in the job.
    pub fn retain_toolpaths(&self, ids: &[ToolpathId]) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|k| ids.contains(&k.id));
    }

    /// How many results are kept, all toolpaths together.
    pub fn len(&self) -> usize {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Whether no result is kept.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Counts one computation of a toolpath (the tests read it to prove a result came from here).
    pub fn counted(&self) {
        self.computations.fetch_add(1, Ordering::Relaxed);
    }

    /// How many toolpath computations this session has run.
    pub fn computations(&self) -> usize {
        self.computations.load(Ordering::Relaxed)
    }

    /// The regeneration under way or finished and not yet adopted, if any.
    pub fn running(&self) -> Option<Arc<Regeneration>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Records `job` as the session's regeneration.
    pub fn start(&self, job: Arc<Regeneration>) {
        *self.running.lock().unwrap_or_else(PoisonError::into_inner) = Some(job);
    }

    /// Takes the finished regeneration out, for its results to be adopted; `None` while it runs.
    pub fn take_finished(&self) -> Option<Arc<Regeneration>> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.as_ref().is_some_and(|job| job.finished()) { running.take() } else { None }
    }
}

impl Drop for RoutingPaths {
    /// The session is going away: its regeneration stops at its next toolpath.
    fn drop(&mut self) {
        if let Some(job) = self.running.get_mut().unwrap_or_else(PoisonError::into_inner).as_ref() {
            job.cancel();
        }
    }
}

/// What one toolpath's computation came to in a regeneration.
#[derive(Debug, Clone)]
pub struct Regenerated {
    /// The toolpath.
    pub id: ToolpathId,
    /// The fingerprint of the inputs it was computed from.
    pub inputs: Fingerprint,
    /// Its operations, or why they could not be computed.
    pub outcome: Result<Arc<Vec<Op>>, String>,
}

/// One background regeneration's shared state.
#[derive(Debug, Default)]
pub struct Regeneration {
    results: Mutex<Vec<Regenerated>>,
    cancelled: AtomicBool,
    finished: AtomicBool,
    total: usize,
    queue: Mutex<Vec<ToolpathId>>,
}

impl Regeneration {
    /// A regeneration of `total` toolpaths, none done.
    pub fn new(total: usize) -> Regeneration {
        Regeneration { total, ..Regeneration::default() }
    }

    /// A regeneration of the queue: the toolpaths it holds, in the order it computes them. The
    /// Browser asks [`Regeneration::queued`] to tell a toolpath the job will reach (computing) from
    /// one it will not.
    pub fn from_queue<T>(queue: &[(ToolpathId, Fingerprint, T)]) -> Regeneration {
        Regeneration { total: queue.len(), queue: Mutex::new(queue.iter().map(|(id, ..)| *id).collect()), ..Regeneration::default() }
    }

    /// The toolpaths the regeneration was queued with, in cutting order.
    pub fn queued(&self) -> Vec<ToolpathId> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Records a toolpath's result.
    pub fn record(&self, done: Regenerated) {
        self.results.lock().unwrap_or_else(PoisonError::into_inner).push(done);
    }

    /// The results so far.
    pub fn results(&self) -> Vec<Regenerated> {
        self.results.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Toolpaths done of how many.
    pub fn steps(&self) -> (usize, usize) {
        (self.results.lock().unwrap_or_else(PoisonError::into_inner).len(), self.total)
    }

    /// Stop before the next toolpath, and a 3D one under way where it is; nothing more is adopted.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Whether it was cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Marks it finished: every toolpath done, or stopped.
    pub fn finish(&self) {
        self.finished.store(true, Ordering::Release);
    }

    /// Whether it has finished.
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Runs the queue in order with `compute`, checking the cancel flag before each toolpath (a
    /// cancelled run records nothing more), then marks it finished, whatever happens: one left
    /// running would keep every later one from starting. A toolpath whose computation panics is
    /// that toolpath's failure. The worker thread's body, and the whole run where no thread is to
    /// be had.
    pub fn run<T>(&self, queue: &[(ToolpathId, Fingerprint, T)], compute: impl Fn(&T) -> Result<Vec<Op>, String>) {
        struct Finish<'a>(&'a Regeneration);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                self.0.finish();
            }
        }
        let _finish = Finish(self);
        for (id, inputs, what) in queue {
            if self.is_cancelled() {
                break;
            }
            let outcome = catch_unwind(AssertUnwindSafe(|| compute(what)))
                .unwrap_or_else(|why| Err(format!("an error in SolidCraft stopped it: {}", said(&*why))))
                .map(Arc::new);
            if self.is_cancelled() {
                break;
            }
            self.record(Regenerated { id: *id, inputs: inputs.clone(), outcome });
        }
    }
}

/// What a panic said.
fn said(why: &(dyn Any + Send)) -> &str {
    why.downcast_ref::<&str>().copied().or_else(|| why.downcast_ref::<String>().map(String::as_str)).unwrap_or("no reason given")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn print(n: u8) -> Fingerprint {
        Fingerprint::parse(&format!("{n:0>width$x}", width = crate::FINGERPRINT_HEX_LEN)).unwrap()
    }

    #[test]
    fn a_toolpath_keeps_its_most_recent_results() {
        let paths = RoutingPaths::default();
        let id = ToolpathId(7);
        for n in 0..6 {
            paths.keep(id, print(n), Arc::new(Vec::new()));
        }
        assert_eq!(paths.len(), KEPT_PER_TOOLPATH);
        assert!(paths.get(id, &print(0)).is_none() && paths.get(id, &print(1)).is_none());
        assert!(paths.get(id, &print(5)).is_some() && paths.get(id, &print(2)).is_some());
        // Another toolpath's results are its own.
        paths.keep(ToolpathId(8), print(0), Arc::new(Vec::new()));
        assert!(paths.get(ToolpathId(8), &print(0)).is_some() && paths.get(id, &print(0)).is_none());
        paths.retain_toolpaths(&[ToolpathId(8)]);
        assert_eq!(paths.len(), 1);
    }

    #[test]
    fn a_cancelled_run_records_nothing_more() {
        let queue: Vec<(ToolpathId, Fingerprint, u8)> = (0..3).map(|n| (ToolpathId(u64::from(n)), print(n), n)).collect();
        let job = Regeneration::new(queue.len());
        job.run(&queue, |n| if *n == 1 { Err("no".into()) } else { Ok(Vec::new()) });
        assert!(job.finished());
        assert_eq!(job.steps(), (3, 3));
        assert!(job.results()[1].outcome.is_err());
        // Cancelled while computing the first toolpath: it is not recorded, nor are the rest.
        let job = Regeneration::new(queue.len());
        job.run(&queue, |_| {
            job.cancel();
            Ok(Vec::new())
        });
        assert!(job.finished() && job.results().is_empty());
    }

    /// CAMCarve/routing#120: a toolpath whose computation panics fails with what the panic said,
    /// the ones after it are computed, and the run ends, so another can start.
    #[test]
    fn a_panic_fails_its_toolpath_and_the_run_still_ends() {
        let queue: Vec<(ToolpathId, Fingerprint, u8)> = (0..3).map(|n| (ToolpathId(u64::from(n)), print(n), n)).collect();
        let (paths, job) = (RoutingPaths::default(), Arc::new(Regeneration::from_queue(&queue)));
        paths.start(Arc::clone(&job));
        job.run(&queue, |n| {
            assert!(*n != 1, "toolpath {n} broke");
            Ok(Vec::new())
        });
        let failed: Vec<Option<String>> = job.results().into_iter().map(|r| r.outcome.err()).collect();
        assert!(failed[0].is_none() && failed[2].is_none(), "{failed:?}");
        assert!(failed[1].as_ref().is_some_and(|why| why.contains("toolpath 1 broke")), "{failed:?}");
        assert!(paths.take_finished().is_some() && paths.running().is_none());
    }

    /// `from_queue` keeps the ids the regeneration will reach, in the order it computes them —
    /// what the Browser's rows ask to tell a toolpath the job will reach from one it will not.
    #[test]
    fn a_queued_regeneration_keeps_the_ids_it_will_reach() {
        let queue: Vec<(ToolpathId, Fingerprint, u8)> = [1u8, 7, 3].into_iter().map(|n| (ToolpathId(n.into()), print(n), 0u8)).collect();
        let job = Regeneration::from_queue(&queue);
        assert_eq!(job.queued(), vec![ToolpathId(1), ToolpathId(7), ToolpathId(3)]);
        assert_eq!(job.steps(), (0, 3), "nothing done yet");
        assert!(!job.finished());
        job.run(&queue, |_| Ok(Vec::new()));
        assert_eq!(job.queued(), vec![ToolpathId(1), ToolpathId(7), ToolpathId(3)], "the queue stays the queue");
        assert_eq!(job.steps(), (3, 3));
        // `new` knows only the count: the Browser then sees no queue, and computes no row as computing.
        assert!(Regeneration::new(2).queued().is_empty());
    }
}
