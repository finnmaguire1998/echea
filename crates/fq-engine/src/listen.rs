//! Ways to listen to the final sound, as on other things, without changing the song.
//!
//! This is only for what comes out of the speakers. Export makes a sound of its own, which
//! never asks for any of it.
//!
//! The phone, laptop and small speaker are examples of the kind, made from a few filters.
//! They are not copies of any product, and no device was measured to make them.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

use crate::channel::{Glide, samples, within_full_level};

/// How long a change takes.
const SWITCH_SECONDS: f64 = 0.01;
/// [`Listening::Quiet`] turns the sound down by 24 dB.
const QUIET: f32 = 0.063_095_73;
/// Dim turns it down by 20 dB.
const DIM: f32 = 0.1;
/// Smaller than this, what a filter remembers is silence. Numbers near 0 are slow to work
/// with on some processors.
const FORGOTTEN: f64 = 1e-20;

// Each makes its choice about as loud as Normal, for music that is the same on both sides.
const PHONE_GAIN: f32 = 1.46;
const LAPTOP_GAIN: f32 = 1.184;
const SMALL_GAIN: f32 = 1.254;

/// How the final sound is listened to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listening {
    /// As it is.
    #[default]
    Normal,
    /// Like the speaker of a phone: one side, and no bass.
    Phone,
    /// Like the speakers of a laptop: little bass.
    Laptop,
    /// Like one small speaker: one side, and some bass and top missing.
    SmallSpeaker,
    /// Both sides together.
    Mono,
    /// Turned down, to hear what still comes through.
    Quiet,
}

impl Listening {
    /// Every choice, as a menu lists them.
    pub const ALL: [Listening; 6] = [
        Self::Normal,
        Self::Phone,
        Self::Laptop,
        Self::SmallSpeaker,
        Self::Mono,
        Self::Quiet,
    ];

    pub(crate) fn from_number(number: u8) -> Self {
        Self::ALL
            .get(usize::from(number))
            .copied()
            .unwrap_or_default()
    }
}

/// A second-order filter, as in the common "Audio EQ Cookbook" formulas.
#[derive(Clone, Copy)]
struct Biquad {
    /// What goes in, now and one and two samples ago.
    b: [f64; 3],
    /// What came out one and two samples ago.
    a: [f64; 2],
    /// What is remembered for each side.
    memory: [[f64; 2]; 2],
}

impl Biquad {
    /// Leaves the sound as it is.
    const NONE: Self = Self {
        b: [1.0, 0.0, 0.0],
        a: [0.0; 2],
        memory: [[0.0; 2]; 2],
    };

    /// Lets through what is above `hertz`, or below it.
    fn new(sample_rate: f64, hertz: f64, above: bool) -> Self {
        // Too near half the sample rate, the formulas break down.
        let turn = TAU * hertz.min(sample_rate * 0.45) / sample_rate;
        let (sin, cos) = turn.sin_cos();
        // Flat up to the corner, without a bump.
        let alpha = sin * FRAC_1_SQRT_2;
        let b = if above {
            [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0]
        } else {
            [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0]
        };
        let scale = 1.0 + alpha;
        Self {
            b: b.map(|b| b / scale),
            a: [-2.0 * cos / scale, (1.0 - alpha) / scale],
            ..Self::NONE
        }
    }

    fn next(&mut self, side: usize, input: f64) -> f64 {
        let memory = &mut self.memory[side];
        let output = self.b[0] * input + memory[0];
        memory[0] = self.b[1] * input - self.a[0] * output + memory[1];
        memory[1] = self.b[2] * input - self.a[1] * output;
        for value in memory {
            if value.abs() < FORGOTTEN {
                *value = 0.0;
            }
        }
        output
    }
}

/// One choice, with what its filters remember.
#[derive(Clone, Copy)]
struct Path {
    choice: Listening,
    filters: [Biquad; 3],
    gain: f32,
}

impl Path {
    fn new(sample_rate: f64, choice: Listening) -> Self {
        let low_cut = |hertz| Biquad::new(sample_rate, hertz, true);
        let high_cut = |hertz| Biquad::new(sample_rate, hertz, false);
        let (filters, gain) = match choice {
            Listening::Phone => (
                [low_cut(450.0), low_cut(450.0), high_cut(7_000.0)],
                PHONE_GAIN,
            ),
            Listening::Laptop => (
                [low_cut(180.0), low_cut(180.0), high_cut(13_000.0)],
                LAPTOP_GAIN,
            ),
            Listening::SmallSpeaker => (
                [low_cut(120.0), low_cut(120.0), high_cut(8_000.0)],
                SMALL_GAIN,
            ),
            Listening::Quiet => ([Biquad::NONE; 3], QUIET),
            Listening::Normal | Listening::Mono => ([Biquad::NONE; 3], 1.0),
        };
        Self {
            choice,
            filters,
            gain,
        }
    }

    fn next(&mut self, [left, right]: [f32; 2]) -> [f32; 2] {
        let one = matches!(
            self.choice,
            Listening::Phone | Listening::SmallSpeaker | Listening::Mono
        );
        let sides = if one {
            [(left + right) * 0.5; 2]
        } else {
            [left, right]
        };
        match self.choice {
            // Exactly as it came, even -0.0.
            Listening::Normal | Listening::Mono => sides,
            Listening::Quiet => sides.map(|side| side * self.gain),
            Listening::Phone | Listening::Laptop | Listening::SmallSpeaker => {
                let mut out = [0.0; 2];
                for (side, (out, input)) in out.iter_mut().zip(sides).enumerate() {
                    let filtered = self
                        .filters
                        .iter_mut()
                        .fold(f64::from(input), |x, filter| filter.next(side, x));
                    // Filters and the gain can lift a peak past full level.
                    *out = within_full_level(filtered as f32 * self.gain);
                }
                out
            }
        }
    }
}

/// Applies the choice to the final sound. A change fades from the old to the new over 10 ms.
pub(crate) struct Listener {
    sample_rate: f64,
    now: Path,
    /// What it is changing to.
    next: Option<Path>,
    /// How many samples of the change have passed.
    faded: usize,
    length: usize,
    dim: Glide<1>,
}

impl Listener {
    pub(crate) fn new(sample_rate: f64) -> Self {
        Self {
            sample_rate,
            now: Path::new(sample_rate, Listening::Normal),
            next: None,
            faded: 0,
            length: samples(SWITCH_SECONDS, sample_rate),
            dim: Glide::new(sample_rate, [1.0]),
        }
    }

    /// Applies the choice to the next block. It never allocates.
    pub(crate) fn process(
        &mut self,
        choice: Listening,
        dim: bool,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let dim = if dim { DIM } else { 1.0 };
        if [dim] != self.dim.target() {
            self.dim.go_to([dim]);
        }
        for (left, right) in left.iter_mut().zip(right) {
            // A change that is under way finishes before the next begins.
            if self.next.is_none() && choice != self.now.choice {
                self.next = Some(Path::new(self.sample_rate, choice));
                self.faded = 0;
            }
            let input = [*left, *right];
            let mut out = self.now.next(input);
            if let Some(next) = &mut self.next {
                let new = next.next(input);
                self.faded += 1;
                let share = self.faded as f32 / self.length as f32;
                out = [0, 1].map(|side| out[side] + (new[side] - out[side]) * share);
                if self.faded >= self.length {
                    self.now = *next;
                    self.next = None;
                }
            }
            let [dim] = self.dim.next();
            (*left, *right) = (out[0] * dim, out[1] * dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::heap_calls;

    const RATE: f64 = 48_000.0;

    /// A sine, on each side at its own level.
    fn tone(hertz: f64, frames: usize, [left, right]: [f32; 2]) -> (Vec<f32>, Vec<f32>) {
        let wave = |i| (TAU * hertz * i as f64 / RATE).sin() as f32;
        (
            (0..frames).map(|i| wave(i) * left).collect(),
            (0..frames).map(|i| wave(i) * right).collect(),
        )
    }

    fn hear(
        listener: &mut Listener,
        choice: Listening,
        dim: bool,
        (mut left, mut right): (Vec<f32>, Vec<f32>),
    ) -> (Vec<f32>, Vec<f32>) {
        for (left, right) in left.chunks_mut(64).zip(right.chunks_mut(64)) {
            let calls = heap_calls(|| listener.process(choice, dim, left, right));
            assert_eq!(calls, 0);
        }
        (left, right)
    }

    /// The highest level once the change and the filters have settled.
    fn level(choice: Listening, dim: bool, hertz: f64, sides: [f32; 2]) -> [f32; 2] {
        let mut listener = Listener::new(RATE);
        let out = hear(&mut listener, choice, dim, tone(hertz, 48_000, sides));
        [out.0, out.1].map(|side| side[24_000..].iter().fold(0.0_f32, |m, s| m.max(s.abs())))
    }

    fn close(value: f32, to: f32) -> bool {
        (value - to).abs() < to * 0.03 + 0.001
    }

    #[test]
    fn normal_leaves_every_sample_exactly_as_it_was() {
        let mut listener = Listener::new(RATE);
        let mut sound = tone(997.0, 4_000, [0.7, -0.3]);
        sound.0[5] = -0.0;
        let out = hear(&mut listener, Listening::Normal, false, sound.clone());
        let bits = |side: &[f32]| side.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&out.0), bits(&sound.0));
        assert_eq!(bits(&out.1), bits(&sound.1));
    }

    #[test]
    fn mono_quiet_and_dim_change_the_level_and_the_sides() {
        let [left, right] = level(Listening::Mono, false, 1_000.0, [0.6, 0.2]);
        assert!(close(left, 0.4) && left == right, "{left} {right}");
        let [left, right] = level(Listening::Mono, false, 1_000.0, [0.5, -0.5]);
        assert_eq!([left, right], [0.0; 2]);
        let [left, right] = level(Listening::Quiet, false, 1_000.0, [0.5, 0.25]);
        assert!(close(left, 0.5 * QUIET) && close(right, 0.25 * QUIET));
        let [left, _] = level(Listening::Normal, true, 1_000.0, [0.5, 0.5]);
        assert!(close(left, 0.05), "{left}");
        let [left, _] = level(Listening::Quiet, true, 1_000.0, [0.5, 0.5]);
        assert!(close(left, 0.5 * QUIET * DIM), "{left}");
    }

    #[test]
    fn the_small_speakers_lose_the_bass_and_keep_the_middle() {
        use Listening::{Laptop, Phone, SmallSpeaker};
        let at = |choice, hertz| level(choice, false, hertz, [0.2, 0.2])[0];
        for (choice, deep, gain) in [
            (Phone, 100.0, PHONE_GAIN),
            (Laptop, 40.0, LAPTOP_GAIN),
            (SmallSpeaker, 30.0, SMALL_GAIN),
        ] {
            assert!(at(choice, deep) < 0.2 * gain * 0.08, "{choice:?}");
            assert!(at(choice, 2_000.0) > 0.2 * gain * 0.9, "{choice:?}");
            assert!(at(choice, 20_000.0) < 0.2 * gain * 0.5, "{choice:?}");
        }
        // A phone has one speaker, and a laptop two.
        let [left, right] = level(Phone, false, 2_000.0, [0.2, 0.0]);
        assert!(left == right && left > 0.0);
        let [left, right] = level(Laptop, false, 2_000.0, [0.2, 0.0]);
        assert!(left > 0.0 && right == 0.0);
    }

    #[test]
    fn nothing_passes_full_level() {
        for choice in Listening::ALL {
            for hertz in [120.0, 450.0, 2_000.0, 7_000.0] {
                let [left, right] = level(choice, false, hertz, [1.0, 1.0]);
                assert!(left <= 1.0 && right <= 1.0, "{choice:?} {hertz}");
            }
        }
    }

    #[test]
    fn every_change_fades_and_never_jumps() {
        // A low tone moves little from one sample to the next.
        let mut listener = Listener::new(RATE);
        let mut last = 0.0;
        let sound = tone(200.0, 96_000, [0.5, 0.5]).0;
        for (place, block) in sound.chunks(240).enumerate() {
            // Changes come faster than one can finish, too.
            let choice = Listening::ALL[place / 3 % Listening::ALL.len()];
            let dim = place % 7 < 3;
            let out = hear(&mut listener, choice, dim, (block.to_vec(), block.to_vec()));
            for sample in out.0 {
                assert!((sample - last).abs() < 0.05, "{choice:?} {last} {sample}");
                last = sample;
            }
        }
    }

    #[test]
    fn a_filter_falls_silent_after_the_sound() {
        let mut listener = Listener::new(RATE);
        let choice = Listening::Phone;
        hear(
            &mut listener,
            choice,
            false,
            tone(1_000.0, 4_800, [0.5, 0.5]),
        );
        let silence = (vec![0.0; 48_000], vec![0.0; 48_000]);
        let out = hear(&mut listener, choice, false, silence);
        assert!(out.0[24_000..].iter().all(|sample| *sample == 0.0));
    }
}
