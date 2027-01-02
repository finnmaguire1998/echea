//! A lock-free ring of sound that passes from one thread to another.
//!
//! [`spsc`](crate::spsc) passes one value at a time. This passes blocks of samples, and its
//! reader can look at any frame that has not been let go of, which resampling needs. Frames
//! are counted from 0 and never start again, so a number always means the same frame.
//!
//! The writer never waits and never writes over anything that is still held. **The audio
//! thread must not drop either half**, because that can free memory.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::spsc::CacheLine;

/// Makes a ring that holds this many frames of 1 or 2 channels. Only this allocates.
pub(crate) fn sound_ring(channels: usize, frames: usize) -> (SoundWriter, SoundReader) {
    let channels = channels.clamp(1, 2);
    let side = || (0..frames.max(1)).map(|_| AtomicU32::new(0)).collect();
    let ring = Arc::new(Ring {
        sides: [
            side(),
            if channels == 2 {
                side()
            } else {
                Box::default()
            },
        ],
        channels,
        let_go: CacheLine(AtomicU64::new(0)),
        written: CacheLine(AtomicU64::new(0)),
        over: AtomicBool::new(false),
    });
    let writer = SoundWriter {
        ring: Arc::clone(&ring),
    };
    (writer, SoundReader { ring })
}

/// Frames from `let_go` up to `written` are held. Only the reader changes `let_go`, and only
/// the writer changes `written` and the samples of frames that are not held.
struct Ring {
    /// The bits of each `f32`. They are atomic so that this needs no unsafe code, which costs
    /// nothing: a relaxed store is an ordinary one.
    sides: [Box<[AtomicU32]>; 2],
    channels: usize,
    let_go: CacheLine<AtomicU64>,
    written: CacheLine<AtomicU64>,
    /// The writer has been dropped.
    over: AtomicBool,
}

impl Ring {
    /// Where a frame is kept.
    fn slot(&self, side: usize, frame: u64) -> Option<&AtomicU32> {
        let side = self.sides.get(side)?;
        side.get(frame.checked_rem(side.len() as u64)? as usize)
    }
}

pub(crate) struct SoundWriter {
    ring: Arc<Ring>,
}

impl SoundWriter {
    /// How many more frames fit now. They still fit later. Real-time safe.
    pub(crate) fn room(&self) -> usize {
        // Relaxed: only this half changes `written`.
        let written = self.ring.written.0.load(Ordering::Relaxed);
        // Acquire pairs with the release in `let_go`, so the reader has finished with every
        // frame that this shows as free.
        let held = written.saturating_sub(self.ring.let_go.0.load(Ordering::Acquire));
        self.ring.sides[0].len().saturating_sub(held as usize)
    }

    /// Adds these frames, or none if they do not all fit, and returns whether it did. Only the
    /// first side of a ring with one channel counts. Real-time safe.
    pub(crate) fn write(&mut self, sides: [&[f32]; 2]) -> bool {
        let sides = &sides[..self.ring.channels];
        let frames = sides.iter().map(|side| side.len()).min().unwrap_or(0);
        self.add(frames, |side, frame| {
            let samples = sides.get(side).and_then(|side| side.get(frame));
            samples.copied().unwrap_or(0.0)
        })
    }

    /// The same, with silence. Real-time safe.
    pub(crate) fn write_silence(&mut self, frames: usize) -> bool {
        self.add(frames, |_, _| 0.0)
    }

    fn add(&mut self, frames: usize, sample: impl Fn(usize, usize) -> f32) -> bool {
        if frames > self.room() {
            return false;
        }
        // Relaxed: only this half changes it.
        let written = self.ring.written.0.load(Ordering::Relaxed);
        for side in 0..self.ring.channels {
            for frame in 0..frames {
                if let Some(slot) = self.ring.slot(side, written + frame as u64) {
                    // Relaxed: the release below publishes it.
                    slot.store(sample(side, frame).to_bits(), Ordering::Relaxed);
                }
            }
        }
        // Release: whoever sees this number also sees the samples.
        let written = written.saturating_add(frames as u64);
        self.ring.written.0.store(written, Ordering::Release);
        true
    }
}

impl Drop for SoundWriter {
    fn drop(&mut self) {
        // Release: whoever sees this also sees everything that was written.
        self.ring.over.store(true, Ordering::Release);
    }
}

pub(crate) struct SoundReader {
    ring: Arc<Ring>,
}

impl SoundReader {
    /// The frames that can be read. Real-time safe.
    pub(crate) fn held(&self) -> Range<u64> {
        // Relaxed: only this half changes it.
        let start = self.ring.let_go.0.load(Ordering::Relaxed);
        // Acquire pairs with the release in `add`.
        start..self.ring.written.0.load(Ordering::Acquire)
    }

    /// One sample of a frame in [`held`](Self::held). Any other may be old or new sound, or
    /// silence if it was never written. Real-time safe.
    pub(crate) fn sample(&self, frame: u64, side: usize) -> f32 {
        // Relaxed: the acquire in `held` made the samples visible.
        let bits = |slot: &AtomicU32| slot.load(Ordering::Relaxed);
        self.ring
            .slot(side, frame)
            .map_or(0.0, |slot| f32::from_bits(bits(slot)))
    }

    /// Gives back every frame before this one. Real-time safe.
    pub(crate) fn let_go(&mut self, before: u64) {
        let held = self.held();
        let before = before.clamp(held.start, held.end);
        // Release tells the writer that this half has finished with them.
        self.ring.let_go.0.store(before, Ordering::Release);
    }

    /// Whether the writer has gone, so that nothing more will come. Look at
    /// [`held`](Self::held) after this.
    pub(crate) fn is_over(&self) -> bool {
        // Acquire pairs with the release in `drop`.
        self.ring.over.load(Ordering::Acquire)
    }

    pub(crate) fn channels(&self) -> usize {
        self.ring.channels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::heap_calls;

    fn all(reader: &SoundReader) -> Vec<f32> {
        let frames = reader.held();
        frames.map(|frame| reader.sample(frame, 0)).collect()
    }

    #[test]
    fn frames_keep_their_numbers_round_the_end() {
        let (mut writer, mut reader) = sound_ring(1, 4);
        let mut next = 0.0;
        for round in 0..10 {
            let block = [next, next + 1.0, next + 2.0];
            next += 3.0;
            assert!(writer.write([&block, &[]]));
            assert_eq!(reader.held(), round * 3..round * 3 + 3);
            assert_eq!(all(&reader), block);
            reader.let_go(round * 3 + 3);
        }
    }

    #[test]
    fn a_block_that_does_not_fit_is_left_out_whole() {
        let (mut writer, mut reader) = sound_ring(1, 4);
        assert!(writer.write([&[1.0, 2.0, 3.0], &[]]));
        assert!(!writer.write([&[4.0, 5.0], &[]]));
        assert_eq!(all(&reader), [1.0, 2.0, 3.0]);
        reader.let_go(1);
        assert!(writer.write([&[4.0, 5.0], &[]]));
        assert_eq!(all(&reader), [2.0, 3.0, 4.0, 5.0]);
        // Nobody can let go of what is not there yet, or take back what they let go of.
        reader.let_go(99);
        assert_eq!(reader.held(), 5..5);
        reader.let_go(0);
        assert_eq!(reader.held(), 5..5);
    }

    #[test]
    fn both_sides_arrive_and_a_short_side_ends_the_block() {
        let (mut writer, reader) = sound_ring(2, 4);
        assert!(writer.write([&[1.0, 2.0], &[-1.0, -2.0]]));
        assert!(writer.write([&[3.0, 4.0], &[-3.0]]));
        assert_eq!(reader.held(), 0..3);
        assert_eq!(reader.sample(1, 1), -2.0);
        assert_eq!(reader.sample(2, 1), -3.0);
        // What is not held is silence, and so is a side that does not exist.
        assert_eq!(reader.sample(3, 0), 0.0);
        assert_eq!(reader.sample(0, 2), 0.0);
    }

    #[test]
    fn silence_is_written_over_old_sound() {
        let (mut writer, mut reader) = sound_ring(1, 4);
        assert!(writer.write([&[1.0; 4], &[]]));
        reader.let_go(4);
        assert!(writer.write_silence(3));
        assert!(!writer.write_silence(2));
        assert_eq!(all(&reader), [0.0; 3]);
    }

    #[test]
    fn the_reader_learns_that_the_writer_has_gone() {
        let (mut writer, reader) = sound_ring(1, 4);
        assert!(writer.write([&[1.0], &[]]));
        assert!(!reader.is_over());
        drop(writer);
        assert!(reader.is_over());
        assert_eq!(all(&reader), [1.0]);
    }

    #[test]
    fn using_it_never_touches_the_heap() {
        let (mut writer, mut reader) = sound_ring(2, 64);
        let calls = heap_calls(|| {
            for frame in 0..100 {
                writer.write([&[0.5; 32], &[0.5; 32]]);
                reader.let_go(frame * 32);
            }
        });
        assert_eq!(calls, 0);
    }

    #[test]
    fn sound_arrives_in_order_across_threads() {
        let frames: u64 = if cfg!(miri) { 300 } else { 300_000 };
        let (mut writer, mut reader) = sound_ring(1, 64);
        let thread = std::thread::spawn(move || {
            let mut next = 0;
            while next < frames {
                let block = [next as f32, (next + 1) as f32, (next + 2) as f32];
                if writer.write([&block, &[]]) {
                    next += 3;
                } else {
                    std::hint::spin_loop();
                }
            }
        });
        while reader.held().start < frames {
            let held = reader.held();
            for frame in held.clone() {
                assert_eq!(reader.sample(frame, 0), frame as f32);
            }
            reader.let_go(held.end);
        }
        thread.join().unwrap();
    }
}
