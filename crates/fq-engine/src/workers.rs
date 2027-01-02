//! Shares the work of each block between several threads.
//!
//! The thread that calls [`Engine::render`](crate::engine::Engine::render) does
//! its own share, so a block still finishes if any worker is asleep, away or gone.
//! There are [two ways](#the-two-waits-without-a-limit) that a worker can delay it.
//!
//! # Setting up a worker
//!
//! This crate never creates threads, because audio threads need set-up that
//! differs between systems. The caller creates each one, does that set-up on it,
//! and then calls [`WorkerHandle::for_this_thread`]. The [`WorkerHandle`] goes to
//! [`Engine::with_workers`](crate::engine::Engine::with_workers), and the thread
//! keeps the [`Worker`] and calls [`Worker::run`]:
//!
//! ```
//! use std::{sync::mpsc, thread};
//! use fq_engine::{engine::Engine, workers::{Returned, WorkerHandle}};
//!
//! let (handles_in, handles) = mpsc::channel();
//! let threads: Vec<_> = (0..3)
//!     .map(|_| {
//!         let handles_in = handles_in.clone();
//!         thread::spawn(move || {
//!             let (handle, mut worker) = WorkerHandle::for_this_thread();
//!             handles_in.send((handle, worker.recall())).unwrap();
//!             loop {
//!                 // Join the audio device's workgroup here, if it has one.
//!                 match worker.run() {
//!                     Returned::Recalled => { /* Leave the old workgroup. */ }
//!                     Returned::EngineDropped => break,
//!                 }
//!             }
//!         })
//!     })
//!     .collect();
//! let (handles, recalls): (Vec<_>, Vec<_>) = handles.iter().take(3).unzip();
//! let (engine, _controller) = Engine::with_workers(64, handles);
//! // When the audio device changes, ask each worker to come back and move.
//! recalls.iter().for_each(|recall| recall.recall());
//! drop(engine);
//! threads.into_iter().for_each(|thread| thread.join().unwrap());
//! ```
//!
//! A worker may be recalled at any time, including before its first `run`. It
//! comes back once it owes no audio, and can then take as long as it likes. Until
//! it calls `run` again the engine manages without it.
//!
//! **Give workers the same priority as the audio callback.** See
//! [the two waits](#the-two-waits-without-a-limit) below. **Give them the same
//! floating-point settings too,** such as flushing tiny numbers to zero, or the
//! sound could depend on which thread ran a node.
//!
//! # If a node panics
//!
//! The same happens on a worker as on the audio callback. The node is silent for the
//! rest of that block and is never run again, and
//! [`failed_node`](crate::engine::Controller::failed_node) reports it. Everything else
//! carries on, and the worker keeps helping. The message of the panic is freed with
//! the node, by [`collect_garbage`](crate::engine::Controller::collect_garbage). The
//! panic itself allocates and prints, so that one block may be late.
//!
//! # How a block is shared out
//!
//! Each node has a count of unfinished inputs. The thread that finishes a node's
//! last input makes it ready. If that makes several nodes ready, the thread runs
//! one of them next and puts the rest in a list for anyone to claim.
//!
//! A worker that finds nothing to claim looks again for a few tens of
//! microseconds while the block lasts, then sleeps. Whoever makes more nodes
//! ready than it can run itself wakes that many sleeping workers.
//!
//! No wake-up is lost. A worker first marks itself as asleep, then looks for work
//! once more, and only then sleeps. The other side first adds the work, then looks
//! for sleeping workers. Whichever goes second sees what the other did.
//! A worker that is recalled passes on its wake-up, in case it was for new work.
//!
//! # Small songs
//!
//! Waking workers costs energy, and a small song does not need them. With
//! [`Engine::set_alone`](crate::engine::Engine::set_alone), each block starts on the
//! calling thread alone. If it takes longer than the time given, the thread calls the
//! workers to help with the rest. The blocks after that have help from the start, until
//! [`CALM_BLOCKS`] of them in a row took less than that time. The sound is the same
//! either way.
//!
//! A large song that has stopped still runs all its instruments and effects, but the workers
//! should sleep. So three things differ after a silent block. The shares in brackets are
//! those of the app, where the time given is 20% of the time there is.
//!
//! - The thread may work alone for three times as long (60%). It calls sooner if another track
//!   like the longest of this block would take it past that. That leaves time to finish with
//!   help when Play makes a silent song loud at once, unless it needs about twice the time
//!   there is on one thread, or a single track needs nearly half of it.
//! - If it does call, the next block still starts alone, unless this one took more than four
//!   times as long (80%). So one slow block does not keep the workers awake.
//! - Any block counts as quick while the workers help, because only trying shows whether the
//!   thread can manage alone. The first block that it tries has less patience, twice as long
//!   (40%), because it may turn out to be far too much work for one thread.
//!
//! The thread looks at the clock between tracks and not between nodes, so it calls a
//! little late. "No wake-up is lost" does not hold for a block that no worker was called
//! to, and does not need to, because the calling thread can finish any block by itself.
//!
//! # The two waits without a limit
//!
//! A block cannot end while a worker is in the middle of a node. Nobody else can
//! finish that node, and the worker still has pointers into the plan, so leaving
//! early would be unsafe. **If the system pauses a worker at that moment, the
//! audio callback waits until the worker runs again, however long that takes.**
//!
//! The second wait is much shorter. A thread that hands out a place in the ready
//! list fills it in its very next step, and another thread that claims the place
//! first has to wait for that. Either thread can be a worker or the callback.
//!
//! These are the only ways that a worker can hold up the audio.
//!
//! A waiting thread first spins for a few tens of microseconds. After that it offers
//! its processor core to other threads between checks, in case the paused thread
//! needs that core. This makes a long wait less likely, but does not limit it.
//!
//! The project's rules for real-time code forbid waiting without a limit. The
//! project owner approved these two exceptions: **the audio thread may wait for a
//! worker to finish a node that it has already claimed, and any rendering thread may
//! wait for another to fill a place in the ready list.** They have two conditions:
//!
//! 1. The waits are documented here.
//! 2. Workers run at the same real-time priority as the audio callback. This crate
//!    cannot check that, so it is up to whoever creates the threads.
//!
//! # Why a late worker cannot touch a freed plan
//!
//! The engine may retire a plan as soon as a block ends, and
//! [`collect_garbage`](crate::engine::Controller::collect_garbage) may then free
//! it. A worker can wake at any moment, so it follows one rule: **it touches the
//! plan only while it holds a claim on an unfinished node.**
//!
//! - Everything a worker looks at before it has a claim is in `Team`, which
//!   the engine and all the workers own together. It outlives every plan.
//! - A claim is one atomic step on `Team::queue`. It succeeds only if a node is
//!   waiting to be claimed at that very moment. It does not matter how old the
//!   worker's information was: a claim that succeeds is for the current block.
//! - A block ends when every node is finished. A claimed node is not finished, so
//!   the plan stays until the worker marks it finished. That mark is also in
//!   `Team`, and the worker does not use the plan after making it.
//!
//! So a worker that wakes late finds nothing to claim and goes back to sleep. The
//! engine never has to wait for it.

use std::cell::{Cell, UnsafeCell};
use std::hint;
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::{Arc, OnceLock};
use std::thread::{self, Thread};

use crate::plan::{EMPTY, InstalledNode, RenderPlan, Schedule, SharedBlock, StereoMut};
use crate::spsc::CacheLine;

/// How many times a thread checks for something before it sleeps or lets other
/// threads run. This is about 35 µs on an Apple M3. Miri runs each step far more
/// slowly, so there it gives up sooner.
const SPINS: u32 = if cfg!(miri) { 20 } else { 4_000 };

/// How many blocks in a row must be quick before the workers may sleep again. This is
/// about a second. Miri is far slower. See [Small songs](self#small-songs).
const CALM_BLOCKS: u32 = if cfg!(miri) { 8 } else { 200 };

/// When an engine with workers does without them. See [Small songs](self#small-songs).
#[derive(Clone, Copy, Debug)]
pub struct Alone {
    /// The time in nanoseconds, from any starting point. It is called on the audio
    /// thread, so it must be real-time safe.
    pub clock: fn() -> u64,
    /// How long a block may take on one thread, for each of its samples. After a silent
    /// block it is three times this, so this must be less than a third of the time there is.
    pub nanos_per_frame: f64,
}

/// How many times longer a block may take after a silent one: until the thread calls for help,
/// the same for the first block after the workers helped, and until the next block has help
/// from the start.
const SILENT_ALONE: f64 = 3.0;
const SILENT_TRIAL: f64 = 2.0;
const SILENT_SLOW: f64 = 4.0;

/// One worker's place in an engine. Dropping it stops the worker.
pub struct WorkerHandle {
    seat: Arc<Seat>,
}

/// Renders for an engine on the thread that created it.
pub struct Worker {
    seat: Arc<Seat>,
    /// Only this thread can be woken, so the worker must stay on it.
    _not_send: PhantomData<*mut ()>,
}

/// Asks a [`Worker`] to come back from [`Worker::run`]. Clones ask the same worker.
#[derive(Clone)]
pub struct Recall {
    seat: Arc<Seat>,
}

/// Why [`Worker::run`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returned {
    /// [`Recall::recall`] was called. The engine may still be playing, so call
    /// [`Worker::run`] again to go on helping.
    Recalled,
    /// The engine or the [`WorkerHandle`] was dropped. There is no more work.
    EngineDropped,
}

/// What a worker shares with whoever controls it.
struct Seat {
    thread: Thread,
    /// Filled in when the handle is given to an engine, with this worker's place in
    /// [`Team::sleepers`].
    team: OnceLock<(Arc<Team>, usize)>,
    recalled: AtomicBool,
    stopped: AtomicBool,
}

impl WorkerHandle {
    /// Makes the current thread able to work for an engine. Send the handle to
    /// whoever creates the engine, and call [`Worker::run`] here.
    pub fn for_this_thread() -> (WorkerHandle, Worker) {
        let seat = Arc::new(Seat {
            thread: thread::current(),
            team: OnceLock::new(),
            recalled: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        });
        let worker = Worker {
            seat: Arc::clone(&seat),
            _not_send: PhantomData,
        };
        (WorkerHandle { seat }, worker)
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // Relaxed is enough because this stands alone.
        self.seat.stopped.store(true, Ordering::Relaxed);
        self.seat.thread.unpark();
    }
}

impl Recall {
    /// Makes [`Worker::run`] return as soon as the worker owes no audio. If it is
    /// not running, its next `run` returns at once. Several calls before it
    /// returns count as one.
    pub fn recall(&self) {
        // Release makes anything the caller has prepared, such as a new workgroup,
        // visible to the worker. It pairs with the acquire in `run`.
        self.seat.recalled.store(true, Ordering::Release);
        self.seat.thread.unpark();
    }
}

impl Worker {
    /// Lets other threads ask this worker to come back.
    pub fn recall(&self) -> Recall {
        Recall {
            seat: Arc::clone(&self.seat),
        }
    }

    /// Sleeps without helping the engine, until told to stop. This is for a thread that
    /// must not render now, because it does not have the audio callback's priority.
    pub fn wait(&mut self) -> Returned {
        loop {
            // As in `run`.
            if self.seat.stopped.load(Ordering::Relaxed) {
                return Returned::EngineDropped;
            }
            if self.seat.recalled.swap(false, Ordering::Acquire) {
                return Returned::Recalled;
            }
            thread::park();
        }
    }

    /// Helps the engine until told to stop. This sleeps whenever there is nothing
    /// to do, including before the engine exists.
    ///
    /// The worker owes the engine nothing once this returns. A node that panics does
    /// not end this.
    pub fn run(&mut self) -> Returned {
        let seat = &*self.seat;
        let mut spins = 0;
        loop {
            // Whoever sets one of these wakes the thread afterwards, so a change
            // just after these checks makes `park` return immediately.
            if seat.stopped.load(Ordering::Relaxed) {
                return Returned::EngineDropped;
            }
            if seat.recalled.load(Ordering::Relaxed) && seat.recalled.swap(false, Ordering::Acquire)
            {
                // Somebody may have just woken this worker for new work, instead of
                // another one. So pass that on. A needless wake-up does no harm.
                if let Some((team, _)) = seat.team.get() {
                    team.wake(1);
                }
                return Returned::Recalled;
            }
            let Some((team, place)) = seat.team.get() else {
                // `Pool::new` wakes this thread once there is a team.
                thread::park();
                continue;
            };
            if let Some(claim) = team.claim() {
                team.work(claim);
                spins = 0;
            } else if spins < SPINS && team.is_busy() {
                // Another node may become ready soon.
                spins += 1;
                hint::spin_loop();
            } else {
                team.sleep(*place);
                spins = 0;
            }
        }
    }
}

/// The engine's side of its workers.
pub(crate) struct Pool {
    team: Arc<Team>,
    /// Dropping these stops the workers.
    #[allow(dead_code)]
    workers: Vec<WorkerHandle>,
    /// Missing if every block has help from the start.
    alone: Option<Alone>,
    /// The next block has help from the start.
    helped: bool,
    /// The next block is the first without help.
    trial: bool,
    /// How many blocks in a row had help and were quick.
    calm: u32,
    /// Nothing could be heard in the last block.
    silent: bool,
}

impl Pool {
    pub(crate) fn new(workers: Vec<WorkerHandle>) -> Self {
        let sleepers = workers.iter().map(|worker| Sleeper {
            thread: worker.seat.thread.clone(),
            asleep: AtomicBool::new(false),
        });
        let team = Arc::new(Team {
            queue: CacheLine(AtomicU64::new(0)),
            unfinished: CacheLine(AtomicUsize::new(0)),
            sleepers: sleepers.collect(),
            calls: AtomicBool::new(true),
            block: UnsafeCell::new(MaybeUninit::uninit()),
        });
        for (place, WorkerHandle { seat }) in workers.iter().enumerate() {
            // This is always the first time, because the handle is used up here.
            let _ = seat.team.set((Arc::clone(&team), place));
            seat.thread.unpark();
        }
        Self {
            team,
            workers,
            alone: None,
            helped: true,
            trial: false,
            calm: 0,
            silent: false,
        }
    }

    pub(crate) fn set_alone(&mut self, alone: Alone) {
        self.alone = Some(alone);
        self.helped = false;
        self.calm = 0;
    }

    /// Does the same as [`RenderPlan::render`], with help.
    pub(crate) fn render(
        &mut self,
        plan: &mut RenderPlan,
        nodes: &mut [Option<InstalledNode>],
        mut output: StereoMut<'_>,
    ) {
        let count = plan.ids().len();
        let block = plan.share(nodes, output.len());
        // `compile` refuses a graph without an output, so there is a node to run.
        // SAFETY: this function runs the block below and does not touch the plan
        // or nodes until it has ended.
        unsafe {
            match self.alone {
                None => self.team.render(block, count, None),
                Some(alone) => self.render_thriftily(block, count, output.len(), alone),
            }
        };
        plan.copy_output(output.reborrow());
        if self.alone.is_some() {
            self.silent = is_silent(output.left) && is_silent(output.right);
        }
    }

    /// Renders a block, and decides whether the next one has help from the start.
    ///
    /// # Safety
    ///
    /// As for [`Team::render`].
    unsafe fn render_thriftily(
        &mut self,
        block: SharedBlock,
        count: usize,
        frames: usize,
        Alone {
            clock,
            nanos_per_frame,
        }: Alone,
    ) {
        let start = clock();
        // Too large a number becomes the largest there is, and one that is not a number 0.
        let limit = |times: f64| (frames as f64 * nanos_per_frame * times) as u64;
        let is_over = |times| clock().saturating_sub(start) > limit(times);
        if !self.helped {
            let patience = match (self.silent, self.trial) {
                (false, _) => 1.0,
                (true, false) => SILENT_ALONE,
                (true, true) => SILENT_TRIAL,
            };
            self.trial = false;
            // When the thread last looked at the clock, and the longest time between two looks.
            let (last, longest) = (Cell::new(start), Cell::new(0));
            let silent = self.silent;
            let must_call = || {
                let now = clock();
                longest.set(longest.get().max(now.saturating_sub(last.replace(now))));
                let next = if silent { longest.get() } else { 0 };
                now.saturating_sub(start).saturating_add(next) > limit(patience)
            };
            // SAFETY: the caller promises the same.
            unsafe { self.team.render(block, count, Some(&must_call)) };
            self.helped =
                self.team.calls.load(Ordering::Relaxed) && (!self.silent || is_over(SILENT_SLOW));
            return;
        }
        // SAFETY: as above.
        unsafe { self.team.render(block, count, None) };
        self.calm = if is_over(1.0) && !self.silent {
            0
        } else {
            self.calm + 1
        };
        if self.calm >= CALM_BLOCKS {
            self.calm = 0;
            self.helped = false;
            self.trial = true;
        }
    }
}

/// Whether nobody could hear this. An echo fades for a long time after the last sound that
/// anyone hears, so this does not wait for zero.
fn is_silent(samples: &[f32]) -> bool {
    /// This is -100 dB.
    const FAINTEST: f32 = 1e-5;
    samples.iter().all(|sample| sample.abs() < FAINTEST)
}

/// What the threads that render have in common. It never belongs to a plan, so a
/// worker can look at it at any time.
///
/// Between blocks nothing is waiting to be claimed and nothing is unfinished.
struct Team {
    /// How many places in the plan's ready list have been claimed (the low half)
    /// and handed out to be filled (the high half). Keeping both in one number
    /// makes a claim a single step.
    queue: CacheLine<AtomicU64>,
    /// How many of the block's nodes have not finished.
    unfinished: CacheLine<AtomicUsize>,
    /// One for each worker.
    sleepers: Box<[Sleeper]>,
    /// Whether anyone may wake a worker for this block. See
    /// [Small songs](self#small-songs). It stands alone: a thread that sees an old value
    /// wakes too many or too few, and the block still ends.
    calls: AtomicBool,
    /// The current block. Only for threads with a claim.
    block: UnsafeCell<MaybeUninit<SharedBlock>>,
}

// SAFETY: `block` is what prevents this from being automatic. It is written only
// between blocks, and read only by threads that hold a claim, which cannot exist
// then. The plan and nodes it leads to may move between threads, because `Node`
// is `Send`, and `SharedBlock` sets out who may touch what.
unsafe impl Send for Team {}
// SAFETY: as above.
unsafe impl Sync for Team {}

/// How to wake one worker. This is separate from [`Seat`], which owns the team.
struct Sleeper {
    thread: Thread,
    /// Whether the worker is asleep, or about to be, and no call to `wake` has
    /// chosen it yet.
    asleep: AtomicBool,
}

/// Permission to run the node at this place in the ready list. Until that node is
/// marked as finished, the block cannot end.
struct Claim(usize);

/// Adds one to the high half of [`Team::queue`].
const ONE_READY: u64 = 1 << 32;

impl Team {
    /// Renders one block of `count` nodes, and returns when it has ended. With
    /// `is_over`, no worker is woken until that says so.
    ///
    /// # Safety
    ///
    /// Only one thread may call this at a time. The plan and nodes behind `block`
    /// must not be touched in any other way until this returns.
    unsafe fn render(
        &self,
        block: SharedBlock,
        count: usize,
        mut is_over: Option<&dyn Fn() -> bool>,
    ) {
        self.calls.store(is_over.is_none(), Ordering::Relaxed);
        // SAFETY: the last block has ended, so nobody holds a claim, and no
        // claim can be made until the store to `queue` below.
        unsafe { (*self.block.get()).write(block) };
        // SAFETY: this block does not end before the loop below does.
        let sources = unsafe { block.schedule() }.sources;
        // Relaxed is enough because the next store publishes this one.
        self.unfinished.0.store(count, Ordering::Relaxed);
        // Release makes the block and the plan visible to whoever claims a node.
        let queue = sources as u64 * ONE_READY;
        self.queue.0.store(queue, Ordering::Release);

        // This thread runs one of them.
        self.wake(sources.saturating_sub(1));

        let mut wait = Wait::new();
        // Acquire pairs with the release in `work`, so all the results are visible.
        while self.unfinished.0.load(Ordering::Acquire) > 0 {
            if is_over.is_some_and(|is_over| is_over()) {
                is_over = None;
                self.calls.store(true, Ordering::Relaxed);
                // This thread runs one of them.
                self.wake(self.ready().saturating_sub(1));
            }
            if let Some(claim) = self.claim() {
                self.work(claim);
                wait = Wait::new();
            } else {
                // Workers are in the middle of all the nodes that can run. Any
                // others are free to sleep, but these must finish: see "The two
                // waits without a limit" above.
                wait.pause();
            }
        }
    }

    /// Wakes up to `count` sleeping workers, after adding work for them. This never
    /// waits for them.
    fn wake(&self, count: usize) {
        if count == 0 || !self.calls.load(Ordering::Relaxed) {
            return;
        }
        // Pairs with the fence in `sleep`. Either this thread sees that the worker
        // is asleep, or the worker sees the new work.
        fence(Ordering::SeqCst);
        // The swap makes sure that two threads do not both count the same worker.
        // Relaxed is enough because the work itself is passed on by `queue`.
        let asleep = self.sleepers.iter().filter(|sleeper| {
            sleeper.asleep.load(Ordering::Relaxed) && sleeper.asleep.swap(false, Ordering::Relaxed)
        });
        asleep.take(count).for_each(|s| s.thread.unpark());
    }

    /// Puts the worker at `place` to sleep until there may be work for it, or it is
    /// recalled or stopped. It may also wake for no reason.
    fn sleep(&self, place: usize) {
        // `Pool::new` gives each worker its own place, so this always succeeds.
        let Some(sleeper) = self.sleepers.get(place) else {
            return;
        };
        sleeper.asleep.store(true, Ordering::Relaxed);
        // Pairs with the fence in `wake`.
        fence(Ordering::SeqCst);
        // Work added since the last look may not come with a wake-up.
        if !self.has_ready() {
            thread::park();
        }
        sleeper.asleep.store(false, Ordering::Relaxed);
    }

    /// Whether a node is waiting to be claimed. The answer may be out of date.
    fn has_ready(&self) -> bool {
        self.ready() > 0
    }

    /// How many nodes are waiting to be claimed. The answer may be out of date.
    fn ready(&self) -> usize {
        let queue = self.queue.0.load(Ordering::Relaxed);
        (queue / ONE_READY).saturating_sub(queue % ONE_READY) as usize
    }

    /// Whether a block has unfinished nodes. The answer may be out of date.
    fn is_busy(&self) -> bool {
        self.unfinished.0.load(Ordering::Relaxed) > 0
    }

    /// Claims a node that is ready, if there is one.
    fn claim(&self) -> Option<Claim> {
        let mut queue = self.queue.0.load(Ordering::Relaxed);
        loop {
            let (claimed, ready) = (queue % ONE_READY, queue / ONE_READY);
            if claimed >= ready {
                return None;
            }
            // Acquire pairs with the release in `render`, so the block is visible.
            // The changes made by other threads since then do not break that link.
            // Each failure means that another thread claimed or added a node, so
            // this repeats at most a few times.
            match self.queue.0.compare_exchange(
                queue,
                queue + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Claim(claimed as usize)),
                Err(newer) => queue = newer,
            }
        }
    }

    /// Runs the claimed node, then others that this makes ready.
    ///
    /// The block may end, and its plan may be freed, at any moment after the last
    /// node is marked as finished.
    #[cfg_attr(feature = "rtsan", rtsan_standalone::nonblocking)]
    fn work(&self, Claim(place): Claim) {
        // SAFETY: a claim means that `render` has written the block and will not
        // replace it yet.
        let block = unsafe { (*self.block.get()).assume_init() };
        // SAFETY: the claimed node is unfinished, so the block has not ended.
        let mut slot = unsafe { take_ready(block.schedule(), place) };
        loop {
            // SAFETY: this node is unfinished, so the block has not ended. All its
            // inputs have finished, or it would not be ready. It became ready
            // only once, and only this thread has claimed it.
            unsafe { block.run(slot) };
            // SAFETY: this node still counts as unfinished.
            let next = unsafe { self.release_readers(block.schedule(), slot) };
            // Release makes this node's sound visible to `render`. From here on,
            // only `next`, which is unfinished, can keep the plan alive.
            self.unfinished.0.fetch_sub(1, Ordering::Release);
            match next {
                Some(next) => slot = next,
                None => return,
            }
        }
    }

    /// Tells the nodes that read `slot` that it is done. Returns one that is now
    /// ready, for this thread to run, and lets any thread claim the others.
    fn release_readers(&self, schedule: &Schedule, slot: usize) -> Option<usize> {
        let mut next = None;
        let mut added = 0;
        // `compile` makes every list as long as the plan, and only uses slots in
        // the plan, so the indexing here never panics.
        for &reader in &schedule.readers[slot] {
            // Release makes this node's sound visible to the thread that finishes
            // the last input, and acquire shows that thread all the others.
            let was_waiting = schedule.waiting[reader].fetch_sub(1, Ordering::AcqRel);
            if was_waiting == 1
                && let Some(other) = next.replace(reader)
            {
                // Relaxed is enough because the store below passes on the sound.
                let queue = self.queue.0.fetch_add(ONE_READY, Ordering::Relaxed);
                let place = (queue / ONE_READY) as usize;
                // Each node becomes ready once, so there is always a place.
                // Release passes on everything `other` depends on.
                schedule.ready[place].store(other, Ordering::Release);
                added += 1;
            }
        }
        self.wake(added);
        next
    }
}

/// Finds out which node is at a claimed place in the ready list.
fn take_ready(schedule: &Schedule, place: usize) -> usize {
    let mut wait = Wait::new();
    loop {
        // Acquire pairs with the release in `release_readers`. A claim is always
        // for a place on the list, so this never panics.
        let slot = schedule.ready[place].load(Ordering::Acquire);
        if slot != EMPTY {
            return slot;
        }
        // Another thread has handed out this place, and filling it is its very next
        // step. This is the second of "The two waits without a limit" above.
        wait.pause();
    }
}

/// Waits for another thread to do something, a little at a time.
struct Wait(u32);

impl Wait {
    fn new() -> Self {
        Self(0)
    }

    /// Spins at first, because the other thread is usually almost done. Then lets
    /// other threads use this processor core, in case that one needs it.
    fn pause(&mut self) {
        if self.0 < SPINS {
            self.0 += 1;
            hint::spin_loop();
        } else {
            thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread::{JoinHandle, ThreadId};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::engine::tests::heap_calls;
    use crate::engine::{Controller, Engine};
    use crate::nodes::{Mix, Sine, Synth};
    use crate::plan::{GraphSpec, Node, NodeId, Stereo, compile};
    use crate::player::{Pattern, PatternNote, Player, Sounding};

    type Graph = Vec<(NodeId, Vec<NodeId>)>;
    type Added = Vec<(NodeId, Box<dyn Node>)>;

    /// Long enough that only a real fault reaches it, even on a busy machine.
    const PATIENCE: Duration = Duration::from_secs(if cfg!(miri) { 5 } else { 60 });

    /// Starts threads that run `body` with a worker, and collects their handles.
    fn spawn<T: Send + 'static>(
        count: usize,
        body: impl Fn(Worker) -> T + Clone + Send + 'static,
    ) -> (Vec<WorkerHandle>, Vec<Recall>, Vec<JoinHandle<T>>) {
        let (sender, handles) = mpsc::channel();
        let threads = (0..count).map(|_| {
            let (sender, body) = (sender.clone(), body.clone());
            thread::spawn(move || {
                let (handle, worker) = WorkerHandle::for_this_thread();
                sender.send((handle, worker.recall())).unwrap();
                body(worker)
            })
        });
        let threads: Vec<_> = threads.collect();
        let (handles, recalls) = handles.iter().take(count).unzip();
        (handles, recalls, threads)
    }

    fn submit(control: &mut Controller, nodes: Graph, output: NodeId, added: Added) {
        let plan = compile(&GraphSpec { nodes, output }, 64).unwrap();
        control.submit(plan, added).unwrap();
    }

    /// `width` separate nodes made by `make`, and one that adds them up.
    fn fan(control: &mut Controller, width: u32, mut make: impl FnMut(u32) -> Box<dyn Node>) {
        let output = NodeId(width);
        let mut nodes: Graph = (0..width).map(|i| (NodeId(i), vec![])).collect();
        nodes.push((output, (0..width).map(NodeId).collect()));
        let mut added: Added = (0..width).map(|i| (NodeId(i), make(i))).collect();
        added.push((output, Box::new(Mix::new(1.0))));
        submit(control, nodes, output, added);
    }

    fn join<T>(threads: Vec<JoinHandle<T>>) -> Vec<T> {
        let start = Instant::now();
        while threads.iter().any(|thread| !thread.is_finished()) {
            assert!(start.elapsed() < PATIENCE, "a worker never stopped");
            thread::sleep(Duration::from_millis(1));
        }
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    }

    /// Waits until `count` threads are inside a node at once, so that a single
    /// thread cannot finish the block. Then returns true.
    fn meet(inside: &AtomicUsize, count: usize) -> bool {
        inside.fetch_add(1, Ordering::AcqRel);
        let start = Instant::now();
        while inside.load(Ordering::Acquire) < count {
            if start.elapsed() > PATIENCE {
                return false;
            }
            thread::yield_now();
        }
        true
    }

    /// Plays 1 if it met the other nodes that share the counter.
    struct Meeting(Arc<AtomicUsize>, usize);
    impl Node for Meeting {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            let met = f32::from(meet(&self.0, self.1));
            out.both(|out| out.fill(met));
        }
    }

    thread_local! {
        /// How many `Tangle` nodes this thread has run.
        static TANGLES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Mixes its inputs with its own state, so that the order of the inputs and
    /// every earlier block change the sound. Each side gets its own.
    struct Tangle([f32; 2]);
    impl Tangle {
        fn new(start: f32) -> Self {
            Self([start, start + 0.5])
        }
    }
    impl Node for Tangle {
        fn process(&mut self, inputs: &[Stereo<'_>], out: StereoMut<'_>) {
            TANGLES.set(TANGLES.get() + 1);
            let [left, right] = &mut self.0;
            for (i, (l, r)) in out.left.iter_mut().zip(out.right).enumerate() {
                for input in inputs {
                    *left = *left * 0.7 + input.left[i] * 0.31;
                    *right = *right * 0.7 + input.right[i] * 0.31;
                }
                *left = *left * 0.99 + 0.001;
                *right = *right * 0.99 + 0.001;
                (*l, *r) = (*left, *right);
            }
        }
    }

    /// Renders both sides, for tests that only look at the left.
    fn render(engine: &mut Engine, out: &mut [f32]) {
        let mut right = [9.0; 128];
        engine.render(out, &mut right[..out.len()]);
    }

    /// Repeatable random numbers, using the public SplitMix64 method.
    struct Random(u64);
    impl Random {
        fn below(&mut self, limit: u32) -> u32 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % u64::from(limit)) as u32
        }
    }

    /// Plays a fixed series of random graphs and returns every sample's exact
    /// bits. Many nodes carry on from one graph to the next, and old plans are
    /// freed straight after the block that replaces them.
    fn play_random_graphs(
        graphs: usize,
        workers: Vec<WorkerHandle>,
        alone: Option<Alone>,
    ) -> Vec<u32> {
        let mut random = Random(8);
        let (mut engine, mut control) = Engine::with_workers(64, workers);
        if let Some(alone) = alone {
            engine.set_alone(alone);
        }
        let mut live = Vec::new();
        let mut sound = Vec::new();
        for _ in 0..graphs {
            let size = 1 + random.below(40);
            let mut unread: Vec<_> = (0..size).map(NodeId).collect();
            let mut nodes: Graph = Vec::new();
            for i in 0..size {
                let reads = if i == 0 { 0 } else { random.below(4) };
                let inputs: Vec<_> = (0..reads).map(|_| NodeId(random.below(i))).collect();
                unread.retain(|id| !inputs.contains(id));
                nodes.push((NodeId(i), inputs));
            }
            // The output hears every node, so none can go wrong unnoticed.
            let output = NodeId(1_000);
            nodes.push((output, unread));
            // The order of the list must not matter.
            for i in (1..nodes.len()).rev() {
                nodes.swap(i, random.below(i as u32 + 1) as usize);
            }
            let added = nodes.iter().filter(|(id, _)| !live.contains(id));
            let added = added.map(|(id, _)| {
                let node: Box<dyn Node> = match random.below(4) {
                    0 => Box::new(Sine::new(48_000.0, f64::from(100 + id.0), 0.3)),
                    _ => Box::new(Tangle::new(id.0 as f32 * 0.01)),
                };
                (*id, node)
            });
            let added = added.collect();
            live = nodes.iter().map(|(id, _)| *id).collect();
            submit(&mut control, nodes, output, added);
            for _ in 0..3 {
                // Sometimes longer than a block, which splits it.
                let mut left = vec![0.0; 1 + random.below(100) as usize];
                let mut right = left.clone();
                engine.render(&mut left, &mut right);
                control.collect_garbage();
                sound.extend(left.iter().chain(&right).map(|sample| sample.to_bits()));
            }
        }
        sound
    }

    #[test]
    fn random_graphs_sound_identical_with_any_number_of_workers() {
        let graphs = if cfg!(miri) { 6 } else { 500 };
        let alone = play_random_graphs(graphs, Vec::new(), None);
        assert!(alone.iter().any(|bits| *bits != 0));
        // Each look at the clock takes one. So help comes partway through many blocks, and
        // not at all in others.
        let some = Alone {
            clock: || PRETEND.replace(PRETEND.get() + 1),
            nanos_per_frame: 0.1,
        };
        for (count, some) in [
            (1, None),
            (3, None),
            (8, None),
            (1, Some(some)),
            (3, Some(some)),
        ] {
            let (handles, _, threads) = spawn(count, |mut worker| {
                worker.run();
                TANGLES.get()
            });
            let shared = play_random_graphs(graphs, handles, some);
            assert!(alone == shared, "{count} workers changed the sound");
            // Timing decides how much they help, so this is only for information.
            // `workers_really_share_the_work` proves that they do.
            let helped: usize = join(threads).iter().sum();
            println!("{count} workers ran {helped} nodes");
        }
    }

    /// Plays one constant on the left and another on the right.
    struct Sides(f32, f32);
    impl Node for Sides {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            out.left.fill(self.0);
            out.right.fill(self.1);
        }
    }

    #[test]
    fn left_and_right_stay_apart() {
        for count in [0, 3] {
            let (handles, _, threads) = spawn(count, |mut worker| worker.run());
            let (mut engine, mut control) = Engine::with_workers(64, handles);
            fan(&mut control, 8, |i| Box::new(Sides(i as f32, -1.0)));
            // Longer than a block, so that it is split.
            let (mut left, mut right) = ([9.0; 100], [9.0; 100]);
            engine.render(&mut left, &mut right);
            assert_eq!(left, [28.0; 100], "{count} workers");
            assert_eq!(right, [-8.0; 100], "{count} workers");
            drop(engine);
            join(threads);
        }
    }

    #[test]
    fn workers_really_share_the_work() {
        let (handles, _, threads) = spawn(3, |mut worker| worker.run());
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        let inside = Arc::new(AtomicUsize::new(0));
        fan(&mut control, 4, |_| Box::new(Meeting(inside.clone(), 4)));
        let mut out = [0.0; 64];
        render(&mut engine, &mut out);
        assert_eq!(out, [4.0; 64]);
        drop(engine);
        join(threads);
    }

    /// Takes long enough for idle workers to fall asleep.
    struct Slow;
    impl Node for Slow {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            // Miri's clock moves on a lot with each step.
            let millis = if cfg!(miri) { 50 } else { 1 };
            thread::sleep(Duration::from_millis(millis));
            out.both(|out| out.fill(0.0));
        }
    }

    /// Keeps a processor busy for a number of steps.
    struct Busy(u32);
    impl Node for Busy {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            (0..self.0).for_each(|_| hint::spin_loop());
            out.both(|out| out.fill(0.0));
        }
    }

    #[test]
    fn a_sleeping_worker_joins_when_work_appears_during_a_block() {
        // By the time the first node ends, the worker is asleep.
        one_node_feeds_two(if cfg!(miri) { 5 } else { 200 }, |_| Box::new(Slow));
    }

    #[test]
    fn a_worker_that_is_falling_asleep_does_not_miss_work() {
        // The first node ends a little later each time, so that sometimes it is
        // just as the worker gives up looking.
        let (blocks, step) = if cfg!(miri) { (60, 1) } else { (4_000, 2) };
        one_node_feeds_two(blocks, |block| Box::new(Busy(block * step)));
    }

    /// Plays blocks where one node feeds two others, which only finish if they
    /// overlap. So a worker has to join in after the first node, every time.
    fn one_node_feeds_two(blocks: u32, first: impl Fn(u32) -> Box<dyn Node>) {
        let (handles, _, threads) = spawn(1, |mut worker| worker.run());
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        for block in 0..blocks {
            let [start, brief, left, right, output] =
                [0, 1, 2, 3, 4].map(|i| NodeId(block * 5 + i));
            let nodes = vec![
                (start, vec![]),
                (brief, vec![]),
                (left, vec![start]),
                (right, vec![start]),
                (output, vec![brief, left, right]),
            ];
            let inside = Arc::new(AtomicUsize::new(0));
            let added: Added = vec![
                (start, first(block)),
                // Wakes the worker, which then runs out of work.
                (brief, Box::new(Busy(0))),
                (left, Box::new(Meeting(inside.clone(), 2))),
                (right, Box::new(Meeting(inside, 2))),
                (output, Box::new(Mix::new(1.0))),
            ];
            submit(&mut control, nodes, output, added);
            let mut out = [0.0; 64];
            render(&mut engine, &mut out);
            control.collect_garbage();
            assert_eq!(out, [2.0; 64], "block {block}");
        }
        drop(engine);
        join(threads);
    }

    #[test]
    fn dropping_the_engine_stops_every_worker() {
        let (handles, _, threads) = spawn(8, |mut worker| worker.run());
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        fan(&mut control, 8, |_| Box::new(Tangle::new(0.0)));
        render(&mut engine, &mut [0.0; 64]);
        assert!(threads.iter().all(|thread| !thread.is_finished()));
        drop(engine);
        assert_eq!(join(threads), [Returned::EngineDropped; 8]);
    }

    #[test]
    fn dropping_an_unused_handle_stops_its_worker() {
        let (handles, _, threads) = spawn(2, |mut worker| worker.run());
        drop(handles);
        assert_eq!(join(threads), [Returned::EngineDropped; 2]);
    }

    #[test]
    fn a_worker_that_never_wakes_cannot_stall_a_block() {
        // These threads hold a worker each, but never run it.
        let (finish, finished) = mpsc::channel::<()>();
        let finished = Arc::new(std::sync::Mutex::new(finished));
        let (handles, _, threads) = spawn(3, move |_worker| {
            let _ = finished.lock().unwrap().recv();
        });
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        fan(&mut control, 20, |_| Box::new(Sine::new(4.0, 1.0, 1.0)));
        let (done, rendered) = mpsc::channel();
        thread::spawn(move || {
            // Miri's clock counts steps, so long blocks would use up the time.
            let mut out = [0.0; if cfg!(miri) { 8 } else { 64 }];
            for _ in 0..10 {
                render(&mut engine, &mut out);
            }
            done.send(out[1]).unwrap();
        });
        assert_eq!(rendered.recv_timeout(PATIENCE), Ok(20.0));
        drop(finish);
        join(threads);
    }

    #[test]
    fn a_recalled_worker_can_leave_and_come_back() {
        let (left, has_left) = mpsc::channel();
        let (go, may_go) = mpsc::channel::<()>();
        let may_go = Arc::new(std::sync::Mutex::new(may_go));
        let (handles, recalls, threads) = spawn(1, move |mut worker| {
            assert_eq!(worker.run(), Returned::Recalled);
            left.send(()).unwrap();
            may_go.lock().unwrap().recv().unwrap();
            worker.run()
        });
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        fan(&mut control, 4, |_| Box::new(Tangle::new(0.0)));
        let mut out = [0.0; 64];
        render(&mut engine, &mut out);
        recalls[0].recall();
        has_left.recv_timeout(PATIENCE).unwrap();
        // The engine manages without it, and old plans can be freed.
        for _ in 0..5 {
            let nodes = vec![(NodeId(0), vec![]), (NodeId(1), vec![])];
            submit(&mut control, nodes, NodeId(0), vec![]);
            render(&mut engine, &mut out);
            control.collect_garbage();
        }
        go.send(()).unwrap();
        // This block needs both threads.
        let inside = Arc::new(AtomicUsize::new(0));
        let [a, b, output] = [10, 11, 12].map(NodeId);
        let added: Added = vec![
            (a, Box::new(Meeting(inside.clone(), 2))),
            (b, Box::new(Meeting(inside, 2))),
            (output, Box::new(Mix::new(1.0))),
        ];
        let nodes = vec![(a, vec![]), (b, vec![]), (output, vec![a, b])];
        submit(&mut control, nodes, output, added);
        render(&mut engine, &mut out);
        assert_eq!(out, [2.0; 64]);
        drop(engine);
        assert_eq!(join(threads), [Returned::EngineDropped]);
    }

    #[test]
    fn a_recalled_worker_passes_on_its_wake_up() {
        // Two sleeping workers, acted out on this thread to fix the order.
        let (first, mut leaving) = WorkerHandle::for_this_thread();
        let (second, _staying) = WorkerHandle::for_this_thread();
        let pool = Pool::new(vec![first, second]);
        let asleep = |place: usize| &pool.team.sleepers[place].asleep;
        asleep(0).store(true, Ordering::Relaxed);
        asleep(1).store(true, Ordering::Relaxed);
        // New work wakes the first one, just as it is recalled.
        leaving.recall().recall();
        pool.team.wake(1);
        assert!(asleep(1).load(Ordering::Relaxed));
        assert_eq!(leaving.run(), Returned::Recalled);
        assert!(!asleep(1).load(Ordering::Relaxed), "nobody was woken");
    }

    #[test]
    fn a_recall_before_running_is_not_lost() {
        let (handle, mut worker) = WorkerHandle::for_this_thread();
        worker.recall().recall();
        worker.recall().recall();
        assert_eq!(worker.run(), Returned::Recalled);
        drop(handle);
        assert_eq!(worker.run(), Returned::EngineDropped);
    }

    /// Runs a test that could wait for ever if a node's fault left a block unfinished,
    /// and fails if it takes too long.
    fn with_time_limit(test: impl FnOnce() + Send + 'static) {
        let (done, finished) = mpsc::channel();
        let body = thread::spawn(move || {
            test();
            done.send(()).unwrap();
        });
        // Each step inside gives up after `PATIENCE`, with a clearer message.
        let result = finished.recv_timeout(PATIENCE * 5);
        assert_ne!(result, Err(mpsc::RecvTimeoutError::Timeout), "it is stuck");
        assert!(body.join().is_ok(), "it failed, as shown above");
    }

    /// Checks that `count` workers and this thread still render together.
    fn everyone_still_helps(engine: &mut Engine, control: &mut Controller, count: usize) {
        let inside = Arc::new(AtomicUsize::new(0));
        let width = count as u32 + 1;
        // Ids that no other node in these tests has.
        let ids: Vec<_> = (0..width).map(|i| NodeId(1_000 + i)).collect();
        let output = NodeId(2_000);
        let mut nodes: Graph = ids.iter().map(|id| (*id, vec![])).collect();
        nodes.push((output, ids.clone()));
        let meeting = || Box::new(Meeting(inside.clone(), count + 1)) as Box<dyn Node>;
        let mut added: Added = ids.iter().map(|id| (*id, meeting())).collect();
        added.push((output, Box::new(Mix::new(1.0))));
        submit(control, nodes, output, added);
        let mut out = [0.0; 64];
        render(engine, &mut out);
        assert_eq!(out, [width as f32; 64], "{count} workers");
    }

    #[test]
    fn a_node_that_panics_is_silenced_and_everything_else_carries_on() {
        struct Fails(Arc<AtomicUsize>);
        impl Node for Fails {
            fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
                self.0.fetch_add(1, Ordering::Relaxed);
                out.both(|out| out.fill(100.0));
                panic!("a deliberate fault");
            }
        }
        with_time_limit(move || {
            for count in [0, 1, 3] {
                let (handles, _, threads) = spawn(count, |mut worker| worker.run());
                let (mut engine, mut control) = Engine::with_workers(64, handles);
                let runs = Arc::new(AtomicUsize::new(0));
                fan(&mut control, 2, |i| match i {
                    0 => Box::new(Sides(1.0, 2.0)),
                    _ => Box::new(Fails(runs.clone())),
                });
                assert_eq!(control.failed_node(), None);
                for _ in 0..3 {
                    // Longer than a block, so that it is split.
                    let (mut left, mut right) = ([9.0; 100], [9.0; 100]);
                    engine.render(&mut left, &mut right);
                    assert_eq!(left, [1.0; 100], "{count} workers");
                    assert_eq!(right, [2.0; 100], "{count} workers");
                    assert_eq!(control.failed_node(), Some(NodeId(1)));
                }
                assert_eq!(runs.load(Ordering::Relaxed), 1, "{count} workers");
                everyone_still_helps(&mut engine, &mut control, count);
                drop(engine);
                assert_eq!(join(threads), vec![Returned::EngineDropped; count]);
            }
        });
    }

    /// Panics on whichever kind of thread it is told to.
    struct Faulty {
        inside: Arc<AtomicUsize>,
        callback: ThreadId,
        on_callback: bool,
    }
    impl Node for Faulty {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            out.both(|out| out.fill(1.0));
            // Both threads must take one of these nodes in the first block.
            assert!(meet(&self.inside, 2));
            let first_block = self.inside.load(Ordering::Acquire) == 2;
            let on_callback = thread::current().id() == self.callback;
            if first_block && on_callback == self.on_callback {
                panic!("a deliberate fault");
            }
        }
    }

    #[test]
    fn a_panic_is_handled_alike_on_every_thread() {
        with_time_limit(move || {
            for on_callback in [false, true] {
                let (handles, _, threads) = spawn(1, |mut worker| worker.run());
                let (mut engine, mut control) = Engine::with_workers(64, handles);
                let inside = Arc::new(AtomicUsize::new(0));
                fan(&mut control, 2, |_| {
                    Box::new(Faulty {
                        inside: inside.clone(),
                        callback: thread::current().id(),
                        on_callback,
                    })
                });
                let mut out = [0.0; 64];
                for _ in 0..3 {
                    render(&mut engine, &mut out);
                    assert_eq!(out, [1.0; 64], "on the callback: {on_callback}");
                    assert!(control.failed_node().is_some());
                }
                // Both ran in the first block, and only one in the others.
                assert_eq!(inside.load(Ordering::Relaxed), 4);
                everyone_still_helps(&mut engine, &mut control, 1);
                drop(engine);
                assert_eq!(join(threads), [Returned::EngineDropped]);
            }
        });
    }

    #[test]
    fn a_failed_node_and_its_panic_are_freed_only_by_collect_garbage() {
        /// Panics with something that shows when it is freed.
        struct Fails(Arc<()>);
        impl Node for Fails {
            fn process(&mut self, _: &[Stereo<'_>], _: StereoMut<'_>) {
                std::panic::panic_any(Arc::clone(&self.0));
            }
        }
        with_time_limit(|| {
            for count in [0, 1, 3] {
                let (handles, _, threads) = spawn(count, |mut worker| worker.run());
                let (mut engine, mut control) = Engine::with_workers(64, handles);
                let alive = Arc::new(());
                fan(&mut control, 4, |_| Box::new(Fails(alive.clone())));
                let mut out = [9.0; 64];
                render(&mut engine, &mut out);
                assert_eq!(out, [0.0; 64], "{count} workers");
                // One in each node, and one in each panic.
                assert_eq!(Arc::strong_count(&alive), 1 + 4 + 4, "{count} workers");
                let nodes = vec![(NodeId(9), vec![])];
                let new: Added = vec![(NodeId(9), Box::new(Sides(1.0, 1.0)))];
                submit(&mut control, nodes, NodeId(9), new);
                assert_eq!(heap_calls(|| render(&mut engine, &mut out)), 0);
                assert_eq!(out, [1.0; 64], "{count} workers");
                assert_eq!(Arc::strong_count(&alive), 1 + 4 + 4, "{count} workers");
                assert_eq!(control.collect_garbage(), 6); // the plan and 5 nodes
                assert_eq!(Arc::strong_count(&alive), 1, "{count} workers");
                drop(engine);
                assert_eq!(join(threads), vec![Returned::EngineDropped; count]);
            }
        });
    }

    #[test]
    fn neither_side_touches_the_heap() {
        neither_touches_the_heap(None);
        // Help comes partway through each block.
        let clock = || PRETEND.replace(PRETEND.get() + 1);
        neither_touches_the_heap(Some(Alone {
            clock,
            nanos_per_frame: 0.01,
        }));
    }

    fn neither_touches_the_heap(alone: Option<Alone>) {
        let (handles, recalls, threads) = spawn(2, |mut worker| {
            let calls = heap_calls(|| assert_eq!(worker.run(), Returned::Recalled));
            (calls, worker.run())
        });
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        if let Some(alone) = alone {
            engine.set_alone(alone);
        }
        let mut out = [0.0; 128];
        // Meeting forces both workers to join in.
        let inside = Arc::new(AtomicUsize::new(0));
        fan(&mut control, 3, |_| Box::new(Meeting(inside.clone(), 3)));
        assert_eq!(heap_calls(|| render(&mut engine, &mut out)), 0);
        for _ in 0..10 {
            let nodes = (0..4).map(|i| (NodeId(i), vec![])).collect();
            submit(&mut control, nodes, NodeId(0), vec![]);
            assert_eq!(heap_calls(|| render(&mut engine, &mut out)), 0);
            control.collect_garbage();
        }
        recalls.iter().for_each(Recall::recall);
        // The workers must be back before the engine goes, or they would see that
        // first.
        while recalls
            .iter()
            .any(|r| r.seat.recalled.load(Ordering::Relaxed))
        {
            thread::yield_now();
        }
        drop(engine);
        assert_eq!(join(threads), [(0, Returned::EngineDropped); 2]);
    }

    /// Runs a player once this many threads are each inside one of these nodes.
    struct Together(Arc<AtomicUsize>, usize, Player);
    impl Node for Together {
        fn process(&mut self, inputs: &[Stereo<'_>], out: StereoMut<'_>) {
            assert!(meet(&self.0, self.1));
            self.2.process(inputs, out);
        }
    }

    #[test]
    fn playing_a_device_never_touches_the_heap() {
        for count in [0, 3] {
            let (handles, recalls, threads) = spawn(count, |mut worker| {
                let calls = heap_calls(|| assert_eq!(worker.run(), Returned::Recalled));
                (calls, worker.run())
            });
            let (mut engine, mut control) = Engine::with_workers(64, handles);
            // Enough threads for all of them in the first block.
            let inside = Arc::new(AtomicUsize::new(0));
            let mut controls = Vec::new();
            let players = (0..4).map(|_| {
                let synth = Box::new(Synth::new(48_000.0).0);
                let (player, control) = Player::new(48_000.0, 64, synth);
                controls.push(control);
                Together(inside.clone(), count + 1, player)
            });
            let mut players: Vec<_> = players.collect();
            fan(&mut control, 4, |_| Box::new(players.pop().unwrap()));
            let mut out = [0.0; 128];
            let mut peak = 0.0_f32;
            let (blocks, step) = if cfg!(miri) { (10, 5) } else { (200, 1) };
            for block in 0..blocks {
                for controls in &mut controls {
                    match block * step % 50 {
                        0 => {
                            // More events than fit in one list, and a short loop.
                            let notes = (0..300).map(|i| PatternNote {
                                pitch: (i % 128) as u8,
                                velocity: 100,
                                start: i / 4 * 16,
                                length: 16,
                            });
                            let notes: Vec<_> = notes.collect();
                            let pattern =
                                Pattern::new(&notes, 4_800, Some(0..4_800), 0.05, 48_000).unwrap();
                            controls.set_pattern(pattern).unwrap();
                        }
                        5 => controls.play_from(0, Sounding::default()).unwrap(),
                        20 => controls.preview(60, 100).unwrap(),
                        40 => controls.stop().unwrap(),
                        _ => controls.collect_garbage(),
                    }
                }
                let mut right = [0.0; 128];
                assert_eq!(heap_calls(|| engine.render(&mut out, &mut right)), 0);
                peak = out.iter().fold(peak, |peak, s| peak.max(s.abs()));
            }
            assert!(peak > 0.1);
            recalls.iter().for_each(Recall::recall);
            while recalls
                .iter()
                .any(|r| r.seat.recalled.load(Ordering::Relaxed))
            {
                thread::yield_now();
            }
            drop(engine);
            assert_eq!(join(threads), vec![(0, Returned::EngineDropped); count]);
        }
    }

    #[test]
    fn plans_are_freed_while_workers_wake_late() {
        // Every block replaces every node and the plan, and frees the old ones
        // at once. Workers are busy leaving the last block at the time. Miri
        // reports any use of freed memory.
        let blocks = if cfg!(miri) { 40 } else { 20_000 };
        let (handles, _, threads) = spawn(4, |mut worker| worker.run());
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        let mut out = [0.0; 16];
        for block in 0..blocks {
            let ids = [0, 1, 2, 3].map(|i| NodeId(block * 4 + i));
            let [a, b, c, output] = ids;
            let nodes = vec![(a, vec![]), (b, vec![]), (c, vec![a]), (output, vec![b, c])];
            let added = ids.map(|id| (id, Box::new(Tangle::new(1.0)) as Box<dyn Node>));
            submit(&mut control, nodes, output, added.into());
            render(&mut engine, &mut out);
            // The old plan and its 4 nodes.
            assert_eq!(control.collect_garbage(), if block == 0 { 0 } else { 5 });
        }
        drop((engine, control));
        join(threads);
    }

    #[test]
    fn helpers_that_never_sleep_see_each_block_properly() {
        // Sleeping and waking also pass memory between threads, which could hide a
        // mistake. These helpers do neither, so only the queue protects them.
        let blocks = if cfg!(miri) { 12 } else { 5_000 };
        let mut pool = Pool::new(Vec::new());
        let team = Arc::clone(&pool.team);
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    // Relaxed, so that this does not pass on memory either.
                    while !stop.load(Ordering::Relaxed) {
                        match team.claim() {
                            Some(claim) => team.work(claim),
                            None => hint::spin_loop(),
                        }
                    }
                });
            }
            for _ in 0..blocks {
                // Two nodes meet at a third, which feeds three more, so that sound
                // passes between threads in every way there is.
                let [a, b, c, d, e, f, output] = [0, 1, 2, 3, 4, 5, 6].map(NodeId);
                let spec = GraphSpec {
                    nodes: vec![
                        (a, vec![]),
                        (b, vec![]),
                        (c, vec![a, b]),
                        (d, vec![c]),
                        (e, vec![c]),
                        (f, vec![c]),
                        (output, vec![d, e, f]),
                    ],
                    output,
                };
                let play = |pool: Option<&mut Pool>| {
                    let mut plan = compile(&spec, 4).unwrap();
                    let mut nodes: Vec<_> = (0..7)
                        .map(|i| Some(InstalledNode::new(Box::new(Tangle::new(i as f32)))))
                        .collect();
                    let (mut left, mut right) = ([0.0; 4], [0.0; 4]);
                    let out = StereoMut {
                        left: &mut left,
                        right: &mut right,
                    };
                    match pool {
                        Some(pool) => pool.render(&mut plan, &mut nodes, out),
                        None => plan.render(&mut nodes, out),
                    }
                    [left, right]
                };
                // The plan and nodes are freed as soon as each block ends.
                assert_eq!(play(Some(&mut pool)), play(None));
            }
            stop.store(true, Ordering::Relaxed);
        });
    }

    thread_local! {
        /// What [`pretend_clock`] says on this thread, which only nodes move on.
        static PRETEND: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    fn pretend_clock() -> u64 {
        PRETEND.get()
    }

    const ALONE: Alone = Alone {
        clock: pretend_clock,
        nanos_per_frame: 10.0,
    };

    /// Seems to take this long, and notes which threads ran it.
    struct Takes(Arc<AtomicU64>, mpsc::Sender<ThreadId>);
    impl Node for Takes {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            PRETEND.set(PRETEND.get() + self.0.load(Ordering::Relaxed));
            out.both(|out| out.fill(1.0));
            self.1.send(thread::current().id()).unwrap();
        }
    }

    #[test]
    fn a_small_song_wakes_nobody_and_a_large_one_does() {
        with_time_limit(|| {
            let (handles, _, threads) = spawn(1, |mut worker| worker.run());
            let (mut engine, mut control) = Engine::with_workers(64, handles);
            engine.set_alone(ALONE);
            let (time, (ran, runs)) = (Arc::new(AtomicU64::new(100)), mpsc::channel());
            fan(&mut control, 4, |_| {
                Box::new(Takes(time.clone(), ran.clone()))
            });
            let mut out = [0.0; 64];
            let pool = |engine: &Engine| {
                let pool = engine.pool().unwrap();
                (pool.helped, pool.team.calls.load(Ordering::Relaxed))
            };
            // The worker looks for work once when it starts, and must not find any.
            while !engine.pool().unwrap().team.sleepers[0]
                .asleep
                .load(Ordering::Relaxed)
            {
                thread::yield_now();
            }
            // A block may take 640, and this takes 400.
            for _ in 0..if cfg!(miri) { 3 } else { 50 } {
                render(&mut engine, &mut out);
                assert_eq!(pool(&engine), (false, false));
            }
            let here = thread::current().id();
            assert!(runs.try_iter().all(|thread| thread == here));
            // Now each takes 400, so it calls for help after two of them. It is the last
            // block that starts alone.
            time.store(400, Ordering::Relaxed);
            render(&mut engine, &mut out);
            assert_eq!(pool(&engine), (true, true));
            // The worker has its own pretend clock, so what it takes over is not counted.
            // Blocks that are quick, but not for long enough, keep their help.
            time.store(0, Ordering::Relaxed);
            for _ in 1..CALM_BLOCKS {
                render(&mut engine, &mut out);
                assert_eq!(pool(&engine), (true, true));
            }
            time.store(700, Ordering::Relaxed);
            // The last node always runs after the others. Run until this thread had one.
            while engine.pool().unwrap().calm > 0 {
                render(&mut engine, &mut out);
            }
            time.store(0, Ordering::Relaxed);
            for _ in 0..CALM_BLOCKS {
                assert_eq!(pool(&engine), (true, true));
                render(&mut engine, &mut out);
            }
            assert!(!pool(&engine).0);
            render(&mut engine, &mut out);
            assert_eq!(pool(&engine), (false, false));
            assert_eq!(out, [4.0; 64]);
            drop(engine);
            join(threads);
        });
    }

    #[test]
    fn a_large_song_that_has_stopped_lets_the_workers_sleep() {
        /// Takes this long on whichever thread runs it, and plays this.
        struct Plays(Arc<AtomicU64>, Arc<AtomicBool>);
        impl Node for Plays {
            fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
                PRETEND.set(PRETEND.get() + self.0.load(Ordering::Relaxed));
                let level = if self.1.load(Ordering::Relaxed) {
                    0.5
                } else {
                    1e-7
                };
                out.both(|out| out.fill(level));
            }
        }
        // There is no worker to take a node, so each block takes exactly as long as its one.
        let (handle, _worker) = WorkerHandle::for_this_thread();
        let (mut engine, mut control) = Engine::with_workers(64, vec![handle]);
        engine.set_alone(ALONE);
        // Ten nodes that each take this long. The thread looks at the clock before each one.
        let (time, playing) = (
            Arc::new(AtomicU64::new(100)),
            Arc::new(AtomicBool::new(true)),
        );
        fan(&mut control, 10, |_| {
            Box::new(Plays(time.clone(), playing.clone()))
        });
        let mut out = [0.0; 64];
        // Whether the last block called for help, and whether the next has it from the start.
        let mut block = |each| {
            time.store(each, Ordering::Relaxed);
            render(&mut engine, &mut out);
            let pool = engine.pool().unwrap();
            (pool.team.calls.load(Ordering::Relaxed), pool.helped)
        };
        // A block may take 640, and this takes 1,000.
        for _ in 0..2 * CALM_BLOCKS {
            assert_eq!(block(100), (true, true));
        }
        // The first silent block still follows one that was heard, so it does not count.
        playing.store(false, Ordering::Relaxed);
        for _ in 0..CALM_BLOCKS {
            assert_eq!(block(190), (true, true));
        }
        assert_eq!(block(190), (true, false));
        // The first block alone may take 1,280 before it calls. It was done by 2,560, so the
        // ones after it start alone too. They may take 1,920, and then the workers stay asleep
        // for as long as the silence lasts.
        assert_eq!(block(190), (true, false));
        for _ in 0..3 * CALM_BLOCKS {
            assert_eq!(block(190), (false, false));
        }
        // One that takes longer gets help, and the next still starts alone.
        assert_eq!(block(220), (true, false));
        assert_eq!(block(190), (false, false));
        // Over 2,560 is slow enough to have help from then on, apart from a try now and then.
        for _ in 0..3 {
            assert_eq!(block(270), (true, true));
            for _ in 1..CALM_BLOCKS {
                assert_eq!(block(270), (true, true));
            }
            assert_eq!(block(270), (true, false));
        }
        assert_eq!(block(190), (true, false));
        assert_eq!(block(190), (false, false));
        // Heard again, it has help from the third block at the latest.
        playing.store(true, Ordering::Relaxed);
        block(190);
        assert_eq!(block(190), (true, true));
    }

    #[test]
    fn a_silent_block_calls_before_a_long_track_could_make_it_late() {
        /// Takes 27% of the time there is, if the time given is 20%. Notes whether anyone had
        /// called for help when it started.
        struct Long(Arc<Team>, mpsc::Sender<bool>);
        impl Node for Long {
            fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
                PRETEND.set(PRETEND.get() + 864);
                self.1.send(self.0.calls.load(Ordering::Relaxed)).unwrap();
                out.both(|out| out.fill(1.0));
            }
        }
        let (handle, _worker) = WorkerHandle::for_this_thread();
        let (mut engine, mut control) = Engine::with_workers(64, vec![handle]);
        engine.set_alone(ALONE);
        let mut out = [0.0; 64];
        let team = Arc::clone(&engine.pool().unwrap().team);
        let silence: Added = vec![(NodeId(9), Box::new(Mix::new(1.0)))];
        submit(&mut control, vec![(NodeId(9), vec![])], NodeId(9), silence);
        for _ in 0..3 {
            render(&mut engine, &mut out);
        }
        // Someone presses Play. Alone, the third would end at 81%, with the fourth still to do.
        let (noted, notes) = mpsc::channel();
        fan(&mut control, 4, |_| {
            Box::new(Long(Arc::clone(&team), noted.clone()))
        });
        render(&mut engine, &mut out);
        assert_eq!(
            notes.try_iter().collect::<Vec<_>>(),
            [false, false, true, true]
        );
    }

    #[test]
    fn a_worker_joins_a_block_that_takes_too_long() {
        /// The first one only takes long. The others must run on two threads at once.
        struct Late(bool, Arc<AtomicUsize>);
        impl Node for Late {
            fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
                PRETEND.set(PRETEND.get() + 10_000);
                let met = self.0 || meet(&self.1, 2);
                out.both(|out| out.fill(f32::from(met)));
            }
        }
        let (handles, _, threads) = spawn(1, |mut worker| worker.run());
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        engine.set_alone(ALONE);
        let mut out = [0.0; 64];
        for _ in 0..if cfg!(miri) { 3 } else { 200 } {
            // Every time is the first time for the engine.
            engine.set_alone(ALONE);
            let inside = Arc::new(AtomicUsize::new(0));
            fan(&mut control, 3, |i| Box::new(Late(i == 0, inside.clone())));
            // Each graph replaces the nodes of the last, which have the same numbers.
            render(&mut engine, &mut out);
            assert_eq!(out, [3.0; 64]);
            let nothing = vec![(NodeId(9), vec![])];
            let silent: Added = vec![(NodeId(9), Box::new(Tangle::new(0.0)))];
            submit(&mut control, nothing, NodeId(9), silent);
            render(&mut engine, &mut out);
            control.collect_garbage();
        }
        drop(engine);
        join(threads);
    }

    #[test]
    fn a_waiting_worker_helps_nobody_and_hears_every_request() {
        let (handles, recalls, threads) = spawn(1, |mut worker| {
            let first = worker.wait();
            (first, worker.wait(), TANGLES.get())
        });
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        fan(&mut control, 8, |i| Box::new(Tangle::new(i as f32)));
        for _ in 0..20 {
            render(&mut engine, &mut [0.0; 64]);
        }
        recalls[0].recall();
        while recalls[0].seat.recalled.load(Ordering::Relaxed) {
            thread::yield_now();
        }
        render(&mut engine, &mut [0.0; 64]);
        drop(engine);
        let expected = (Returned::Recalled, Returned::EngineDropped, 0);
        assert_eq!(join(threads), [expected]);
    }

    #[test]
    fn a_recall_passes_on_what_was_prepared() {
        // Stands in for a new workgroup.
        struct Parcel(UnsafeCell<u32>);
        // SAFETY: the main thread writes before the recall, and the worker reads
        // after it. Miri reports a data race if that order is not enforced.
        unsafe impl Sync for Parcel {}

        let parcel = Arc::new(Parcel(UnsafeCell::new(0)));
        let received = parcel.clone();
        let (handles, recalls, threads) = spawn(1, move |mut worker| {
            let parcel = &received;
            // Stay awake, because waking up would also pass on the parcel.
            while !worker.seat.recalled.load(Ordering::Relaxed) {
                hint::spin_loop();
            }
            assert_eq!(worker.run(), Returned::Recalled);
            // SAFETY: as above.
            unsafe { *parcel.0.get() }
        });
        // SAFETY: as above.
        unsafe { *parcel.0.get() = 7 };
        recalls[0].recall();
        assert_eq!(join(threads), [7]);
        drop(handles);
    }

    #[test]
    fn a_synth_can_move_between_threads() {
        let (handles, _, threads) = spawn(2, |mut worker| worker.run());
        let (mut engine, mut control) = Engine::with_workers(64, handles);
        let (synth, mut keys) = Synth::new(48_000.0);
        let (mut twin, mut twin_keys) = Synth::new(48_000.0);
        let nodes = vec![(NodeId(0), vec![]), (NodeId(1), vec![])];
        let added: Added = vec![
            (NodeId(0), Box::new(synth)),
            (NodeId(1), Box::new(Tangle::new(0.0))),
        ];
        submit(&mut control, nodes, NodeId(0), added);
        let (mut out, mut expected) = ([0.0; 64], [0.0; 64]);
        for note in 60..80 {
            keys.note_on(note, 100).unwrap();
            twin_keys.note_on(note, 100).unwrap();
            render(&mut engine, &mut out);
            let mut right = [0.0; 64];
            twin.process(
                &[],
                StereoMut {
                    left: &mut expected,
                    right: &mut right,
                },
            );
            assert_eq!(out, expected);
        }
        drop(engine);
        join(threads);
    }
}
