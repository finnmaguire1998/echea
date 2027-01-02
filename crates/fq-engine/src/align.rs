//! Holds a track's sound back, so that it stays in time with a track whose effects delay
//! theirs.

use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};

/// How long a change takes.
const FADE_SECONDS: f64 = 0.01;
/// How many samples are kept.
const KEPT: usize = Align::MOST_WAIT as usize;

struct Shared {
    /// The latest request: its number, and then the wait in the last 32 bits. Every one is
    /// different, so an old answer is never taken for an answer to a new one.
    wanted: AtomicU64,
    /// The latest request that has been carried out.
    reached: AtomicU64,
    silent: AtomicBool,
}

fn wait_of(request: u64) -> usize {
    // The cut leaves the last 32 bits, which are the wait.
    (request as u32).min(Align::MOST_WAIT) as usize
}

/// Controls an [`Align`] from another thread.
pub struct AlignControls {
    shared: Arc<Shared>,
}

impl AlignControls {
    /// Changes the wait with a fade. Never busy.
    pub fn set_wait(&self, samples: u32) {
        let wait = samples.min(Align::MOST_WAIT);
        // Relaxed: this value stands alone. An error means that nothing is new.
        let _ = (self.shared.wanted).try_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
            let number = (last >> 32).wrapping_add(1);
            (wait_of(last) != wait as usize).then_some(number << 32 | u64::from(wait))
        });
    }

    /// Whether the last wait asked for has been reached, and its fade has been played.
    pub fn is_settled(&self) -> bool {
        // Relaxed: these values stand alone, and each request has its own number.
        let wanted = self.shared.wanted.load(Ordering::Relaxed);
        self.shared.reached.load(Ordering::Relaxed) == wanted
    }

    /// Whether nothing but silence is left inside.
    pub fn is_silent(&self) -> bool {
        // Relaxed: this value stands alone.
        self.shared.silent.load(Ordering::Relaxed)
    }
}

/// A change from one wait to another.
struct Change {
    request: u64,
    /// The wait before.
    from: usize,
    /// How many samples of the fade have been played.
    done: usize,
}

/// Holds sound back. It reads one node.
///
/// It always keeps the last samples, so it can fade from any wait to any other at once.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct Align {
    shared: Arc<Shared>,
    /// The last samples that came in, for the left and for the right.
    kept: [Vec<f32>; 2],
    /// Where the oldest sample is, which the next one replaces.
    next: usize,
    /// How many of the last samples count, up to `KEPT`. Any before those are silence.
    known: usize,
    wait: usize,
    change: Option<Change>,
    /// How many samples a fade takes, which is never 0.
    fade: usize,
    /// How many samples of silence came in last, up to `KEPT`.
    quiet: usize,
}

impl Align {
    /// The longest wait, in samples: about 0.17 s at 48 kHz. A longer one counts as this.
    pub const MOST_WAIT: u32 = 8_192;

    /// Begins with this wait, with no fade.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // Without controls, it could never change.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, wait: u32) -> (Align, AlignControls) {
        check_sample_rate(sample_rate);
        let wait = wait.min(Self::MOST_WAIT);
        let shared = Arc::new(Shared {
            wanted: AtomicU64::new(wait.into()),
            reached: AtomicU64::new(wait.into()),
            silent: AtomicBool::new(true),
        });
        let kept = [(); 2].map(|()| {
            let mut side = vec![0.0; KEPT];
            // The system only finds the memory when it is first written to, which can be
            // slow. So write to it here. `black_box` stops the compiler from leaving this out.
            black_box(side.as_mut_slice()).fill(0.0);
            side
        });
        let align = Align {
            shared: Arc::clone(&shared),
            kept,
            next: 0,
            known: 0,
            wait: wait as usize,
            change: None,
            fade: ((FADE_SECONDS * sample_rate).round() as usize).max(1),
            quiet: KEPT,
        };
        (align, AlignControls { shared })
    }

    /// Plays samples while the wait stays the same. All of these have the same length, which
    /// is at most `KEPT`.
    fn copy(&mut self, input: [&[f32]; 2], output: [&mut [f32]; 2]) {
        let frames = input[0].len();
        for ((kept, input), output) in self.kept.iter_mut().zip(input).zip(output) {
            // The first ones came in before. The rest are in the input.
            let (old, new) = output.split_at_mut(self.wait.min(frames));
            let from = (self.next + KEPT - self.wait) % KEPT;
            let (before, after) = old.split_at_mut(old.len().min(KEPT - from));
            before.copy_from_slice(&kept[from..][..before.len()]);
            after.copy_from_slice(&kept[..after.len()]);
            let forgotten = self.wait.saturating_sub(self.known).min(old.len());
            old[..forgotten].fill(0.0);
            new.copy_from_slice(&input[..new.len()]);

            let (before, after) = input.split_at(frames.min(KEPT - self.next));
            kept[self.next..][..before.len()].copy_from_slice(before);
            kept[..after.len()].copy_from_slice(after);
        }
        self.next = (self.next + frames) % KEPT;
        self.known = (self.known + frames).min(KEPT);
    }

    /// Plays one sample, and moves on with a change.
    fn step(&mut self, input: [f32; 2]) -> [f32; 2] {
        let (next, known) = (self.next, self.known);
        let late = |kept: &[f32], now, wait| match wait {
            0 => now,
            _ if wait > known => 0.0,
            // This is read before the new sample replaces the oldest.
            _ => kept[(next + KEPT - wait) % KEPT],
        };
        let mut output = [0.0; 2];
        for ((output, kept), now) in output.iter_mut().zip(&mut self.kept).zip(input) {
            *output = late(kept, now, self.wait);
            if let Some(change) = &self.change {
                let from = late(kept, now, change.from);
                let share = (change.done + 1) as f32 / self.fade as f32;
                // Exact at the end, even if the old sound is not a number.
                if change.done + 1 < self.fade {
                    *output = from + (*output - from) * share;
                }
            }
            kept[next] = now;
        }
        self.next = (next + 1) % KEPT;
        self.known = (known + 1).min(KEPT);
        if let Some(change) = &mut self.change {
            change.done += 1;
        }
        output
    }

    /// Ends a fade that is over, and starts the next if another wait is wanted.
    fn follow(&mut self, wanted: u64) {
        if let Some(change) = self.change.take_if(|change| change.done >= self.fade) {
            // Relaxed: this value stands alone.
            self.shared.reached.store(change.request, Ordering::Relaxed);
        }
        if self.change.is_some() {
            return;
        }
        let wait = wait_of(wanted);
        if wait != self.wait {
            self.change = Some(Change {
                request: wanted,
                from: self.wait,
                done: 0,
            });
            self.wait = wait;
        } else {
            // Relaxed: this value stands alone.
            self.shared.reached.store(wanted, Ordering::Relaxed);
        }
    }
}

impl Node for Align {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        // Relaxed: this value stands alone.
        let wanted = self.shared.wanted.load(Ordering::Relaxed);
        let StereoMut { left, right } = output;
        let frames = left.len().min(right.len());
        let silence = Stereo {
            left: &[],
            right: &[],
        };
        let input = inputs.first().copied().unwrap_or(silence);
        let whole = input.left.len() >= frames && input.right.len() >= frames;

        let mut at = 0;
        while at < frames {
            self.follow(wanted);
            if self.change.is_none() && whole {
                let end = frames.min(at + KEPT);
                self.copy(
                    [&input.left[at..end], &input.right[at..end]],
                    [&mut left[at..end], &mut right[at..end]],
                );
                at = end;
            } else {
                // Missing sound is silence.
                let sample = [input.left, input.right];
                let sample = sample.map(|side| side.get(at).copied().unwrap_or(0.0));
                [left[at], right[at]] = self.step(sample);
                at += 1;
            }
        }
        // The last sample may have ended a fade.
        self.follow(wanted);

        // Counted from the end, so this stops at once while there is sound.
        let sides = [input.left, input.right].map(|side| {
            let side = &side[..side.len().min(frames)];
            let sound = side.iter().rposition(|sample| *sample != 0.0);
            sound.map_or(usize::MAX, |last| frames - 1 - last)
        });
        let quiet = sides[0].min(sides[1]);
        self.quiet = if quiet == usize::MAX {
            self.quiet.saturating_add(frames).min(KEPT)
        } else {
            quiet.min(KEPT)
        };
        let silent = self.quiet >= KEPT;
        // Relaxed: this value stands alone.
        self.shared.silent.store(silent, Ordering::Relaxed);
    }

    fn silence(&mut self) {
        // Quick, because it leaves the old sound where it is. A song can have hundreds of these.
        self.known = 0;
        self.quiet = KEPT;
        // Relaxed: this value stands alone.
        self.shared.silent.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::engine::tests::heap_calls;

    const RATE: f64 = 48_000.0;
    /// How many samples a fade takes.
    const FADE: usize = 480;

    /// Plays one block, and checks that it never uses the heap. The right side is the left
    /// one upside down.
    fn play(align: &mut Align, input: &[f32]) -> Vec<f32> {
        let below: Vec<_> = input.iter().map(|sample| -sample).collect();
        // Old samples, to show that all of them are replaced.
        let (mut left, mut right) = (vec![9.0; input.len()], vec![9.0; input.len()]);
        let calls = heap_calls(|| {
            let input = Stereo {
                left: input,
                right: &below,
            };
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            align.process(&[input], output);
        });
        assert_eq!(calls, 0);
        assert!(left.iter().zip(&right).all(|(left, right)| *left == -right));
        left
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }

        /// Often one of the edges.
        fn wait(&mut self) -> u32 {
            match self.below(4) {
                0 => 0,
                1 => Align::MOST_WAIT,
                _ => self.below(u64::from(Align::MOST_WAIT) + 1) as u32,
            }
        }

        fn noise(&mut self, samples: usize) -> Vec<f32> {
            let mut sample = || self.below(2_001) as f32 / 1_000.0 - 1.0;
            (0..samples).map(|_| sample()).collect()
        }
    }

    #[test]
    fn a_click_comes_out_late_by_exactly_the_wait() {
        for wait in [0, 1, 72, 8_192, 8_193, u32::MAX] {
            // Longer than all that it keeps, too.
            let blocks = [1_000, 1, 64, 256, 9_000];
            for block in blocks.into_iter().take(if cfg!(miri) { 1 } else { 5 }) {
                let (mut align, controls) = Align::new(RATE, wait);
                assert!(controls.is_settled());
                let mut input = vec![0.0; 9_000];
                input[300] = 1.0;
                let blocks = input.chunks(block);
                let output: Vec<_> = blocks.flat_map(|part| play(&mut align, part)).collect();
                let mut expected = vec![0.0; 9_000];
                expected[300 + wait.min(8_192) as usize] = 1.0;
                assert!(output == expected, "{wait} in blocks of {block}");
            }
        }
    }

    #[test]
    fn a_wait_of_0_changes_nothing() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let (mut align, _controls) = Align::new(RATE, 0);
        for _ in 0..if cfg!(miri) { 5 } else { 100 } {
            let frames = random.below(1_001) as usize;
            let sound = random.noise(frames);
            assert_eq!(play(&mut align, &sound), sound);
        }
    }

    #[test]
    fn silence_is_the_same_as_if_only_silence_had_come_in() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let (mut align, controls) = Align::new(RATE, 500);
        let (mut cleared, same) = Align::new(RATE, 500);
        for round in 0..if cfg!(miri) { 5 } else { 2_000 } {
            if random.below(8) == 0 {
                let wait = random.wait();
                controls.set_wait(wait);
                same.set_wait(wait);
            }
            if random.below(8) == 0 {
                align.silence();
                assert!(controls.is_silent());
                for side in &mut cleared.kept {
                    side.fill(0.0);
                }
            }
            let frames = random.below(1_001) as usize;
            let sound = random.noise(frames);
            assert!(
                play(&mut align, &sound) == play(&mut cleared, &sound),
                "{round}"
            );
        }
    }

    #[test]
    fn no_change_clicks_and_the_newest_wait_wins() {
        // A sine of 100 Hz moves by at most this from one sample to the next. During a fade,
        // the sound also moves from one place in it to another. Those are at most 2 apart,
        // and that is spread evenly over the samples of the fade. A little is added for
        // rounding.
        let sine = TAU * 100.0 / RATE;
        let limit = ((sine + 2.0 / FADE as f64) * 1.001) as f32;
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let (mut align, controls) = Align::new(RATE, 0);
        let mut time = 0;
        let mut last = 0.0;
        let mut largest = 0.0_f32;
        let mut busy = 0;
        for _ in 0..if cfg!(miri) { 20 } else { 2_000 } {
            for _ in 0..random.below(3) {
                controls.set_wait(random.wait());
            }
            busy += usize::from(!controls.is_settled());
            let frames = random.below(600) as usize;
            let sound: Vec<_> = (time..time + frames)
                .map(|i| (i as f64 * sine).sin() as f32)
                .collect();
            time += frames;
            for sample in play(&mut align, &sound) {
                largest = largest.max((sample - last).abs());
                last = sample;
            }
        }
        assert!(largest <= limit, "{largest} is over {limit}");
        assert!(busy > if cfg!(miri) { 5 } else { 500 }, "{busy}");

        for _ in 0..if cfg!(miri) { 1 } else { 50 } {
            let wait = random.wait();
            controls.set_wait(random.wait());
            play(&mut align, &[0.0; 100]);
            controls.set_wait(wait);
            // One fade may have to end first.
            play(&mut align, &[0.0; 2 * FADE]);
            assert!(controls.is_settled());
            let sound = random.noise(20_000);
            let output = play(&mut align, &sound);
            let wait = wait as usize;
            assert!(output[wait..] == sound[..20_000 - wait]);
        }
    }

    #[test]
    fn a_fade_takes_10_ms_and_ends_before_the_next() {
        let (mut align, controls) = Align::new(RATE, 0);
        controls.set_wait(150);
        // The same again is nothing new.
        controls.set_wait(150);
        for sample in 1..=FADE {
            assert!(!controls.is_settled(), "at {sample}");
            if sample == 10 {
                // Back again, before the first fade is over.
                controls.set_wait(0);
            }
            play(&mut align, &[1.0]);
        }
        assert!(!controls.is_settled());
        play(&mut align, &[1.0; FADE - 1]);
        assert!(!controls.is_settled());
        play(&mut align, &[1.0]);
        assert!(controls.is_settled());
        // Two requests that cancel out are done once they are seen.
        controls.set_wait(5);
        controls.set_wait(0);
        assert!(!controls.is_settled());
        play(&mut align, &[1.0]);
        assert!(controls.is_settled());
    }

    #[test]
    fn it_says_when_only_silence_is_left() {
        for wait in [0, 72, 8_192] {
            let (mut align, controls) = Align::new(RATE, wait);
            assert!(controls.is_silent());
            play(&mut align, &[0.0; 10]);
            assert!(controls.is_silent());
            play(&mut align, &[0.0, 0.5, 0.0, 0.0]);
            assert!(!controls.is_silent());
            play(&mut align, &[0.0; 8_189]);
            assert!(!controls.is_silent());
            play(&mut align, &[0.0]);
            assert!(controls.is_silent());
            assert!(play(&mut align, &[0.0; 9_000]).iter().all(|s| *s == 0.0));
        }
    }

    #[test]
    fn it_copes_without_an_input() {
        let (mut align, controls) = Align::new(RATE, 3);
        play(&mut align, &[0.5; 10]);
        let (mut left, mut right) = ([9.0; 9_000], [9.0; 9_000]);
        let output = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        assert_eq!(heap_calls(|| align.process(&[], output)), 0);
        assert_eq!(
            (left[..3].to_vec(), right[..3].to_vec()),
            (vec![0.5; 3], vec![-0.5; 3])
        );
        assert!(left[3..].iter().chain(&right[3..]).all(|s| *s == 0.0));
        assert!(controls.is_silent());
    }
}
