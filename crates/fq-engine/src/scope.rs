//! How a device sends its sound to the screen, for a picture of it.

use std::hint::black_box;
use std::iter;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// How many of the newest samples can be read, which is two turns of the lowest key at 48 kHz.
pub const KEPT: usize = 16_384;
/// The same for a device at a fast rate. See [`Scope::keep_more`].
pub const KEPT_MORE: usize = 65_536;
/// From this rate on, more is kept.
pub const FAST_RATE: f64 = 50_000.0;
/// How many numbers a device can send beside its sound.
pub const NUMBERS: usize = 16;

/// The newest samples of a device before and after what it does, and a few numbers that say
/// where it is, such as how far a filter is open. It only costs anything while someone watches.
/// The device and the screen share one: the audio thread writes, and one other thread watches
/// and reads.
///
/// Nobody ever waits. New samples go over the oldest, so the picture is never behind.
#[derive(Default)]
pub struct Scope {
    watched: AtomicBool,
    /// Three samples in each, as [`pack`] does it: the less memory this takes, the less the
    /// audio thread waits for it. Made when someone first watches, away from that thread. The
    /// length is a power of 2.
    samples: OnceLock<Box<[AtomicU64]>>,
    more: AtomicBool,
    /// How many samples were ever written. It wraps round after thousands of years.
    written: AtomicU64,
    /// The same when someone last started to watch.
    from: AtomicU64,
    /// What they mean is up to the device.
    numbers: [AtomicU32; NUMBERS],
}

impl Scope {
    /// Whether anyone wants to see it. Real-time safe.
    pub fn is_watched(&self) -> bool {
        // Relaxed: this value stands alone.
        self.watched.load(Ordering::Relaxed)
    }

    /// Keeps [`KEPT_MORE`] samples, so that a fast rate has as much time of sound as others. Call
    /// it before anyone watches. Not for the audio thread.
    pub fn keep_more(&self) {
        // Relaxed: this value stands alone.
        self.more.store(true, Ordering::Relaxed);
    }

    /// Adds these samples: before, after, and the whole sound of a device that has more than
    /// goes into those two. Does nothing until someone has watched. Real-time safe. Only one
    /// thread may call it.
    pub fn write(&self, before: &[f32], after: &[f32], whole: &[f32]) {
        let count = before.len().min(after.len()).min(whole.len());
        let samples = before.iter().zip(after).zip(whole);
        self.add(
            count,
            samples.map(|((before, after), whole)| pack([*before, *after, *whole])),
        );
    }

    /// Adds this many silent samples. Real-time safe, as [`write`](Self::write).
    pub fn write_silence(&self, count: usize) {
        self.add(count, iter::repeat_n(0, count));
    }

    fn add(&self, count: usize, samples: impl Iterator<Item = u64>) {
        let Some(ring) = self.samples.get() else {
            return;
        };
        // Relaxed: only this thread changes it.
        let written = self.written.load(Ordering::Relaxed);
        let start = written as usize % ring.len();
        // Relaxed: `written` tells the other thread about them.
        if let Some(places) = ring.get(start..start + count) {
            for (place, sample) in places.iter().zip(samples) {
                place.store(sample, Ordering::Relaxed);
            }
        } else {
            let places = ring[start..].iter().chain(ring.iter().cycle());
            for (place, sample) in places.zip(samples) {
                place.store(sample, Ordering::Relaxed);
            }
        }
        // Release, so that whoever sees the number sees these samples too.
        let written = written.wrapping_add(count as u64);
        self.written.store(written, Ordering::Release);
    }

    /// Sends these numbers in place of the last. Each can be read before the next has arrived,
    /// so none may need another to make sense. Real-time safe.
    pub fn note(&self, numbers: [f32; NUMBERS]) {
        for (place, number) in self.numbers.iter().zip(numbers) {
            // Relaxed: each stands alone.
            place.store(number.to_bits(), Ordering::Relaxed);
        }
    }

    /// Starts or stops watching. What was heard before is forgotten. Not for the audio thread.
    pub fn watch(&self, on: bool) {
        if on {
            // The system hands out memory only once something is written to it, which must not be
            // the audio thread. `black_box` keeps the compiler from leaving these zeros out.
            let empty = || AtomicU64::new(black_box(0));
            // Relaxed: it was set long before.
            let more = self.more.load(Ordering::Relaxed);
            let kept = if more { KEPT_MORE } else { KEPT };
            self.samples
                .get_or_init(|| iter::repeat_with(empty).take(kept).collect());
            if !self.is_watched() {
                // Relaxed: only this thread uses `from`.
                let written = self.written.load(Ordering::Relaxed);
                self.from.store(written, Ordering::Relaxed);
                self.note([0.0; NUMBERS]);
            }
        }
        // Relaxed: the memory is announced by itself, and the rest stands alone.
        self.watched.store(on, Ordering::Relaxed);
    }

    /// Fills both with the newest samples, oldest first. What was not heard yet is silent.
    /// Returns how many samples there ever were, which stands still while the device is not
    /// running.
    pub fn read(&self, before: &mut [f32], after: &mut [f32]) -> u64 {
        before.fill(0.0);
        after.fill(0.0);
        let both = before.iter_mut().rev().zip(after.iter_mut().rev());
        self.newest(both, |(before, after), [b, a, _]| {
            (*before, *after) = (b, a)
        })
    }

    /// The same for the whole sound, of a device that sends it.
    pub fn read_whole(&self, whole: &mut [f32]) -> u64 {
        whole.fill(0.0);
        self.newest(whole.iter_mut().rev(), |place, [_, _, sample]| {
            *place = sample
        })
    }

    /// How many samples can be read, once someone watches.
    pub fn kept(&self) -> usize {
        self.samples.get().map_or(KEPT, |ring| ring.len())
    }

    /// Gives each place a sample, from the newest on.
    fn newest<T>(&self, places: impl Iterator<Item = T>, put: impl Fn(T, [f32; 3])) -> u64 {
        // Acquire: see `add`.
        let written = self.written.load(Ordering::Acquire);
        let Some(ring) = self.samples.get() else {
            return written;
        };
        // Relaxed: only this thread changes it.
        let heard = written.wrapping_sub(self.from.load(Ordering::Relaxed));
        for (back, place) in (1..=heard.min(ring.len() as u64)).zip(places) {
            // Relaxed: see `add`. A writer that laps this reader gives newer samples, which are
            // still whole.
            let at = written.wrapping_sub(back) as usize % ring.len();
            put(place, unpack(ring[at].load(Ordering::Relaxed)));
        }
        written
    }

    /// The last numbers that the device sent. All are 0 before the first.
    pub fn numbers(&self) -> [f32; NUMBERS] {
        // Relaxed: each stands alone.
        let read = |number: &AtomicU32| f32::from_bits(number.load(Ordering::Relaxed));
        self.numbers.each_ref().map(read)
    }
}

/// How many of the last bits of each `f32` are left out. What stays is exact to 1 part in 4,096,
/// which is far finer than any picture, and silence stays silence.
const LEFT_OUT: u32 = 11;
/// How many bits each has.
const BITS: u32 = 32 - LEFT_OUT;

/// Puts three samples into one number, so that they arrive together.
fn pack([before, after, whole]: [f32; 3]) -> u64 {
    let bits = |sample: f32| u64::from(sample.to_bits() >> LEFT_OUT);
    bits(before) << (2 * BITS) | bits(after) << BITS | bits(whole)
}

fn unpack(bits: u64) -> [f32; 3] {
    let sample = |place: u32| f32::from_bits(((bits >> (place * BITS)) as u32) << LEFT_OUT);
    [sample(2), sample(1), sample(0)]
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;
    use crate::engine::tests::heap_calls;

    fn read<const N: usize>(scope: &Scope) -> ([f32; N], [f32; N]) {
        let (mut before, mut after) = ([9.0; N], [9.0; N]);
        scope.read(&mut before, &mut after);
        (before, after)
    }

    #[test]
    fn the_newest_samples_can_be_read_and_older_ones_make_way() {
        let scope = Scope::default();
        scope.write(&[1.0], &[1.0], &[1.0]);
        assert_eq!(read::<2>(&scope), ([0.0; 2], [0.0; 2]), "nobody watched");
        scope.watch(true);
        let calls = heap_calls(|| {
            let sound = [1.0, 2.0, 3.0];
            scope.write(&sound, &sound.map(|sample| -sample), &sound);
            scope.write_silence(1);
            scope.note([5.0; NUMBERS]);
        });
        assert_eq!(calls, 0);
        let expected = ([0.0, 1.0, 2.0, 3.0, 0.0], [0.0, -1.0, -2.0, -3.0, 0.0]);
        assert_eq!(read::<5>(&scope), expected);
        assert_eq!(scope.numbers(), [5.0; NUMBERS]);
        // More than fits, in odd blocks.
        let count = 2 * KEPT + 7;
        // Whole numbers this small lose nothing.
        let long: Vec<f32> = (0..count).map(|i| (i % 4_001) as f32).collect();
        long.chunks(333)
            .for_each(|part| scope.write(part, part, part));
        let (mut before, mut after) = (vec![0.0; KEPT], vec![0.0; KEPT]);
        scope.read(&mut before, &mut after);
        assert_eq!(before, long[count - KEPT..]);
        assert_eq!(after, before);
    }

    #[test]
    fn the_whole_sound_goes_beside_the_two() {
        let scope = Scope::default();
        scope.keep_more();
        scope.watch(true);
        assert_eq!(scope.kept(), KEPT_MORE);
        scope.write(&[1.0, 1.0], &[2.0, 2.0], &[3.0, -4.0]);
        scope.write_silence(1);
        let mut whole = [9.0; 5];
        assert_eq!(scope.read_whole(&mut whole), 3);
        assert_eq!(whole, [0.0, 0.0, 3.0, -4.0, 0.0]);
        // More than fits, in odd blocks.
        let count = KEPT_MORE + 999;
        let long: Vec<f32> = (0..count).map(|i| (i % 4_001) as f32).collect();
        let none = [0.0; 333];
        for part in long.chunks(333) {
            scope.write(&none, &none, part);
        }
        let mut whole = vec![0.0; KEPT_MORE];
        scope.read_whole(&mut whole);
        assert_eq!(whole, long[count - KEPT_MORE..]);
    }

    #[test]
    fn three_samples_fit_in_one_number() {
        for sample in [0.0, -0.0, 1.0, -0.3, 1e-6, -7.7, 1e9] {
            let packed = unpack(pack([sample, 0.0, -sample]));
            let near = |a: f32, b: f32| (a - b).abs() <= b.abs() / 4_096.0;
            assert!(
                near(packed[0], sample) && near(packed[2], -sample),
                "{packed:?}"
            );
            assert_eq!(packed[1], 0.0);
        }
        assert_eq!(unpack(0), [0.0; 3]);
    }

    #[test]
    fn watching_again_starts_afresh() {
        let scope = Scope::default();
        scope.watch(true);
        scope.write(&[1.0; 4], &[1.0; 4], &[1.0; 4]);
        // Watching on changes nothing.
        scope.watch(true);
        assert_eq!(read::<2>(&scope).0, [1.0; 2]);
        scope.watch(false);
        assert!(!scope.is_watched());
        scope.watch(true);
        assert_eq!(read::<2>(&scope).0, [0.0; 2]);
        scope.write(&[2.0], &[2.0], &[2.0]);
        assert_eq!(read::<2>(&scope).0, [0.0, 2.0]);
    }

    #[test]
    fn two_threads_never_see_half_a_sample() {
        // Fewer under Miri, which is very slow.
        let blocks = if cfg!(miri) { 20 } else { 20_000 };
        let scope = Scope::default();
        scope.watch(true);
        thread::scope(|threads| {
            let writing = threads.spawn(|| {
                for block in 0..blocks {
                    let sound = [(block % 4_001) as f32; 64];
                    scope.write(&sound, &sound.map(|sample| -sample), &sound);
                }
            });
            while !writing.is_finished() {
                let (before, after) = read::<256>(&scope);
                assert!(before.iter().zip(after).all(|(a, b)| *a == -b));
            }
        });
        assert_eq!(read::<1>(&scope).0, [((blocks - 1) % 4_001) as f32]);
    }
}
