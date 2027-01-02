//! An organ: nine plain tones that sliders mix, and a speaker that spins.
//!
//! As in a tonewheel organ, every key shares one set of tones. Each tone is made once,
//! however many keys use it, so another key costs almost nothing. How hard a key is hit
//! changes nothing.
//!
//! Like the synth, it works most things out once every 16 samples, counted from `prepare`
//! or `reset`, so that the sound does not depend on the size of a block.

use std::array;
use std::f32::consts::TAU;
use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::noise::Noise;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, NoteKey, ParameterDescriptor,
    ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail, TimedEvent,
};

use crate::level::{SILENT_DB, amplitude};

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.organ";

/// How many sliders there are, each for one tone.
pub const TONES: usize = 9;
/// Their controls, from the deepest tone to the highest.
pub const SLIDERS: [ParameterId; TONES] = [
    ParameterId(1),
    ParameterId(2),
    ParameterId(3),
    ParameterId(4),
    ParameterId(5),
    ParameterId(6),
    ParameterId(7),
    ParameterId(8),
    ParameterId(9),
];
pub const CLICK: ParameterId = ParameterId(10);
pub const KNOCK: ParameterId = ParameterId(11);
/// Off, Slow or Fast.
pub const SPEAKER: ParameterId = ParameterId(12);
pub const LEVEL: ParameterId = ParameterId(13);

pub const SPEAKER_OFF: f32 = 0.0;
pub const SPEAKER_SLOW: f32 = 1.0;
pub const SPEAKER_FAST: f32 = 2.0;

/// The name of each slider, and how many semitones its tone is from the key.
pub const TONE_NAMES: [(&str, i32); TONES] = [
    ("Octave below", -12),
    ("Main note", 0),
    ("Fifth above", 7),
    ("Octave above", 12),
    ("High fifth", 19),
    ("Two octaves", 24),
    ("High third", 28),
    ("Top fifth", 31),
    ("Three octaves", 36),
];

/// Where the sliders start. This is also the first ready-made sound.
const DEFAULT_SLIDERS: [f32; TONES] = [100.0, 100.0, 85.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
const DEFAULT_CLICK: f32 = 30.0;
const DEFAULT_KNOCK: f32 = 0.0;

const COUNT: usize = 13;
/// How many samples each step covers.
const STEP: usize = 16;
/// The lowest and highest tones that there are, as MIDI pitches. A slider that would go
/// past an end plays the same note in the last octave that there is, as real organs do.
const LOWEST_TONE: i32 = 24;
const HIGHEST_TONE: i32 = 114;
const WHEELS: usize = (HIGHEST_TONE - LOWEST_TONE + 1) as usize;
/// The most keys that sound. One more lets the oldest go.
const MOST_KEYS: usize = 16;
/// Room for keys that are still fading.
const PLACES: usize = 32;
/// How loud one tone of one key is with its slider all the way up.
const TONE_GAIN: f32 = 0.032;
const ATTACK_SECONDS: f32 = 0.004;
const RELEASE_SECONDS: f32 = 0.003;
/// How long until the knock has fallen to a thousandth.
const KNOCK_SECONDS: f32 = 0.3;
const KNOCK_GAIN: f32 = 2.0;
/// Which tone the knock is.
const KNOCK_TONE: usize = 4;
const CLICK_SECONDS: f32 = 0.006;
const CLICK_GAIN: f32 = 0.12;
/// The click is noise above about this.
const CLICK_HERTZ: f32 = 2_000.0;
/// Below this the output is left as it is. Above it, loud peaks are rounded off, so that
/// no number of keys goes past full scale at Level 0 dB.
const KNEE: f32 = 0.7;

/// The part of the speaker that turns the high sounds, then the part for the low ones.
struct RotorKind {
    slow_hertz: f32,
    fast_hertz: f32,
    /// How long every change of speed takes.
    change_seconds: f32,
    /// How much the delay moves, which bends the pitch.
    depth_seconds: f32,
    /// How much quieter it is when it faces away.
    shade: f32,
}

const HORN: RotorKind = RotorKind {
    slow_hertz: 0.8,
    fast_hertz: 6.7,
    change_seconds: 1.5,
    depth_seconds: 0.000_35,
    shade: 0.45,
};
const DRUM: RotorKind = RotorKind {
    slow_hertz: 0.67,
    fast_hertz: 5.7,
    change_seconds: 4.0,
    depth_seconds: 0.000_2,
    shade: 0.3,
};
/// Sounds below this go to the drum, and the rest to the horn.
const CROSSOVER_HERTZ: f32 = 800.0;
/// How long sound takes from the speaker to a microphone, on average.
const DELAY_SECONDS: f32 = 0.001;
/// Where the two microphones stand, in turns of the speaker.
const MICROPHONES: [f32; 2] = [0.0, 0.3];

/// A value that takes a fixed time to reach each new target, once per step.
#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    now: f32,
    done: u32,
    steps: u32,
}

impl Glide {
    fn new(value: f32, steps: u32) -> Self {
        Self {
            from: value,
            to: value,
            now: value,
            done: steps,
            steps,
        }
    }

    fn jump(&mut self, value: f32) {
        *self = Self::new(value, self.steps);
    }

    fn aim(&mut self, to: f32) {
        if to != self.to {
            (self.from, self.to, self.done) = (self.now, to, 0);
        }
    }

    fn advance(&mut self) {
        if self.done < self.steps {
            self.done += 1;
            let part = self.done as f32 / self.steps as f32;
            self.now = if self.done == self.steps {
                self.to
            } else {
                self.from + (self.to - self.from) * part
            };
        }
    }
}

/// One turning part of the speaker.
struct Rotor {
    kind: &'static RotorKind,
    /// In turns a second.
    speed: Glide,
    /// In turns, from 0 to 1.
    angle: f64,
    /// The delay and loudness for each microphone, at the start and end of the step.
    delay: [[f32; 2]; 2],
    gain: [[f32; 2]; 2],
}

impl Rotor {
    fn new(kind: &'static RotorKind, speaker: f32, step_rate: f32) -> Self {
        let steps = (kind.change_seconds * step_rate).round().max(1.0) as u32;
        Self {
            kind,
            speed: Glide::new(Self::hertz(kind, speaker), steps),
            angle: 0.0,
            delay: [[0.0; 2]; 2],
            gain: [[1.0; 2]; 2],
        }
    }

    fn hertz(kind: &RotorKind, speaker: f32) -> f32 {
        if speaker == SPEAKER_FAST {
            kind.fast_hertz
        } else if speaker == SPEAKER_SLOW {
            kind.slow_hertz
        } else {
            0.0
        }
    }

    fn reset(&mut self, speaker: f32) {
        self.speed.jump(Self::hertz(self.kind, speaker));
        self.angle = 0.0;
        self.place(0);
        self.place(1);
    }

    /// Works out what each microphone hears, at the start (0) or end (1) of a step.
    fn place(&mut self, end: usize) {
        for (ear, offset) in MICROPHONES.iter().enumerate() {
            let facing = (TAU * (self.angle as f32 - offset)).cos();
            self.delay[ear][end] = DELAY_SECONDS - self.kind.depth_seconds * facing;
            self.gain[ear][end] = 1.0 - self.kind.shade * (1.0 - facing) / 2.0;
        }
    }

    fn advance(&mut self, step_rate: f32) {
        self.speed.advance();
        for ear in 0..2 {
            self.delay[ear][0] = self.delay[ear][1];
            self.gain[ear][0] = self.gain[ear][1];
        }
        self.angle = (self.angle + f64::from(self.speed.now) / f64::from(step_rate)).fract();
        self.place(1);
    }
}

/// A short memory of the sound, to hear it late.
struct Delay {
    samples: Vec<f32>,
    at: usize,
}

impl Delay {
    fn new(longest: usize) -> Self {
        Self {
            samples: vec![0.0; (longest + 2).next_power_of_two()],
            at: 0,
        }
    }

    fn clear(&mut self) {
        self.samples.fill(0.0);
        self.at = 0;
    }

    fn push(&mut self, sample: f32) {
        self.at = (self.at + 1) & (self.samples.len() - 1);
        self.samples[self.at] = sample;
    }

    fn ago(&self, samples: usize) -> f32 {
        // The length is a power of two, so the place is always inside.
        let mask = self.samples.len() - 1;
        self.samples[(self.at + self.samples.len() - samples) & mask]
    }

    /// Between two samples.
    fn ago_part(&self, samples: f32) -> f32 {
        let whole = samples as usize;
        let part = samples - whole as f32;
        self.ago(whole) * (1.0 - part) + self.ago(whole + 1) * part
    }
}

struct Speaker {
    rate: f32,
    horn: Rotor,
    drum: Rotor,
    /// How much of the speaker is heard: none of it when it is off.
    mix: Glide,
    mix_ramp: [f32; 2],
    /// Two filters in a row for each part, so that little of either leaks into the other.
    to_drum: [Filter; 2],
    to_horn: [Filter; 2],
    lows: Delay,
    highs: Delay,
}

impl Speaker {
    fn new(rate: f32, speaker: f32) -> Self {
        let step_rate = rate / STEP as f32;
        let longest = ((DELAY_SECONDS + HORN.depth_seconds) * rate).ceil() as usize;
        let mix_steps = (HORN.change_seconds * step_rate).round().max(1.0) as u32;
        let mut speaker_now = Self {
            rate,
            horn: Rotor::new(&HORN, speaker, step_rate),
            drum: Rotor::new(&DRUM, speaker, step_rate),
            mix: Glide::new(0.0, mix_steps),
            mix_ramp: [0.0; 2],
            to_drum: split(rate, FilterMode::LowPass),
            to_horn: split(rate, FilterMode::HighPass),
            lows: Delay::new(longest),
            highs: Delay::new(longest),
        };
        speaker_now.reset(speaker);
        speaker_now
    }

    fn reset(&mut self, speaker: f32) {
        self.horn.reset(speaker);
        self.drum.reset(speaker);
        self.jump_mix(speaker);
        for filter in self.to_drum.iter_mut().chain(&mut self.to_horn) {
            filter.reset();
        }
        self.lows.clear();
        self.highs.clear();
    }

    fn jump_mix(&mut self, speaker: f32) {
        let mix = f32::from(speaker != SPEAKER_OFF);
        self.mix.jump(mix);
        self.mix_ramp = [mix; 2];
    }

    /// Starts changing to this speed.
    fn aim(&mut self, speaker: f32) {
        for rotor in [&mut self.horn, &mut self.drum] {
            rotor.speed.aim(Rotor::hertz(rotor.kind, speaker));
        }
        self.mix.aim(f32::from(speaker != SPEAKER_OFF));
    }

    fn advance(&mut self) {
        let step_rate = self.rate / STEP as f32;
        self.horn.advance(step_rate);
        self.drum.advance(step_rate);
        self.mix.advance();
        self.mix_ramp = [self.mix_ramp[1], self.mix.now];
    }

    /// `along` goes from 0 to 1 over a step.
    fn process(&mut self, sample: f32, along: f32) -> [f32; 2] {
        let between = |[from, to]: [f32; 2]| from + (to - from) * along;
        let [first, second] = &mut self.to_drum;
        self.lows.push(second.process(first.process(sample)));
        let [first, second] = &mut self.to_horn;
        self.highs.push(second.process(first.process(sample)));
        let mix = between(self.mix_ramp);
        if mix <= 0.0 {
            return [sample; 2];
        }
        array::from_fn(|ear| {
            let turned = [(&self.horn, &self.highs), (&self.drum, &self.lows)]
                .map(|(rotor, sound)| {
                    let late = between(rotor.delay[ear]) * self.rate;
                    sound.ago_part(late) * between(rotor.gain[ear])
                })
                .iter()
                .sum::<f32>();
            sample + (turned - sample) * mix
        })
    }
}

fn split(rate: f32, mode: FilterMode) -> [Filter; 2] {
    let mut filter = Filter::new(rate);
    filter.set_mode(mode);
    filter.set(CROSSOVER_HERTZ, 0.707);
    [filter.clone(), filter]
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Free,
    Held,
    Released,
}

#[derive(Clone, Copy)]
struct Note {
    state: State,
    key: NoteKey,
    pitch: u8,
    /// How much of it is heard, from 0 to 1.
    level: f32,
    /// What is left of the knock, from 1.
    knock: f32,
    /// How many keys had been pressed before it.
    order: u64,
}

const SILENT: Note = Note {
    state: State::Free,
    key: NoteKey(0),
    pitch: 0,
    level: 0.0,
    knock: 0.0,
    order: 0,
};

/// The tone that the slider `tone` of a key plays, as a place among the wheels.
fn wheel_of(pitch: u8, tone: usize) -> usize {
    let mut pitch = i32::from(pitch) + TONE_NAMES[tone].1;
    while pitch > HIGHEST_TONE {
        pitch -= 12;
    }
    while pitch < LOWEST_TONE {
        pitch += 12;
    }
    (pitch - LOWEST_TONE) as usize
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    notes: [Note; PLACES],
    pressed: u64,
    /// How far each tone turns in one sample, where a whole turn is 2^32. Where a tone is
    /// follows from this and the clock, so tones turn whether they are heard or not.
    turns: [u32; WHEELS],
    /// How loud each tone is at the start and end of the step.
    gains: [[f32; 2]; WHEELS],
    /// How loud each tone was when a cut came, and how many samples of its fade are left.
    cut: [f32; WHEELS],
    cut_left: u32,
    cut_length: u32,
    /// The tones that can be heard in this step.
    on: [u8; WHEELS],
    on_count: usize,
    sliders: [Smoother; TONES],
    slider_now: [f32; TONES],
    knock: Smoother,
    knock_now: f32,
    level: Smoother,
    level_ramp: [f32; 2],
    click_left: f32,
    click_low: f32,
    noise: Noise,
    speaker: Speaker,
    /// The sample within the current step.
    sample: usize,
    /// How many samples there have been.
    clock: u64,
}

impl Sound {
    fn new(rate: f32, values: &[f32; COUNT]) -> Self {
        let step_rate = rate / STEP as f32;
        let smoother = || Smoother::new(step_rate, 0.02, 0.0);
        let mut sound = Self {
            rate,
            notes: [SILENT; PLACES],
            pressed: 0,
            turns: array::from_fn(|i| {
                let from_a = LOWEST_TONE + i as i32 - 69;
                let turns = 440.0 * 2_f64.powf(f64::from(from_a) / 12.0) / f64::from(rate);
                (turns * 4_294_967_296.0) as u32
            }),
            gains: [[0.0; 2]; WHEELS],
            cut: [0.0; WHEELS],
            cut_left: 0,
            cut_length: ((RELEASE_SECONDS * rate).round() as u32).max(1),
            on: [0; WHEELS],
            on_count: 0,
            sliders: array::from_fn(|_| smoother()),
            slider_now: [0.0; TONES],
            knock: smoother(),
            knock_now: 0.0,
            level: smoother(),
            level_ramp: [0.0; 2],
            click_left: 0.0,
            click_low: 0.0,
            noise: Noise::new(0x0E6A),
            speaker: Speaker::new(rate, value_of(values, SPEAKER)),
            sample: 0,
            clock: 0,
        };
        sound.jump(values);
        sound
    }

    /// Goes to the value of every control at once, because nothing has been heard.
    fn jump(&mut self, values: &[f32; COUNT]) {
        for (i, id) in SLIDERS.iter().enumerate() {
            self.slider_now[i] = slider_gain(value_of(values, *id));
            self.sliders[i].jump(self.slider_now[i]);
        }
        self.knock_now = value_of(values, KNOCK) / 100.0;
        self.knock.jump(self.knock_now);
        let level = amplitude(value_of(values, LEVEL));
        self.level.jump(level);
        self.level_ramp = [level; 2];
        self.speaker.reset(value_of(values, SPEAKER));
    }

    fn reset(&mut self, values: &[f32; COUNT]) {
        self.notes = [SILENT; PLACES];
        self.pressed = 0;
        self.gains = [[0.0; 2]; WHEELS];
        self.cut = [0.0; WHEELS];
        self.cut_left = 0;
        self.on_count = 0;
        self.click_left = 0.0;
        self.click_low = 0.0;
        self.noise.reset();
        self.sample = 0;
        self.clock = 0;
        self.jump(values);
    }

    fn follow(&mut self, id: ParameterId, values: &[f32; COUNT]) {
        if self.clock == 0 {
            self.jump(values);
            return;
        }
        let value = value_of(values, id);
        if let Some(i) = SLIDERS.iter().position(|slider| *slider == id) {
            self.sliders[i].set_target(slider_gain(value));
        } else if id == KNOCK {
            self.knock.set_target(value / 100.0);
        } else if id == LEVEL {
            self.level.set_target(amplitude(value));
        } else if id == SPEAKER {
            self.speaker.aim(value);
        }
    }

    fn note_on(&mut self, key: NoteKey, pitch: u8, velocity: u8, click: f32) {
        if velocity == 0 {
            return;
        }
        let held = self.notes.iter().filter(|n| n.state == State::Held).count();
        if held >= MOST_KEYS {
            let held = self.notes.iter_mut().filter(|n| n.state == State::Held);
            if let Some(oldest) = held.min_by_key(|n| n.order) {
                oldest.state = State::Released;
            }
        }
        // A free place, or else the oldest of those that are fading.
        let free = self.notes.iter().position(|n| n.state == State::Free);
        let place = free.or_else(|| {
            let fading = self.notes.iter().enumerate();
            let fading = fading.filter(|(_, n)| n.state == State::Released);
            fading.min_by_key(|(_, n)| n.order).map(|(i, _)| i)
        });
        let Some(place) = place else { return };
        self.pressed += 1;
        self.notes[place] = Note {
            state: State::Held,
            key,
            pitch,
            level: 0.0,
            knock: 1.0,
            order: self.pressed,
        };
        // A key that is pressed with others makes one click with them, not a louder one.
        if self.click_left == 0.0 {
            self.noise.reset();
            self.click_low = 0.0;
        }
        self.click_left = self.click_left.max(click);
    }

    fn note_off(&mut self, key: NoteKey) {
        for note in &mut self.notes {
            if note.state == State::Held && note.key == key {
                note.state = State::Released;
            }
        }
    }

    /// Ends every note from this sample on. What they sounded like fades on its own, so
    /// that a note that starts now is not touched.
    fn cut(&mut self) {
        let along = self.sample as f32 / STEP as f32;
        // At the start of a step, the last one has run to its end.
        let along = if self.sample == 0 { 1.0 } else { along };
        let left = self.cut_left as f32 / self.cut_length as f32;
        for (cut, [from, to]) in self.cut.iter_mut().zip(&mut self.gains) {
            *cut = *cut * left + *from + (*to - *from) * along;
            (*from, *to) = (0.0, 0.0);
        }
        self.cut_left = self.cut_length;
        self.notes = [SILENT; PLACES];
    }

    /// Works out how loud each tone is at the end of the next step.
    fn step(&mut self, click: f32) {
        for (now, smoother) in self.slider_now.iter_mut().zip(&mut self.sliders) {
            *now = smoother.next_sample();
        }
        self.knock_now = self.knock.next_sample();
        self.level_ramp = [self.level_ramp[1], self.level.next_sample()];
        self.speaker.advance();

        // A key with no click starts more gently.
        let attack = ATTACK_SECONDS * (1.0 - 0.9 * click);
        let rise = (STEP as f32 / (attack * self.rate)).min(1.0);
        let fall = STEP as f32 / (RELEASE_SECONDS * self.rate);
        let dies = 0.001_f32.powf(STEP as f32 / (KNOCK_SECONDS * self.rate));

        let mut targets = [0.0_f32; WHEELS];
        for note in &mut self.notes {
            match note.state {
                State::Free => continue,
                State::Held => note.level = (note.level + rise).min(1.0),
                State::Released => {
                    note.level = (note.level - fall).max(0.0);
                    if note.level == 0.0 {
                        note.state = State::Free;
                        continue;
                    }
                }
            }
            for (tone, gain) in self.slider_now.iter().enumerate() {
                targets[wheel_of(note.pitch, tone)] += note.level * gain * TONE_GAIN;
            }
            let knock = note.level * note.knock * self.knock_now;
            targets[wheel_of(note.pitch, KNOCK_TONE)] += knock * KNOCK_GAIN * TONE_GAIN;
            note.knock *= dies;
            if note.knock < 1e-4 {
                note.knock = 0.0;
            }
        }

        self.on_count = 0;
        for (i, (gain, target)) in self.gains.iter_mut().zip(targets).enumerate() {
            let was = gain[1];
            *gain = [was, target];
            let cut = if self.cut_left > 0 { self.cut[i] } else { 0.0 };
            if was != 0.0 || target != 0.0 || cut != 0.0 {
                self.on[self.on_count] = i as u8;
                self.on_count += 1;
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32], click: f32) {
        let click_falls = 0.001_f32.powf(1.0 / (CLICK_SECONDS * self.rate));
        let low_part = 1.0 - (-TAU * CLICK_HERTZ / self.rate).exp();
        let mut done = 0;
        let frames = left.len().min(right.len());
        while done < frames {
            if self.sample == 0 {
                self.step(click);
            }
            // At most to the end of the step.
            let length = (STEP - self.sample).min(frames - done);
            let tones = self.tones();
            let out = left[done..done + length]
                .iter_mut()
                .zip(&mut right[done..done + length]);
            for ((left, right), mut sum) in out.zip(tones) {
                let along = (self.sample + 1) as f32 / STEP as f32;
                if self.click_left > 0.0 {
                    let noise = self.noise.next_sample();
                    self.click_low += low_part * (noise - self.click_low);
                    sum += (noise - self.click_low) * self.click_left * CLICK_GAIN;
                    self.click_left *= click_falls;
                    if self.click_left < 1e-4 {
                        self.click_left = 0.0;
                    }
                }
                let [from, to] = self.level_ramp;
                let level = from + (to - from) * along;
                let [l, r] = self.speaker.process(sum, along);
                *left = rounded(l) * level;
                *right = rounded(r) * level;
                self.sample = (self.sample + 1) % STEP;
                self.clock += 1;
            }
            self.cut_left = self.cut_left.saturating_sub(length as u32);
            done += length;
        }
    }

    /// All the tones added together, for the samples from here to the end of the step. Only
    /// the first of them are used when a change comes sooner.
    ///
    /// Each tone is worked out for a whole step at once, which the processor does several
    /// samples at a time.
    fn tones(&self) -> [f32; STEP] {
        let along: [f32; STEP] = array::from_fn(|k| (self.sample + k + 1) as f32 / STEP as f32);
        let fade: [f32; STEP] = array::from_fn(|k| {
            self.cut_left.saturating_sub(k as u32) as f32 / self.cut_length as f32
        });
        let mut sum = [0.0; STEP];
        for &i in &self.on[..self.on_count] {
            // `on` only holds places of wheels.
            let i = usize::from(i);
            let [from, to] = self.gains[i];
            let turns = self.turns[i];
            let start = (self.clock as u32).wrapping_mul(turns);
            let cut = self.cut[i];
            for (k, sum) in sum.iter_mut().enumerate() {
                let phase = start.wrapping_add(turns.wrapping_mul(k as u32));
                let gain = from + (to - from) * along[k] + cut * fade[k];
                *sum += gain * sine(phase);
            }
        }
        sum
    }
}

/// The sine of a phase, where a whole turn is 2^32. It is out by less than one part in
/// 100,000, and costs far less than `f32::sin`.
fn sine(phase: u32) -> f32 {
    // From -1 to 1 over one turn.
    let x = phase as i32 as f32 / 2_147_483_648.0;
    // The second half of each half turn mirrors the first.
    let y = if x.abs() > 0.5 {
        (1.0 - x.abs()).copysign(x)
    } else {
        x
    };
    let y2 = y * y;
    // The start of the series for sin(πy).
    y * (std::f32::consts::PI
        + y2 * (-5.167_712 + y2 * (2.550_164 + y2 * (-0.599_264_5 + y2 * 0.082_145_89))))
}

/// Leaves quiet sound as it is, and never goes past 1.
fn rounded(sample: f32) -> f32 {
    let size = sample.abs();
    if size <= KNEE {
        sample
    } else {
        let over = (size - KNEE) / (1.0 - KNEE);
        (KNEE + (1.0 - KNEE) * over.tanh()).copysign(sample)
    }
}

/// A slider's travel feels even to the ear.
fn slider_gain(value: f32) -> f32 {
    (value / 100.0).powi(2)
}

fn place(id: ParameterId) -> Option<usize> {
    let place = (id.0 as usize).checked_sub(1)?;
    (place < COUNT).then_some(place)
}

fn value_of(values: &[f32; COUNT], id: ParameterId) -> f32 {
    place(id).map_or(0.0, |place| values[place])
}

/// An organ with nine sliders and a spinning speaker. Plays up to 16 keys.
pub struct Organ {
    descriptor: Arc<DeviceDescriptor>,
    values: [f32; COUNT],
    /// Whether the modulation wheel was last above the middle.
    wheel_up: bool,
    /// Made by `prepare`.
    sound: Option<Box<Sound>>,
}

impl Default for Organ {
    fn default() -> Self {
        Self::new()
    }
}

impl Organ {
    /// Every control starts at its default, which is the first ready-made sound.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them as a change does, and ignores controls
    /// that it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        let descriptor = descriptor();
        let defaults = array::from_fn(|i| descriptor.parameters[i].default_value());
        let mut organ = Self {
            descriptor: Arc::new(descriptor),
            values: defaults,
            wheel_up: false,
            sound: None,
        };
        for (id, value) in values {
            organ.set(*id, *value);
        }
        organ
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        let Some(place) = place(id) else { return };
        let Some(value) = self.descriptor.parameters[place].limit(value) else {
            return;
        };
        // The same value again leaves a speed that the wheel chose.
        if self.values[place] == value {
            return;
        }
        self.values[place] = value;
        if let Some(sound) = &mut self.sound {
            sound.follow(id, &self.values);
        }
    }

    /// Pushing the wheel up makes the speaker fast, and pulling it back makes it slow. A
    /// speaker that is off stays off.
    fn wheel(&mut self, amount: f32) {
        let up = amount >= 0.5;
        if up == self.wheel_up {
            return;
        }
        self.wheel_up = up;
        if value_of(&self.values, SPEAKER) == SPEAKER_OFF {
            return;
        }
        if let Some(sound) = &mut self.sound {
            let speed = if up { SPEAKER_FAST } else { SPEAKER_SLOW };
            sound.speaker.aim(speed);
        }
    }

    fn handle(&mut self, event: DeviceEvent) {
        match event {
            DeviceEvent::SetParameter { id, value } => self.set(id, value),
            DeviceEvent::Wheel { amount } if amount.is_finite() => self.wheel(amount),
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                let click = value_of(&self.values, CLICK) / 100.0;
                if let Some(sound) = &mut self.sound {
                    sound.note_on(key, pitch, velocity, click);
                }
            }
            DeviceEvent::NoteOff { key } => {
                if let Some(sound) = &mut self.sound {
                    sound.note_off(key);
                }
            }
            DeviceEvent::Cut => {
                if let Some(sound) = &mut self.sound {
                    sound.cut();
                }
            }
            // A real organ has no pitch wheel.
            DeviceEvent::Bend { .. } | DeviceEvent::Wheel { .. } | DeviceEvent::MoveNote { .. } => {
            }
        }
    }
}

impl Device for Organ {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.wheel_up = false;
        self.sound = Some(Box::new(Sound::new(
            config.sample_rate as f32,
            &self.values,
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
            let click = value_of(&self.values, CLICK) / 100.0;
            if let Some(sound) = &mut self.sound {
                sound.render(&mut left[done..frame], &mut right[done..frame], click);
            }
            done = frame;
            self.handle(*event);
        }
        let click = value_of(&self.values, CLICK) / 100.0;
        if let Some(sound) = &mut self.sound {
            sound.render(&mut left[done..frames], &mut right[done..frames], click);
        }
    }

    fn reset(&mut self) {
        self.wheel_up = false;
        if let Some(sound) = &mut self.sound {
            sound.reset(&self.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let Some(sound) = &self.sound else {
            return Tail::Samples(0);
        };
        // The release, one step to start it, and the time the sound takes in the speaker.
        let seconds = RELEASE_SECONDS + DELAY_SECONDS + HORN.depth_seconds;
        Tail::Samples((seconds * sound.rate).ceil() as u64 + 2 * STEP as u64)
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, group: &'static str, kind, help: &'static str| {
        ParameterDescriptor {
            id,
            name: name.into(),
            group: group.into(),
            main: true,
            help: Some(help.into()),
            kind,
        }
    };
    let number = |unit: &'static str, [min, max, default]: [f32; 3]| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve: Curve::Linear,
        smoothing_ms: 20.0,
    };
    let helps = [
        "A deep tone, one octave under the key.",
        "The tone of the key itself.",
        "A tone a fifth above the key, which makes it fuller.",
        "A tone one octave above the key.",
        "A tone an octave and a fifth above the key.",
        "A tone two octaves above the key.",
        "A bright tone two octaves and a third above the key.",
        "A bright tone two octaves and a fifth above the key.",
        "The highest tone, three octaves above the key.",
    ];
    let mut parameters: Vec<_> = (0..TONES)
        .map(|i| {
            control(
                SLIDERS[i],
                TONE_NAMES[i].0,
                "Tones",
                number("%", [0.0, 100.0, DEFAULT_SLIDERS[i]]),
                helps[i],
            )
        })
        .collect();
    parameters.extend([
        control(
            CLICK,
            "Click",
            "Organ",
            number("%", [0.0, 100.0, DEFAULT_CLICK]),
            "The tick of a key as it goes down.",
        ),
        control(
            KNOCK,
            "Knock",
            "Organ",
            number("%", [0.0, 100.0, DEFAULT_KNOCK]),
            "A short, hollow tone at the start of each note.",
        ),
        control(
            SPEAKER,
            "Speaker",
            "Organ",
            ParameterKind::Choice {
                names: vec!["Off".into(), "Slow".into(), "Fast".into()],
                default: SPEAKER_SLOW as usize,
            },
            "A speaker that spins. The modulation wheel changes its speed too.",
        ),
        control(
            LEVEL,
            "Level",
            "Organ",
            number("dB", [SILENT_DB, 6.0, 0.0]),
            "How loud the organ is.",
        ),
    ]);
    DeviceDescriptor {
        id: ID.into(),
        name: "Organ".into(),
        kind: DeviceKind::Instrument,
        parameters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_change_of_speed_takes_the_same_time() {
        let step_rate = 3_000.0;
        for kind in [&HORN, &DRUM] {
            let steps = (kind.change_seconds * step_rate) as usize;
            for from in [SPEAKER_OFF, SPEAKER_SLOW, SPEAKER_FAST] {
                for to in [SPEAKER_OFF, SPEAKER_SLOW, SPEAKER_FAST] {
                    let mut rotor = Rotor::new(kind, from, step_rate);
                    let end = Rotor::hertz(kind, to);
                    rotor.speed.aim(end);
                    for _ in 1..steps {
                        rotor.advance(step_rate);
                    }
                    assert_eq!(rotor.speed.now == end, from == to, "{from} to {to}");
                    rotor.advance(step_rate);
                    assert_eq!(rotor.speed.now, end, "{from} to {to}");
                }
            }
        }
    }

    #[test]
    fn a_speed_changes_from_where_it_is_and_not_at_once() {
        let mut glide = Glide::new(0.0, 100);
        glide.aim(1.0);
        for _ in 0..50 {
            glide.advance();
        }
        assert_eq!(glide.now, 0.5);
        glide.aim(0.0);
        glide.advance();
        assert!((glide.now - 0.495).abs() < 1e-6, "{}", glide.now);
    }

    #[test]
    fn the_quick_sine_is_close_to_the_true_one() {
        for i in 0..=100_000_u32 {
            let phase = i.wrapping_mul(42_949);
            let true_sine = (std::f64::consts::TAU * f64::from(phase) / 4_294_967_296.0).sin();
            let out = (f64::from(sine(phase)) - true_sine).abs();
            assert!(out < 1e-5, "{phase}: {out}");
        }
    }

    #[test]
    fn quiet_sound_is_left_alone_and_loud_sound_never_passes_full_scale() {
        for sample in [0.0, 0.3, -0.7] {
            assert_eq!(rounded(sample), sample);
        }
        let mut last = 0.0;
        for i in 0..2_000 {
            let out = rounded(i as f32 * 0.005);
            assert!(out >= last && out <= 1.0, "{out}");
            assert_eq!(rounded(-(i as f32) * 0.005), -out);
            last = out;
        }
    }

    #[test]
    fn tones_past_an_end_play_in_the_last_octave() {
        assert_eq!(wheel_of(60, 1), 60 - 24);
        assert_eq!(wheel_of(127, 8), 103 - 24);
        assert_eq!(wheel_of(0, 0), 0);
        for pitch in 0..=127 {
            for tone in 0..TONES {
                assert!(wheel_of(pitch, tone) < WHEELS);
            }
        }
    }

    #[test]
    fn controls_are_in_the_order_of_their_numbers() {
        for (i, parameter) in descriptor().parameters.iter().enumerate() {
            assert_eq!(parameter.id.0 as usize, i + 1);
        }
        assert_eq!(descriptor().parameters.len(), COUNT);
    }
}
