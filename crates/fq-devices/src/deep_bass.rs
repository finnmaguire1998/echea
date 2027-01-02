//! The deep bass: a sine with a hard hit and a long tail, that slides from note to note.
//!
//! It plays one note at a time. A key that goes down while another is held slides to it,
//! without a new hit. After all keys are up, the next one hits again. Drive bends the sine
//! at a higher rate, which makes it audible on small speakers. Everything is the same on both
//! sides, so the bottom stays in the middle.

use std::f64::consts::TAU;
use std::sync::Arc;

use fq_dsp::oversample::{MOST_FRAMES, Oversampler};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, NoteControl, NoteKey,
    ParameterDescriptor, ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail,
    TimedEvent,
};

use crate::level::from_db;
use crate::lines::Line;

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.deep_bass";

pub const HIT: ParameterId = ParameterId(1);
pub const LENGTH: ParameterId = ParameterId(2);
pub const SLIDE: ParameterId = ParameterId(3);
pub const DRIVE: ParameterId = ParameterId(4);
pub const TONE: ParameterId = ParameterId(5);
pub const LEVEL: ParameterId = ParameterId(6);

/// How far above the note the hit starts at its most, in semitones.
const HIT_SEMITONES: f64 = 36.0;
/// The hit falls to about a third in this time, and is far below a cent after 0.25 s.
const HIT_SECONDS: f64 = 0.015;
/// The time for a note to rise to its level.
const ATTACK_SECONDS: f64 = 0.002;
/// The time to fall by 60 dB after its key comes up.
const RELEASE_SECONDS: f64 = 0.06;
/// The time to fade when it is cut.
const CUT_SECONDS: f64 = 0.003;
/// The time to reach a new place of the pitch wheel, or a new tuning.
const WHEEL_SECONDS: f64 = 0.01;
/// The time for a control to reach its new value.
const GLIDE_SECONDS: f32 = 0.02;
/// How far the pitch wheel bends, in semitones.
const BEND_SEMITONES: f64 = 2.0;
/// Quieter than this is silent.
const SILENT: f64 = 1e-4;
/// Its level at its hardest, at 0 dB.
const GAIN: f32 = 0.4;
/// After this many silent samples, the filters have nothing left, and it rests.
const FLUSH: usize = 4_800;
/// How many keys are remembered.
const KEYS: usize = 16;

/// Zero in place of a number too small to hear and slow to work with.
fn without_tiny(value: f32) -> f32 {
    if value.abs() < 1e-20 { 0.0 } else { value }
}

fn descriptor() -> DeviceDescriptor {
    let number =
        |id, name: &'static str, unit: &'static str, range: [f32; 3], curve, help: &'static str| {
            let [min, max, default] = range;
            ParameterDescriptor {
                id,
                name: name.into(),
                group: "Bass".into(),
                main: true,
                help: Some(help.into()),
                kind: ParameterKind::Number {
                    unit: unit.into(),
                    min,
                    max,
                    default,
                    curve,
                    smoothing_ms: GLIDE_SECONDS * 1_000.0,
                },
            }
        };
    let linear = Curve::Linear;
    DeviceDescriptor {
        id: ID.into(),
        name: "Deep bass".into(),
        kind: DeviceKind::Instrument,
        parameters: vec![
            number(
                HIT,
                "Hit",
                "%",
                [0.0, 100.0, 40.0],
                linear,
                "How hard each note starts: it falls into its pitch.",
            ),
            number(
                LENGTH,
                "Length",
                "s",
                [0.1, 10.0, 2.5],
                Curve::Exponential,
                "How long a held note rings.",
            ),
            number(
                SLIDE,
                "Slide",
                "ms",
                [0.0, 500.0, 80.0],
                linear,
                "How long the pitch takes to reach a note that overlaps the one before.",
            ),
            number(
                DRIVE,
                "Drive",
                "%",
                [0.0, 100.0, 25.0],
                linear,
                "Adds growl, which also lets small speakers play the bass.",
            ),
            number(
                TONE,
                "Tone",
                "%",
                [0.0, 100.0, 60.0],
                linear,
                "Darker, to brighter.",
            ),
            number(
                LEVEL,
                "Level",
                "dB",
                [-24.0, 12.0, 0.0],
                linear,
                "How loud it is.",
            ),
        ],
    }
}

/// A key that is down.
#[derive(Clone, Copy)]
struct Held {
    key: NoteKey,
    pitch: u8,
    velocity: u8,
    /// How it bends by itself.
    line: Line,
}

const NOBODY: Held = Held {
    key: NoteKey(0),
    pitch: 0,
    velocity: 0,
    line: Line::ZERO,
};

/// Moves in a straight line to where it was told to go.
#[derive(Clone, Copy, Default)]
struct Ramp {
    at: f64,
    to: f64,
    step: f64,
    left: u64,
}

impl Ramp {
    fn jump(&mut self, to: f64) {
        *self = Self {
            at: to,
            to,
            step: 0.0,
            left: 0,
        };
    }

    fn go(&mut self, to: f64, samples: f64) {
        let samples = samples.round();
        if samples < 1.0 {
            self.jump(to);
        } else {
            self.to = to;
            self.step = (to - self.at) / samples;
            self.left = samples as u64;
        }
    }

    fn next(&mut self) -> f64 {
        if self.left > 0 {
            self.left -= 1;
            self.at = if self.left == 0 {
                self.to
            } else {
                self.at + self.step
            };
        }
        self.at
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Stage {
    #[default]
    Silent,
    /// Rising to the level of its key.
    Attack,
    /// Ringing while its key is down.
    Ring,
    Release,
    Cut,
}

/// What `prepare` makes.
struct Playing {
    rate: f64,
    oversampler: Box<Oversampler>,
    /// How many times louder Drive pushes, how much quieter that makes what comes out, the
    /// low-pass pace and the level.
    push: Smoother,
    ease: Smoother,
    pace: Smoother,
    level: Smoother,
    /// The sample before, as it went into the curve, and its root.
    before: f32,
    root: f32,
    low: [f32; 2],
    /// The pitch of the note, without bends and without the hit.
    pitch: Ramp,
    /// The wheel and the tuning together, in semitones.
    offset: Ramp,
    /// How far above its note the hit still is, from 1 to 0.
    hit: f64,
    stage: Stage,
    envelope: f64,
    /// What the attack rises to, and how far with each sample.
    peak: f64,
    rise: f64,
    /// From 0 to 1.
    phase: f64,
    clock: u64,
    /// The line of the note that sounds, and what it was when its key came up.
    line: Line,
    sounding: Option<NoteKey>,
    /// The sample on which the last slide started.
    slid_at: u64,
    silent_for: usize,
}

/// The deep bass. Plays one note at a time.
pub struct DeepBass {
    descriptor: Arc<DeviceDescriptor>,
    /// In the order of the descriptor.
    values: [f32; 6],
    /// From -1 to 1.
    wheel: f32,
    /// In semitones.
    tuning: f32,
    /// The keys that are down, the newest last.
    held: [Held; KEYS],
    count: usize,
    playing: Option<Playing>,
}

impl Default for DeepBass {
    fn default() -> Self {
        Self::new()
    }
}

impl DeepBass {
    /// Every control starts at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them as `PlayerControls::set_parameter`
    /// does, and ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        let descriptor = descriptor();
        let mut defaults = [0.0; 6];
        for (value, parameter) in defaults.iter_mut().zip(&descriptor.parameters) {
            *value = parameter.default_value();
        }
        let mut bass = Self {
            descriptor: Arc::new(descriptor),
            values: defaults,
            wheel: 0.0,
            tuning: 0.0,
            held: [NOBODY; KEYS],
            count: 0,
            playing: None,
        };
        for (id, value) in values {
            bass.set(*id, *value);
        }
        bass
    }

    fn value(&self, id: ParameterId) -> f32 {
        let mut all = self.descriptor.parameters.iter().zip(&self.values);
        all.find(|(p, _)| p.id == id)
            .map_or(0.0, |(_, value)| *value)
    }

    /// Where Drive, Tone and Level are heading: push, ease, pace and level.
    fn targets(&self, rate: f64) -> [f32; 4] {
        let drive = self.value(DRIVE) / 100.0;
        // From barely bent to nearly square.
        let push = 0.1 * 200_f32.powf(drive);
        // Growl adds little loudness.
        let ease = 1.0 / (1.0 + 0.3 * drive);
        let hertz = 150.0 * 2_f64.powf(f64::from(self.value(TONE)) * 0.07);
        let pace = 1.0 - (-TAU * hertz.min(0.45 * rate) / rate).exp();
        [push, ease, pace as f32, GAIN * from_db(self.value(LEVEL))]
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        let mut all = self.descriptor.parameters.iter().zip(&mut self.values);
        let Some((parameter, current)) = all.find(|(p, _)| p.id == id) else {
            return;
        };
        let Some(value) = parameter.limit(value) else {
            return;
        };
        *current = value;
        let Some(rate) = self.playing.as_ref().map(|playing| playing.rate) else {
            return;
        };
        let targets = self.targets(rate);
        if let Some(playing) = &mut self.playing {
            let silent = playing.stage == Stage::Silent;
            let smoothers = [
                &mut playing.push,
                &mut playing.ease,
                &mut playing.pace,
                &mut playing.level,
            ];
            for (smoother, target) in smoothers.into_iter().zip(targets) {
                if silent {
                    smoother.jump(target);
                } else {
                    smoother.set_target(target);
                }
            }
        }
    }

    /// Starts towards where the wheel and the tuning are now.
    fn follow_offset(&mut self) {
        let to = f64::from(self.wheel) * BEND_SEMITONES + f64::from(self.tuning);
        if let Some(playing) = &mut self.playing {
            // The next note goes there at once.
            if playing.stage == Stage::Silent {
                playing.offset.jump(to);
            } else {
                playing.offset.go(to, WHEEL_SECONDS * playing.rate);
            }
        }
    }

    fn forget(&mut self, key: NoteKey) -> bool {
        let held = &self.held[..self.count];
        let Some(place) = held.iter().position(|held| held.key == key) else {
            return false;
        };
        self.held.copy_within(place + 1..self.count, place);
        self.count -= 1;
        true
    }

    fn handle(&mut self, event: DeviceEvent) {
        let slide = f64::from(self.value(SLIDE)) / 1_000.0;
        match event {
            DeviceEvent::SetParameter { id, value } => self.set(id, value),
            DeviceEvent::Bend { amount } if amount.is_finite() => {
                self.wheel = amount.clamp(-1.0, 1.0);
                self.follow_offset();
            }
            DeviceEvent::Bend { .. } | DeviceEvent::Wheel { .. } => {}
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                let slides = self.count > 0;
                self.forget(key);
                if self.count == KEYS {
                    self.held.copy_within(1.., 0);
                    self.count -= 1;
                }
                let held = Held {
                    key,
                    pitch,
                    velocity,
                    line: Line::ZERO,
                };
                self.held[self.count] = held;
                self.count += 1;
                if let Some(playing) = &mut self.playing {
                    // One that has died away cannot be heard sliding, so hit again.
                    if slides && playing.stage != Stage::Silent {
                        playing.slide_to(held, slide);
                    } else {
                        playing.hit(held);
                    }
                }
            }
            DeviceEvent::NoteOff { key } => {
                if !self.forget(key) {
                    return;
                }
                let next = self.count.checked_sub(1).map(|top| self.held[top]);
                if let Some(playing) = &mut self.playing
                    && playing.sounding == Some(key)
                {
                    match next {
                        Some(held) => playing.slide_to(held, slide),
                        None => playing.release(),
                    }
                }
            }
            DeviceEvent::MoveNote {
                key,
                control: NoteControl::Pitch,
                from,
                to,
                samples,
            } => {
                let now = self.playing.as_ref().map_or(0, |playing| playing.clock);
                let Some(line) = Line::new(NoteControl::Pitch, from, to, samples, now) else {
                    return;
                };
                let held = &mut self.held[..self.count];
                let Some(held) = held.iter_mut().find(|held| held.key == key) else {
                    return;
                };
                held.line = line;
                if let Some(playing) = &mut self.playing
                    && playing.sounding == Some(key)
                {
                    playing.bend(line);
                }
            }
            DeviceEvent::MoveNote { .. } => {}
            DeviceEvent::Cut => {
                self.count = 0;
                if let Some(playing) = &mut self.playing
                    && playing.stage != Stage::Silent
                {
                    playing.stage = Stage::Cut;
                    playing.rise = playing.envelope / (CUT_SECONDS * playing.rate);
                    playing.sounding = None;
                }
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let hit = f64::from(self.value(HIT)) / 100.0 * HIT_SEMITONES;
        let length = f64::from(self.value(LENGTH));
        let Some(playing) = &mut self.playing else {
            return;
        };
        // How much of each is left after one sample.
        let fall = 10_f64.powf(-3.0 / (length * playing.rate));
        let release = 10_f64.powf(-3.0 / (RELEASE_SECONDS * playing.rate));
        let hit_fall = (-1.0 / (HIT_SECONDS * playing.rate)).exp();
        let mut done = 0;
        while done < left.len() {
            let mut frames = (left.len() - done).min(MOST_FRAMES);
            if playing.stage == Stage::Silent {
                if playing.silent_for >= FLUSH {
                    playing.rest();
                    playing.clock += (left.len() - done) as u64;
                    return;
                }
                // So that it rests from the same sample at any block size.
                frames = frames.min(FLUSH - playing.silent_for);
                playing.silent_for += frames;
            }
            let out = &mut left[done..done + frames];
            playing.render(out, hit, [fall, release, hit_fall]);
            right[done..done + frames].copy_from_slice(out);
            done += frames;
        }
    }
}

impl Playing {
    fn new(rate: f64, [push, ease, pace, level]: [f32; 4], offset: f64) -> Self {
        let smoother = |value| Smoother::new(rate as f32, GLIDE_SECONDS, value);
        let mut playing = Self {
            rate,
            oversampler: Box::new(Oversampler::new(rate as f32)),
            push: smoother(push),
            ease: smoother(ease),
            pace: smoother(pace),
            level: smoother(level),
            before: 0.0,
            root: 1.0,
            low: [0.0; 2],
            pitch: Ramp::default(),
            offset: Ramp::default(),
            hit: 0.0,
            stage: Stage::Silent,
            envelope: 0.0,
            peak: 0.0,
            rise: 0.0,
            phase: 0.0,
            clock: 0,
            line: Line::ZERO,
            sounding: None,
            slid_at: u64::MAX,
            silent_for: FLUSH,
        };
        playing.offset.jump(offset);
        playing
    }

    /// Forgets the sound so far, which has died away.
    fn rest(&mut self) {
        self.oversampler.reset();
        (self.before, self.root, self.low) = (0.0, 1.0, [0.0; 2]);
    }

    fn hit(&mut self, held: Held) {
        // A sine that starts at 0 does not click. One that sounds carries on from where it is.
        if self.stage == Stage::Silent {
            self.phase = 0.0;
        }
        self.pitch.jump(f64::from(held.pitch));
        self.line = held.line;
        self.sounding = Some(held.key);
        self.hit = 1.0;
        self.peak = f64::from(held.velocity) / 127.0;
        self.rise = (self.peak - self.envelope) / (ATTACK_SECONDS * self.rate);
        self.stage = Stage::Attack;
        self.silent_for = 0;
    }

    fn slide_to(&mut self, held: Held, seconds: f64) {
        // From where it is heard now, so that nothing jumps.
        let now = self.pitch.at + f64::from(self.line.at(self.clock));
        self.line = held.line;
        self.pitch.jump(now - f64::from(self.line.at(self.clock)));
        self.pitch.go(f64::from(held.pitch), seconds * self.rate);
        self.sounding = Some(held.key);
        self.slid_at = self.clock;
    }

    /// Follows a new line for the note that sounds.
    fn bend(&mut self, line: Line) {
        // A note's own bend comes just after the note. The slide to it has not moved yet, so
        // it still starts where it was heard.
        if self.slid_at == self.clock && self.pitch.left > 0 {
            let jump = f64::from(line.at(self.clock)) - f64::from(self.line.at(self.clock));
            self.pitch.at -= jump;
            self.pitch.step = (self.pitch.to - self.pitch.at) / self.pitch.left as f64;
        }
        self.line = line;
    }

    fn release(&mut self) {
        if self.stage != Stage::Silent {
            self.stage = Stage::Release;
        }
        // The key is up, so it stays as far as it has bent.
        let bent = f64::from(self.line.at(self.clock));
        self.pitch.jump(self.pitch.at + bent);
        self.line = Line::ZERO;
        self.sounding = None;
    }

    /// Writes at most [`MOST_FRAMES`] samples.
    fn render(&mut self, out: &mut [f32], hit: f64, [fall, release, hit_fall]: [f64; 3]) {
        let mut pushes = [0.0; MOST_FRAMES];
        let mut evens = [0.0; MOST_FRAMES];
        let frames = out.len();
        for ((sample, push), even) in out.iter_mut().zip(&mut pushes).zip(&mut evens) {
            match self.stage {
                Stage::Silent => {}
                Stage::Attack => {
                    self.envelope += self.rise;
                    let there = if self.rise >= 0.0 {
                        self.envelope >= self.peak
                    } else {
                        self.envelope <= self.peak
                    };
                    if there {
                        (self.envelope, self.stage) = (self.peak, Stage::Ring);
                    }
                }
                Stage::Ring => self.envelope *= fall,
                Stage::Release => self.envelope *= release,
                Stage::Cut => self.envelope -= self.rise,
            }
            let fades = matches!(self.stage, Stage::Ring | Stage::Release | Stage::Cut);
            if fades && self.envelope < SILENT {
                (self.envelope, self.stage) = (0.0, Stage::Silent);
            }
            let semitones = self.pitch.next()
                + self.offset.next()
                + f64::from(self.line.at(self.clock))
                + hit * self.hit;
            self.hit *= hit_fall;
            if self.hit < 1e-9 {
                self.hit = 0.0;
            }
            self.clock += 1;
            *sample = (self.envelope * (TAU * self.phase).sin()) as f32;
            let hertz = 440.0 * ((semitones - 69.0) / 12.0).exp2();
            self.phase = (self.phase + (hertz / self.rate).min(0.45)).fract();
            *push = self.push.next_sample();
            // The top of a full sine stays where it is. From the same push, so that the two
            // never disagree while Drive turns.
            *even = (1.0 + *push * *push).sqrt() / *push * self.ease.next_sample();
        }
        let (before, root) = (&mut self.before, &mut self.root);
        self.oversampler
            .process(&mut out[..frames], |place, sound| {
                let (push, even) = (pushes[place], evens[place]);
                for sample in sound {
                    // The average of the curve from the sample before to this one, which
                    // makes far fewer false tones than its height at each sample.
                    let now = *sample * push;
                    let now_root = (1.0 + now * now).sqrt();
                    *sample = (*before + now) / (*root + now_root) * even;
                    (*before, *root) = (now, now_root);
                }
            });
        for sample in out {
            let pace = self.pace.next_sample();
            let [first, second] = &mut self.low;
            *first += pace * (*sample - *first);
            *second += pace * (*first - *second);
            // These two feed back on themselves, so they would shrink for ever.
            (*first, *second) = (without_tiny(*first), without_tiny(*second));
            *sample = *second * self.level.next_sample();
        }
    }
}

impl Device for DeepBass {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let rate = config.sample_rate;
        let offset = f64::from(self.wheel) * BEND_SEMITONES + f64::from(self.tuning);
        self.count = 0;
        self.playing = Some(Playing::new(rate, self.targets(rate), offset));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (left, right) = (context.output.left, context.output.right);
        left.fill(0.0);
        right.fill(0.0);
        let frames = left.len().min(right.len());
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            let frame = (*frame).clamp(done, frames);
            self.render(&mut left[done..frame], &mut right[done..frame]);
            done = frame;
            self.handle(*event);
        }
        self.render(&mut left[done..frames], &mut right[done..frames]);
    }

    fn reset(&mut self) {
        self.count = 0;
        if let Some(rate) = self.playing.as_ref().map(|playing| playing.rate) {
            let offset = f64::from(self.wheel) * BEND_SEMITONES + f64::from(self.tuning);
            let targets = self.targets(rate);
            if let Some(playing) = &mut self.playing {
                playing.rest();
                (playing.stage, playing.envelope) = (Stage::Silent, 0.0);
                (playing.sounding, playing.silent_for) = (None, FLUSH);
                playing.offset.jump(offset);
                let smoothers = [
                    &mut playing.push,
                    &mut playing.ease,
                    &mut playing.pace,
                    &mut playing.level,
                ];
                for (smoother, target) in smoothers.into_iter().zip(targets) {
                    smoother.jump(target);
                }
            }
        }
    }

    fn set_tuning(&mut self, semitones: f32) {
        if semitones.is_finite() {
            self.tuning = semitones;
            self.follow_offset();
        }
    }

    fn latency_samples(&self) -> u32 {
        let playing = self.playing.as_ref();
        playing.map_or(0, |playing| playing.oversampler.latency_samples())
    }

    fn tail(&self) -> Tail {
        let Some(playing) = &self.playing else {
            return Tail::Samples(0);
        };
        let ring = (2.0 * RELEASE_SECONDS * playing.rate) as u64;
        Tail::Samples(ring + u64::from(self.latency_samples()))
    }
}
