//! What the cymbals and percussion sound like, before the parts that every drum shares.
//!
//! Each is a set of pure tones that ring and fade on their own, as the parts of a struck
//! object do, with some noise for the strike and the hiss. A shaker has no ring: it is many
//! small grains, each a tiny burst of noise.
//!
//! The recipes are original, and released under CC0 1.0.

use std::array;
use std::f32::consts::{PI, TAU};

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::noise::Noise;

use crate::level::from_db;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Rim,
    Shaker,
    Cowbell,
    Crash,
    Ride,
    HandDrum,
}

/// The most tones that ring at once.
const TONES: usize = 96;
/// The pitch of a falling ring is worked out again after this many samples.
const STEP: u32 = 32;
/// How many samples pass before tones that have gone are forgotten.
const TIDY: u32 = 512;
/// A tone quieter than this, 100 dB below full level, has gone.
const SILENT: f32 = 1e-5;
/// The sound fades to nothing over this last part of its time.
const ENDING: f32 = 0.25;

/// One tone of a ring: hertz, level, and the seconds it takes to fall by 60 dB.
type Partial = (f32, f32, f32);

const WOOD: [Partial; 6] = [
    (415.0, 0.55, 0.075),
    (873.0, 0.5, 0.06),
    (1_690.0, 1.0, 0.065),
    (2_310.0, 0.45, 0.045),
    (3_540.0, 0.3, 0.03),
    (5_120.0, 0.18, 0.022),
];
const METAL_RIM: [Partial; 8] = [
    (415.0, 0.4, 0.09),
    (1_247.0, 0.5, 0.26),
    (1_983.0, 0.75, 0.32),
    (2_871.0, 0.6, 0.3),
    (3_917.0, 0.45, 0.24),
    (5_303.0, 0.35, 0.19),
    (7_129.0, 0.25, 0.14),
    (9_241.0, 0.16, 0.1),
];

/// The low tone and the high one. Each has a few quieter ones above it.
const COWBELL: (f32, f32) = (557.0, 1.46);
/// How many times further apart the two tones get, at most.
const COWBELL_APART: f32 = 1.27;
/// How many times higher than its tone, the level, and the part of the time it rings.
const BELL_OVER: [Partial; 5] = [
    (1.0, 1.0, 1.0),
    (2.01, 0.28, 0.55),
    (3.02, 0.42, 0.45),
    (4.93, 0.24, 0.3),
    (7.11, 0.12, 0.2),
];

/// The bell of the ride, in the middle of the cymbal.
const RIDE_BELL: [Partial; 7] = [
    (523.0, 0.35, 1.5),
    (811.0, 0.8, 1.7),
    (1_307.0, 0.75, 1.5),
    (1_873.0, 0.7, 1.2),
    (2_659.0, 0.6, 0.95),
    (3_767.0, 0.4, 0.7),
    (5_231.0, 0.25, 0.5),
];

/// The ways in which a round skin moves, as times the lowest. Then how much of each is
/// heard from hits at [`PLACES_HIT`], from the theory of an ideal skin.
const SKIN: [(f32, [f32; 5]); 8] = [
    (1.0, [0.986, 0.853, 0.608, 0.338, 0.103]),
    (1.593, [0.188, 0.51, 0.568, 0.385, 0.127]),
    (2.136, [0.032, 0.274, 0.479, 0.399, 0.142]),
    (2.295, [0.925, 0.343, 0.272, 0.384, 0.152]),
    (2.653, [0.005, 0.141, 0.388, 0.397, 0.153]),
    (2.917, [0.33, 0.543, 0.011, 0.345, 0.167]),
    (3.155, [0.001, 0.07, 0.306, 0.387, 0.163]),
    (3.5, [0.083, 0.473, 0.175, 0.291, 0.177]),
];
/// From the middle, where 1 is the edge.
const PLACES_HIT: [f32; 5] = [0.1, 0.325, 0.55, 0.75, 0.92];
const SKIN_HERTZ: f32 = 196.0;

impl Kind {
    /// In seconds. `own` is from -1 to 1.
    pub fn lasts(self, length: f32, own: f32) -> f32 {
        length
            * match self {
                Self::Rim => between(own, 0.1, 0.16, 0.4),
                Self::Shaker => shake_seconds(own) + 0.06,
                Self::Cowbell => 0.55,
                Self::Crash => 3.2,
                Self::Ride => 2.6,
                Self::HandDrum => between(own, 0.38, 0.6, 0.75),
            }
    }

    /// What makes it about as loud wherever its own control is, in dB: at the lowest, in the
    /// middle and at the highest.
    fn even(self) -> [f32; 3] {
        match self {
            Self::Rim => [1.0, 0.0, 0.5],
            Self::Shaker => [3.0, 0.0, -3.0],
            Self::Cowbell => [0.0, 0.0, 0.0],
            Self::Crash => [2.5, 0.0, 1.5],
            Self::Ride => [0.0, 0.0, -2.0],
            Self::HandDrum => [-1.5, 0.0, 2.0],
        }
    }
}

/// How long the grains of a shaker keep falling.
fn shake_seconds(own: f32) -> f32 {
    between(own, 0.014, 0.085, 0.34)
}

fn between(own: f32, low: f32, middle: f32, high: f32) -> f32 {
    if own < 0.0 {
        middle * (low / middle).powf(-own)
    } else {
        middle * (high / middle).powf(own)
    }
}

fn between_db(own: f32, [low, middle, high]: [f32; 3]) -> f32 {
    let end = if own < 0.0 { low } else { high };
    middle + own.abs() * (end - middle)
}

/// Noise that rises and falls.
struct Hiss {
    low: Filter,
    high: Filter,
    level: f32,
    /// What is left of the rise, and of the whole.
    rise: f32,
    fall: f32,
    rise_by: f32,
    fall_by: f32,
}

impl Hiss {
    fn new(rate: f32) -> Self {
        let (mut low, mut high) = (Filter::new(rate), Filter::new(rate));
        low.set_mode(FilterMode::LowPass);
        high.set_mode(FilterMode::HighPass);
        Self {
            low,
            high,
            level: 0.0,
            rise: 0.0,
            fall: 0.0,
            rise_by: 0.0,
            fall_by: 0.0,
        }
    }

    /// `rise` is a time constant, and `fall` the time to fall by 60 dB. Both in seconds.
    fn set(&mut self, band: (f32, f32), level: f32, rise: f32, fall: f32, rate: f32) {
        self.high.reset();
        self.low.reset();
        self.high.set(band.0, 0.707);
        self.low.set(band.1, 0.707);
        self.level = level;
        (self.rise, self.fall) = (1.0, 1.0);
        self.rise_by = if rise > 0.0 {
            (-1.0 / (rise * rate)).exp()
        } else {
            0.0
        };
        self.fall_by = fall_by(fall, rate);
    }

    fn next_sample(&mut self, noise: f32) -> f32 {
        if self.level == 0.0 || self.fall < 1e-5 {
            return 0.0;
        }
        let sound = self.low.process(self.high.process(noise));
        self.rise = without_tiny(self.rise * self.rise_by);
        self.fall *= self.fall_by;
        sound * self.level * (1.0 - self.rise) * self.fall
    }
}

/// Numbers extremely close to 0 can slow the processor down, so a level that has fallen this
/// far, 240 dB below full level, becomes exactly 0.
pub(crate) fn without_tiny(value: f32) -> f32 {
    if value.abs() < 1e-12 { 0.0 } else { value }
}

/// What to multiply by for each sample, to fall by 60 dB in this time.
fn fall_by(seconds: f32, rate: f32) -> f32 {
    (-6.907_755 / (seconds * rate)).exp()
}

pub(crate) struct Percussion {
    kind: Kind,
    rate: f32,
    noise: Noise,
    noise_level: f32,
    hiss: [Hiss; 3],
    ring: Ring,
    grains: Grains,
    at: u64,
    length: u64,
    gain: f32,
    /// Random numbers from 0 to 1, always the same, for the tones of a cymbal.
    chance: [(f32, f32, f32); TONES],
}

impl Percussion {
    pub fn new(kind: Kind, seed: u32, rate: f32) -> Self {
        let mut pick = Noise::new(seed + 100);
        let mut next = || 0.5 + 0.5 * pick.next_sample();
        Self {
            kind,
            rate,
            noise: Noise::new(seed),
            noise_level: (rate / 48_000.0).sqrt(),
            hiss: array::from_fn(|_| Hiss::new(rate)),
            ring: Ring::default(),
            grains: Grains::new(rate),
            at: 0,
            length: 1,
            gain: 1.0,
            chance: array::from_fn(|_| (next(), next(), next())),
        }
    }

    /// `pitch` multiplies every frequency, and `samples` is how long it lasts.
    pub fn start(&mut self, pitch: f32, length: f32, own: f32, samples: u64) {
        self.noise.reset();
        (self.at, self.length) = (0, samples);
        self.ring.clear();
        for hiss in &mut self.hiss {
            hiss.level = 0.0;
        }
        // Equal parts of two sounds, with no dip in between.
        let (one, other) = {
            let turn = (own + 1.0) * PI / 4.0;
            (turn.cos(), turn.sin())
        };
        self.gain = from_db(between_db(own, self.kind.even()));
        match self.kind {
            Kind::Rim => {
                for (hertz, level, seconds) in WOOD {
                    self.tone(hertz * pitch, 0.9 * one * level, seconds * 1.7 * length);
                }
                for (hertz, level, seconds) in METAL_RIM {
                    self.tone(hertz * pitch, 0.8 * other * level, seconds * length);
                }
                self.hiss(0, (900.0, 7_000.0), pitch, 1.1 * one, 0.0, 0.012);
                self.hiss(1, (3_000.0, 14_000.0), pitch, 0.9 * other, 0.0, 0.02);
            }
            Kind::Shaker => {
                let seconds = shake_seconds(own) * length;
                let count = between(own, 4.0, 22.0, 80.0);
                self.grains.start(count as u32, seconds, pitch, self.rate);
            }
            Kind::Cowbell => {
                let low = COWBELL.0 * pitch;
                let apart = COWBELL.1 * COWBELL_APART.powf(own);
                // They part around their middle, so that the bell stays as high.
                let middle = (COWBELL.1 / apart).sqrt();
                for (tone, level) in [(low * middle, 0.75), (low * middle * apart, 1.0)] {
                    for (times, over, part) in BELL_OVER {
                        let seconds = 0.5 * part * length;
                        self.tone(tone * times, 0.45 * level * over, seconds);
                        // The stick presses on the bell, so most of the sound goes at once.
                        self.tone(tone * times * 1.004, 0.55 * level * over, 0.28 * seconds);
                    }
                }
                self.hiss(0, (1_500.0, 9_000.0), pitch, 0.5, 0.0, 0.01);
            }
            Kind::Crash => self.crash(pitch, length, own),
            Kind::Ride => {
                // Some of the wash is always left, or it would be a bell and no cymbal.
                let wash = one.max(0.42);
                // The tip of the stick, then the bell, then the wash of the whole cymbal.
                for i in 0..56 {
                    let (place, level, spread) = self.chance[i];
                    let hertz = 420.0 + 11_500.0 * ((i as f32 + place) / 56.0).powf(1.25);
                    let loud = if (2_400.0..6_500.0).contains(&hertz) {
                        0.16
                    } else {
                        0.075
                    };
                    let seconds = (3.4 / (1.0 + hertz / 2_600.0)) * (0.7 + 0.6 * spread);
                    let level = loud * (0.35 + level) * (1.25 * wash).min(1.2);
                    self.scattered(i, hertz * pitch, level, seconds * length);
                }
                for (hertz, level, seconds) in RIDE_BELL {
                    self.tone(
                        hertz * pitch,
                        0.62 * other * other * level,
                        seconds * length,
                    );
                    // A twin that is a little off makes it shimmer.
                    let level = 0.25 * other * other * level;
                    self.tone(hertz * pitch * 1.0031, level, 0.8 * seconds * length);
                }
                self.hiss(0, (4_200.0, 15_000.0), pitch, 1.1, 0.0, 0.03);
                self.hiss(
                    1,
                    (5_500.0, 14_000.0),
                    pitch,
                    0.42 * wash,
                    0.004,
                    1.1 * length,
                );
                self.hiss(
                    2,
                    (1_800.0, 6_000.0),
                    pitch,
                    0.16 * wash,
                    0.01,
                    1.9 * length,
                );
            }
            Kind::HandDrum => {
                let place = 0.5 - 0.42 * own;
                let after = PLACES_HIT.iter().position(|p| *p >= place);
                let after = after.unwrap_or(PLACES_HIT.len() - 1).max(1);
                let (from, to) = (PLACES_HIT[after - 1], PLACES_HIT[after]);
                let part = ((place - from) / (to - from)).clamp(0.0, 1.0);
                let heard = SKIN
                    .map(|(_, heard)| heard[after - 1] + part * (heard[after] - heard[after - 1]));
                // The flat of the hand in the middle hides the high tones. Fingers at the
                // edge do not.
                let soft = between(own, 1_900.0, 720.0, 330.0);
                let seconds = between(own, 0.3, 0.5, 0.62);
                let level = |times: f32, heard: f32| {
                    let over = SKIN_HERTZ * (times - 1.0) / soft;
                    heard * (-over * over).exp()
                };
                let pairs = || SKIN.iter().zip(heard);
                let all: f32 = pairs().map(|((t, _), h)| level(*t, h).powi(2)).sum();
                let gain = 0.85 / all.sqrt();
                for ((times, _), heard) in pairs() {
                    let level = gain * level(*times, heard);
                    let seconds = seconds / times.powf(0.9);
                    self.tone(SKIN_HERTZ * pitch * times, level, seconds * length);
                }
                self.ring
                    .fall_from(between(own, 0.05, 0.1, 0.28), 0.03, self.rate);
                let slap = between(own, 1.1, 0.5, 0.2);
                self.hiss(
                    0,
                    (between(own, 1_100.0, 700.0, 150.0), 5_500.0),
                    pitch,
                    slap,
                    0.0005,
                    0.035,
                );
            }
        }
        self.ring.settle();
    }

    fn crash(&mut self, pitch: f32, length: f32, own: f32) {
        // Towards metal, the hiss goes, and fewer and clearer tones are left.
        let hiss = if own > 0.0 { 1.0 - 0.8 * own } else { 1.0 };
        let metal = if own > 0.0 { 1.0 } else { 1.0 + 0.85 * own };
        for i in 0..TONES {
            let (place, level, spread) = self.chance[i];
            let hertz = 290.0 + 13_000.0 * ((i as f32 + place) / TONES as f32).powf(1.45);
            // Every third tone stays. The others make it dense.
            let stays = if i % 3 == 0 {
                1.0 + 0.9 * own.max(0.0)
            } else {
                1.0 - 0.9 * own.max(0.0)
            };
            let shape = (hertz / 900.0).min(1.0) * (4_500.0 / hertz).min(1.0).sqrt();
            let level = 0.17 * metal * stays * shape * (0.3 + level);
            let seconds = (4.6 / (1.0 + hertz / 3_200.0)) * (0.7 + 0.6 * spread);
            self.scattered(i, hertz * pitch, level, seconds.min(3.2) * length);
        }
        self.ring.swell(0.005, self.rate);
        // The stick, then the hiss, which takes a moment to spread over the cymbal. The
        // highest part goes first.
        self.hiss(0, (2_500.0, 12_000.0), pitch, 0.9, 0.0, 0.05);
        self.hiss(
            1,
            (5_500.0, 16_000.0),
            pitch,
            2.3 * hiss,
            0.006,
            1.5 * length,
        );
        self.hiss(
            2,
            (1_300.0, 6_500.0),
            pitch,
            1.0 * hiss,
            0.014,
            2.6 * length,
        );
    }

    fn tone(&mut self, hertz: f32, level: f32, seconds: f32) {
        self.ring.add(hertz, level, 0.0, seconds, self.rate);
    }

    /// One of the many tones of a cymbal. They start at different points of their waves, or
    /// they would all add up at the first moment, as in a click.
    fn scattered(&mut self, i: usize, hertz: f32, level: f32, seconds: f32) {
        let phase = TAU * (self.chance[i].1 * 7.0).fract();
        self.ring.add(hertz, level, phase, seconds, self.rate);
    }

    fn hiss(&mut self, i: usize, band: (f32, f32), pitch: f32, level: f32, rise: f32, fall: f32) {
        let band = (band.0 * pitch, band.1 * pitch);
        let level = level * self.noise_level;
        self.hiss[i].set(band, level, rise, fall, self.rate);
    }

    pub fn next_sample(&mut self) -> f32 {
        let noise = self.noise.next_sample();
        let mut sum = if self.kind == Kind::Shaker {
            self.grains.next_sample(noise) * self.noise_level
        } else {
            let hiss: f32 = self.hiss.iter_mut().map(|h| h.next_sample(noise)).sum();
            hiss + self.ring.next_sample()
        };
        self.at += 1;
        let left = self.length.saturating_sub(self.at) as f32 / (ENDING * self.length as f32);
        if left < 1.0 {
            sum *= left;
        }
        sum * self.gain
    }
}

/// Tones that each fade at their own speed. Each is a point that turns in a circle and
/// moves towards the middle.
struct Ring {
    count: usize,
    across: [f32; TONES],
    up: [f32; TONES],
    /// How far the point moves for each sample.
    cos: [f32; TONES],
    sin: [f32; TONES],
    /// The turn of each in radians, and its fall, for a sample.
    turn: [f32; TONES],
    fall: [f32; TONES],
    /// How many octaves higher it still is, what that falls by in a [`STEP`], and the samples
    /// until the next.
    higher: f32,
    higher_by: f32,
    wait: u32,
    /// What is left of its rise, and what that falls by.
    rise: f32,
    rise_by: f32,
    /// Samples until it looks for tones that have gone.
    tidy: u32,
}

impl Default for Ring {
    fn default() -> Self {
        let none = [0.0; TONES];
        Self {
            count: 0,
            across: none,
            up: none,
            cos: none,
            sin: none,
            turn: none,
            fall: none,
            higher: 0.0,
            higher_by: 0.0,
            wait: 0,
            rise: 0.0,
            rise_by: 0.0,
            tidy: TIDY,
        }
    }
}

impl Ring {
    fn clear(&mut self) {
        self.count = 0;
        self.higher = 0.0;
        self.rise = 0.0;
        self.tidy = TIDY;
    }

    /// Makes all of it rise. `seconds` is a time constant.
    fn swell(&mut self, seconds: f32, rate: f32) {
        self.rise = 1.0;
        self.rise_by = (-1.0 / (seconds * rate)).exp();
    }

    /// Forgets tones that are too quiet to hear, which saves work.
    fn tidy(&mut self) {
        let mut i = 0;
        while i < self.count {
            let size = self.across[i].powi(2) + self.up[i].powi(2);
            if size > SILENT * SILENT {
                i += 1;
                continue;
            }
            self.count -= 1;
            let last = self.count;
            let lists = [
                &mut self.across,
                &mut self.up,
                &mut self.cos,
                &mut self.sin,
                &mut self.turn,
                &mut self.fall,
            ];
            for list in lists {
                list[i] = list[last];
            }
            // Groups of eight are worked out whole, so what is left over must be nothing.
            (self.across[last], self.up[last]) = (0.0, 0.0);
        }
    }

    /// Leaves out tones that are silent or too high for the sample rate or for ears.
    fn add(&mut self, hertz: f32, level: f32, phase: f32, seconds: f32, rate: f32) {
        let i = self.count;
        if i == TONES || level < 1e-4 || hertz > (0.45 * rate).min(19_000.0) {
            return;
        }
        self.across[i] = level * phase.cos();
        self.up[i] = level * phase.sin();
        self.turn[i] = TAU * hertz / rate;
        self.fall[i] = fall_by(seconds, rate);
        self.count += 1;
    }

    /// Starts this many octaves higher. `seconds` is a time constant.
    fn fall_from(&mut self, octaves: f32, seconds: f32, rate: f32) {
        self.higher = octaves;
        self.higher_by = (-(STEP as f32) / (seconds * rate)).exp();
    }

    /// Works out how each tone moves.
    fn settle(&mut self) {
        let times = self.higher.exp2();
        for i in 0..self.count {
            let (sin, cos) = (self.turn[i] * times).sin_cos();
            self.cos[i] = self.fall[i] * cos;
            self.sin[i] = self.fall[i] * sin;
        }
        self.wait = STEP;
        // Left over from an earlier hit.
        for i in self.count..TONES {
            (self.across[i], self.up[i]) = (0.0, 0.0);
        }
    }

    fn next_sample(&mut self) -> f32 {
        if self.higher > 0.0 {
            self.wait -= 1;
            if self.wait == 0 {
                self.higher *= self.higher_by;
                if self.higher < 1e-4 {
                    self.higher = 0.0;
                }
                self.settle();
            }
        }
        self.tidy -= 1;
        if self.tidy == 0 {
            self.tidy = TIDY;
            self.tidy();
        }
        // Whole groups of eight, which the processor can work out together.
        const GROUP: usize = 8;
        let end = self.count.next_multiple_of(GROUP).min(TONES);
        let mut sums = [0.0_f32; GROUP];
        let points = self.across[..end].as_chunks_mut::<GROUP>().0.iter_mut();
        let points = points.zip(self.up[..end].as_chunks_mut::<GROUP>().0);
        let moves = self.cos[..end].as_chunks::<GROUP>().0.iter();
        let moves = moves.zip(self.sin[..end].as_chunks::<GROUP>().0);
        for ((across, up), (cos, sin)) in points.zip(moves) {
            for i in 0..GROUP {
                let (a, u) = (across[i], up[i]);
                across[i] = a * cos[i] - u * sin[i];
                up[i] = a * sin[i] + u * cos[i];
                sums[i] += up[i];
            }
        }
        self.rise = without_tiny(self.rise * self.rise_by);
        sums.iter().sum::<f32>() * (1.0 - self.rise)
    }
}

/// The grains of a shaker. Each lands on one of two places, which sound a little different.
struct Grains {
    places: [(Filter, f32); 2],
    top: Filter,
    chance: Noise,
    count: u32,
    landed: u32,
    /// Samples since the start, and when the next lands.
    at: u32,
    next: u32,
    span: f32,
    fall_by: f32,
}

impl Grains {
    fn new(rate: f32) -> Self {
        let band = || {
            let mut filter = Filter::new(rate);
            filter.set_mode(FilterMode::BandPass);
            filter
        };
        let mut top = Filter::new(rate);
        top.set_mode(FilterMode::HighPass);
        Self {
            places: [(band(), 0.0), (band(), 0.0)],
            top,
            chance: Noise::new(0),
            count: 0,
            landed: 0,
            at: 0,
            next: 0,
            span: 0.0,
            fall_by: 0.0,
        }
    }

    fn start(&mut self, count: u32, seconds: f32, pitch: f32, rate: f32) {
        self.chance.reset();
        for ((filter, level), hertz) in self.places.iter_mut().zip([5_300.0, 8_100.0]) {
            filter.reset();
            filter.set(hertz * pitch, 1.6);
            *level = 0.0;
        }
        self.top.reset();
        self.top.set(3_200.0 * pitch, 0.707);
        (self.count, self.landed, self.at, self.next) = (count, 0, 0, 0);
        self.span = seconds * rate;
        self.fall_by = fall_by(0.022, rate);
    }

    fn next_sample(&mut self, noise: f32) -> f32 {
        while self.landed < self.count && self.at >= self.next {
            // Most land together a third of the way through, when the shaker stops.
            let part = self.landed as f32 / self.count as f32;
            let swell = if self.count < 6 {
                1.0 - 0.5 * part
            } else {
                let up = (part / 0.35).min(1.0);
                let down = ((1.0 - part) / 0.65).min(1.0);
                (0.25 + 0.75 * up * up) * down * (0.4 + 0.6 * down)
            };
            let size = 0.45 + 0.55 * self.chance.next_sample().abs();
            let place = usize::from(self.chance.next_sample() > 0.0);
            let level = &mut self.places[place].1;
            *level = (*level * *level + (swell * size).powi(2)).sqrt();
            self.landed += 1;
            let jitter = 0.5 + 0.48 * self.chance.next_sample();
            let next = (self.landed as f32 + jitter) / self.count as f32;
            self.next = (next * self.span) as u32;
        }
        self.at += 1;
        let mut sum = 0.0;
        for (filter, level) in &mut self.places {
            sum += filter.process(noise * *level);
            *level = without_tiny(*level * self.fall_by);
        }
        self.top.process(sum)
    }
}
