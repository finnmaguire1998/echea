//! Brings a song to its loudness.

use fq_dsp::loudness::{Loudness, PeakFinder};

use crate::Chain;
use crate::release::{Aim, LIMITER, Song};

/// How many samples it works on between two chances to stop.
const BLOCK: usize = 1_024;
/// The most that Louder can do, in dB.
const MOST_LOUDER_DB: f64 = 24.0;
/// How often it tries a Louder before it takes the best one.
const GOES: usize = 6;
/// It stops looking once it is this close to the aim, in LU.
const CLOSE_ENOUGH: f64 = 0.1;
/// Within this, in LU, the song counts as having reached the aim.
const REACHED: f64 = 0.2;

/// What it takes to finish a song, and how it came out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finished {
    /// How much quieter the song gets just before the limiter, in dB, from 0 down.
    pub trim_db: f32,
    /// The limiter's Louder, in dB.
    pub louder_db: f32,
    /// How loud it came out, in LUFS. `None` if it is silent, or too short to measure.
    pub loudness: Option<f32>,
    /// Its highest peak, between the samples too, where 0 dB is full level. Negative infinity
    /// if it is silent.
    pub peak_db: f32,
    /// The furthest that the limiter turned it down, in dB, from 0 up.
    pub held_db: f32,
    /// Whether it is within 0.2 LU of the aim.
    pub reached: bool,
    /// How loud it was after the first three effects, before the trim and the limiter, in
    /// LUFS. [`finish_from`] starts from it. `None` as for `loudness`.
    pub shaped_loudness: Option<f32>,
}

/// Works out how far to turn a song up or down, so that it comes out as loud as the aim.
///
/// `mix` is the left and the right. If one is longer, the rest of it is left out. `carry_on`
/// gets the share that is done, from 0 to 1, for every 1,024 samples. If it returns false,
/// this stops and returns `None`. It takes a while, so call it in the background.
///
/// # Panics
///
/// If the sample rate is 0.
pub fn finish(
    song: &Song,
    aim: Aim,
    mix: [&[f32]; 2],
    rate: u32,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Option<Finished> {
    finish_from(song, aim, mix, rate, None, carry_on)
}

/// The same as [`finish`], but first tries what the limiter took away `last` time, so that it
/// is done sooner after a small change. The result is within the same 0.2 LU of the aim.
///
/// # Panics
///
/// If the sample rate is 0.
pub fn finish_from(
    song: &Song,
    aim: Aim,
    mix: [&[f32]; 2],
    rate: u32,
    last_time: Option<&Finished>,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Option<Finished> {
    // The first three effects do not depend on how loud the song gets, so they run once.
    let mut chain = Chain::new(song, 0.0, 0.0, rate, BLOCK);
    let late = chain.latency_before_limiter();
    let mut shaped = [(); 2].map(|()| Vec::with_capacity(frames(mix)));
    let mut loudness = Loudness::new(rate as f32);
    // One more than the goes, for the first three effects.
    let mut share = |pass: usize, share: f32| carry_on((pass as f32 + share) / (GOES + 1) as f32);
    play(
        mix,
        late,
        &mut |done| share(0, done),
        |left, right| chain.shape(left, right),
        |left, right| {
            loudness.add(left, right);
            shaped[0].extend_from_slice(left);
            shaped[1].extend_from_slice(right);
        },
    )?;
    let shaped = [&shaped[0][..], &shaped[1]];
    let mut go =
        |pass: usize, gain: f64| limited(song, gain, shaped, rate, &mut |done| share(pass, done));

    let shaped_loudness = loudness.whole();
    let Some(own) = shaped_loudness.filter(|_| chain.has_limiter()) else {
        return Some(go(1, 0.0)?.finished(song.wanted(aim), shaped_loudness));
    };
    let wanted = song.wanted(aim);
    let mut best: Option<Go> = None;
    // The gain and the loudness of the last go. This is without the limiter.
    let mut last = (0.0, f64::from(own));
    let first = last_time.and_then(|then| {
        let before = f64::from(then.shaped_loudness?);
        let loud = f64::from(then.loudness?);
        let reaching = before + f64::from(then.trim_db + then.louder_db);
        // As below: the slope of the loudness, from how much the limiter took away.
        let held = f64::from(then.held_db);
        let slope = if held > 0.0 {
            1.0 - 2.0 * (reaching - loud) / held
        } else {
            1.0
        };
        let into = reaching + (f64::from(wanted) - loud) / slope.clamp(0.1, 1.0);
        let gain = into - last.1;
        gain.is_finite().then_some(gain)
    });
    let mut gain = first
        .unwrap_or_else(|| f64::from(wanted) - last.1)
        .min(MOST_LOUDER_DB);
    for pass in 1..=GOES {
        let now = go(pass, gain)?;
        let (left, held) = (now.left(wanted), f64::from(now.held_db));
        if best
            .as_ref()
            .is_none_or(|best| left.abs() < best.left(wanted).abs())
        {
            best = Some(now);
        }
        if left.abs() <= CLOSE_ENOUGH {
            break;
        }
        // How much louder the song gets here for each dB.
        let loud = f64::from(wanted) - left;
        let slope = if pass > 1 {
            (loud - last.1) / (gain - last.0)
        } else if held > 0.0 {
            // It was 1 until the limiter began to hold the song back, and has fallen evenly
            // since. So it is now as far below its mean as 1 is above.
            1.0 - 2.0 * (last.1 + gain - loud) / held
        } else {
            1.0
        };
        last = (gain, loud);
        gain = (gain + left / slope.clamp(0.1, 1.0)).min(MOST_LOUDER_DB);
        // It cannot get any louder, or has no loudness.
        if gain == last.0 || !gain.is_finite() {
            break;
        }
    }
    best.map(|best| best.finished(wanted, shaped_loudness))
}

/// The finished sound, the left and the right. It is as long as the mix, and starts on the
/// same sample. `mix` and `carry_on` are as for [`finish`].
///
/// # Panics
///
/// If the sample rate is 0.
pub fn render(
    song: &Song,
    finished: &Finished,
    mix: [&[f32]; 2],
    rate: u32,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Option<[Vec<f32>; 2]> {
    let mut chain = Chain::new(song, finished.trim_db, finished.louder_db, rate, BLOCK);
    let mut sound = [(); 2].map(|()| Vec::with_capacity(frames(mix)));
    play(
        mix,
        chain.latency_samples(),
        carry_on,
        |left, right| chain.process(left, right),
        |left, right| {
            sound[0].extend_from_slice(left);
            sound[1].extend_from_slice(right);
        },
    )?;
    Some(sound)
}

/// How a song came out with one gain.
struct Go {
    gain: f64,
    loudness: Option<f32>,
    peak: f32,
    held_db: f32,
}

impl Go {
    /// How far it is below what is wanted, in LU. Infinite if it has no loudness.
    fn left(&self, wanted: f32) -> f64 {
        let loudness = self.loudness.unwrap_or(f32::NEG_INFINITY);
        f64::from(wanted) - f64::from(loudness)
    }

    fn finished(&self, wanted: f32, shaped_loudness: Option<f32>) -> Finished {
        let (trim_db, louder_db) = apart(self.gain);
        Finished {
            trim_db,
            louder_db,
            loudness: self.loudness,
            peak_db: 20.0 * self.peak.log10(),
            held_db: self.held_db,
            reached: self.left(wanted).abs() <= REACHED,
            shaped_loudness,
        }
    }
}

/// Louder starts at 0, so the trim does the rest.
fn apart(gain: f64) -> (f32, f32) {
    (gain.min(0.0) as f32, gain.max(0.0) as f32)
}

/// Sends the sound of the first three effects through the trim and the limiter.
fn limited(
    song: &Song,
    gain: f64,
    shaped: [&[f32]; 2],
    rate: u32,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Option<Go> {
    let (trim_db, louder_db) = apart(gain);
    let mut chain = Chain::new(song, trim_db, louder_db, rate, BLOCK);
    let readings = chain.readings(LIMITER);
    if let Some(readings) = &readings {
        readings.watch(true);
    }
    let late = chain.latency_samples() - chain.latency_before_limiter();
    let mut loudness = Loudness::new(rate as f32);
    let mut peaks = Peaks::new();
    play(
        shaped,
        late,
        carry_on,
        |left, right| chain.limit(left, right),
        |left, right| {
            loudness.add(left, right);
            peaks.add(left, right);
        },
    )?;
    Some(Go {
        gain,
        loudness: loudness.whole(),
        peak: peaks.highest(),
        held_db: readings.map_or(0.0, |readings| readings.take().down_db),
    })
}

/// The highest peak of a sound.
struct Peaks {
    finder: PeakFinder,
    highest: f32,
}

impl Peaks {
    fn new() -> Self {
        Self {
            finder: PeakFinder::new(),
            highest: 0.0,
        }
    }

    fn add(&mut self, left: &[f32], right: &[f32]) {
        for (left, right) in left.iter().zip(right) {
            self.highest = self.highest.max(self.finder.next(*left, *right));
        }
    }

    /// Call it once, at the end. The last peaks only come out of the finder now.
    fn highest(mut self) -> f32 {
        self.add(&[0.0; PeakFinder::DELAY], &[0.0; PeakFinder::DELAY]);
        self.highest
    }
}

fn frames([left, right]: [&[f32]; 2]) -> usize {
    left.len().min(right.len())
}

/// Plays a whole sound in blocks, and gives `take` what comes out, which is `late` samples
/// late. So it leaves out that many at the start, and plays that much silence at the end.
fn play(
    sound: [&[f32]; 2],
    late: usize,
    carry_on: &mut dyn FnMut(f32) -> bool,
    mut through: impl FnMut(&mut [f32], &mut [f32]),
    mut take: impl FnMut(&[f32], &[f32]),
) -> Option<()> {
    let frames = frames(sound);
    let total = frames + late;
    let mut block = [[0.0; BLOCK]; 2];
    for start in (0..total).step_by(BLOCK) {
        if !carry_on(start as f32 / total as f32) {
            return None;
        }
        let length = BLOCK.min(total - start);
        let sounding = frames.saturating_sub(start).min(length);
        for (block, sound) in block.iter_mut().zip(sound) {
            if sounding > 0 {
                block[..sounding].copy_from_slice(&sound[start..start + sounding]);
            }
            block[sounding..length].fill(0.0);
        }
        let [left, right] = &mut block;
        through(&mut left[..length], &mut right[..length]);
        let first = late.saturating_sub(start).min(length);
        take(&left[first..length], &right[first..length]);
    }
    Some(())
}
