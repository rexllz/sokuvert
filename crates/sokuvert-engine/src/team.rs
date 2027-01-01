//! Threads that compute one step of the model together. All of them run the same function and meet at barriers, which
//! costs far less than handing out each of the hundreds of small jobs of a step. Between steps they spin for a moment
//! and then sleep, so an idle translator uses no processor time.

use std::cell::{Cell, UnsafeCell};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

/// How long a thread waits for the next step before it sleeps. Two words of one translation are only milliseconds apart.
const LINGER: Duration = Duration::from_micros(200);

type Job = *const (dyn Fn(&Member) + Sync);

/// Its own cache lines, so that threads do not slow each other down by writing to neighbors.
#[repr(align(128))]
struct Apart<T>(T);

struct Shared {
    size: usize,
    job: UnsafeCell<Option<Job>>,
    step: Apart<AtomicUsize>,
    stop: AtomicBool,
    next: Apart<AtomicUsize>,
    arrived: Apart<AtomicUsize>,
    round: Apart<AtomicUsize>,
    asleep: Vec<AtomicBool>,
}

// SAFETY: `job` is written only by `Team::run` while every helper waits for `step` to change, and read only after that
// change was seen. `run` returns after the last barrier, when no helper uses the job any more.
unsafe impl Sync for Shared {}
// SAFETY: as above. The job itself is `Sync`.
unsafe impl Send for Shared {}

/// One thread's view of the team during a step.
pub struct Member<'a> {
    shared: &'a Shared,
    round: Cell<usize>,
}

impl Member<'_> {
    /// Shares `0..count` in pieces of `piece` among the threads. Returns once all of it is done.
    pub fn share(&self, count: usize, piece: usize, mut work: impl FnMut(Range<usize>)) {
        let s = self.shared;
        let piece = piece.max(1);
        loop {
            let from = s.next.0.fetch_add(piece, Relaxed);
            if from >= count {
                break;
            }
            work(from..count.min(from + piece));
        }
        self.meet();
    }

    /// Like `share`, with pieces large enough to keep the overhead low and small enough to even out slower cores.
    pub fn spread(&self, count: usize, work: impl FnMut(Range<usize>)) {
        self.share(count, count.div_ceil(self.shared.size * 4), work);
    }

    pub fn each(&self, count: usize, mut work: impl FnMut(usize)) {
        self.share(count, 1, |r| r.for_each(&mut work));
    }

    /// Waits until every thread is here.
    pub fn meet(&self) {
        let s = self.shared;
        let round = self.round.get();
        self.round.set(round.wrapping_add(1));
        if s.arrived.0.fetch_add(1, AcqRel) + 1 == s.size {
            // Nobody claims work now: every thread is here, and leaves only after `round` changes.
            s.next.0.store(0, Relaxed);
            s.arrived.0.store(0, Relaxed);
            s.round.0.store(round.wrapping_add(1), Release);
            return;
        }
        let mut spins = 0u32;
        while s.round.0.load(Acquire) == round {
            spins += 1;
            if spins < 20_000 {
                std::hint::spin_loop();
            } else {
                // Another program has the core that we wait for.
                thread::yield_now();
            }
        }
    }
}

/// The others would wait forever for a thread that failed, so a panic inside a step ends the program.
struct NoPanic;
impl Drop for NoPanic {
    fn drop(&mut self) {
        if thread::panicking() {
            std::process::abort();
        }
    }
}

pub struct Team {
    shared: Arc<Shared>,
    threads: Vec<Thread>,
    handles: Vec<JoinHandle<()>>,
}

impl Team {
    pub fn new(size: usize) -> crate::Res<Self> {
        let size = size.max(1);
        let shared = Arc::new(Shared {
            size,
            job: UnsafeCell::new(None),
            step: Apart(AtomicUsize::new(0)),
            stop: AtomicBool::new(false),
            next: Apart(AtomicUsize::new(0)),
            arrived: Apart(AtomicUsize::new(0)),
            round: Apart(AtomicUsize::new(0)),
            asleep: (1..size).map(|_| AtomicBool::new(false)).collect(),
        });
        let mut team = Self {
            shared: shared.clone(),
            threads: Vec::new(),
            handles: Vec::new(),
        };
        for i in 0..size - 1 {
            let shared = shared.clone();
            let handle = thread::Builder::new()
                .name(format!("engine-{}", i + 1))
                .spawn(move || helper(&shared, i))?;
            team.threads.push(handle.thread().clone());
            team.handles.push(handle);
        }
        Ok(team)
    }

    pub fn size(&self) -> usize {
        self.shared.size
    }

    /// Runs `job` on every thread, this one included, and returns when all have finished.
    pub fn run(&mut self, job: &(dyn Fn(&Member) + Sync)) {
        let s = &*self.shared;
        // SAFETY: only the lifetime is erased. The barrier below keeps `job` alive until every helper is done with it,
        // and `&mut self` rules out a second step at the same time.
        unsafe {
            *s.job.get() = Some(std::mem::transmute::<
                *const (dyn Fn(&Member) + Sync + '_),
                *const (dyn Fn(&Member) + Sync + 'static),
            >(job));
        }
        s.step.0.fetch_add(1, SeqCst);
        self.wake();
        let _guard = NoPanic;
        let me = Member {
            shared: s,
            round: Cell::new(s.round.0.load(Acquire)),
        };
        job(&me);
        me.meet();
    }

    fn wake(&self) {
        for (thread, asleep) in self.threads.iter().zip(&self.shared.asleep) {
            if asleep.load(SeqCst) {
                thread.unpark();
            }
        }
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        self.shared.stop.store(true, SeqCst);
        self.shared.step.0.fetch_add(1, SeqCst);
        self.threads.iter().for_each(Thread::unpark);
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn helper(s: &Shared, index: usize) {
    let mut seen = 0;
    let mut round = 0;
    loop {
        let start = Instant::now();
        let mut spins = 0u32;
        while s.step.0.load(Acquire) == seen {
            spins = spins.wrapping_add(1);
            if !spins.is_multiple_of(64) || start.elapsed() < LINGER {
                std::hint::spin_loop();
                continue;
            }
            // `run` changes `step` before it looks at `asleep`, and this thread does the reverse, so one of the two
            // always notices the other.
            s.asleep[index].store(true, SeqCst);
            while s.step.0.load(SeqCst) == seen {
                thread::park();
            }
            s.asleep[index].store(false, Relaxed);
        }
        seen = seen.wrapping_add(1);
        if s.stop.load(SeqCst) {
            return;
        }
        let _guard = NoPanic;
        let me = Member {
            shared: s,
            round: Cell::new(round),
        };
        // SAFETY: `step` changed, so the job is set, and it stays alive until this thread is at the barrier.
        unsafe { (*(*s.job.get()).expect("the job is set before the step starts"))(&me) };
        me.meet();
        round = me.round.get();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_done_once_and_finished_before_the_next_part_starts() {
        for size in [1, 2, 5] {
            let mut team = Team::new(size).unwrap();
            for step in 0..200 {
                let first: Vec<_> = (0..37).map(|_| AtomicUsize::new(0)).collect();
                let second = AtomicUsize::new(0);
                team.run(&|m| {
                    m.each(first.len(), |i| {
                        first[i].fetch_add(1, Relaxed);
                    });
                    m.spread(1000, |r| {
                        assert!(first.iter().all(|n| n.load(Relaxed) == 1));
                        second.fetch_add(r.len(), Relaxed);
                    });
                });
                assert_eq!(second.load(Relaxed), 1000);
                if step % 50 == 0 {
                    thread::sleep(LINGER * 3); // The helpers fall asleep and have to wake up again.
                }
            }
        }
    }
}
