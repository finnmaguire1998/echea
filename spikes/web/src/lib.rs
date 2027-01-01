//! The engine as plain functions, for a browser's audio thread to call.
//!
//! One thread does everything here, so the engine and its controls live together.
//! There is no function to free a synth: closing the page frees all its memory.

use fq_engine::engine::{Controller, Engine};
use fq_engine::nodes::{Synth, SynthKeys};
use fq_engine::plan::{GraphSpec, NodeId, compile};

/// How many samples a browser asks for at a time.
pub const FRAMES: usize = 128;

/// An engine that plays one synth.
pub struct WebSynth {
    engine: Engine,
    /// Kept because the engine expects its other half to exist.
    _controller: Controller,
    keys: SynthKeys,
    /// The left. The page plays it on both sides, and the synth makes both the same.
    output: [f32; FRAMES],
    right: [f32; FRAMES],
}

/// Creates a synth. This allocates, so call it before the sound starts.
///
/// # Panics
///
/// Panics unless the sample rate is a positive number.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub extern "C" fn synth_create(sample_rate: f64) -> *mut WebSynth {
    let id = NodeId(0);
    let graph = GraphSpec {
        nodes: vec![(id, Vec::new())],
        output: id,
    };
    let plan = compile(&graph, FRAMES).expect("a graph of one node is valid");
    let (synth, keys) = Synth::new(sample_rate);
    let (engine, mut controller) = Engine::new(FRAMES);
    controller
        .submit(plan, vec![(id, Box::new(synth))])
        .expect("a new engine accepts a plan");
    Box::into_raw(Box::new(WebSynth {
        engine,
        _controller: controller,
        keys,
        output: [0.0; FRAMES],
        right: [0.0; FRAMES],
    }))
}

/// Where [`synth_render`] puts its [`FRAMES`] samples. This never changes.
///
/// # Safety
///
/// `synth` must come from [`synth_create`].
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn synth_output(synth: *const WebSynth) -> *const f32 {
    // SAFETY: the caller promises that `synth` is valid, and synths are never freed.
    unsafe { (&raw const (*synth).output).cast() }
}

/// Presses a key from the next block. Returns whether there was room for it. If
/// not, try again after the next block.
///
/// # Safety
///
/// `synth` must come from [`synth_create`], and nothing else may be using it.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn synth_note_on(synth: *mut WebSynth, note: u8, velocity: u8) -> bool {
    // SAFETY: the caller promises that `synth` is valid and not in use.
    let synth = unsafe { &mut *synth };
    synth.keys.note_on(note, velocity).is_ok()
}

/// Releases a key from the next block. Returns whether there was room, as in
/// [`synth_note_on`].
///
/// # Safety
///
/// `synth` must come from [`synth_create`], and nothing else may be using it.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn synth_note_off(synth: *mut WebSynth, note: u8) -> bool {
    // SAFETY: the caller promises that `synth` is valid and not in use.
    let synth = unsafe { &mut *synth };
    synth.keys.note_off(note).is_ok()
}

/// Renders the next [`FRAMES`] samples.
///
/// # Safety
///
/// `synth` must come from [`synth_create`], and nothing else may be using it or
/// its output.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn synth_render(synth: *mut WebSynth) {
    // SAFETY: the caller promises that `synth` is valid and not in use.
    let synth = unsafe { &mut *synth };
    synth.engine.render(&mut synth.output, &mut synth.right);
}

#[cfg(test)]
mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    use super::*;

    /// Counts how often each thread uses the heap.
    struct CountingAllocator;

    thread_local! {
        static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
    }

    // SAFETY: every call goes to the system allocator unchanged.
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            HEAP_CALLS.set(HEAP_CALLS.get() + 1);
            // SAFETY: the caller keeps the rules of `alloc`.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            HEAP_CALLS.set(HEAP_CALLS.get() + 1);
            // SAFETY: the caller keeps the rules of `dealloc`.
            unsafe { System.dealloc(pointer, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    /// Renders some blocks and returns the loudest sample.
    fn peak(synth: *mut WebSynth, blocks: usize) -> f32 {
        let mut peak = 0.0_f32;
        for _ in 0..blocks {
            // SAFETY: `synth` came from `synth_create`, and only this thread uses it.
            let output = unsafe {
                synth_render(synth);
                std::slice::from_raw_parts(synth_output(synth), FRAMES)
            };
            peak = output.iter().fold(peak, |peak, s| peak.max(s.abs()));
        }
        peak
    }

    #[test]
    fn a_note_sounds_until_it_is_released() {
        let synth = synth_create(48_000.0);
        assert_eq!(peak(synth, 10), 0.0);
        // SAFETY: `synth` came from `synth_create`, and only this thread uses it.
        assert!(unsafe { synth_note_on(synth, 60, 100) });
        assert!(peak(synth, 100) > 0.01);
        // SAFETY: as above.
        assert!(unsafe { synth_note_off(synth, 60) });
        peak(synth, 100);
        assert_eq!(peak(synth, 10), 0.0);
    }

    #[test]
    fn a_full_queue_refuses_notes_until_the_next_block() {
        let synth = synth_create(48_000.0);
        // SAFETY: `synth` came from `synth_create`, and only this thread uses it.
        let press = || unsafe { synth_note_on(synth, 60, 100) };
        assert!((0..1_000).any(|_| !press()));
        peak(synth, 1);
        assert!(press());
    }

    #[test]
    fn playing_never_uses_the_heap() {
        let synth = synth_create(48_000.0);
        let before = HEAP_CALLS.get();
        assert!(before > 0, "the counter must work");
        // SAFETY: `synth` came from `synth_create`, and only this thread uses it.
        unsafe {
            synth_note_on(synth, 60, 100);
            peak(synth, 10);
            synth_note_off(synth, 60);
            peak(synth, 100);
        }
        assert_eq!(HEAP_CALLS.get(), before);
    }
}
