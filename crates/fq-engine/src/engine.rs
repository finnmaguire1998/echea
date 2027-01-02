//! Plays render plans, and swaps them without interrupting the sound.
//!
//! An [`Engine`] lives on the audio thread and a [`Controller`] lives elsewhere.
//! Two queues join them: plans go one way, and old plans come back to be freed.
//!
//! ```text
//!              plan + new nodes
//! Controller ────────────────────► Engine
//!            ◄────────────────────
//!           old plan + removed nodes
//! ```
//!
//! The controller works out in advance where every node goes, so swapping only
//! moves pointers. It can do so because it knows which nodes the engine will have
//! by then: plans arrive in the order they were submitted, and none is skipped.
//!
//! # Silence
//!
//! [`Controller::silence`] ends every sound. The engine fades its output, and then each node
//! forgets what it holds, all between the same two blocks. This goes past the queues and takes
//! no part in them, so it works however busy they are.
//!
//! # Faults
//!
//! A node that panics is silent from then on, and the others carry on.
//! [`Controller::failed_node`] says which one it was. The last step before the sound
//! leaves the engine replaces any number that is not finite with silence, because it
//! could be a loud noise on a real device. [`Controller::bad_samples`] counts those.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::mem;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::plan::{InstalledNode, Node, NodeId, RenderPlan, StereoMut};
use crate::spsc::{Consumer, Producer, channel};
use crate::workers::{Alone, Pool, WorkerHandle};

/// How many plans can wait in each queue.
const QUEUE_CAPACITY: usize = 8;

/// A plan with the nodes it runs.
struct Performance {
    plan: RenderPlan,
    /// One for each of the plan's slots. Nodes that the previous plan also uses
    /// are missing until the swap, and nodes that the next plan also uses are
    /// missing after it.
    nodes: Vec<Option<InstalledNode>>,
    /// Nodes to take from the previous plan.
    carried: Vec<Carried>,
}

struct Carried {
    old_slot: usize,
    new_slot: usize,
}

impl Performance {
    /// Moves the nodes that both plans use out of `previous`.
    fn take_carried(&mut self, previous: &mut Performance) {
        for &Carried { old_slot, new_slot } in &self.carried {
            let old = previous.nodes.get_mut(old_slot);
            // Both slots always exist, because `submit` took them from the plans.
            if let (Some(old), Some(new)) = (old, self.nodes.get_mut(new_slot)) {
                // `new` is empty, so this leaves nothing behind.
                mem::swap(old, new);
            }
        }
    }
}

/// What the two sides tell each other about silence. Each request has its number in the first
/// 32 bits, so none is like the one before, and the length of the fade in the last 32.
#[derive(Default)]
struct Silence {
    /// The latest request.
    wanted: AtomicU64,
    /// The latest request that has been carried out.
    reached: AtomicU64,
}

/// The fade before everything is silent.
struct Fade {
    /// The latest request that it is for.
    request: u64,
    /// These count samples. The length is never 0.
    done: u32,
    length: u32,
}

impl Fade {
    fn new(request: u64) -> Self {
        Self {
            request,
            done: 0,
            // The cut leaves the last 32 bits, which are the length.
            length: (request as u32).max(1),
        }
    }

    fn is_over(&self) -> bool {
        self.done >= self.length
    }

    /// Makes the next samples quieter. They are exactly silent from the end of the fade on.
    fn apply(&mut self, block: StereoMut<'_>) {
        for (left, right) in block.left.iter_mut().zip(block.right) {
            self.done = self.done.saturating_add(1).min(self.length);
            if self.is_over() {
                (*left, *right) = (0.0, 0.0);
            } else {
                let level = (self.length - self.done) as f32 / self.length as f32;
                *left *= level;
                *right *= level;
            }
        }
    }
}

/// Plays the latest plan.
///
/// **Never drop this on the audio thread**, because that frees memory. Stop the
/// audio first, then drop it elsewhere.
pub struct Engine {
    max_frames: usize,
    current: Option<Box<Performance>>,
    /// An old plan that has not been sent back yet, because the queue was full.
    retired: Option<Box<Performance>>,
    incoming: Consumer<Box<Performance>>,
    outgoing: Producer<Box<Performance>>,
    /// Missing if this thread does all the work.
    pool: Option<Pool>,
    /// See [`Controller::bad_samples`].
    bad_samples: Arc<AtomicU64>,
    silence: Arc<Silence>,
    /// Missing unless the sound is about to end.
    fade: Option<Fade>,
}

/// Sends plans to an [`Engine`]. It must not be used on the audio thread.
pub struct Controller {
    max_frames: usize,
    /// The nodes in the last submitted plan.
    live: HashMap<NodeId, Live>,
    outgoing: Producer<Box<Performance>>,
    garbage: Consumer<Box<Performance>>,
    bad_samples: Arc<AtomicU64>,
    silence: Arc<Silence>,
}

/// What the controller knows about a node in the last submitted plan.
struct Live {
    slot: usize,
    /// Becomes true if the node panics.
    failed: Arc<AtomicBool>,
}

impl Engine {
    /// Creates an engine that renders in blocks of up to `max_frames` samples. It
    /// is silent until it receives a plan.
    ///
    /// # Panics
    ///
    /// Panics if `max_frames` is 0.
    // There is no useful engine without a controller.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(max_frames: usize) -> (Engine, Controller) {
        Self::with_workers(max_frames, Vec::new())
    }

    /// Creates an engine that shares its work with other threads. The sound is
    /// exactly the same. See [`workers`](crate::workers) for how to set them up.
    ///
    /// Dropping the engine stops the workers. With no workers, this is the same
    /// as [`new`](Self::new).
    ///
    /// # Panics
    ///
    /// Panics if `max_frames` is 0.
    pub fn with_workers(max_frames: usize, workers: Vec<WorkerHandle>) -> (Engine, Controller) {
        assert!(max_frames > 0, "an engine needs blocks of at least 1 frame");
        let (plans_in, plans_out) = channel(QUEUE_CAPACITY);
        let (garbage_in, garbage_out) = channel(QUEUE_CAPACITY);
        let bad_samples = Arc::new(AtomicU64::new(0));
        let silence = Arc::<Silence>::default();
        let engine = Engine {
            max_frames,
            current: None,
            retired: None,
            incoming: plans_out,
            outgoing: garbage_in,
            pool: (!workers.is_empty()).then(|| Pool::new(workers)),
            bad_samples: Arc::clone(&bad_samples),
            silence: Arc::clone(&silence),
            fade: None,
        };
        let controller = Controller {
            max_frames,
            live: HashMap::new(),
            outgoing: plans_in,
            garbage: garbage_out,
            bad_samples,
            silence,
        };
        (engine, controller)
    }

    /// From now on, the workers sleep while blocks are quick enough without them, which
    /// saves energy. The sound is the same. See
    /// [Small songs](crate::workers#small-songs). Without workers this does nothing.
    pub fn set_alone(&mut self, alone: Alone) {
        if let Some(pool) = &mut self.pool {
            pool.set_alone(alone);
        }
    }

    #[cfg(test)]
    pub(crate) fn pool(&self) -> Option<&Pool> {
        self.pool.as_ref()
    }

    /// Fills `left` and `right` with the next samples. Call this only on the audio
    /// thread.
    ///
    /// New plans take effect at the start of a call. More than `max_frames` samples
    /// are rendered as several blocks. Both sides must have the same length. If one
    /// is longer, the rest of it is silent. Every sample is a finite number.
    #[cfg_attr(feature = "rtsan", rtsan_standalone::nonblocking)]
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.swap_plans();
        let frames = left.len().min(right.len());
        // `frames` is at most either length, so these cannot panic.
        let (left, left_rest) = left.split_at_mut(frames);
        let (right, right_rest) = right.split_at_mut(frames);
        left_rest.fill(0.0);
        right_rest.fill(0.0);
        let Some(current) = &mut self.current else {
            left.fill(0.0);
            right.fill(0.0);
            // There is nothing to end. Relaxed: this value stands alone.
            let wanted = self.silence.wanted.load(Ordering::Relaxed);
            self.silence.reached.store(wanted, Ordering::Relaxed);
            return;
        };
        // `new` rules out a length of 0, which would panic.
        let left = left.chunks_mut(self.max_frames);
        let right = right.chunks_mut(self.max_frames);
        let mut bad = 0;
        for (left, right) in left.zip(right) {
            follow_silence(&self.silence, &mut self.fade, &mut current.nodes);
            let mut block = StereoMut { left, right };
            let output = block.reborrow();
            match &mut self.pool {
                Some(pool) => pool.render(&mut current.plan, &mut current.nodes, output),
                None => current.plan.render(&mut current.nodes, output),
            }
            // Nothing may change the sound after this.
            bad += silence_bad_samples(block.left) + silence_bad_samples(block.right);
            // Except this, which makes it quieter.
            if let Some(fade) = &mut self.fade {
                fade.apply(block);
            }
        }
        if bad > 0 {
            // Relaxed: this number stands alone.
            self.bad_samples.fetch_add(bad, Ordering::Relaxed);
        }
    }

    /// Moves to the newest plan that has arrived.
    ///
    /// Plans are never skipped, because each may bring nodes that later ones use.
    fn swap_plans(&mut self) {
        let mut has_room = self.send_back_retired();
        // The limit stops a busy controller from holding up the sound.
        for _ in 0..QUEUE_CAPACITY {
            // Without room for the old plan, keep playing it. The new one waits.
            if !has_room {
                return;
            }
            let Some(mut next) = self.incoming.pop() else {
                return;
            };
            if let Some(current) = &mut self.current {
                next.take_carried(current);
            }
            // `retired` is empty here, so this frees nothing.
            self.retired = self.current.replace(next);
            has_room = self.send_back_retired();
        }
    }

    /// Tries to send back the old plan. Returns whether `retired` is now empty.
    fn send_back_retired(&mut self) -> bool {
        if let Some(old) = self.retired.take()
            && let Err(old) = self.outgoing.push(old)
        {
            self.retired = Some(old);
        }
        self.retired.is_none()
    }
}

/// Empties the nodes if a fade is over, and starts one if it was asked for. Call this before
/// each block.
fn follow_silence(silence: &Silence, fade: &mut Option<Fade>, nodes: &mut [Option<InstalledNode>]) {
    if let Some(over) = fade.take_if(|fade| fade.is_over()) {
        // In the order in which they run, so each finds the ones before it empty.
        for node in nodes.iter_mut().flatten() {
            node.silence();
        }
        // Relaxed: this value stands alone.
        silence.reached.store(over.request, Ordering::Relaxed);
    }
    // Acquire pairs with the release in `Controller::silence`. So the nodes now read all that
    // they were sent before this request, and the end of the fade covers it.
    let wanted = silence.wanted.load(Ordering::Acquire);
    match fade {
        Some(fade) => fade.request = wanted,
        // Relaxed: only this thread changes it.
        None if silence.reached.load(Ordering::Relaxed) != wanted => {
            *fade = Some(Fade::new(wanted));
        }
        None => {}
    }
}

/// Replaces every sample that is not finite with 0, and returns how many there were.
/// The others keep their exact bits.
fn silence_bad_samples(samples: &mut [f32]) -> u64 {
    // Counting in 32 bits lets the compiler handle several samples at a time.
    let mut bad = 0_u32;
    for sample in samples {
        let finite = sample.is_finite();
        bad = bad.wrapping_add(u32::from(!finite));
        *sample = if finite { *sample } else { 0.0 };
    }
    u64::from(bad)
}

impl Controller {
    /// Sends a plan to the engine, which plays it from its next block.
    ///
    /// `added` holds nodes that are new in this plan. Others keep their state from
    /// the last submitted plan. Nodes that this plan leaves out are retired, so a
    /// later plan can only use them again if they are added again.
    ///
    /// If this fails, nothing has changed, and the error contains the plan and
    /// nodes. See [`SubmitErrorReason`] for the causes.
    pub fn submit(
        &mut self,
        plan: RenderPlan,
        added: Vec<(NodeId, Box<dyn Node>)>,
    ) -> Result<(), SubmitError> {
        let slots: HashMap<_, _> = plan.ids().enumerate().map(|(s, id)| (id, s)).collect();
        if let Err(reason) = self.check(&plan, &slots, &added) {
            return Err(SubmitError {
                reason,
                plan,
                added,
            });
        }

        let carried = slots.iter().filter_map(|(id, &new_slot)| {
            let old_slot = self.live.get(id)?.slot;
            Some(Carried { old_slot, new_slot })
        });
        let carried = carried.collect();
        let mut nodes: Vec<_> = slots.iter().map(|_| None).collect();
        let mut added_flags = Vec::with_capacity(added.len());
        for (id, node) in added {
            let node = InstalledNode::new(node);
            added_flags.push((id, node.failed()));
            nodes[slots[&id]] = Some(node);
        }
        let next = Box::new(Performance {
            plan,
            nodes,
            carried,
        });

        if let Err(returned) = self.outgoing.push(next) {
            let Performance {
                plan, mut nodes, ..
            } = *returned;
            let added = added_flags.into_iter();
            let added =
                added.filter_map(|(id, _)| Some((id, nodes[slots[&id]].take()?.into_node())));
            return Err(SubmitError {
                reason: SubmitErrorReason::QueueFull,
                plan,
                added: added.collect(),
            });
        }
        // Nodes that this plan leaves out are forgotten here.
        let mut flags: HashMap<_, _> = self.live.drain().map(|(id, l)| (id, l.failed)).collect();
        flags.extend(added_flags);
        let live = slots.into_iter().filter_map(|(id, slot)| {
            // `check` made sure that every node is either new or in the last plan.
            let failed = flags.remove(&id)?;
            Some((id, Live { slot, failed }))
        });
        self.live = live.collect();
        Ok(())
    }

    /// Looks for mistakes that would leave the engine unable to play the plan.
    fn check(
        &self,
        plan: &RenderPlan,
        slots: &HashMap<NodeId, usize>,
        added: &[(NodeId, Box<dyn Node>)],
    ) -> Result<(), SubmitErrorReason> {
        if plan.max_frames() < self.max_frames {
            return Err(SubmitErrorReason::TooFewFrames {
                plan: plan.max_frames(),
                engine: self.max_frames,
            });
        }
        let mut new = HashSet::with_capacity(added.len());
        for (id, _) in added {
            if !slots.contains_key(id) {
                return Err(SubmitErrorReason::NotInPlan(*id));
            }
            if self.live.contains_key(id) || !new.insert(*id) {
                return Err(SubmitErrorReason::AlreadyPresent(*id));
            }
        }
        let missing = plan
            .ids()
            .find(|id| !self.live.contains_key(id) && !new.contains(id));
        missing.map_or(Ok(()), |id| Err(SubmitErrorReason::MissingNode(id)))
    }

    /// Fades all sound out over this many samples, from the next block on. Then every node
    /// forgets what it holds, so no more of it comes. That covers everything the nodes were sent
    /// before this. What they are sent before [`is_silencing`](Self::is_silencing) is false
    /// again may be lost too. This is never busy, and uses no queue.
    pub fn silence(&mut self, fade: u32) {
        // Relaxed: only this changes it.
        let last = self.silence.wanted.load(Ordering::Relaxed);
        let request = (last >> 32).wrapping_add(1) << 32 | u64::from(fade);
        // Release pairs with the acquire in `follow_silence`.
        self.silence.wanted.store(request, Ordering::Release);
    }

    /// Whether the engine has yet to end the sounds from before the last
    /// [`silence`](Self::silence). It stays true while the engine is not running.
    pub fn is_silencing(&self) -> bool {
        // Relaxed: these values stand alone, and each request has its own number.
        let wanted = self.silence.wanted.load(Ordering::Relaxed);
        self.silence.reached.load(Ordering::Relaxed) != wanted
    }

    /// A node that panicked and has been silent since, if there is one. Adding a
    /// new node under the same id clears it.
    ///
    /// This covers the last submitted plan, so leaving the node out clears it too. If
    /// several have failed, this is the one with the lowest id.
    pub fn failed_node(&self) -> Option<NodeId> {
        // Relaxed: each flag stands alone.
        let live = self.live.iter();
        let failed = live.filter(|(_, live)| live.failed.load(Ordering::Relaxed));
        failed.map(|(id, _)| *id).min_by_key(|id| id.0)
    }

    /// Whether this node has panicked, and has been silent since. False for a node that is
    /// not in the last submitted plan.
    pub fn has_failed(&self, id: NodeId) -> bool {
        // Relaxed: each flag stands alone.
        let live = self.live.get(&id);
        live.is_some_and(|live| live.failed.load(Ordering::Relaxed))
    }

    /// How many samples were not finite, and were replaced by silence. The left and
    /// right count separately.
    ///
    /// This is the last check of the finished sound. A track's own are stopped and counted
    /// before that, by its [channel](crate::channel::ChannelControls::bad_samples).
    pub fn bad_samples(&self) -> u64 {
        // Relaxed: this number stands alone.
        self.bad_samples.load(Ordering::Relaxed)
    }

    /// Frees retired plans and nodes. Returns how many were freed, counting each
    /// plan and each node as one.
    ///
    /// Call this regularly. Otherwise the queues fill up, the engine keeps playing
    /// an old plan, and [`submit`](Self::submit) reports a full queue.
    pub fn collect_garbage(&mut self) -> usize {
        let mut freed = 0;
        while let Some(old) = self.garbage.pop() {
            freed += 1 + old.nodes.iter().flatten().count();
        }
        freed
    }
}

/// A plan that could not be submitted, returned with its nodes so that nothing is
/// lost.
pub struct SubmitError {
    pub reason: SubmitErrorReason,
    pub plan: RenderPlan,
    /// In the order they were given.
    pub added: Vec<(NodeId, Box<dyn Node>)>,
}

/// Why a plan could not be submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitErrorReason {
    /// Too many plans are waiting. Call [`Controller::collect_garbage`] and try
    /// again after the engine has rendered another block.
    QueueFull,
    /// The plan needs this node, but it was not added and is not in the last
    /// submitted plan.
    MissingNode(NodeId),
    /// This node was added, but the plan does not use it.
    NotInPlan(NodeId),
    /// This node was added twice, or is already in the last submitted plan.
    /// Replacing it would lose its state, so give a new node a new id.
    AlreadyPresent(NodeId),
    /// The plan was compiled for shorter blocks than the engine renders.
    TooFewFrames { plan: usize, engine: usize },
}

impl fmt::Display for SubmitErrorReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::QueueFull => write!(f, "too many plans are waiting"),
            Self::MissingNode(id) => write!(f, "the plan needs {id:?}, which was not added"),
            Self::NotInPlan(id) => write!(f, "{id:?} was added, but the plan does not use it"),
            Self::AlreadyPresent(id) => write!(
                f,
                "{id:?} was added, but it is already in this plan or the last one"
            ),
            Self::TooFewFrames { plan, engine } => write!(
                f,
                "the plan allows {plan} frames, but the engine renders up to {engine}"
            ),
        }
    }
}

// Plans and nodes cannot be printed, so this shows the ids of the added nodes.
impl fmt::Debug for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let added: Vec<_> = self.added.iter().map(|(id, _)| id).collect();
        f.debug_struct("SubmitError")
            .field("reason", &self.reason)
            .field("added", &added)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for SubmitError {}

#[cfg(test)]
pub(crate) mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;
    use crate::nodes::{Mix, Sine, Synth};
    use crate::plan::{GraphSpec, Stereo, compile};

    /// Counts how often the current thread allocates or frees memory.
    struct CountingAllocator;

    thread_local! {
        static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
    }

    fn count_heap_call() {
        HEAP_CALLS.with(|calls| calls.set(calls.get() + 1));
    }

    // SAFETY: every call goes straight to the system allocator with the same
    // arguments. The counter needs no memory of its own.
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count_heap_call();
            // SAFETY: the caller keeps the promises that `alloc` asks for.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            count_heap_call();
            // SAFETY: `ptr` came from `System` with this layout.
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    pub(crate) fn heap_calls(work: impl FnOnce()) -> usize {
        let before = HEAP_CALLS.get();
        work();
        HEAP_CALLS.get() - before
    }

    /// Renders one block, and checks that it never touches the heap and that both
    /// sides sound the same.
    fn render(engine: &mut Engine, output: &mut [f32]) {
        let mut right = [9.0; 128];
        let right = &mut right[..output.len()];
        assert_eq!(heap_calls(|| engine.render(output, right)), 0);
        assert_eq!(output, right);
    }

    struct Counter(f32);
    impl Node for Counter {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            out.both(|out| {
                for s in out {
                    *s = self.0;
                    self.0 += 1.0;
                }
            });
        }
    }

    /// Plays a constant, and lets a test see when it has been dropped.
    struct Tracked(f32, #[allow(dead_code)] Arc<()>);
    impl Node for Tracked {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            out.both(|out| out.fill(self.0));
        }
    }

    /// Counts for ever, going back to 0 after 65,535.
    struct Clock(u16);
    impl Node for Clock {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            out.both(|out| {
                for s in out {
                    *s = f32::from(self.0);
                    self.0 = self.0.wrapping_add(1);
                }
            });
        }
    }

    const A: NodeId = NodeId(1);
    const B: NodeId = NodeId(2);
    const C: NodeId = NodeId(3);

    /// A plan for one node with no inputs.
    fn solo(id: NodeId, max_frames: usize) -> RenderPlan {
        let spec = GraphSpec {
            nodes: vec![(id, vec![])],
            output: id,
        };
        compile(&spec, max_frames).unwrap()
    }

    fn counter() -> Box<dyn Node> {
        Box::new(Counter(0.0))
    }

    #[test]
    fn the_heap_counter_works() {
        assert_eq!(heap_calls(|| drop(std::hint::black_box(Box::new(1)))), 2);
    }

    /// Plays 1 until it is silenced, and then counts how often that happened.
    struct Forgets(Arc<AtomicU64>);
    impl Node for Forgets {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            let level = match self.0.load(Ordering::Relaxed) {
                0 => 1.0,
                _ => 0.0,
            };
            out.both(|out| out.fill(level));
        }

        fn silence(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn silence_fades_and_then_empties_the_nodes_between_blocks() {
        let count = Arc::<AtomicU64>::default();
        let (mut engine, mut control) = Engine::new(4);
        let node = Box::new(Forgets(Arc::clone(&count)));
        control.submit(solo(A, 4), vec![(A, node)]).unwrap();
        let mut out = [0.0; 4];
        render(&mut engine, &mut out);
        assert!(!control.is_silencing());
        control.silence(8);
        assert!(control.is_silencing());
        // One call with several blocks. The node is not told before the fade is over.
        let mut out = [0.0; 8];
        render(&mut engine, &mut out);
        assert_eq!(out, [0.875, 0.75, 0.625, 0.5, 0.375, 0.25, 0.125, 0.0]);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert!(control.is_silencing());
        // No samples are no block.
        render(&mut engine, &mut []);
        assert!(control.is_silencing());
        render(&mut engine, &mut out[..1]);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(!control.is_silencing());
    }

    #[test]
    fn asking_for_silence_again_during_the_fade_does_not_start_it_again() {
        let count = Arc::<AtomicU64>::default();
        let (mut engine, mut control) = Engine::new(4);
        let node = Box::new(Forgets(Arc::clone(&count)));
        control.submit(solo(A, 4), vec![(A, node)]).unwrap();
        let mut out = [0.0; 4];
        control.silence(8);
        render(&mut engine, &mut out);
        control.silence(8);
        render(&mut engine, &mut out);
        assert_eq!(out, [0.375, 0.25, 0.125, 0.0]);
        // This one comes after the last block of the fade, so it needs its own. Something may
        // have been sent just before it.
        control.silence(8);
        render(&mut engine, &mut out);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert!(control.is_silencing());
        render(&mut engine, &mut out);
        render(&mut engine, &mut out);
        assert_eq!(count.load(Ordering::Relaxed), 2);
        assert!(!control.is_silencing());
    }

    #[test]
    fn an_engine_without_a_plan_or_a_fade_is_silent_at_once() {
        let (mut engine, mut control) = Engine::new(4);
        control.silence(8);
        render(&mut engine, &mut [0.0; 4]);
        assert!(!control.is_silencing());

        let node = Box::new(Forgets(Arc::default()));
        control.submit(solo(A, 4), vec![(A, node)]).unwrap();
        let mut out = [9.0; 4];
        control.silence(0);
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0; 4]);
    }

    #[test]
    fn halves_can_move_to_other_threads() {
        fn check<T: Send>() {}
        check::<Engine>();
        check::<Controller>();
    }

    #[test]
    fn node_state_survives_a_swap() {
        let spec = GraphSpec {
            nodes: vec![(A, vec![])],
            output: A,
        };
        let (mut engine, mut control) = Engine::new(4);
        control
            .submit(
                compile(&spec, 4).unwrap(),
                vec![(A, Box::new(Counter(0.0)))],
            )
            .unwrap();
        let mut out = [0.0; 4];
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0]);
        control.submit(compile(&spec, 4).unwrap(), vec![]).unwrap();
        render(&mut engine, &mut out);
        assert_eq!(out, [4.0, 5.0, 6.0, 7.0]);
        assert_eq!(control.collect_garbage(), 1); // the first plan
    }

    #[test]
    fn state_survives_when_nodes_change_places_between_renders() {
        let (mut engine, mut control) = Engine::new(1);
        control.submit(solo(A, 1), vec![(A, counter())]).unwrap();
        let mut out = [0.0];
        render(&mut engine, &mut out);
        // Two swaps before the next render, and A is no longer first.
        for output in [B, A] {
            let spec = GraphSpec {
                nodes: vec![(B, vec![]), (A, vec![])],
                output,
            };
            let added = if output == B {
                vec![(B, Box::new(Counter(50.0)) as Box<dyn Node>)]
            } else {
                vec![]
            };
            control.submit(compile(&spec, 1).unwrap(), added).unwrap();
        }
        render(&mut engine, &mut out);
        assert_eq!(out, [1.0]);
        assert_eq!(control.collect_garbage(), 2);
    }

    /// Subtracts its second input from its first.
    struct Difference;
    impl Node for Difference {
        fn process(&mut self, inputs: &[Stereo<'_>], out: StereoMut<'_>) {
            let [first, second] = inputs else {
                panic!("expected 2 inputs, not {}", inputs.len());
            };
            out.both(|out| {
                for ((s, a), b) in out.iter_mut().zip(first.left).zip(second.left) {
                    *s = a - b;
                }
            });
        }
    }

    #[test]
    fn a_graph_listed_out_of_order_sounds_right() {
        // D = 10 * A - B. Every node runs in a different place from where it is
        // listed, and swapping the inputs of D would change the sound.
        let d = NodeId(4);
        let spec = GraphSpec {
            nodes: vec![(d, vec![C, B]), (C, vec![A]), (B, vec![]), (A, vec![])],
            output: d,
        };
        let (mut engine, mut control) = Engine::new(4);
        let added: Vec<(NodeId, Box<dyn Node>)> = vec![
            (A, counter()),
            (B, Box::new(Counter(100.0))),
            (C, Box::new(Mix::new(10.0))),
            (d, Box::new(Difference)),
        ];
        control.submit(compile(&spec, 4).unwrap(), added).unwrap();
        let mut out = [0.0; 4];
        render(&mut engine, &mut out);
        assert_eq!(out, [-100.0, -91.0, -82.0, -73.0]);
    }

    #[test]
    fn an_id_can_be_removed_and_added_again_between_renders() {
        let (mut engine, mut control) = Engine::new(1);
        control.submit(solo(A, 1), vec![(A, counter())]).unwrap();
        let mut out = [0.0];
        render(&mut engine, &mut out);
        control.submit(solo(B, 1), vec![(B, counter())]).unwrap();
        let new = Box::new(Counter(70.0));
        control.submit(solo(A, 1), vec![(A, new)]).unwrap();
        render(&mut engine, &mut out);
        // The new node plays, not the old one with the same id.
        assert_eq!(out, [70.0]);
        // Two plans, the old A and B.
        assert_eq!(control.collect_garbage(), 4);
        render(&mut engine, &mut out);
        assert_eq!(out, [71.0]);
    }

    #[test]
    fn silent_without_a_plan() {
        let (mut engine, _control) = Engine::new(4);
        let mut out = [9.0; 6];
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0; 6]);
    }

    #[test]
    fn renders_any_length() {
        let (mut engine, mut control) = Engine::new(4);
        control.submit(solo(A, 8), vec![(A, counter())]).unwrap();
        let mut out = [9.0; 10];
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]);
        render(&mut engine, &mut []);
        render(&mut engine, &mut out[..2]);
        assert_eq!(out[..2], [10.0, 11.0]);
    }

    #[test]
    fn sides_of_different_lengths_end_in_silence() {
        for planned in [false, true] {
            let (mut engine, mut control) = Engine::new(4);
            if planned {
                control.submit(solo(A, 4), vec![(A, counter())]).unwrap();
            }
            let (mut long, mut short) = ([9.0; 7], [9.0; 5]);
            engine.render(&mut long, &mut short);
            let sound = [0.0, 1.0, 2.0, 3.0, 4.0].map(|s| if planned { s } else { 0.0 });
            assert_eq!((&long[..5], short), (&sound[..], sound));
            assert_eq!(long[5..], [0.0; 2]);
            engine.render(&mut short, &mut long);
            assert_eq!(long[..5], short);
            assert_eq!(long[5..], [0.0; 2]);
        }
    }

    #[test]
    fn a_removed_node_is_dropped_only_by_collect_garbage() {
        let alive = Arc::new(());
        let (mut engine, mut control) = Engine::new(1);
        let tracked = Box::new(Tracked(1.0, alive.clone()));
        control.submit(solo(A, 1), vec![(A, tracked)]).unwrap();
        let mut out = [0.0];
        render(&mut engine, &mut out);
        control.submit(solo(B, 1), vec![(B, counter())]).unwrap();
        render(&mut engine, &mut out);
        render(&mut engine, &mut out);
        assert_eq!(Arc::strong_count(&alive), 2);
        assert_eq!(control.collect_garbage(), 2); // the plan and the node
        assert_eq!(Arc::strong_count(&alive), 1);
        assert_eq!(control.collect_garbage(), 0);
    }

    #[test]
    fn rendering_a_whole_graph_never_touches_the_heap() {
        let (synth, mut keys) = Synth::new(48_000.0);
        keys.note_on(60, 100).unwrap();
        let spec = GraphSpec {
            nodes: vec![(C, vec![A, B, A]), (A, vec![]), (B, vec![])],
            output: C,
        };
        let (mut engine, mut control) = Engine::new(64);
        let added: Vec<(NodeId, Box<dyn Node>)> = vec![
            (A, Box::new(Sine::new(48_000.0, 440.0, 0.1))),
            (B, Box::new(synth)),
            (C, Box::new(Mix::new(1.0))),
        ];
        control.submit(compile(&spec, 64).unwrap(), added).unwrap();
        let mut out = [0.0; 128];
        for _ in 0..10 {
            render(&mut engine, &mut out);
            assert!(out.iter().any(|s| *s != 0.0));
            control.submit(compile(&spec, 64).unwrap(), vec![]).unwrap();
            control.collect_garbage();
        }
    }

    #[test]
    fn a_full_return_queue_frees_and_loses_nothing() {
        let alive = Arc::new(());
        let (mut engine, mut control) = Engine::new(1);
        let mut out = [0.0];
        // Nobody collects, so the return queue fills up, then the plan queue.
        // Each plan replaces the only node.
        let mut submitted = 0;
        loop {
            let id = NodeId(submitted);
            let node = Box::new(Tracked(submitted as f32, alive.clone()));
            let result = control.submit(solo(id, 1), vec![(id, node)]);
            render(&mut engine, &mut out);
            if let Err(error) = result {
                assert_eq!(error.reason, SubmitErrorReason::QueueFull);
                break;
            }
            submitted += 1;
            assert_eq!(Arc::strong_count(&alive), 1 + submitted as usize);
            assert!(submitted < 1_000);
        }
        let stuck_on = out;
        assert!(stuck_on[0] > 0.0);
        render(&mut engine, &mut out);
        assert_eq!(out, stuck_on);
        // Once somebody collects, every plan is played and then freed.
        let mut freed = 0;
        for _ in 0..3 {
            freed += control.collect_garbage();
            render(&mut engine, &mut out);
        }
        freed += control.collect_garbage();
        assert_eq!(out, [(submitted - 1) as f32]);
        assert_eq!(freed, 2 * (submitted as usize - 1));
        assert_eq!(Arc::strong_count(&alive), 2);
        drop((engine, control));
        assert_eq!(Arc::strong_count(&alive), 1);
    }

    #[test]
    fn submit_rejects_mistakes_and_returns_everything() {
        let (mut engine, mut control) = Engine::new(4);
        let mut check = |plan: RenderPlan, added: Vec<NodeId>, reason| {
            let nodes = added.iter().map(|id| (*id, counter())).collect();
            let plan_ids: Vec<_> = plan.ids().collect();
            let error = control.submit(plan, nodes).unwrap_err();
            assert_eq!(error.reason, reason);
            assert_eq!(error.plan.ids().collect::<Vec<_>>(), plan_ids);
            let returned: Vec<_> = error.added.iter().map(|(id, _)| *id).collect();
            assert_eq!(returned, added);
        };
        check(solo(A, 4), vec![], SubmitErrorReason::MissingNode(A));
        check(
            solo(A, 3),
            vec![A],
            SubmitErrorReason::TooFewFrames { plan: 3, engine: 4 },
        );
        check(solo(A, 4), vec![A, B], SubmitErrorReason::NotInPlan(B));
        check(solo(A, 4), vec![A, A], SubmitErrorReason::AlreadyPresent(A));

        control.submit(solo(A, 4), vec![(A, counter())]).unwrap();
        let error = control.submit(solo(A, 4), vec![(A, counter())]);
        assert_eq!(
            error.unwrap_err().reason,
            SubmitErrorReason::AlreadyPresent(A)
        );
        // The mistakes changed nothing.
        let mut out = [9.0; 2];
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0, 1.0]);
        assert_eq!(control.collect_garbage(), 0);
        // A node must be added again after a plan leaves it out.
        control.submit(solo(B, 4), vec![(B, counter())]).unwrap();
        let error = control.submit(solo(A, 4), vec![]).unwrap_err();
        assert_eq!(error.reason, SubmitErrorReason::MissingNode(A));
    }

    #[test]
    fn a_full_queue_returns_everything_and_can_be_retried() {
        let (mut engine, mut control) = Engine::new(1);
        control.submit(solo(A, 1), vec![(A, counter())]).unwrap();
        while control.submit(solo(A, 1), vec![]).is_ok() {}
        let spec = GraphSpec {
            nodes: vec![(A, vec![]), (B, vec![]), (C, vec![A, B])],
            output: C,
        };
        let added: Vec<(NodeId, Box<dyn Node>)> =
            vec![(C, Box::new(Mix::new(1.0))), (B, Box::new(Counter(10.0)))];
        let error = control
            .submit(compile(&spec, 1).unwrap(), added)
            .unwrap_err();
        assert_eq!(error.reason, SubmitErrorReason::QueueFull);
        let ids: Vec<_> = error.added.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [C, B]);
        let mut out = [0.0];
        render(&mut engine, &mut out);
        control.submit(error.plan, error.added).unwrap();
        render(&mut engine, &mut out);
        assert_eq!(out, [11.0]);
    }

    /// Plays 1 until it is told to panic. Counts how often it runs.
    struct Fragile {
        runs: Arc<AtomicUsize>,
        broken: Arc<AtomicBool>,
    }
    impl Node for Fragile {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            self.runs.fetch_add(1, Ordering::Relaxed);
            // Half-written sound must not be heard either.
            out.both(|out| out.fill(1.0));
            assert!(!self.broken.load(Ordering::Relaxed), "a deliberate fault");
        }
    }

    fn fragile(broken: bool) -> (Box<dyn Node>, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let runs = Arc::new(AtomicUsize::new(0));
        let broken = Arc::new(AtomicBool::new(broken));
        let node = Fragile {
            runs: Arc::clone(&runs),
            broken: Arc::clone(&broken),
        };
        (Box::new(node), runs, broken)
    }

    /// A plan where C plays the sum of A and B.
    fn pair() -> RenderPlan {
        let spec = GraphSpec {
            nodes: vec![(A, vec![]), (B, vec![]), (C, vec![A, B])],
            output: C,
        };
        compile(&spec, 4).unwrap()
    }

    #[test]
    fn a_node_that_panics_later_stays_silent_across_plans() {
        let (mut engine, mut control) = Engine::new(4);
        let (node, runs, broken) = fragile(false);
        let mix = Box::new(Mix::new(1.0));
        let added: Vec<(NodeId, Box<dyn Node>)> = vec![(A, node), (B, counter()), (C, mix)];
        control.submit(pair(), added).unwrap();
        let mut out = [0.0; 4];
        render(&mut engine, &mut out);
        assert_eq!(out, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(control.failed_node(), None);

        broken.store(true, Ordering::Relaxed);
        let mut right = [0.0; 4];
        // Not `render`, because the panic itself uses the heap.
        engine.render(&mut out, &mut right);
        assert_eq!((out, right), ([4.0, 5.0, 6.0, 7.0], [4.0, 5.0, 6.0, 7.0]));
        assert_eq!(control.failed_node(), Some(A));

        // It could work again, but its state is unknown, so it is left alone.
        broken.store(false, Ordering::Relaxed);
        render(&mut engine, &mut out);
        assert_eq!(out, [8.0, 9.0, 10.0, 11.0]);
        control.submit(pair(), vec![]).unwrap();
        render(&mut engine, &mut out);
        assert_eq!(out, [12.0, 13.0, 14.0, 15.0]);
        assert_eq!(control.failed_node(), Some(A));
        assert_eq!(runs.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_new_node_under_the_same_id_clears_a_failure() {
        let (mut engine, mut control) = Engine::new(4);
        control
            .submit(solo(A, 4), vec![(A, fragile(true).0)])
            .unwrap();
        let mut out = [9.0; 4];
        engine.render(&mut out, &mut [0.0; 4]);
        assert_eq!(out, [0.0; 4]);
        assert_eq!(control.failed_node(), Some(A));
        // An id can only be added again once a plan has left it out.
        control.submit(solo(B, 4), vec![(B, counter())]).unwrap();
        assert_eq!(control.failed_node(), None);
        control.submit(solo(A, 4), vec![(A, counter())]).unwrap();
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(control.failed_node(), None);
    }

    #[test]
    fn an_old_node_that_fails_late_does_not_blame_its_replacement() {
        let (mut engine, mut control) = Engine::new(4);
        let (node, _, broken) = fragile(false);
        control.submit(solo(A, 4), vec![(A, node)]).unwrap();
        let mut out = [0.0; 4];
        render(&mut engine, &mut out);
        // Nobody frees old plans, so the last of these leaves no room for another, and
        // the engine cannot move on to the plans after it yet.
        for _ in 0..=QUEUE_CAPACITY {
            control.submit(solo(A, 4), vec![]).unwrap();
            render(&mut engine, &mut out);
        }
        control.submit(solo(B, 4), vec![(B, counter())]).unwrap();
        control.submit(solo(A, 4), vec![(A, counter())]).unwrap();
        broken.store(true, Ordering::Relaxed);
        out = [9.0; 4];
        engine.render(&mut out, &mut [0.0; 4]);
        assert_eq!(out, [0.0; 4], "the old node did not play");
        assert_eq!(control.failed_node(), None);
        control.collect_garbage();
        render(&mut engine, &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(control.failed_node(), None);
    }

    #[test]
    fn every_failed_node_is_reported_until_it_is_replaced() {
        let (mut engine, mut control) = Engine::new(4);
        let mix = Box::new(Mix::new(1.0));
        let added: Vec<(NodeId, Box<dyn Node>)> =
            vec![(A, fragile(true).0), (B, fragile(true).0), (C, mix)];
        control.submit(pair(), added).unwrap();
        engine.render(&mut [0.0; 4], &mut [0.0; 4]);
        assert_eq!(control.failed_node(), Some(A));
        assert_eq!(
            [A, B, C].map(|id| control.has_failed(id)),
            [true, true, false]
        );
        control.submit(solo(B, 4), vec![]).unwrap();
        assert_eq!(control.failed_node(), Some(B));
        // A node that is gone has not failed, and nor has a new one in its place.
        assert_eq!(
            [A, B, C].map(|id| control.has_failed(id)),
            [false, true, false]
        );
        control.submit(solo(A, 4), vec![(A, counter())]).unwrap();
        assert_eq!([A, B, C].map(|id| control.has_failed(id)), [false; 3]);
    }

    /// Plays the same samples in every block, different on each side.
    struct Samples([f32; 8], [f32; 8]);
    impl Node for Samples {
        fn process(&mut self, _: &[Stereo<'_>], out: StereoMut<'_>) {
            out.left.copy_from_slice(&self.0);
            out.right.copy_from_slice(&self.1);
        }
    }

    #[test]
    fn numbers_that_are_not_finite_become_silence_and_are_counted() {
        let bad = [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        let good = [f32::MAX, f32::MIN, f32::MIN_POSITIVE, -0.0];
        let tiny = f32::from_bits(1);
        let left = [
            good[0], bad[0], good[1], bad[1], good[2], bad[2], good[3], bad[3],
        ];
        let right = [tiny, -tiny, 1.0, -1.0, 0.0, 1.5, f32::INFINITY, 0.1];
        let (mut engine, mut control) = Engine::new(8);
        let node = Box::new(Samples(left, right));
        control.submit(solo(A, 8), vec![(A, node)]).unwrap();
        // Two blocks.
        let (mut out_left, mut out_right) = ([9.0; 16], [9.0; 16]);
        assert_eq!(control.bad_samples(), 0);
        let calls = heap_calls(|| engine.render(&mut out_left, &mut out_right));
        assert_eq!(calls, 0);
        let bits = |samples: &[f32]| samples.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
        let expected = |samples: [f32; 8]| {
            let samples = samples.map(|s| if s.is_finite() { s } else { 0.0 });
            bits(&[samples, samples].concat())
        };
        assert_eq!(bits(&out_left), expected(left));
        assert_eq!(bits(&out_right), expected(right));
        assert_eq!(control.bad_samples(), 10);
        engine.render(&mut out_left, &mut out_right);
        assert_eq!(control.bad_samples(), 20);
        assert_eq!(control.failed_node(), None);
    }

    #[test]
    fn swaps_while_another_thread_renders() {
        let swaps = if cfg!(miri) { 30 } else { 5_000 };
        let (mut engine, mut control) = Engine::new(8);
        let clock = Box::new(Clock(0));
        control.submit(solo(A, 8), vec![(A, clock)]).unwrap();
        // The other thread must start with a plan.
        engine.swap_plans();
        let (mut stop, mut stopped) = crate::spsc::channel(1);
        let audio = std::thread::spawn(move || {
            let mut out = [0.0; 8];
            let mut next = 0_u16;
            let mut finished = false;
            while !finished {
                finished = stopped.pop().is_some();
                render(&mut engine, &mut out);
                for sample in out {
                    assert_eq!(sample, f32::from(next));
                    next = next.wrapping_add(1);
                }
                std::thread::yield_now();
            }
            engine
        });
        let mut freed = 0;
        for _ in 0..swaps {
            let mut plan = solo(A, 8);
            while let Err(error) = control.submit(plan, vec![]) {
                assert_eq!(error.reason, SubmitErrorReason::QueueFull);
                assert!(!audio.is_finished());
                plan = error.plan;
                freed += control.collect_garbage();
                std::thread::yield_now();
            }
        }
        stop.push(()).unwrap();
        let mut engine = audio.join().unwrap();
        // Plans may still wait in either queue. Emptying one lets the engine take
        // the rest from the other, and then send back the last it replaced.
        for _ in 0..2 {
            freed += control.collect_garbage();
            engine.swap_plans();
        }
        freed += control.collect_garbage();
        // Each new plan replaced one, and the only node was always carried over.
        assert_eq!(freed, swaps);
    }
}
