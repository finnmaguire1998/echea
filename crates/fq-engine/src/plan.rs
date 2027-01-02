//! Turns a graph of sound-processing nodes into a plan the audio thread can run.
//!
//! [`compile`] does everything slow in advance: it checks the graph, puts the
//! nodes in order and allocates their buffers. A plan holds no sound state. That
//! belongs to the nodes, which the [`engine`](crate::engine) carries from one plan
//! to the next.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::mem::{self, MaybeUninit};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::slice;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Identifies a node for as long as it exists, across any number of plans.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeId(pub u32);

/// Sound for the left and right. Both sides have the same length.
#[derive(Clone, Copy)]
pub struct Stereo<'a> {
    pub left: &'a [f32],
    pub right: &'a [f32],
}

/// Room for sound on the left and right. Both sides have the same length.
pub struct StereoMut<'a> {
    pub left: &'a mut [f32],
    pub right: &'a mut [f32],
}

impl<'a> StereoMut<'a> {
    /// Lends the buffers out again, for use in a loop.
    pub fn reborrow(&mut self) -> StereoMut<'_> {
        StereoMut {
            left: &mut *self.left,
            right: &mut *self.right,
        }
    }

    /// How many samples there are for each side.
    pub(crate) fn len(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    /// Splits off the first `frames` samples, or all of them if there are fewer.
    pub(crate) fn take(&mut self, frames: usize) -> StereoMut<'a> {
        let take = |side: &mut &'a mut [f32]| {
            let all = mem::take(side);
            // The limit means that this cannot panic.
            let (first, rest) = all.split_at_mut(frames.min(all.len()));
            *side = rest;
            first
        };
        StereoMut {
            left: take(&mut self.left),
            right: take(&mut self.right),
        }
    }

    /// Fills both sides with the same sound.
    pub(crate) fn both(self, fill: impl FnOnce(&mut [f32])) {
        fill(self.left);
        // Unlike `copy_from_slice`, this never panics.
        for (right, left) in self.right.iter_mut().zip(self.left) {
            *right = *left;
        }
    }
}

/// Something that makes or changes sound.
pub trait Node: Send {
    /// Fills `output` with the next samples.
    ///
    /// `inputs` holds the output of each node this one reads, in the order the
    /// graph lists them. All buffers have the same length, which can be anything up
    /// to the engine's limit. `output` holds old samples, so write to all of it.
    ///
    /// This runs on the audio thread or a [worker](crate::workers), and can move
    /// between them from one block to the next. It must never allocate, free,
    /// lock, do I/O, log or panic.
    ///
    /// A node that panics all the same is never run again, and is silent from then
    /// on. See [`Controller::failed_node`](crate::engine::Controller::failed_node).
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>);
}

/// A node in an engine, and whether it has panicked.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub(crate) struct InstalledNode {
    node: Box<dyn Node>,
    /// What the node panicked with. Kept, because freeing it is not allowed while
    /// rendering. It is freed with the node.
    panic: Option<Box<dyn Any + Send>>,
    /// The controller has a copy. It belongs to this node and not to its id, so a
    /// new node under the same id starts afresh.
    failed: Arc<AtomicBool>,
}

impl InstalledNode {
    pub(crate) fn new(node: Box<dyn Node>) -> Self {
        Self {
            node,
            panic: None,
            failed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn into_node(self) -> Box<dyn Node> {
        self.node
    }

    /// Becomes true if the node panics.
    pub(crate) fn failed(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.failed)
    }

    /// Runs the node, or fills `output` with silence if it panics now or has done so
    /// before. This never panics.
    fn process(&mut self, inputs: &[Stereo<'_>], mut output: StereoMut<'_>) {
        if self.panic.is_none() {
            // The node may be left in a strange state, but not an unsafe one, and it
            // is not run again. The panic itself allocates and prints, so this one
            // block may be late.
            let result = catch_unwind(AssertUnwindSafe(|| {
                self.node.process(inputs, output.reborrow());
            }));
            let Err(panic) = result else {
                return;
            };
            // There was none before, so this frees nothing.
            self.panic = Some(panic);
            // Relaxed: the controller reads nothing else because of this.
            self.failed.store(true, Ordering::Relaxed);
        }
        output.left.fill(0.0);
        output.right.fill(0.0);
    }
}

/// A graph of nodes. It must not contain cycles.
pub struct GraphSpec {
    /// Every node, with the nodes it reads from. The order does not matter.
    /// Listing an input twice adds it twice.
    pub nodes: Vec<(NodeId, Vec<NodeId>)>,
    /// The node to listen to.
    pub output: NodeId,
}

/// Why a graph cannot be turned into a plan.
#[derive(Debug, PartialEq)]
pub enum CompileError {
    /// Some nodes feed each other in a circle, so none of them can go first.
    Cycle,
    /// A node reads from this one, or it is the output, but it is not listed.
    MissingNode(NodeId),
    /// This node is listed more than once.
    DuplicateNode(NodeId),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cycle => write!(f, "the graph contains a cycle"),
            Self::MissingNode(id) => write!(f, "{id:?} is used but not listed"),
            Self::DuplicateNode(id) => write!(f, "{id:?} is listed more than once"),
        }
    }
}

impl std::error::Error for CompileError {}

/// Nodes in the order they run, with their buffers. Make one with [`compile`].
///
/// Nodes are known by their **slot**, which is their place in that order.
pub struct RenderPlan {
    /// Each step only reads from the steps before it.
    steps: Vec<Step>,
    schedule: Box<Schedule>,
    /// The slot to listen to.
    output: usize,
    /// Further outputs, each with its number and the slot to listen to.
    more: Box<[(usize, usize)]>,
    max_frames: usize,
}

struct Step {
    id: NodeId,
    /// The slots this step reads. All are lower than its own.
    inputs: Box<[usize]>,
    input_list: InputList,
    buffer: Buffer,
}

/// What one node plays. Each side is `max_frames` long.
struct Buffer {
    left: Box<[f32]>,
    right: Box<[f32]>,
}

impl Buffer {
    fn new(max_frames: usize) -> Self {
        Self {
            left: vec![0.0; max_frames].into(),
            right: vec![0.0; max_frames].into(),
        }
    }

    /// The first `frames` samples, or `None` if there are not that many.
    fn get(&self, frames: usize) -> Option<Stereo<'_>> {
        Some(Stereo {
            left: self.left.get(..frames)?,
            right: self.right.get(..frames)?,
        })
    }

    /// As [`get`](Self::get), to write to.
    fn get_mut(&mut self, frames: usize) -> Option<StereoMut<'_>> {
        Some(StereoMut {
            left: self.left.get_mut(..frames)?,
            right: self.right.get_mut(..frames)?,
        })
    }
}

/// What several threads need to share out one block. Rendering on a single thread
/// does not use it.
pub(crate) struct Schedule {
    /// For each slot, the slots that read it. One that reads it twice is listed
    /// twice.
    pub(crate) readers: Box<[Box<[usize]>]>,
    /// For each slot, how many of its inputs are unfinished in this block.
    pub(crate) waiting: Box<[AtomicUsize]>,
    /// Slots in the order they became ready in this block, then [`EMPTY`].
    pub(crate) ready: Box<[AtomicUsize]>,
    /// How many slots have no inputs. They come first, and are ready at once.
    pub(crate) sources: usize,
}

/// Marks a place in [`Schedule::ready`] that has not been filled yet.
pub(crate) const EMPTY: usize = usize::MAX;

/// Checks a graph and prepares it to render blocks of up to `max_frames` samples.
///
/// Nodes that the output does not depend on still run, so that they keep time
/// with the rest.
pub fn compile(spec: &GraphSpec, max_frames: usize) -> Result<RenderPlan, CompileError> {
    compile_with_more(spec, &[], max_frames)
}

/// As [`compile`], for a device with more than one pair of outputs. Each of `more` is the
/// number of a further pair, from 0, and the node to listen to there.
/// [`Engine::render_all`](crate::engine::Engine::render_all) plays them.
pub fn compile_with_more(
    spec: &GraphSpec,
    more: &[(usize, NodeId)],
    max_frames: usize,
) -> Result<RenderPlan, CompileError> {
    // Until the nodes are in order, they are known by their place in `spec`.
    let mut places = HashMap::with_capacity(spec.nodes.len());
    for (place, (id, _)) in spec.nodes.iter().enumerate() {
        if places.insert(*id, place).is_some() {
            return Err(CompileError::DuplicateNode(*id));
        }
    }
    let find = |id: &NodeId| {
        let place = places.get(id).copied();
        place.ok_or(CompileError::MissingNode(*id))
    };

    let output = find(&spec.output)?;
    let more: Result<Vec<_>, _> = more
        .iter()
        .map(|(pair, id)| Ok((*pair, find(id)?)))
        .collect();
    let more = more?;
    let mut readers = vec![Vec::new(); spec.nodes.len()];
    for (place, (_, inputs)) in spec.nodes.iter().enumerate() {
        for input in inputs {
            readers[find(input)?].push(place);
        }
    }

    // Repeatedly take a node whose inputs have all been taken. `order` is also the
    // list of nodes still to visit.
    let mut waiting: Vec<usize> = spec.nodes.iter().map(|(_, inputs)| inputs.len()).collect();
    let mut order: Vec<usize> = (0..waiting.len()).filter(|&p| waiting[p] == 0).collect();
    let sources = order.len();
    let mut slots = vec![0; waiting.len()];
    let mut slot = 0;
    while let Some(&place) = order.get(slot) {
        slots[place] = slot;
        slot += 1;
        for &reader in &readers[place] {
            waiting[reader] -= 1;
            if waiting[reader] == 0 {
                order.push(reader);
            }
        }
    }
    if order.len() < spec.nodes.len() {
        return Err(CompileError::Cycle);
    }

    let steps = order.iter().map(|&place| {
        let (id, inputs) = &spec.nodes[place];
        Step {
            id: *id,
            inputs: inputs.iter().map(|input| slots[places[input]]).collect(),
            input_list: InputList::new(inputs.len()),
            buffer: Buffer::new(max_frames),
        }
    });
    let steps: Vec<_> = steps.collect();
    let readers = order.iter().map(|&place| {
        let readers = readers[place].iter();
        readers.map(|&reader| slots[reader]).collect()
    });
    // `share` fills in the counts at the start of each block.
    let blank = || steps.iter().map(|_| AtomicUsize::new(EMPTY)).collect();
    let schedule = Box::new(Schedule {
        readers: readers.collect(),
        waiting: blank(),
        ready: blank(),
        sources,
    });
    Ok(RenderPlan {
        steps,
        schedule,
        output: slots[output],
        more: more
            .into_iter()
            .map(|(pair, place)| (pair, slots[place]))
            .collect(),
        max_frames,
    })
}

impl RenderPlan {
    /// The longest block this plan can render.
    pub(crate) fn max_frames(&self) -> usize {
        self.max_frames
    }

    /// The nodes this plan needs, in slot order.
    pub(crate) fn ids(&self) -> impl ExactSizeIterator<Item = NodeId> + '_ {
        self.steps.iter().map(|step| step.id)
    }

    /// Renders one block of up to `max_frames` samples. `nodes` is in slot order.
    ///
    /// The checks for missing nodes and buffers never fail in practice, because
    /// `Controller::submit` rules those cases out. They are here so that a mistake
    /// would cause silence rather than a panic.
    pub(crate) fn render(&mut self, nodes: &mut [Option<InstalledNode>], output: StereoMut<'_>) {
        let frames = output.len();
        for (slot, node) in nodes.iter_mut().enumerate() {
            let Some((earlier, rest)) = self.steps.split_at_mut_checked(slot) else {
                break;
            };
            let (Some(step), Some(node)) = (rest.first_mut(), node) else {
                continue;
            };
            let Some(buffer) = step.buffer.get_mut(frames) else {
                continue;
            };
            let inputs = step.inputs.iter();
            let inputs = inputs.filter_map(|&input| earlier.get(input)?.buffer.get(frames));
            node.process(step.input_list.fill(inputs), buffer);
        }
        self.copy_output(output);
    }

    /// Copies the block that was just rendered.
    pub(crate) fn copy_output(&self, output: StereoMut<'_>) {
        let StereoMut { left, right } = output;
        let step = self.steps.get(self.output);
        for (output, buffer) in [
            (left, step.map(|step| &step.buffer.left)),
            (right, step.map(|step| &step.buffer.right)),
        ] {
            match buffer.and_then(|buffer| buffer.get(..output.len())) {
                // Both have the same length, so this cannot panic.
                Some(buffer) => output.copy_from_slice(buffer),
                None => output.fill(0.0),
            }
        }
    }

    /// Whether this is so for both sides of each further output, in the first `frames` samples
    /// of the block that was just rendered. It counts those that the device lacks too.
    pub(crate) fn all_more(&self, frames: usize, is_so: impl Fn(&[f32]) -> bool) -> bool {
        self.more.iter().all(|&(_, slot)| {
            let buffer = self.steps.get(slot).map(|step| &step.buffer);
            buffer.is_none_or(|buffer| {
                let sides = [&buffer.left, &buffer.right];
                sides.into_iter().all(|side| {
                    let side = side.get(..frames);
                    side.is_none_or(&is_so)
                })
            })
        })
    }

    /// Copies `frames` samples of each further output that was just rendered. `more` holds the
    /// pairs one after another: `length` samples for the left of the first, as many for its
    /// right, and so on. They go to `start` and after in each. Samples that have no room are
    /// left out, and nothing else in `more` changes.
    pub(crate) fn copy_more(&self, more: &mut [f32], length: usize, start: usize, frames: usize) {
        for &(pair, slot) in &self.more {
            let Some(Step { buffer, .. }) = self.steps.get(slot) else {
                continue;
            };
            let sides = more.chunks_exact_mut(length.max(1));
            // A pair that is far too high finds no sides.
            let sides = sides.skip(pair.saturating_mul(2));
            for (side, buffer) in sides.zip([&buffer.left, &buffer.right]) {
                let samples = side.iter_mut().skip(start).take(frames);
                for (sample, from) in samples.zip(buffer) {
                    *sample = *from;
                }
            }
        }
    }

    /// Prepares one block of up to `max_frames` samples for several threads to
    /// render. `nodes` is in slot order.
    ///
    /// Using the plan or `nodes` directly ends the sharing, so every thread must
    /// have finished with the result by then.
    pub(crate) fn share(
        &mut self,
        nodes: &mut [Option<InstalledNode>],
        frames: usize,
    ) -> SharedBlock {
        let schedule = &mut self.schedule;
        for (waiting, step) in schedule.waiting.iter_mut().zip(&self.steps) {
            *waiting.get_mut() = step.inputs.len();
        }
        for (slot, ready) in schedule.ready.iter_mut().enumerate() {
            *ready.get_mut() = if slot < schedule.sources { slot } else { EMPTY };
        }
        SharedBlock {
            // `submit` gives every step a node, so these lengths are the same.
            count: self.steps.len().min(nodes.len()),
            steps: self.steps.as_mut_ptr(),
            nodes: nodes.as_mut_ptr(),
            schedule: &raw const *self.schedule,
            frames,
        }
    }
}

/// A block of a plan that several threads can render together. Nothing here keeps
/// the plan alive: [`workers`](crate::workers) explains what does.
#[derive(Clone, Copy)]
pub(crate) struct SharedBlock {
    steps: *mut Step,
    nodes: *mut Option<InstalledNode>,
    count: usize,
    schedule: *const Schedule,
    frames: usize,
}

impl SharedBlock {
    /// # Safety
    ///
    /// The block must not have ended, and must not end while the result is in use.
    pub(crate) unsafe fn schedule<'a>(self) -> &'a Schedule {
        // SAFETY: the plan is alive until the block ends, and until then threads
        // only share its schedule, whose changing parts are atomic.
        unsafe { &*self.schedule }
    }

    /// Runs the node in `slot`. This never panics, even if the node does, so the rest
    /// of the block can always finish.
    ///
    /// # Safety
    ///
    /// - The block must not have ended, and must not end during this call.
    /// - Every input of `slot` must have finished in this block, and that must
    ///   have been made visible to this thread.
    /// - This must be the only call for `slot` in this block.
    pub(crate) unsafe fn run(self, slot: usize) {
        if slot >= self.count {
            return;
        }
        // SAFETY: `slot` is in bounds. Only this call uses the node, and `Node` is
        // `Send`, so it may run on a different thread each time.
        let Some(node) = (unsafe { &mut *self.nodes.add(slot) }) else {
            return;
        };
        // SAFETY: `slot` is in bounds. This borrows single fields, because threads
        // that run later nodes may also be holding references to this list.
        let inputs = unsafe { &(*self.steps.add(slot)).inputs };
        // SAFETY: as above, and only this call uses the input list.
        let input_list = unsafe { &mut (*self.steps.add(slot)).input_list };
        // SAFETY: as above. Other nodes only read this buffer, left or right, after
        // this one has finished.
        let buffer = unsafe { &mut (*self.steps.add(slot)).buffer };
        let Some(output) = buffer.get_mut(self.frames) else {
            return;
        };
        let inputs = inputs.iter().filter_map(|&input| {
            // Inputs always come earlier, so this never overlaps `output`.
            if input >= slot {
                return None;
            }
            // SAFETY: `input` is in bounds, and has finished, so nothing writes to
            // either side of its buffer again in this block.
            let buffer = unsafe { &(*self.steps.add(input)).buffer };
            buffer.get(self.frames)
        });
        node.process(input_list.fill(inputs), output);
    }
}

/// Memory for the list of inputs passed to a node, so that rendering does not
/// have to allocate it.
///
/// The references in it are only valid during [`fill`](Self::fill)'s borrow, so
/// between uses the contents count as uninitialised and are never read.
struct InputList(Box<[MaybeUninit<Stereo<'static>>]>);

impl InputList {
    fn new(len: usize) -> Self {
        Self((0..len).map(|_| MaybeUninit::uninit()).collect())
    }

    /// Lists `inputs`, leaving out any that do not fit.
    fn fill<'a>(&'a mut self, inputs: impl Iterator<Item = Stereo<'a>>) -> &'a [Stereo<'a>] {
        let capacity = self.0.len();
        // `MaybeUninit` has the same layout as its contents, and lifetimes do not
        // affect layout, so a `Stereo<'a>` fits where a `Stereo<'static>` does.
        let first = self.0.as_mut_ptr().cast::<Stereo<'a>>();
        let mut count = 0;
        for input in inputs.take(capacity) {
            // SAFETY: `take` keeps `count` below `capacity`, so this stays inside
            // the box, which `self` borrows exclusively for `'a`. The cast above
            // keeps the pointer aligned.
            unsafe { first.add(count).write(input) };
            count += 1;
        }
        // SAFETY: the first `count` entries were written above. They stay valid
        // and unchanged for `'a`, because the result keeps `self` borrowed, and both
        // sides of each entry are borrowed for `'a` too.
        unsafe { slice::from_raw_parts(first, count) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: NodeId = NodeId(1);
    const B: NodeId = NodeId(2);
    const C: NodeId = NodeId(3);
    const D: NodeId = NodeId(4);

    fn error(nodes: Vec<(NodeId, Vec<NodeId>)>, output: NodeId) -> Option<CompileError> {
        compile(&GraphSpec { nodes, output }, 64).err()
    }

    #[test]
    fn rejects_cycles_and_missing_nodes() {
        let cycle = GraphSpec {
            nodes: vec![(A, vec![B]), (B, vec![A])],
            output: A,
        };
        assert_eq!(compile(&cycle, 64).err(), Some(CompileError::Cycle));
        let missing = GraphSpec {
            nodes: vec![(A, vec![B])],
            output: A,
        };
        assert_eq!(
            compile(&missing, 64).err(),
            Some(CompileError::MissingNode(B))
        );
    }

    #[test]
    fn rejects_other_broken_graphs() {
        // A node that feeds itself.
        assert_eq!(error(vec![(A, vec![A])], A), Some(CompileError::Cycle));
        // A cycle that the output does not use.
        assert_eq!(
            error(vec![(A, vec![]), (B, vec![C]), (C, vec![B])], A),
            Some(CompileError::Cycle)
        );
        // An output that does not exist.
        assert_eq!(error(vec![], A), Some(CompileError::MissingNode(A)));
        assert_eq!(
            error(vec![(A, vec![]), (A, vec![])], A),
            Some(CompileError::DuplicateNode(A))
        );
    }

    #[test]
    fn puts_every_node_after_its_inputs() {
        // Listed backwards, with two routes from A to D.
        let spec = GraphSpec {
            nodes: vec![(D, vec![B, C]), (C, vec![A]), (B, vec![A]), (A, vec![])],
            output: D,
        };
        let plan = compile(&spec, 64).unwrap();
        let order: Vec<_> = plan.ids().collect();
        assert_eq!(order.len(), 4);
        for (id, inputs) in &spec.nodes {
            let place = |id| order.iter().position(|other| *other == id).unwrap();
            assert!(inputs.iter().all(|input| place(*input) < place(*id)));
        }
    }

    #[test]
    fn keeps_what_workers_need_to_know() {
        // Slots are A, B, C, D. D reads A twice.
        let spec = GraphSpec {
            nodes: vec![
                (A, vec![]),
                (B, vec![]),
                (D, vec![A, C, A]),
                (C, vec![A, B]),
            ],
            output: D,
        };
        let mut plan = compile(&spec, 64).unwrap();
        assert_eq!(plan.ids().collect::<Vec<_>>(), [A, B, C, D]);
        plan.share(&mut [], 64);
        let schedule = &mut plan.schedule;
        assert_eq!(schedule.sources, 2);
        let mut readers: Vec<_> = schedule.readers.iter().map(|r| r.to_vec()).collect();
        readers.iter_mut().for_each(|r| r.sort());
        assert_eq!(readers, [vec![2, 3, 3], vec![2], vec![3], vec![]]);
        let numbers = |list: &mut [AtomicUsize]| -> Vec<_> {
            list.iter_mut().map(|n| *n.get_mut()).collect()
        };
        assert_eq!(numbers(&mut schedule.waiting), [0, 0, 2, 3]);
        assert_eq!(numbers(&mut schedule.ready), [0, 1, EMPTY, EMPTY]);
    }

    #[test]
    fn compiles_a_very_long_chain() {
        let count = if cfg!(miri) { 100 } else { 100_000 };
        let nodes = (0..count)
            .map(|i| {
                (
                    NodeId(i),
                    (i > 0).then(|| NodeId(i - 1)).into_iter().collect(),
                )
            })
            .collect();
        let output = NodeId(count - 1);
        assert!(compile(&GraphSpec { nodes, output }, 1).is_ok());
    }
}
