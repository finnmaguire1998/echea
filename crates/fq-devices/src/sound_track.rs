//! Plays the sounds of the timeline: what a track of sound has instead of an instrument.
//!
//! It gets its sounds as [`Runs`], and works out from the time in the song what to play. So the
//! same place in the song always gives the same samples, however it got there. Wherever a sound
//! would begin or break off in the middle, it fades for [`FADE_SECONDS`].
//!
//! Each layer of its runs plays by itself. Two that cross are on different layers, and each
//! knows from its own ends how loud it is.

use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use fq_dsp::resample::{Reader, Stretch, halve, level};
use fq_engine::device::{
    Device, DeviceDescriptor, DeviceKind, ProcessConfig, ProcessContext, Tail, Transport,
};
use fq_engine::sample::{Edge, LAYERS, LongLevel, LongSound, Run, Runs, Side};

/// The same as in saved songs.
pub const ID: &str = "freequency.sound";

/// Long enough that no click is heard, and short enough not to soften a drum.
const FADE_SECONDS: f64 = 0.003;
/// How many sounds can fade out at once. More than one only happens if the song jumps or
/// changes again within [`FADE_SECONDS`].
const MOST_FADING: usize = 8;
/// How many samples of a sound are read at once.
const SPACE: usize = 512;
/// How many samples of a sound count for one that is played, at most.
const AROUND: usize = 64;
/// The most samples to play at once.
const MOST_AT_ONCE: usize = 64;
/// A sound with a higher rate also needs copies with fewer samples, or speakers with a low
/// rate would play what they cannot hold.
const HIGHEST_RATE: u32 = 88_200;

/// Gets a sound ready to play. `None` if it makes no sense. Allocates, and takes a while.
pub fn prepare(sample_rate: u32, left: Side, right: Option<Side>) -> Option<LongSound> {
    let decimals = |side: &Side| {
        let mut samples = vec![0.0; side.len()];
        side.read(0, &mut samples);
        samples
    };
    let half = |side: &Side| Side::Decimal(halve(&decimals(side)).into());
    let mut levels = vec![LongLevel { left, right }];
    let mut rate = sample_rate;
    while let Some(last) = levels.last().filter(|_| rate > HIGHEST_RATE) {
        let next = LongLevel {
            left: half(&last.left),
            right: last.right.as_ref().map(half),
        };
        levels.push(next);
        rate /= 2;
    }
    LongSound::new(sample_rate, levels)
}

/// Plays [`Runs`] in time with the song.
pub struct SoundTrack {
    sample_rate: f64,
    /// How many samples a fade lasts.
    fade: f32,
    runs: Option<Runs>,
    /// What plays now, on each layer.
    voices: [Option<Voice>; LAYERS],
    /// What still fades out.
    fading: [Option<Fading>; MOST_FADING],
    /// The sample of the song that comes next, while it plays.
    next: Option<i64>,
    space: Box<[[f32; SPACE]; 2]>,
}

#[derive(Clone)]
struct Voice {
    run: Run,
    reading: Reading,
    /// How much of it is heard, as it began in the middle of its run. 1 once it has faded in.
    opening: f32,
}

/// A voice that was broken off.
struct Fading {
    voice: Voice,
    /// The sample of the song that it would have played next.
    next: i64,
    /// How loud it is. This falls to 0.
    gain: f32,
    /// By how much for each sample.
    fall: f32,
}

/// How to read a sound at the rate of the speakers.
#[derive(Clone, Copy)]
struct Reading {
    /// How many samples of the sound itself one sample that is played takes.
    step: f64,
    level: usize,
    /// How many of its samples one of that level stands for.
    scale: f64,
    stretch: Stretch,
}

impl Reading {
    fn new(sound: &LongSound, sample_rate: f64) -> Self {
        let step = f64::from(sound.sample_rate()) / sample_rate;
        let level = level(step, sound.levels().len());
        let scale = (1_u64 << level.min(32)) as f64;
        Self {
            step,
            level,
            scale,
            stretch: Reader::stretch(step / scale),
        }
    }
}

impl Voice {
    fn new(run: &Run, sample_rate: f64, opening: f32) -> Self {
        Self {
            reading: Reading::new(&run.sound, sample_rate),
            run: run.clone(),
            opening,
        }
    }

    /// Which sample of the sound plays on this one of the song. Worked out afresh each time, so
    /// that rounding never adds up.
    fn place(&self, sample: i64) -> f64 {
        let since = sample.saturating_sub(self.run.start);
        self.run.from as f64 + since as f64 * self.reading.step
    }

    /// How loud the run is on this sample, because it fades at its ends.
    fn edges(&self, sample: i64, fade: f32) -> f32 {
        let part = |samples: i64| (samples.max(0) as f32 / fade).min(1.0);
        let since = sample.saturating_sub(self.run.start);
        let left = self.run.end.saturating_sub(sample);
        // Both of two that cross count from the middle of the same sample, so that one is as
        // far from its end as the other is from its start.
        let crossed = |samples: u32, done: f32, same: bool| {
            let share = (done / samples.max(1) as f32).clamp(0.0, 1.0);
            if same || share == 1.0 {
                share
            } else {
                (share * FRAC_PI_2).sin()
            }
        };
        let first = match self.run.first {
            Edge::Open => 1.0,
            Edge::Cut => part(since),
            Edge::Crossed { samples, same } => crossed(samples, since as f32 + 0.5, same),
        };
        let last = match self.run.last {
            Edge::Open => 1.0,
            Edge::Cut => part(left),
            Edge::Crossed { samples, same } => crossed(samples, left as f32 - 0.5, same),
        };
        first.min(last) * self.run.gain
    }

    /// Whether going on with `other` from this sample would sound the same.
    fn goes_on_as(&self, other: &Self, sample: i64, fade: f32) -> bool {
        let apart = (self.place(sample) - other.place(sample)).abs();
        self.run.sound.is_same(&other.run.sound)
            && apart < 1e-6
            && self.edges(sample, fade) == other.edges(sample, fade)
    }

    /// Adds its sound from this sample on. `gain` gets each sample's number and says how loud
    /// it is.
    fn add(
        &self,
        first: i64,
        (left, right): (&mut [f32], &mut [f32]),
        space: &mut [[f32; SPACE]; 2],
        mut gain: impl FnMut(i64) -> f32,
    ) {
        let Some(level) = self.run.sound.levels().get(self.reading.level) else {
            return;
        };
        let step = self.reading.step / self.reading.scale;
        // As many as the space allows. Only speakers with a very low rate get fewer.
        let fits = (SPACE - AROUND - 2) as f64 / step;
        let at_once = (fits as usize).clamp(1, MOST_AT_ONCE);
        let reader = Reader::shared();
        let [left_space, right_space] = space;
        let parts = left.chunks_mut(at_once).zip(right.chunks_mut(at_once));
        let mut sample = first;
        for (left, right) in parts {
            let place = |sample| self.place(sample) / self.reading.scale;
            // Everything that counts for these samples, and no more than fits.
            let from = place(sample).floor() as i64 - AROUND as i64 / 2;
            let needed = (left.len() as f64 * step).ceil() as usize + AROUND + 2;
            let needed = needed.min(SPACE);
            let sides = (left_space.get_mut(..needed), right_space.get_mut(..needed));
            let (Some(left_side), Some(right_side)) = sides else {
                return;
            };
            level.left.read(from, left_side);
            if let Some(right) = &level.right {
                right.read(from, right_side);
            }
            let right_side = level.right.as_ref().map(|_| &*right_side);
            for (left, right) in left.iter_mut().zip(right) {
                let at = place(sample) - from as f64;
                let sound = reader.read(self.reading.stretch, left_side, right_side, at);
                let gain = gain(sample);
                *left += sound.0 * gain;
                *right += sound.1 * gain;
                sample = sample.saturating_add(1);
            }
        }
    }
}

impl SoundTrack {
    pub fn new() -> Self {
        Self {
            sample_rate: 48_000.0,
            fade: 1.0,
            runs: None,
            voices: [const { None }; LAYERS],
            fading: [const { None }; MOST_FADING],
            next: None,
            space: Box::new([[0.0; SPACE]; 2]),
        }
    }

    /// The sample of the song on which this call starts, or `None` while stopped.
    fn now(&self, transport: &Transport) -> Option<i64> {
        if !transport.playing {
            return None;
        }
        let quarter = self.sample_rate * 60.0 / transport.bpm;
        let now = (transport.position * quarter).round() as i64;
        // The song need not be on a whole sample. Halfway between two, rounding can go either
        // way from call to call, and that is no jump.
        let next = self
            .next
            .filter(|next| now.saturating_sub(*next).abs() <= 1);
        Some(next.unwrap_or(now))
    }

    /// Breaks off what this layer plays before this sample, so that it fades out.
    fn break_off(&mut self, layer: usize, sample: i64) {
        let Some(voice) = self.voices.get_mut(layer).and_then(Option::take) else {
            return;
        };
        let gain = voice.opening * voice.edges(sample, self.fade);
        // Nobody would hear less, and a fade needs something to take away.
        if gain < 1e-6 {
            return;
        }
        let loudness = |place: &Option<Fading>| place.as_ref().map_or(0.0, |old| old.gain);
        // If there is no room, the quietest one makes some.
        let places = self.fading.iter_mut();
        let place = places.min_by(|a, b| loudness(a).total_cmp(&loudness(b)));
        if let Some(place) = place {
            *place = Some(Fading {
                voice,
                next: sample,
                gain,
                fall: gain / self.fade,
            });
        }
    }

    /// Finds what this layer plays on this sample. Returns how many samples it lasts.
    fn follow(&mut self, layer: usize, sample: i64) -> usize {
        let run = self.runs.as_ref().and_then(|runs| runs.at(layer, sample));
        let Some(run) = run else {
            self.break_off(layer, sample);
            return usize::MAX;
        };
        let until = |to: i64| {
            usize::try_from(to.saturating_sub(sample))
                .unwrap_or(0)
                .max(1)
        };
        if run.start > sample {
            let wait = until(run.start);
            self.break_off(layer, sample);
            return wait;
        }
        let left = until(run.end);
        let old = self.voices.get(layer).and_then(Option::as_ref);
        if old.is_some_and(|voice| voice.run == *run) {
            return left;
        }
        // One that begins where its run does needs no more than the run's own fade.
        let opening = if run.start == sample { 1.0 } else { 0.0 };
        let mut new = Voice::new(run, self.sample_rate, opening);
        let fade = self.fade;
        if let Some(old) = old.filter(|old| old.goes_on_as(&new, sample, fade)) {
            // Something else about the song has changed.
            new.opening = old.opening;
        } else {
            self.break_off(layer, sample);
        }
        if let Some(voice) = self.voices.get_mut(layer) {
            *voice = Some(new);
        }
        left
    }

    /// Adds what one layer plays from this sample of the song on.
    fn add_layer(&mut self, layer: usize, first: i64, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        let (mut sample, mut done) = (first, 0);
        while done < frames {
            let lasts = self.follow(layer, sample);
            let end = lasts.saturating_add(done).min(frames);
            let voice = self.voices.get_mut(layer).and_then(Option::as_mut);
            if let Some(voice) = voice {
                let (fade, mut opening) = (self.fade, voice.opening);
                let gain = |sample| {
                    let now = opening;
                    opening = (opening + 1.0 / fade).min(1.0);
                    now * voice.edges(sample, fade)
                };
                let part = (&mut left[done..end], &mut right[done..end]);
                voice.add(sample, part, &mut self.space, gain);
                voice.opening = opening;
            }
            sample = sample.saturating_add((end - done) as i64);
            done = end;
            if let Some(voice) = self.voices.get_mut(layer)
                && voice.as_ref().is_some_and(|voice| voice.run.end <= sample)
            {
                // It has come to its end, so there is nothing to fade.
                *voice = None;
            }
        }
    }
}

impl Default for SoundTrack {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for SoundTrack {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            id: ID.into(),
            name: "Sound".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sample_rate = config.sample_rate;
        self.fade = (config.sample_rate * FADE_SECONDS).round().max(1.0) as f32;
        // This makes it, which the audio thread must not.
        Reader::shared();
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let frames = context.output.left.len().min(context.output.right.len());
        let left = &mut context.output.left[..frames];
        let right = &mut context.output.right[..frames];
        left.fill(0.0);
        right.fill(0.0);
        if frames == 0 {
            return;
        }
        let now = self.now(&context.transport);
        if now.is_none() || now != self.next {
            // It stopped or jumped.
            if let Some(next) = self.next {
                for layer in 0..LAYERS {
                    self.break_off(layer, next);
                }
            }
        }
        self.next = now;
        if let Some(sample) = now {
            for layer in 0..LAYERS {
                self.add_layer(layer, sample, left, right);
            }
            self.next = Some(sample.saturating_add(frames as i64));
        }
        for place in &mut self.fading {
            let Some(fading) = place else { continue };
            let (mut gain, fall) = (fading.gain, fading.fall);
            let falls = |_| {
                gain = (gain - fall).max(0.0);
                gain
            };
            let frames = frames.min((fading.gain / fall).ceil() as usize);
            let part = (&mut left[..frames], &mut right[..frames]);
            fading.voice.add(fading.next, part, &mut self.space, falls);
            fading.gain = gain;
            fading.next = fading.next.saturating_add(frames as i64);
            if gain <= fall / 2.0 {
                *place = None;
            }
        }
    }

    fn reset(&mut self) {
        self.voices = [const { None }; LAYERS];
        self.fading = [const { None }; MOST_FADING];
        self.next = None;
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.fade as u64)
    }

    fn set_runs(&mut self, runs: Option<Runs>) {
        self.runs = runs;
    }
}
