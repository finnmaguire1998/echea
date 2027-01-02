//! How a device sends its sound to the screen, for a picture of it.

use std::hint::black_box;
use std::iter;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// How many of the newest samples can be read. It is two turns of the lowest key at 192 kHz, and
/// at 48 kHz also when that is tuned down by two octaves.
pub const KEPT: usize = 65_536;
/// How many until a device asks for more with [`Scope::keep_longer`]. Going round in less memory
/// takes the audio thread less time. Both are powers of 2, so that counting may wrap round.
pub const KEPT_AT_FIRST: usize = 16_384;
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
    /// audio thread waits for it. Made when someone first watches, away from that thread.
    samples: OnceLock<Box<[AtomicU64; KEPT]>>,
    /// How many samples were ever written. It wraps round after thousands of years.
    written: AtomicU64,
    /// The same when someone last started to watch.
    from: AtomicU64,
    /// Whether samples go round in the whole of `samples`, and how many had been written when
    /// that began. Until then they go round in the first part of it.
    longer: AtomicBool,
    longer_from: AtomicU64,
    /// What they mean is up to the device.
    numbers: [AtomicU32; NUMBERS],
}

impl Scope {
    /// Whether anyone wants to see it. Real-time safe.
    pub fn is_watched(&self) -> bool {
        // Relaxed: this value stands alone.
        self.watched.load(Ordering::Relaxed)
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

    /// Keeps [`KEPT`] samples from now on, until watching starts again. Before this it is a quarter
    /// of that. Those that were kept stay. Real-time safe. Only for the thread that writes.
    pub fn keep_longer(&self) {
        // Relaxed: see `add`. The other thread may see this with an older or a newer `written`.
        // At worst it then shows a wrong piece of the sound in one picture.
        if !self.longer.load(Ordering::Relaxed) {
            let written = self.written.load(Ordering::Relaxed);
            self.longer_from.store(written, Ordering::Relaxed);
            self.longer.store(true, Ordering::Release);
        }
    }

    fn add(&self, count: usize, samples: impl Iterator<Item = u64>) {
        let Some(ring) = self.samples.get() else {
            return;
        };
        // Relaxed: only this thread changes it.
        let written = self.written.load(Ordering::Relaxed);
        let ring = match self.longer.load(Ordering::Relaxed) {
            true => &ring[..],
            false => &ring[..KEPT_AT_FIRST],
        };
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
            self.samples.get_or_init(|| {
                let ring: Box<[AtomicU64]> = iter::repeat_with(empty).take(KEPT).collect();
                let ring = ring.try_into();
                ring.unwrap_or_else(|_| unreachable!("it has as many as were asked for"))
            });
            if !self.is_watched() {
                // Relaxed: only this thread uses `from`.
                let written = self.written.load(Ordering::Relaxed);
                self.from.store(written, Ordering::Relaxed);
                self.longer.store(false, Ordering::Relaxed);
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

    /// Gives each place a sample, from the newest on.
    fn newest<T>(&self, places: impl Iterator<Item = T>, put: impl Fn(T, [f32; 3])) -> u64 {
        // Acquire: see `add`.
        let written = self.written.load(Ordering::Acquire);
        let Some(ring) = self.samples.get() else {
            return written;
        };
        // Relaxed: only this thread changes it.
        let heard = written.wrapping_sub(self.from.load(Ordering::Relaxed));
        // Acquire: see `keep_longer`.
        let longer = self.longer.load(Ordering::Acquire).then(|| {
            // Relaxed: it was set before `longer`.
            written.wrapping_sub(self.longer_from.load(Ordering::Relaxed))
        });
        // How many of the newest went round in all of it. Older ones are where they were, and
        // none of the last `KEPT_AT_FIRST` has been written over.
        let longer = longer.unwrap_or(0).min(KEPT as u64);
        let kept = longer.max(KEPT_AT_FIRST as u64);
        for (back, place) in (1..=heard.min(kept)).zip(places) {
            // Relaxed: see `add`. A writer that laps this reader gives newer samples, which are
            // still whole.
            let round = if back <= longer { KEPT } else { KEPT_AT_FIRST };
            let at = written.wrapping_sub(back) as usize % round;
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
    use std::{array, thread};

    use super::*;
    use crate::engine::tests::heap_calls;

    fn read<const N: usize>(scope: &Scope) -> ([f32; N], [f32; N]) {
        let (mut before, mut after) = ([9.0; N], [9.0; N]);
        scope.read(&mut before, &mut after);
        (before, after)
    }

    #[test]
    fn it_keeps_longer_without_losing_what_it_has() {
        // Each start is at another place in the memory.
        for start in [0, 5_000, 16_000, 40_000, 70_000] {
            let scope = Scope::default();
            scope.watch(true);
            let mut next = 1;
            let mut add = |count: usize| {
                for _ in 0..count / 100 {
                    // Whole numbers this small are kept exactly.
                    let block: [f32; 100] = array::from_fn(|i| ((next + i) % 4_001) as f32);
                    scope.write(&block, &block, &block);
                    next += 100;
                }
                next
            };
            let check = |next: usize, kept: usize| {
                let mut whole = vec![9.0; KEPT];
                scope.read_whole(&mut whole);
                for (back, sample) in (1..).zip(whole.iter().rev()) {
                    let is_kept = back <= kept && back < next;
                    let real = if is_kept { (next - back) % 4_001 } else { 0 };
                    assert_eq!(*sample, real as f32, "{start}, {next}: {back}");
                }
            };
            check(add(start), KEPT_AT_FIRST);
            scope.keep_longer();
            check(add(0), KEPT_AT_FIRST);
            for round in 1..=9 {
                scope.keep_longer();
                let next = add(10_000);
                check(next, (round * 10_000).clamp(KEPT_AT_FIRST, KEPT));
            }
        }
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
        let count = 2 * KEPT_AT_FIRST + 7;
        // Whole numbers this small lose nothing.
        let long: Vec<f32> = (0..count).map(|i| (i % 4_001) as f32).collect();
        long.chunks(333)
            .for_each(|part| scope.write(part, part, part));
        let (mut before, mut after) = (vec![0.0; KEPT_AT_FIRST], vec![0.0; KEPT_AT_FIRST]);
        scope.read(&mut before, &mut after);
        assert!(before == long[count - KEPT_AT_FIRST..]);
        assert!(after == before);
    }

    #[test]
    fn the_whole_sound_goes_beside_the_two() {
        let scope = Scope::default();
        scope.watch(true);
        scope.keep_longer();
        scope.write(&[1.0, 1.0], &[2.0, 2.0], &[3.0, -4.0]);
        scope.write_silence(1);
        let mut whole = [9.0; 5];
        assert_eq!(scope.read_whole(&mut whole), 3);
        assert_eq!(whole, [0.0, 0.0, 3.0, -4.0, 0.0]);
        // More than fits, in odd blocks.
        let count = KEPT + 999;
        let long: Vec<f32> = (0..count).map(|i| (i % 4_001) as f32).collect();
        let none = [0.0; 333];
        for part in long.chunks(333) {
            scope.write(&none, &none, part);
        }
        let mut whole = vec![0.0; KEPT];
        scope.read_whole(&mut whole);
        assert!(whole == long[count - KEPT..]);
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
