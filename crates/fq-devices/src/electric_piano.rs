//! An electric piano of our own, made from nothing but sums: no recordings.
//!
//! Each note is two dying sine tones. One is the note itself, and it goes through a bent line
//! that stands for a pickup: what is heard is how fast the place on that line changes. A soft
//! note stays where the line is nearly straight, and a hard one swings round the bend, which
//! makes it growl. The other tone is a bright, short "ting" that is not in tune with the first,
//! which is the bell. Both are made by turning a
//! point round a circle, which stays in tune however long the note is.
//!
//! What moves with time is worked out every [`STEP`] samples, counted from `prepare` or
//! `reset`, so that the sound does not depend on the size of a block.

use std::f64::consts::TAU;
use std::sync::Arc;

use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, NoteControl, NoteKey,
    ParameterDescriptor, ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail,
    TimedEvent,
};

use crate::level::amplitude;
use crate::lines::{self, Line, Lines, towards};
use crate::percussion::without_tiny;
use crate::synth::{STEP, WHEEL_SECONDS};

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.electric-piano";

/// Permanent, as are the other five.
pub const BELL: ParameterId = ParameterId(1);
pub const GROWL: ParameterId = ParameterId(2);
pub const LENGTH: ParameterId = ParameterId(3);
pub const RELEASE: ParameterId = ParameterId(4);
pub const TREMBLE: ParameterId = ParameterId(5);
pub const LEVEL: ParameterId = ParameterId(6);

/// How many notes can sound at once, including those that are fading after release.
pub const NOTES: usize = 32;
/// The extra places finish the short fade of a note that made way for another.
const PLACES: usize = 2 * NOTES;

/// How far the pitch wheel bends, in semitones.
const BEND_SEMITONES: f32 = 2.0;
/// How loud the loudest note is, before the pickup and the Level dial.
const LOUDEST_NOTE: f32 = 0.16;
/// Notes quieter than this are over: 100 dB below full.
const SILENT: f32 = 1e-5;
const ATTACK_SECONDS: f64 = 0.0015;
/// To fade a note that makes way for another, or that is cut.
const CUT_SECONDS: f64 = 0.003;
/// How long a changed dial takes to arrive, while notes sound.
const DIAL_SECONDS: f32 = 0.02;

/// How many times faster than the note the bell sounds.
const BELL_RATIO: f64 = 6.3;
/// The bell stays below this, in hertz, by coming closer to the note.
const HIGHEST_BELL: f64 = 12_000.0;
/// The bell's level beside the note's, for the hardest note and Bell at 100 %.
const BELL_LEVEL: f32 = 0.5;
/// How long the bell of middle C takes to fall by 60 dB.
const BELL_SECONDS: f64 = 0.7;

/// How far the pickup's line is from the middle. This gives even and odd overtones.
const OFF_CENTRE: f32 = 0.5;
/// How far the hardest note swings along the line, with Growl at 100 %.
const MOST_DRIVE: f32 = 6.0;
/// So that the line is never divided by nothing.
const LEAST_DRIVE: f32 = 0.05;
/// Above this frequency a note growls less, or its overtones would fold back.
const GROWL_UP_TO: f32 = 500.0;

const TREMBLE_HERTZ: f64 = 4.6;

const MIDDLE_C: f64 = 261.625_565;
/// The natural logarithm of 1000, which is 60 dB.
const SIXTY_DB: f64 = 6.907_755_278_982_137;

#[derive(Clone, Copy, PartialEq)]
enum State {
    Free,
    Held,
    Released,
    /// Making way for another note.
    Cut,
}

/// How far round a tone goes with each sample. A tone that would be too high to make, after
/// a long slide, stays just below.
fn angle(hertz: f64, rate: f64) -> f64 {
    (TAU * hertz / rate).min(3.0)
}

/// A point that turns round a circle. Its height is a sine.
#[derive(Clone, Copy)]
struct Turning {
    height: f64,
    across: f64,
    cos: f64,
    sin: f64,
}

impl Turning {
    const STILL: Self = Self {
        height: 0.0,
        across: 1.0,
        cos: 1.0,
        sin: 0.0,
    };

    fn set_speed(&mut self, hertz: f64, rate: f64) {
        (self.sin, self.cos) = angle(hertz, rate).sin_cos();
    }

    fn turn(&mut self) -> f32 {
        let height = self.height;
        self.height = height * self.cos + self.across * self.sin;
        self.across = self.across * self.cos - height * self.sin;
        height as f32
    }
}

#[derive(Clone, Copy)]
struct Voice {
    state: State,
    key: NoteKey,
    pitch: u8,
    /// From 0 to 1, how hard the key was struck.
    hard: f32,
    note: Turning,
    bell: Turning,
    /// How loud the note and the bell are at their start.
    size: f32,
    /// How much is left of the note and of the bell.
    left: f32,
    bell_left: f32,
    /// What is left is multiplied by this at every sample.
    fall: f32,
    bell_fall: f32,
    /// From 0 to 1 at the start, and from 1 to 0 when cut.
    attack: f32,
    cut: f32,
    /// How far the note swings along the pickup's line, and what makes up for its bend.
    drive: f32,
    makes_up: f32,
    /// What turns the change from one sample to the next back into a size of 1.
    per_change: f32,
    /// How loud the bell is beside the note.
    bell_share: f32,
    /// Where the note's sine was at the last sample, and the pickup's answer to it.
    swing: f32,
    picked: f32,
    /// How the note bends, brightens and swells by itself.
    lines: Lines,
    /// Where its loudness is now, on the way to its line.
    loudness: f32,
}

impl Voice {
    const FREE: Self = Self {
        state: State::Free,
        key: NoteKey(0),
        pitch: 0,
        hard: 0.0,
        note: Turning::STILL,
        bell: Turning::STILL,
        size: 0.0,
        left: 0.0,
        bell_left: 0.0,
        fall: 0.0,
        bell_fall: 0.0,
        attack: 0.0,
        cut: 1.0,
        drive: LEAST_DRIVE,
        makes_up: 1.0,
        per_change: 1.0,
        bell_share: 0.0,
        swing: 0.0,
        picked: 0.0,
        lines: Lines {
            pitch: Line::REST,
            brightness: Line::REST,
            loudness: Line::REST,
        },
        loudness: 0.0,
    };

    fn heard(&self) -> f32 {
        self.size * self.left * self.cut
    }
}

/// The dials, as they are set.
#[derive(Clone, Copy)]
struct Values {
    bell: f32,
    growl: f32,
    length: f32,
    release: f32,
    tremble: f32,
    level: f32,
}

impl Values {
    fn place(&mut self, id: ParameterId) -> Option<&mut f32> {
        Some(match id {
            BELL => &mut self.bell,
            GROWL => &mut self.growl,
            LENGTH => &mut self.length,
            RELEASE => &mut self.release,
            TREMBLE => &mut self.tremble,
            LEVEL => &mut self.level,
            _ => return None,
        })
    }
}

/// What `prepare` sets up.
struct Playing {
    rate: f64,
    voices: [Voice; PLACES],
    /// Samples since `prepare` or `reset`.
    clock: u64,
    /// How many notes there have been.
    notes: u64,
    order: [u64; PLACES],
    bell: Smoother,
    growl: Smoother,
    tremble: Smoother,
    gain: Smoother,
    /// The pitch wheel, in semitones.
    bend: Smoother,
    attack_step: f32,
    cut_step: f32,
    loudness_step: f32,
}

impl Playing {
    fn new(rate: f64, values: &Values, bend: f32) -> Self {
        let dial = |value| Smoother::new(rate as f32, DIAL_SECONDS, value);
        Self {
            rate,
            voices: [Voice::FREE; PLACES],
            clock: 0,
            notes: 0,
            order: [0; PLACES],
            bell: dial(values.bell / 100.0),
            growl: dial(values.growl / 100.0),
            tremble: dial(values.tremble / 100.0),
            gain: dial(amplitude(values.level)),
            bend: Smoother::new(rate as f32, WHEEL_SECONDS, bend),
            attack_step: (1.0 / (ATTACK_SECONDS * rate)) as f32,
            cut_step: (1.0 / (CUT_SECONDS * rate)) as f32,
            loudness_step: (1.0 / (f64::from(lines::LEAST_SECONDS) * rate)) as f32,
        }
    }

    fn is_silent(&self) -> bool {
        self.voices.iter().all(|voice| voice.state == State::Free)
    }

    /// A dial goes to its value at once if nothing can be heard to jump.
    fn set_dials(&mut self, values: &Values) {
        let targets = [
            values.bell / 100.0,
            values.growl / 100.0,
            values.tremble / 100.0,
            amplitude(values.level),
        ];
        let jump = self.is_silent();
        let dials = [
            &mut self.bell,
            &mut self.growl,
            &mut self.tremble,
            &mut self.gain,
        ];
        for (dial, target) in dials.into_iter().zip(targets) {
            if jump {
                dial.jump(target);
            } else {
                dial.set_target(target);
            }
        }
        let rate = self.rate;
        for voice in &mut self.voices {
            if voice.state != State::Free {
                set_falls(voice, values, rate);
            }
        }
    }

    fn set_bend(&mut self, semitones: f32) {
        if self.is_silent() {
            self.bend.jump(semitones);
        } else {
            self.bend.set_target(semitones);
        }
    }

    /// Sets the speed of both tones, how loud the bell is and how hard the note growls.
    fn steer(voice: &mut Voice, bend: f32, growl: f32, clock: u64, rate: f64) {
        let semitones = bend + voice.lines.pitch.at(clock);
        let from_a = f64::from(voice.pitch) - 69.0 + f64::from(semitones);
        let hertz = 440.0 * (from_a / 12.0).exp2();
        voice.note.set_speed(hertz, rate);
        voice.bell.set_speed(hertz * bell_ratio(hertz), rate);
        let brightness = 1.0 + voice.lines.brightness.at(clock);
        let reach = (GROWL_UP_TO / hertz as f32).min(1.0);
        let hard = voice.hard * voice.hard * voice.hard;
        voice.drive = LEAST_DRIVE + MOST_DRIVE * growl * hard * reach * brightness;
        voice.makes_up = (1.0 + 0.25 * voice.drive * voice.drive).sqrt() / voice.drive;
        voice.per_change = (0.5 / (0.5 * angle(hertz, rate)).sin()) as f32;
        // The bell grows with touch too, so that a hard note is brighter even without any
        // growl.
        voice.bell_share = BELL_LEVEL * (0.25 + 0.75 * voice.hard) * brightness;
        // The last sample again, as the pickup is now. A change of drive is not a movement.
        voice.picked = soft(voice.drive * voice.swing + OFF_CENTRE);
    }

    fn start(&mut self, key: NoteKey, pitch: u8, velocity: u8, values: &Values) {
        let sounding = |voice: &&Voice| matches!(voice.state, State::Held | State::Released);
        if self.voices.iter().filter(sounding).count() >= NOTES {
            // The quietest released note makes way, or else the quietest held one.
            let quietest = (self.voices.iter_mut())
                .filter(|voice| matches!(voice.state, State::Held | State::Released))
                .min_by(|a, b| {
                    let held = |voice: &Voice| voice.state == State::Held;
                    let by_state = held(a).cmp(&held(b));
                    by_state.then(a.heard().total_cmp(&b.heard()))
                });
            if let Some(voice) = quietest {
                voice.state = State::Cut;
            }
        }
        self.notes += 1;
        // A free place, or else the note that has been fading for longest.
        let place = (self.voices.iter().zip(&self.order))
            .enumerate()
            .filter(|(_, (voice, _))| matches!(voice.state, State::Free | State::Cut))
            .min_by_key(|(_, (voice, order))| (voice.state != State::Free, **order))
            .map(|(place, _)| place);
        let (rate, clock) = (self.rate, self.clock);
        let (Some(place), growl, bend) = (place, self.growl.clone(), self.bend.clone()) else {
            return;
        };
        let (Some(voice), Some(order)) = (self.voices.get_mut(place), self.order.get_mut(place))
        else {
            return;
        };
        *order = self.notes;
        let hard = f32::from(velocity.min(127)) / 127.0;
        *voice = Voice {
            state: State::Held,
            key,
            pitch,
            hard,
            size: LOUDEST_NOTE * hard * hard.sqrt(),
            left: 1.0,
            bell_left: 1.0,
            ..Voice::FREE
        };
        voice.picked = soft(OFF_CENTRE);
        set_falls(voice, values, rate);
        Self::steer(voice, value_of(bend), value_of(growl), clock, rate);
    }

    fn release(&mut self, key: NoteKey, values: &Values) {
        let rate = self.rate;
        let mut held = self.voices.iter_mut();
        if let Some(voice) = held.find(|voice| voice.state == State::Held && voice.key == key) {
            voice.state = State::Released;
            set_falls(voice, values, rate);
        }
    }

    fn cut_all(&mut self) {
        for voice in &mut self.voices {
            if voice.state != State::Free {
                voice.state = State::Cut;
            }
        }
    }

    fn move_note(&mut self, key: NoteKey, control: NoteControl, from: f32, to: f32, samples: f32) {
        let Some(line) = Line::new(control, from, to, samples, self.clock) else {
            return;
        };
        let (rate, clock) = (self.rate, self.clock);
        let (growl, bend) = (value_of(self.growl.clone()), value_of(self.bend.clone()));
        let mut held = self.voices.iter_mut();
        if let Some(voice) = held.find(|voice| voice.state == State::Held && voice.key == key) {
            voice.lines.set(control, line);
            Self::steer(voice, bend, growl, clock, rate);
        }
    }

    /// Both are as long as each other.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut done = 0;
        let frames = left.len().min(right.len());
        while done < frames {
            let into = (self.clock % STEP as u64) as usize;
            let count = (STEP - into).min(frames - done);
            let (left, right) = (
                left.get_mut(done..done + count),
                right.get_mut(done..done + count),
            );
            if let (Some(left), Some(right)) = (left, right) {
                self.step(into == 0, left, right);
            }
            done += count;
        }
    }

    /// At most [`STEP`] samples, without crossing a step.
    fn step(&mut self, starts: bool, left: &mut [f32], right: &mut [f32]) {
        let count = left.len().min(STEP);
        let (mut bells, mut gains, mut trembles) = ([0.0; STEP], [0.0; STEP], [0.0; STEP]);
        let (mut growl, mut bend) = (0.0, 0.0);
        for i in 0..count {
            let dials = (bells.get_mut(i), gains.get_mut(i), trembles.get_mut(i));
            if let (Some(bell), Some(gain), Some(tremble)) = dials {
                *bell = self.bell.next_sample();
                *gain = self.gain.next_sample();
                *tremble = self.tremble.next_sample();
            }
            let (now_growl, now_bend) = (self.growl.next_sample(), self.bend.next_sample());
            if i == 0 {
                (growl, bend) = (now_growl, now_bend);
            }
        }

        let mut sum = [0.0_f32; STEP];
        // The slope of the line where a still note rests.
        let slope = (1.0 + OFF_CENTRE * OFF_CENTRE).powf(-1.5);
        // Notes are only dropped at the end of a step, so that blocks of any size agree.
        let ends = (self.clock + count as u64).is_multiple_of(STEP as u64);
        for voice in &mut self.voices {
            if voice.state == State::Free {
                continue;
            }
            if starts {
                Self::steer(voice, bend, growl, self.clock, self.rate);
            }
            let is_cut = voice.state == State::Cut;
            let loudness = voice.lines.loudness;
            let pickup = voice.per_change * voice.makes_up / slope;
            let samples = sum.iter_mut().zip(&bells).take(count);
            for (i, (sum, bell)) in samples.enumerate() {
                let swing = voice.left * voice.note.turn();
                let ting = voice.bell.turn() * voice.bell_left * bell * voice.bell_share;
                let picked = soft(voice.drive * swing + OFF_CENTRE);
                let heard = (picked - voice.picked) * pickup;
                (voice.swing, voice.picked) = (swing, picked);
                let aim = loudness.at(self.clock + i as u64);
                voice.loudness = towards(voice.loudness, aim, self.loudness_step);
                let size = voice.size * voice.attack * voice.cut * lines::gain(voice.loudness);
                *sum += (heard + ting) * size;
                voice.attack = (voice.attack + self.attack_step).min(1.0);
                voice.left *= voice.fall;
                voice.bell_left = without_tiny(voice.bell_left * voice.bell_fall);
                if is_cut {
                    voice.cut = (voice.cut - self.cut_step).max(0.0);
                }
            }
            // The bell alone is never left: it goes first.
            if ends && voice.heard() < SILENT {
                voice.state = State::Free;
            }
        }

        let sides = left.iter_mut().zip(right.iter_mut());
        for (i, ((left, right), (sum, gain))) in sides.zip(sum.iter().zip(&gains)).enumerate() {
            let tremble = trembles.get(i).copied().unwrap_or(0.0);
            let side = if tremble > 0.0 {
                let turns = (self.clock + i as u64) as f64 * (TREMBLE_HERTZ / self.rate);
                0.9 * tremble * (TAU * turns.fract()).sin() as f32
            } else {
                0.0
            };
            *left = sum * gain * (1.0 + side);
            *right = sum * gain * (1.0 - side);
        }
        self.clock += count as u64;
    }
}

/// A smoother's value now, without moving it on.
fn value_of(mut smoother: Smoother) -> f32 {
    smoother.next_sample()
}

/// A line that is straight in the middle and flattens towards 1 and -1.
fn soft(x: f32) -> f32 {
    x / (1.0 + x * x).sqrt()
}

/// How many times faster than the note the bell sounds.
fn bell_ratio(hertz: f64) -> f64 {
    BELL_RATIO.min(HIGHEST_BELL / hertz).max(1.0)
}

/// How quickly what is left of a note goes. Low notes ring longer.
fn set_falls(voice: &mut Voice, values: &Values, rate: f64) {
    let hertz = 440.0 * ((f64::from(voice.pitch) - 69.0) / 12.0).exp2();
    let seconds = f64::from(values.length) * (MIDDLE_C / hertz).powf(0.35);
    let bell_seconds = BELL_SECONDS * (MIDDLE_C / hertz).sqrt();
    let fall = |seconds: f64| {
        let seconds = match voice.state {
            State::Released => seconds.min(f64::from(values.release) / 1_000.0),
            _ => seconds,
        };
        (-SIXTY_DB / (seconds * rate)).exp() as f32
    };
    (voice.fall, voice.bell_fall) = (fall(seconds), fall(bell_seconds));
}

/// An electric piano that answers to how hard its keys are struck, up to 32 notes at once.
pub struct ElectricPiano {
    descriptor: Arc<DeviceDescriptor>,
    values: Values,
    /// Where the pitch wheel is, from -1 to 1.
    bend: f32,
    /// Made by `prepare`.
    playing: Option<Box<Playing>>,
}

impl Default for ElectricPiano {
    fn default() -> Self {
        Self::new()
    }
}

impl ElectricPiano {
    /// Every control starts at its default.
    pub fn new() -> Self {
        let descriptor = descriptor();
        let mut values = Values {
            bell: 0.0,
            growl: 0.0,
            length: 0.0,
            release: 0.0,
            tremble: 0.0,
            level: 0.0,
        };
        for parameter in &descriptor.parameters {
            if let Some(place) = values.place(parameter.id) {
                *place = parameter.default_value();
            }
        }
        Self {
            descriptor: Arc::new(descriptor),
            values,
            bend: 0.0,
            playing: None,
        }
    }

    fn handle(&mut self, event: DeviceEvent) {
        match event {
            DeviceEvent::SetParameter { id, value } => {
                let mut parameters = self.descriptor.parameters.iter();
                let parameter = parameters.find(|parameter| parameter.id == id);
                let value = parameter.and_then(|parameter| parameter.limit(value));
                let (Some(place), Some(value)) = (self.values.place(id), value) else {
                    return;
                };
                *place = value;
                if let Some(playing) = &mut self.playing {
                    playing.set_dials(&self.values);
                }
            }
            DeviceEvent::Bend { amount } if amount.is_finite() => {
                self.bend = amount.clamp(-1.0, 1.0);
                if let Some(playing) = &mut self.playing {
                    playing.set_bend(self.bend * BEND_SEMITONES);
                }
            }
            // The modulation wheel has nothing to add to.
            DeviceEvent::Bend { .. } | DeviceEvent::Wheel { .. } => {}
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                if let Some(playing) = &mut self.playing {
                    playing.start(key, pitch, velocity, &self.values);
                }
            }
            DeviceEvent::NoteOff { key } => {
                if let Some(playing) = &mut self.playing {
                    playing.release(key, &self.values);
                }
            }
            DeviceEvent::Cut => {
                if let Some(playing) = &mut self.playing {
                    playing.cut_all();
                }
            }
            DeviceEvent::MoveNote {
                key,
                control,
                from,
                to,
                samples,
            } => {
                if let Some(playing) = &mut self.playing {
                    playing.move_note(key, control, from, to, samples);
                }
            }
        }
    }
}

impl Device for ElectricPiano {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let bend = self.bend * BEND_SEMITONES;
        self.playing = Some(Box::new(Playing::new(
            config.sample_rate,
            &self.values,
            bend,
        )));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (left, right) = (context.output.left, context.output.right);
        left.fill(0.0);
        right.fill(0.0);
        let frames = left.len().min(right.len());
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            let frame = (*frame).clamp(done, frames);
            if let Some(playing) = &mut self.playing {
                let (left, right) = (left.get_mut(done..frame), right.get_mut(done..frame));
                if let (Some(left), Some(right)) = (left, right) {
                    playing.render(left, right);
                }
            }
            done = frame;
            self.handle(*event);
        }
        if let Some(playing) = &mut self.playing {
            let (left, right) = (left.get_mut(done..frames), right.get_mut(done..frames));
            if let (Some(left), Some(right)) = (left, right) {
                playing.render(left, right);
            }
        }
    }

    fn reset(&mut self) {
        if let Some(playing) = &mut self.playing {
            let bend = self.bend * BEND_SEMITONES;
            **playing = Playing::new(playing.rate, &self.values, bend);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let Some(playing) = &self.playing else {
            return Tail::Samples(0);
        };
        // A released note is over when it has fallen by 100 dB.
        let release = f64::from(self.values.release) / 1_000.0 * (100.0 / 60.0);
        Tail::Samples((release * playing.rate) as u64 + 2 * STEP as u64)
    }
}

fn dial(
    id: ParameterId,
    name: &'static str,
    unit: &'static str,
    (min, max, default): (f32, f32, f32),
    curve: Curve,
    help: &'static str,
) -> ParameterDescriptor {
    ParameterDescriptor {
        id,
        name: name.into(),
        group: "Electric piano".into(),
        main: true,
        help: Some(help.into()),
        kind: ParameterKind::Number {
            unit: unit.into(),
            min,
            max,
            default,
            curve,
            smoothing_ms: DIAL_SECONDS * 1_000.0,
        },
    }
}

fn descriptor() -> DeviceDescriptor {
    use Curve::{Exponential, Linear};
    DeviceDescriptor {
        id: ID.into(),
        name: "Electric piano".into(),
        kind: DeviceKind::Instrument,
        parameters: vec![
            dial(
                BELL,
                "Bell",
                "%",
                (0.0, 100.0, 50.0),
                Linear,
                "How much of the bright ting at the start is heard.",
            ),
            dial(
                GROWL,
                "Growl",
                "%",
                (0.0, 100.0, 30.0),
                Linear,
                "How rough hard notes become.",
            ),
            dial(
                LENGTH,
                "Length",
                "s",
                (0.3, 20.0, 7.0),
                Exponential,
                "How long a held note rings.",
            ),
            dial(
                RELEASE,
                "Release",
                "ms",
                (20.0, 3_000.0, 250.0),
                Exponential,
                "How quickly it stops when you let go.",
            ),
            dial(
                TREMBLE,
                "Tremble",
                "%",
                (0.0, 100.0, 0.0),
                Linear,
                "How far the sound moves from side to side.",
            ),
            dial(
                LEVEL,
                "Level",
                "dB",
                (-36.0, 12.0, 0.0),
                Linear,
                "How loud it is.",
            ),
        ],
    }
}
