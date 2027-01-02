//! An effect that moves the pitch of a sound up or down.
//!
//! It keeps the last moment of sound, and reads it back faster or slower than it was written.
//! Reading faster catches up with the writing, and reading slower falls behind, so now and then
//! it jumps back or on to a place where the sound looks the same, and fades across to it.
//!
//! The delay goes up and down around a middle one, which is what it says its delay is. At no
//! shift it stays on the middle one exactly.

use std::f64::consts::TAU;
use std::hint::black_box;
use std::sync::Arc;

use fq_dsp::resample::{Reader, Stretch};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.shift";

pub const SEMITONES: ParameterId = ParameterId(1);
pub const FINE: ParameterId = ParameterId(2);
pub const TONE: ParameterId = ParameterId(3);
pub const SPREAD: ParameterId = ParameterId(4);
pub const MIX: ParameterId = ParameterId(5);

const CONTROLS: usize = 5;

/// The delay that it says it has. The wet sound is around this far behind, and the dry sound
/// exactly, so that the two and the other tracks stay lined up.
const DELAY_SECONDS: f64 = 0.016;
/// A fade from one place to another takes at most this long, and less at a large shift, so
/// that it never reads further than `DRIFT` during it.
const FADE_SECONDS: f64 = 0.01;
const DRIFT_SECONDS: f64 = 0.006_25;
/// A jump is at least this much more than the fade moves, and at most `SPAN` more than that.
/// The span holds a whole turn of a 100 Hz tone.
const LEAST_SECONDS: f64 = 0.001;
const SPAN_SECONDS: f64 = 0.010_5;
/// How much sound is compared to find a place that looks the same.
const LOOK_SECONDS: f64 = 0.01;
/// The first search skips places, and compares only some groups of samples.
const EVERY_PLACE: usize = 2;
const EVERY_GROUP: usize = 3;
/// Samples are compared in groups of this many, because processors do that at once.
const LANES: usize = 8;
/// How far each side moves from the pitch at Spread 100%, in cents.
const SPREAD_CENTS: f64 = 10.0;
/// Where Tone turns the highs down at 0% and at 100%, which leaves the sound as it is.
const TONE_HERTZ: [f32; 2] = [1_000.0, 20_000.0];
/// How much sound is kept, which is more than the longest delay and search.
const KEPT_SECONDS: f64 = 0.08;

/// Moves the pitch of a sound.
pub struct Shift {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Shift {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and ignores
    /// controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            sound: None,
        }
    }
}

impl Default for Shift {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Shift {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self { controls, sound } = self;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    sound.render(left, right);
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        self.sound.as_ref().map_or(0, |sound| sound.middle as u32)
    }

    fn tail(&self) -> Tail {
        // Twice the delay is past the longest that the wet sound is behind.
        Tail::Samples(
            self.sound
                .as_ref()
                .map_or(0, |sound| 3 * sound.middle as u64),
        )
    }
}

/// The last moment of one side. Its length is a power of 2.
struct Kept {
    /// Twice over, so that any stretch of it is in one piece.
    sound: Vec<f32>,
    length: usize,
}

impl Kept {
    fn new(length: usize) -> Self {
        let mut sound = vec![0.0; 2 * length];
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here, and not on the audio thread. `black_box` stops the compiler
        // from leaving this out.
        black_box(sound.as_mut_slice()).fill(0.0);
        Self { sound, length }
    }

    fn write(&mut self, at: usize, sample: f32) {
        let at = at & (self.length - 1);
        for place in [at, at + self.length] {
            if let Some(kept) = self.sound.get_mut(place) {
                *kept = sample;
            }
        }
    }

    /// The `count` samples that end before `end`.
    fn before(&self, end: usize, count: usize) -> &[f32] {
        let start = (end.wrapping_sub(count)) & (self.length - 1);
        self.sound.get(start..start + count).unwrap_or(&[])
    }

    /// The sound this many samples before `at`, which can lie between two.
    fn read(&self, reader: &Reader, stretch: Stretch, at: usize, back: f64) -> f32 {
        // The reader needs samples on both sides, so it gets a piece around the place.
        // Twice the most that it adds up, so that it never has to fill in past an end.
        const AROUND: usize = 128;
        let whole = back.ceil();
        let start = at.wrapping_sub(whole as usize + AROUND / 2) & (self.length - 1);
        let piece = self.sound.get(start..start + AROUND).unwrap_or(&[]);
        let place = AROUND as f64 / 2.0 + (whole - back);
        reader.read(stretch, piece, None, place).0
    }
}

/// Where one side reads.
#[derive(Clone, Copy)]
struct Voice {
    /// How far behind it reads, in samples.
    behind: f64,
    /// Where it read before a jump, and how far the fade from there has come, from 0 to 1.
    old: f64,
    faded: f64,
    /// Where the filter of Tone is.
    soft: f32,
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    reader: &'static Reader,
    /// The delay that it says it has, in samples.
    middle: usize,
    kept: [Kept; 2],
    voices: [Voice; 2],
    /// How many samples have been written.
    now: usize,
    /// How many times faster than it was written each side is read.
    speed: [f64; 2],
    stretch: [Stretch; 2],
    tone: Smoother,
    mix: Smoother,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, values: [f32; CONTROLS]) -> Self {
        let length = ((KEPT_SECONDS * rate) as usize).next_power_of_two();
        let middle = (DELAY_SECONDS * rate).round() as usize;
        let voice = Voice {
            behind: middle as f64,
            old: 0.0,
            faded: 1.0,
            soft: 0.0,
        };
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            reader: Reader::shared(),
            middle,
            kept: [Kept::new(length), Kept::new(length)],
            voices: [voice; 2],
            now: 0,
            speed: [1.0; 2],
            stretch: [Reader::stretch(1.0); 2],
            tone: glide(),
            mix: glide(),
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn follow(&mut self, [semitones, fine, tone, spread, mix]: [f32; CONTROLS]) {
        let cents = f64::from(semitones.round()) * 100.0 + f64::from(fine.round());
        let apart = f64::from(spread) / 100.0 * SPREAD_CENTS;
        self.speed = [cents - apart, cents + apart].map(|cents| (cents / 1_200.0).exp2());
        self.stretch = self.speed.map(Reader::stretch);
        let [low, high] = TONE_HERTZ;
        let hertz = low * (high / low).powf(tone / 100.0);
        // At 100% the filter is left out altogether.
        let pace = if tone >= 100.0 {
            1.0
        } else {
            1.0 - (-(TAU as f32) * hertz / self.rate as f32).exp()
        };
        for (control, value) in [(&mut self.tone, pace), (&mut self.mix, mix / 100.0)] {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        for kept in &mut self.kept {
            kept.sound.fill(0.0);
        }
        self.voices = [Voice {
            behind: self.middle as f64,
            old: 0.0,
            faded: 1.0,
            soft: 0.0,
        }; 2];
        self.now = 0;
        self.fresh = true;
        self.follow(values);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            let tone = self.tone.next_sample();
            let mix = self.mix.next_sample();
            let mut dry = [0.0; 2];
            let mut wet = [0.0; 2];
            for (i, sample) in [&*left, &*right].into_iter().enumerate() {
                let sample = if sample.is_finite() { *sample } else { 0.0 };
                // Far above any real sound, and small enough to multiply by itself.
                let sample = sample.clamp(-1e15, 1e15);
                let kept = &mut self.kept[i];
                kept.write(self.now, sample);
                dry[i] = kept.before(self.now.wrapping_sub(self.middle).wrapping_add(1), 1)[0];
                wet[i] = self.side(i);
                let voice = &mut self.voices[i];
                if tone < 1.0 {
                    voice.soft += tone * (wet[i] - voice.soft);
                    if voice.soft.abs() < 1e-15 {
                        voice.soft = 0.0;
                    }
                    wet[i] = voice.soft;
                } else {
                    voice.soft = wet[i];
                }
            }
            *left = dry[0] + mix * (wet[0] - dry[0]);
            *right = dry[1] + mix * (wet[1] - dry[1]);
            self.now = self.now.wrapping_add(1);
        }
    }

    /// The next shifted sample of one side.
    fn side(&mut self, i: usize) -> f32 {
        let (kept, voice) = (&self.kept[i], &mut self.voices[i]);
        let (speed, stretch, rate) = (self.speed[i], self.stretch[i], self.rate);
        let drift = 1.0 - speed;
        // Short enough that reading on through it moves no further than `DRIFT_SECONDS`.
        let fade = (DRIFT_SECONDS * rate / drift.abs().max(1e-9)).min(FADE_SECONDS * rate);
        let least = fade * drift.abs() + LEAST_SECONDS * rate;
        let half = (least + SPAN_SECONDS * rate) / 2.0;
        let middle = self.middle as f64;

        let mut out = kept.read(self.reader, stretch, self.now, voice.behind);
        if voice.faded < 1.0 {
            let old = kept.read(self.reader, stretch, self.now, voice.old);
            // Rises and falls so that two that are alike add up to the same all the way.
            let share = (voice.faded * voice.faded * (3.0 - 2.0 * voice.faded)) as f32;
            out = old + share * (out - old);
            voice.old = (voice.old + drift).max(1.0);
            voice.faded += 1.0 / fade;
        }

        if speed == 1.0 {
            // Back to the middle, to be lined up exactly.
            if voice.faded >= 1.0 && voice.behind != middle {
                voice.old = voice.behind;
                voice.behind = middle;
                voice.faded = 0.0;
            }
            return out;
        }
        voice.behind = (voice.behind + drift).max(1.0);
        let too_close = drift < 0.0 && voice.behind < middle - half;
        let too_far = drift > 0.0 && voice.behind > middle + half;
        if voice.faded >= 1.0 && (too_close || too_far) {
            let way = if too_close { 1.0 } else { -1.0 };
            let jump = best_jump(
                kept,
                self.now.wrapping_add(1),
                voice.behind,
                way,
                least,
                rate,
            );
            voice.old = voice.behind;
            voice.behind += way * jump;
            voice.faded = 0.0;
        }
        out
    }
}

/// How far to jump from `behind`, back if `way` is 1 and on if it is -1, to where the sound
/// looks most like the sound here. From `least` to `least` and the span.
fn best_jump(kept: &Kept, end: usize, behind: f64, way: f64, least: f64, rate: f64) -> f64 {
    let look = (LOOK_SECONDS * rate) as usize;
    // The coarser steps at higher rates keep the work about the same.
    let coarser = ((rate / 48_000.0).round() as usize).max(1);
    let here = end.wrapping_sub(behind.round() as usize);
    let pattern = kept.before(here, look);
    let place = |jump: usize| {
        let there = if way > 0.0 {
            here.wrapping_sub(jump)
        } else {
            here.wrapping_add(jump)
        };
        kept.before(there, look)
    };
    let alike = |jump: usize, every: usize| score(pattern, place(jump), every);
    let (first, last) = (
        least.ceil() as usize,
        (least + SPAN_SECONDS * rate) as usize,
    );
    // Of places that are as good, the one in the middle of the range, so that the delay stays
    // near what it says.
    let usual = (first + last) / 2;
    let better = |best: &mut (usize, f32), jump: usize, score: f32| {
        if score > best.1 {
            *best = (jump, score);
        }
    };
    let mut best = (usual, f32::MIN);
    for jump in (first..=last).step_by(EVERY_PLACE * coarser) {
        better(&mut best, jump, alike(jump, EVERY_GROUP * coarser));
    }
    let around = EVERY_PLACE * coarser;
    let coarse = best.0;
    best.1 = f32::MIN;
    for jump in coarse.saturating_sub(around).max(first)..=(coarse + around).min(last) {
        better(&mut best, jump, alike(jump, 1));
    }
    // Between two samples. The score of a tone goes round as a cosine does, and three points
    // of it say where its top is.
    // Worked out more finely than the search, because the three are very close to each other.
    let [a, b, c] =
        [best.0.saturating_sub(1), best.0, best.0 + 1].map(|jump| closely(pattern, place(jump)));
    let part = if b > 0.0 && b >= a && b >= c {
        let turn = ((a + c) / (2.0 * b)).clamp(-1.0, 1.0).acos();
        if turn > 1e-4 {
            ((c - a) / (2.0 * b * turn.sin())).atan() / turn
        } else {
            0.0
        }
    } else {
        0.0
    };
    best.0 as f64 + part.clamp(-0.5, 0.5)
}

/// How alike two stretches of sound are, whatever the loudness of the second, from every
/// `every`th group of samples.
#[inline]
fn score(pattern: &[f32], other: &[f32], every: usize) -> f32 {
    let (mut both, mut theirs) = ([0.0_f32; LANES], [0.0_f32; LANES]);
    let [a, b] = [pattern, other].map(|side| side.as_chunks::<LANES>().0.iter().step_by(every));
    for (a, b) in a.zip(b) {
        for i in 0..LANES {
            both[i] += a[i] * b[i];
            theirs[i] += b[i] * b[i];
        }
    }
    let theirs: f32 = theirs.iter().sum();
    if theirs > 0.0 {
        both.iter().sum::<f32>() / theirs.sqrt()
    } else {
        0.0
    }
}

/// [`score`] from every sample, in finer numbers.
fn closely(pattern: &[f32], other: &[f32]) -> f64 {
    let (mut both, mut theirs) = (0.0_f64, 0.0_f64);
    for (a, b) in pattern.iter().zip(other) {
        both += f64::from(*a) * f64::from(*b);
        theirs += f64::from(*b) * f64::from(*b);
    }
    if theirs > 0.0 {
        both / theirs.sqrt()
    } else {
        0.0
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Shift".into(),
        main: true,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, [min, max, default]: [f32; 3]| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve: Curve::Linear,
        smoothing_ms: GLIDE_MS,
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Shift".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                SEMITONES,
                "Semitones",
                number("semitones", [-24.0, 24.0, 12.0]),
                "How far up or down. 12 is an octave.",
            ),
            control(
                FINE,
                "Fine",
                number("cents", [-100.0, 100.0, 0.0]),
                "Small steps of pitch, 100 to a semitone.",
            ),
            control(
                TONE,
                "Tone",
                number("%", [0.0, 100.0, 100.0]),
                "Turns down to take the highs off the shifted sound.",
            ),
            control(
                SPREAD,
                "Spread",
                number("%", [0.0, 100.0, 0.0]),
                "Moves left and right apart in pitch, which sounds wide.",
            ),
            control(
                MIX,
                "Mix",
                number("%", [0.0, 100.0, 50.0]),
                "How much of the shifted sound there is.",
            ),
        ],
    }
}
