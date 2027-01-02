//! How far the volume and expression pedals let the sound of a track through.
//!
//! ```text
//! player ─→ swell ─→ effects ─→ channel
//! ```
//!
//! The player works this out, because it hears the pedals and plays what was recorded of them.
//! It writes where the swell goes in each block. Whatever makes the sound of the track applies
//! it there: the player itself, or the pads of a drum rack.

use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering};

use crate::plan::StereoMut;

/// The place of both pedals together, which is one times the other. So this is full level.
pub const FULL_SWELL: u16 = HIGHEST as u16 * HIGHEST as u16;
/// Where a pedal is at full level.
const HIGHEST: u8 = 127;
/// How long it takes to get to a new level.
const GLIDE_SECONDS: f64 = 0.02;
/// An instrument that gave only zeros for this many samples is silent.
const QUIET: usize = 16;

/// How loud this place is, where 1 is full level. This is the curve that the MIDI standard
/// recommends for both pedals: 40 dB for each tenfold.
pub fn swell_gain(place: u16) -> f32 {
    let share = f32::from(place.min(FULL_SWELL)) / f32::from(FULL_SWELL);
    share * share
}

/// Where the volume and expression pedals of a track were left. It outlasts the player, so
/// that another instrument on the same track starts there too.
///
/// Only the player that hears the pedals writes it.
#[derive(Debug)]
pub struct Pedals {
    // Relaxed is enough for both: each stands alone.
    volume: AtomicU8,
    expression: AtomicU8,
}

impl Default for Pedals {
    /// Both at full level.
    fn default() -> Self {
        Self {
            volume: AtomicU8::new(HIGHEST),
            expression: AtomicU8::new(HIGHEST),
        }
    }
}

impl Pedals {
    /// Real-time safe.
    pub(crate) fn set_volume(&self, place: u8) {
        self.volume.store(place.min(HIGHEST), Ordering::Relaxed);
    }

    /// Real-time safe.
    pub(crate) fn set_expression(&self, place: u8) {
        self.expression.store(place.min(HIGHEST), Ordering::Relaxed);
    }

    /// Both together, up to [`FULL_SWELL`]. Real-time safe.
    pub fn place(&self) -> u16 {
        let volume = self.volume.load(Ordering::Relaxed);
        u16::from(volume) * u16::from(self.expression.load(Ordering::Relaxed))
    }
}

/// Where the swell goes in the current block. A player writes it, and what makes the sound
/// reads it later in the same block.
pub(crate) struct SwellPath {
    // Relaxed is enough for all of these: the graph makes sure that a node runs after the
    // ones it reads from, and that it sees what they wrote.
    count: AtomicUsize,
    /// A sample in the block, and the gain that it goes to from there.
    changes: [AtomicU64; Self::MOST],
}

impl SwellPath {
    /// More changes than this in one block are put together. That takes one for each 32 samples
    /// of the longest blocks, and every one of them glides for far longer than that.
    const MOST: usize = 128;

    pub fn new() -> Self {
        let path = Self {
            count: AtomicUsize::new(0),
            changes: std::array::from_fn(|_| AtomicU64::new(0)),
        };
        path.begin(1.0);
        path
    }

    /// Starts a new block at this gain. Real-time safe.
    pub fn begin(&self, gain: f32) {
        self.count.store(0, Ordering::Relaxed);
        self.add(0, gain);
    }

    /// Goes to another gain from this sample on. In order. Real-time safe.
    pub fn add(&self, frame: usize, gain: f32) {
        let count = self.count.load(Ordering::Relaxed);
        // Without room, the last one goes to the latest gain instead.
        let (place, frame) = match self.changes.get(count) {
            Some(place) => (place, frame as u64),
            None => {
                let last = &self.changes[Self::MOST - 1];
                (last, last.load(Ordering::Relaxed) >> 32)
            }
        };
        place.store(frame << 32 | u64::from(gain.to_bits()), Ordering::Relaxed);
        let count = count.saturating_add(1).min(Self::MOST);
        self.count.store(count, Ordering::Relaxed);
    }

    /// Real-time safe.
    fn changes(&self) -> impl Iterator<Item = (usize, f32)> + '_ {
        let count = self.count.load(Ordering::Relaxed);
        self.changes.iter().take(count).map(|change| {
            let bits = change.load(Ordering::Relaxed);
            // The casts only take the two halves apart.
            ((bits >> 32) as usize, f32::from_bits(bits as u32))
        })
    }
}

/// Applies a [`SwellPath`]. Each change glides over 20 ms, so that it never clicks. If the
/// sound was silent just before, it is there at once, so that a note can start at its level.
pub(crate) struct Swell {
    target: f32,
    /// How far each sample moves, and how many are left.
    step: f32,
    left: usize,
    length: usize,
    /// There was no sound just now.
    quiet: bool,
}

impl Swell {
    pub fn new(sample_rate: f64) -> Self {
        Self {
            target: 1.0,
            step: 0.0,
            left: 0,
            length: ((GLIDE_SECONDS * sample_rate).round() as usize).max(1),
            quiet: true,
        }
    }

    /// Real-time safe.
    pub fn apply(&mut self, path: &SwellPath, mut output: StereoMut<'_>) {
        let mut done: usize = 0;
        for (frame, gain) in path.changes() {
            if gain == self.target {
                continue;
            }
            self.go_on(output.take(frame.saturating_sub(done)));
            done = done.max(frame);
            self.go_to(gain);
        }
        self.go_on(output);
    }

    fn go_to(&mut self, gain: f32) {
        // Measured back from the target, so that it is reached exactly.
        let now = self.target - self.step * self.left as f32;
        self.target = gain;
        self.left = if self.quiet { 0 } else { self.length };
        self.step = (gain - now) / self.length as f32;
    }

    fn go_on(&mut self, output: StereoMut<'_>) {
        let StereoMut { left, right } = output;
        let frames = left.len().min(right.len());
        if frames == 0 {
            return;
        }
        let is_zero = |side: &[f32]| side.iter().rev().take(QUIET).all(|sample| *sample == 0.0);
        self.quiet = is_zero(left) && is_zero(right) && (self.quiet || frames >= QUIET);
        // At full level, every sample stays exactly as it is.
        if self.left == 0 && self.target == 1.0 {
            return;
        }
        for (left, right) in left.iter_mut().zip(right) {
            self.left = self.left.saturating_sub(1);
            let gain = self.target - self.step * self.left as f32;
            *left *= gain;
            *right *= gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::heap_calls;

    const RATE: f64 = 48_000.0;
    /// 20 ms.
    const GLIDE: usize = 960;

    /// What is left of a steady sound of 1, in blocks. Each change has its sample.
    fn applied(sound: &[f32], changes: &[(usize, f32)], block: usize) -> Vec<f32> {
        let (path, mut swell) = (SwellPath::new(), Swell::new(RATE));
        let (mut left, mut right) = (sound.to_vec(), sound.to_vec());
        let mut now = 1.0;
        let calls = heap_calls(|| {
            let blocks = left.chunks_mut(block).zip(right.chunks_mut(block));
            for (i, (left, right)) in blocks.enumerate() {
                let start = i * block;
                path.begin(now);
                for (at, gain) in changes {
                    if (start..start + left.len()).contains(at) {
                        path.add(at - start, *gain);
                        now = *gain;
                    }
                }
                swell.apply(&path, StereoMut { left, right });
            }
        });
        assert_eq!(calls, 0);
        assert!(left == right);
        left
    }

    #[test]
    fn the_curve_is_the_standard_one() {
        assert_eq!(swell_gain(FULL_SWELL), 1.0);
        assert_eq!(swell_gain(u16::MAX), 1.0);
        assert_eq!(swell_gain(0), 0.0);
        let pedals = Pedals::default();
        for (volume, expression) in [(127, 127), (64, 127), (127, 64), (64, 64), (1, 1), (90, 3)] {
            pedals.set_volume(volume);
            pedals.set_expression(expression);
            // The standard gives 40 log10(place / 127) dB for each, and adds them.
            let decibels = |place: u8| 40.0 * (f32::from(place) / 127.0).log10();
            let expected = decibels(volume) + decibels(expression);
            let heard = 20.0 * swell_gain(pedals.place()).log10();
            assert!((heard - expected).abs() < 1e-3, "{volume} {expression}");
        }
        pedals.set_volume(200);
        pedals.set_expression(127);
        assert_eq!(pedals.place(), FULL_SWELL);
    }

    #[test]
    fn a_change_glides_over_20_ms_in_blocks_of_any_length() {
        let sound = [1.0; 4_000];
        let whole = applied(&sound, &[(100, 0.25)], 4_000);
        assert!(whole[..100].iter().all(|sample| *sample == 1.0));
        let middle = 1.0 - 0.75 / 2.0;
        assert!((whole[100 + GLIDE / 2 - 1] - middle).abs() < 1e-3);
        assert!(whole[100 + GLIDE - 2] > 0.25);
        assert!(whole[100 + GLIDE - 1..].iter().all(|s| *s == 0.25));
        // As fast as a keyboard can send, all the way up and down.
        let fast: Vec<_> = (0..20).map(|i| (200 + i * 48, (i % 2) as f32)).collect();
        for changes in [&[(100, 0.25)][..], &fast] {
            let whole = applied(&sound, changes, 4_000);
            let steps = whole.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            let most = steps.fold(0.0, f32::max);
            assert!(most < 1.01 / GLIDE as f32, "{most}");
            for block in [1, 7, 256] {
                let parts = applied(&sound, changes, block);
                let close = parts.iter().zip(&whole).all(|(a, b)| (a - b).abs() < 1e-6);
                assert!(close, "blocks of {block}");
            }
        }
    }

    #[test]
    fn a_sound_after_silence_starts_at_its_level() {
        let mut sound = vec![0.0; 2_000];
        sound[1_000..].fill(1.0);
        for at in [0, 500, 1_000] {
            for block in [1, 64, 2_000] {
                let heard = applied(&sound, &[(at, 0.5)], block);
                assert!(heard[1_000..].iter().all(|s| *s == 0.5), "{at} {block}");
            }
        }
        let heard = applied(&sound, &[(1_001, 0.5)], 64);
        assert!(heard[1_001] > 0.99);
    }

    #[test]
    fn at_full_level_nothing_changes() {
        let sound = [0.1, -0.0, f32::MIN_POSITIVE, 7.3, -1.0];
        let heard = applied(&sound, &[(2, 1.0)], 5);
        assert!(
            heard
                .iter()
                .zip(sound)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
    }

    #[test]
    fn too_many_changes_in_a_block_end_at_the_last() {
        let path = SwellPath::new();
        (0..1_000).for_each(|i| path.add(i, i as f32));
        let changes: Vec<_> = path.changes().collect();
        assert_eq!(changes.len(), SwellPath::MOST);
        assert_eq!(changes[0], (0, 1.0));
        assert_eq!(changes[127], (126, 999.0));
        path.begin(0.5);
        assert!(path.changes().eq([(0, 0.5)]));
    }
}
