//! An effect that chops a sound in time with the song: it repeats a slice, plays it
//! backwards, drops it to half speed, stops it like a tape or silences it.
//!
//! A pattern has 16 steps in each bar. Steps of one kind that follow each other make a run,
//! which is cut at each half bar. Each kind can only play what has already been heard:
//!
//! - **Repeat** plays the step before the run, over and over.
//! - **Backwards** plays back from where the run starts.
//! - **Half speed** plays the first half of the run, slowly.
//! - **Stop** slows down until it stands still at the end of the run.
//!
//! The place in the pattern comes from the place in the song, so it is the same wherever
//! playing starts.

use std::hint::black_box;
use std::sync::Arc;

use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, ParameterDescriptor, ParameterId,
    ParameterKind, ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};

use crate::effect::{Controls, GLIDE_MS, copy};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.chop";

pub const BARS: ParameterId = ParameterId(1);
pub const MIX: ParameterId = ParameterId(2);
/// The first step. Each of the others follows it.
const FIRST_STEP: u32 = 100;

pub const STEPS_IN_BAR: usize = 16;
/// How many steps the longest pattern has.
pub const STEPS: usize = 4 * STEPS_IN_BAR;
const CONTROLS: usize = STEPS + 2;
/// A run is cut here, so that nothing looks back further than one bar.
const LONGEST_RUN: usize = STEPS_IN_BAR / 2;

/// How long the fades around a step take, and from one pattern to the next.
const FADE_SECONDS: f64 = 0.003;
const CHANGE_SECONDS: f64 = 0.005;
/// A tape that is stopping gets quieter below this part of its speed.
const QUIET_BELOW: f64 = 0.2;
/// The slowest tempo of a song, which says how long a bar can be.
const SLOWEST_BPM: f64 = 20.0;

/// What one step does. The values are stored in songs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    #[default]
    Play = 0,
    Repeat = 1,
    Backwards = 2,
    Half = 3,
    Stop = 4,
    Silence = 5,
}

impl Step {
    pub const ALL: [Self; 6] = [
        Self::Play,
        Self::Repeat,
        Self::Backwards,
        Self::Half,
        Self::Stop,
        Self::Silence,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Repeat => "Repeat",
            Self::Backwards => "Backwards",
            Self::Half => "Half speed",
            Self::Stop => "Stop",
            Self::Silence => "Silence",
        }
    }

    /// The step that a control's value stands for.
    pub fn of(value: f32) -> Self {
        Self::ALL.get(value as usize).copied().unwrap_or_default()
    }
}

/// The control of the step at this place, from 0. Saved songs store it.
pub const fn step_id(place: usize) -> ParameterId {
    ParameterId(FIRST_STEP + place as u32)
}

/// How many bars a pattern has, for a value of [`BARS`].
pub fn bars(value: f32) -> usize {
    1 << (value as usize).min(2)
}

#[derive(Clone, Copy, PartialEq)]
struct Pattern {
    /// How many steps are used.
    length: usize,
    steps: [Step; STEPS],
}

impl Pattern {
    /// All Play, which leaves the sound as it is.
    const NONE: Self = Self {
        length: STEPS_IN_BAR,
        steps: [Step::Play; STEPS],
    };

    fn of(values: &[f32; CONTROLS]) -> Self {
        let [bars_value, _, steps @ ..] = values;
        let mut pattern = Self {
            length: bars(*bars_value) * STEPS_IN_BAR,
            ..Self::NONE
        };
        for (step, value) in pattern.steps.iter_mut().zip(steps) {
            *step = Step::of(*value);
        }
        pattern
    }

    fn at(&self, place: i64) -> Step {
        let place = place.rem_euclid(self.length as i64) as usize;
        self.steps.get(place).copied().unwrap_or_default()
    }

    /// The first step of the run that `place` is in, and how many steps it has.
    fn run(&self, place: i64) -> (i64, i64) {
        let kind = self.at(place);
        let half = LONGEST_RUN as i64;
        let cut = place.div_euclid(half) * half;
        let (mut first, mut end) = (place, place + 1);
        while first > cut && self.at(first - 1) == kind {
            first -= 1;
        }
        while end < cut + half && self.at(end) == kind {
            end += 1;
        }
        (first, end - first)
    }
}

/// The input so far, up to a bar and a little.
struct Kept {
    left: Vec<f32>,
    right: Vec<f32>,
    /// Where the next sample goes.
    next: usize,
    /// How many samples it holds. Older places count as silence, so that emptying it takes
    /// no time.
    held: usize,
}

impl Kept {
    fn new(length: usize) -> Self {
        let [mut left, mut right] = [vec![0.0; length], vec![0.0; length]];
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here, and not on the audio thread. `black_box` stops the compiler
        // from leaving this out.
        black_box(left.as_mut_slice()).fill(0.0);
        black_box(right.as_mut_slice()).fill(0.0);
        Self {
            left,
            right,
            next: 0,
            held: 0,
        }
    }

    fn write(&mut self, [left, right]: [f32; 2]) {
        for (side, sample) in [(&mut self.left, left), (&mut self.right, right)] {
            if let Some(place) = side.get_mut(self.next) {
                *place = sample;
            }
        }
        self.next = if self.next + 1 >= self.left.len() {
            0
        } else {
            self.next + 1
        };
        self.held = (self.held + 1).min(self.left.len());
    }

    /// The sound this many samples before the last one written.
    fn back(&self, samples: usize) -> [f32; 2] {
        if samples >= self.held {
            return [0.0; 2];
        }
        let length = self.left.len();
        let place = (self.next + length - 1 - samples) % length;
        [&self.left, &self.right].map(|side| side.get(place).copied().unwrap_or(0.0))
    }

    /// The same between two samples.
    fn between(&self, samples: f64) -> [f32; 2] {
        let whole = samples as usize;
        let part = (samples - whole as f64) as f32;
        let near = self.back(whole);
        if part <= 0.0 {
            return near;
        }
        let far = self.back(whole + 1);
        [0, 1].map(|i| near[i] + part * (far[i] - near[i]))
    }
}

/// Where a sample is in the song.
#[derive(Clone, Copy)]
struct Moment {
    /// In steps from the start.
    steps: f64,
    /// How many samples a step has.
    samples: f64,
}

/// What `pattern` makes of the sound at this moment.
fn heard(pattern: &Pattern, kept: &Kept, moment: Moment, fade: f64) -> [f32; 2] {
    let place = (moment.steps + 1e-7).floor() as i64;
    let kind = pattern.at(place);
    let (first, length) = pattern.run(place);
    let run = length as f64 * moment.samples;
    // Samples since the first one of the run.
    let since = ((moment.steps - first as f64) * moment.samples + 1e-4)
        .floor()
        .max(0.0);
    let left_to_go = run - since;
    let around = |from: f64, to: f64| (from / fade).min(to / fade).min(1.0) as f32;
    let (back, level) = match kind {
        Step::Play => {
            // Only beside a step that is not Play is there anything to fade.
            let before = pattern.at(first - 1) != Step::Play;
            let after = pattern.at(first + length) != Step::Play;
            let up = if before { since / fade } else { 1.0 };
            let down = if after { left_to_go / fade } else { 1.0 };
            (0.0, up.min(down).min(1.0) as f32)
        }
        Step::Silence => (0.0, 0.0),
        Step::Repeat => {
            let turn = (since / moment.samples).floor();
            let into = since - turn * moment.samples;
            let back = ((turn + 1.0) * moment.samples).round();
            (back, around(into, moment.samples - into))
        }
        Step::Backwards => (2.0 * since, around(since, left_to_go)),
        Step::Half => (since / 2.0, around(since, left_to_go)),
        Step::Stop => {
            let part = (since / run).min(1.0);
            let quiet = ((1.0 - part) / QUIET_BELOW).min(1.0) as f32;
            (since * part / 2.0, around(since, left_to_go) * quiet)
        }
    };
    let level = level.max(0.0);
    let sound = kept.between(back);
    if level >= 1.0 {
        sound
    } else {
        sound.map(|sample| sample * level)
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    kept: Kept,
    /// What is heard, what was before it, and what the controls ask for.
    pattern: Pattern,
    old: Pattern,
    wanted: Pattern,
    /// How far the change from `old` has come, from 0 to 1.
    changed: f64,
    /// The tempo it last played at, which says how long it can ring.
    bpm: f64,
    /// From 0 to 1, and how far it moves with each sample.
    mix: f32,
    mix_wanted: f32,
    mix_step: f32,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, values: &[f32; CONTROLS]) -> Self {
        // A bar at the slowest tempo, which is the furthest that any step looks back, and
        // some room.
        let longest = (rate * 60.0 / SLOWEST_BPM * 4.5) as usize;
        let mut sound = Self {
            rate,
            kept: Kept::new(longest),
            pattern: Pattern::NONE,
            old: Pattern::NONE,
            wanted: Pattern::NONE,
            changed: 1.0,
            bpm: 120.0,
            mix: 1.0,
            mix_wanted: 1.0,
            mix_step: 0.0,
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn follow(&mut self, values: &[f32; CONTROLS]) {
        self.wanted = Pattern::of(values);
        let mix = values[1] / 100.0;
        if mix != self.mix_wanted {
            self.mix_wanted = mix;
            self.mix_step = (mix - self.mix) / (f64::from(GLIDE_MS) / 1_000.0 * self.rate) as f32;
        }
        if self.fresh {
            self.mix = mix;
        }
    }

    fn reset(&mut self, values: &[f32; CONTROLS]) {
        self.kept.next = 0;
        self.kept.held = 0;
        self.changed = 1.0;
        self.fresh = true;
        self.follow(values);
    }

    /// Changes the sound in place. The first sample is `start` steps into the song, each
    /// sample goes `each` steps on, and a stopped song plays everything as it comes.
    fn render(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        playing: bool,
        [start, each]: [f64; 2],
    ) {
        let fade = (FADE_SECONDS * self.rate).max(1.0);
        let change = 1.0 / (CHANGE_SECONDS * self.rate).max(1.0);
        let wanted = if playing { self.wanted } else { Pattern::NONE };
        for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
            if self.fresh {
                self.pattern = wanted;
                self.changed = 1.0;
                self.fresh = false;
            } else if self.changed >= 1.0 && self.pattern != wanted {
                (self.old, self.pattern) = (self.pattern, wanted);
                self.changed = 0.0;
            }
            let dry = [*left, *right].map(|s| if s.is_finite() { s } else { 0.0 });
            self.kept.write(dry);
            let moment = Moment {
                steps: start + i as f64 * each,
                samples: 1.0 / each,
            };
            let mut wet = heard(&self.pattern, &self.kept, moment, fade);
            if self.changed < 1.0 {
                let old = heard(&self.old, &self.kept, moment, fade);
                let share = self.changed as f32;
                wet = [0, 1].map(|side| old[side] + share * (wet[side] - old[side]));
                self.changed += change;
            }
            if self.mix != self.mix_wanted {
                self.mix += self.mix_step;
                let past = (self.mix_wanted - self.mix) * self.mix_step <= 0.0;
                if past {
                    self.mix = self.mix_wanted;
                }
            }
            for ((sample, dry), wet) in [left, right].into_iter().zip(dry).zip(wet) {
                // The sum would lose the sign of a zero.
                *sample = if wet == dry {
                    dry
                } else if self.mix >= 1.0 {
                    wet
                } else {
                    dry + self.mix * (wet - dry)
                };
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
        }
    }
}

/// Chops a sound in time with the song.
pub struct Chop {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Chop {
    /// Every control at its default, which is every step on Play.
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

impl Default for Chop {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Chop {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate, &self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self { controls, sound } = self;
        let (left, right) = (context.output.left, context.output.right);
        let input = context.inputs.first();
        copy(input.map_or(&[], |input| input.left), left);
        copy(input.map_or(&[], |input| input.right), right);
        let frames = left.len().min(right.len());
        let Transport {
            playing,
            bpm,
            position,
        } = context.transport;
        let mut done = 0;
        let end = TimedEvent {
            frame: frames,
            event: DeviceEvent::Cut,
        };
        for TimedEvent { frame, event } in context.events.iter().chain([&end]) {
            let frame = (*frame).max(done).min(frames);
            if let Some(sound) = sound {
                sound.bpm = bpm.max(SLOWEST_BPM);
                // In steps, which are a quarter of a beat each.
                let each = bpm.max(1.0) / 60.0 / sound.rate * 4.0;
                let time = [position * 4.0 + done as f64 * each, each];
                sound.render(
                    &mut left[done..frame],
                    &mut right[done..frame],
                    playing,
                    time,
                );
            }
            done = frame;
            if let DeviceEvent::SetParameter { id, value } = event {
                controls.set(*id, *value);
                if let Some(sound) = sound {
                    sound.follow(&controls.values);
                }
            }
        }
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(&self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        // It can play again what it heard up to a bar and a step ago.
        Tail::Samples(
            self.sound
                .as_ref()
                .map_or(0, |s| (s.rate * 60.0 / s.bpm * 4.5).ceil() as u64),
        )
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: String, main, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Chop".into(),
        main,
        help: Some(help.into()),
        kind,
    };
    let mut parameters = vec![
        control(
            BARS,
            "Length".into(),
            true,
            ParameterKind::Choice {
                names: vec!["1 bar".into(), "2 bars".into(), "4 bars".into()],
                default: 0,
            },
            "How long the pattern is before it starts again.",
        ),
        control(
            MIX,
            "Mix".into(),
            true,
            ParameterKind::Number {
                unit: "%".into(),
                min: 0.0,
                max: 100.0,
                default: 100.0,
                curve: Curve::Linear,
                smoothing_ms: GLIDE_MS,
            },
            "How much of the chopped sound there is.",
        ),
    ];
    parameters.extend((0..STEPS).map(|place| {
        control(
            step_id(place),
            format!("Step {}", place + 1),
            false,
            ParameterKind::Choice {
                names: Step::ALL.map(|step| step.name().into()).to_vec(),
                default: 0,
            },
            "What the sound does on this step.",
        )
    }));
    DeviceDescriptor {
        id: ID.into(),
        name: "Chop".into(),
        kind: DeviceKind::Effect,
        parameters,
    }
}
