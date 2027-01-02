//! A synth with up to four waves, a filter, two envelopes and slow movement.
//!
//! Most settings are worked out once every 16 samples, which costs far less than
//! doing so for each one. These steps count from `prepare` or `reset`, so that the
//! sound does not depend on the size of a block. Anything that sets a level moves in
//! a straight line within a step, because jumps can be heard as a buzz.

use std::array;
use std::f32::consts::FRAC_PI_4;
use std::sync::Arc;

use fq_dsp::envelope::Envelope;
pub use fq_dsp::envelope::EnvelopeSettings;
use fq_dsp::filter::Filter;
use fq_dsp::lfo::{Lfo, LfoShape};
use fq_dsp::oscillator::{Oscillator, Waveform};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Device, DeviceDescriptor, DeviceEvent, NoteControl, ParameterId, ProcessConfig, ProcessContext,
    Tail, TimedEvent,
};

use fq_engine::scope::{KEPT_AT_FIRST, NUMBERS, Scope};

use crate::controls::{self, *};
use crate::level::{amplitude, from_db};
use crate::lines::{self, KeyLines, Line, Lines, Pressed, towards};
use crate::voices::{Change, PLACES, Voices};

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.synth";

/// How many samples each step covers.
pub(crate) const STEP: usize = 16;
/// The time to fade a voice that must make way, a tone that changes its wave, and
/// the jumps of the LFO.
const FADE_SECONDS: f32 = 0.003;
/// The time to reach each new position of a wheel. Some wheels send only 128 of them.
pub(crate) const WHEEL_SECONDS: f32 = 0.01;
/// How much vibrato the modulation wheel adds at its end, in semitones.
const WHEEL_VIBRATO: f32 = 0.5;
/// The same for pressing a key as hard as possible, if the amount is at its end. Where it
/// starts, in the middle, that is as much as the wheel.
const PRESSURE_VIBRATO: f32 = 2.0 * WHEEL_VIBRATO;
/// How far a note can open or close the filter by itself, in octaves. As the Brightness dial.
pub const BRIGHTNESS_OCTAVES: f32 = 4.0;
/// Leaves room for several notes below the ceiling.
const VOICE_GAIN: f32 = 0.15;
/// `Envelope` allows no longer time.
const LONGEST_SECONDS: f32 = 60.0;

/// Up to four waves, a filter, two envelopes and slow movement. Plays up to 16 notes.
pub struct Synth {
    descriptor: Arc<DeviceDescriptor>,
    /// What each control is set to.
    values: Values,
    /// Where both wheels are, and how hard the keyboard is pressed.
    wheels: Wheels,
    voices: Voices,
    /// Made by `prepare`.
    sound: Option<Box<Sound>>,
    /// Gets what goes into the filters of all notes together, what comes out, and the whole
    /// sound.
    scope: Arc<Scope>,
}

/// Where the newest note is now, for drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteNow {
    /// Where the filter is, with everything that moves it.
    pub cutoff_hertz: f32,
    pub q: f32,
    /// How far the filter's own movement for the note is, as [`Envelope::place`], and how far
    /// that opens the filter, from 0 to 1.
    pub filter_place: f32,
    pub filter_level: f32,
    /// How many turns the sweep has made since the note began, and where it is, from -1 to 1.
    pub sweep_turns: f32,
    pub sweep: f32,
    /// The same as the two of the filter, for the volume. How hard the key was hit does not count.
    pub volume_place: f32,
    pub volume_level: f32,
    /// How far the pitch wheel and the note's own line bend it, in semitones.
    pub bend: f32,
    /// How far vibrato moves each wave, in semitones.
    pub vibrato: [f32; MOST_WAVES],
    /// How often its whole sound repeats, or nearly does.
    pub hertz: f32,
    /// Another number for each new note. They start again after a few thousand.
    pub note: f32,
}

impl NoteNow {
    /// `None` while no note sounds. Give it the synth's own [`Scope`].
    pub fn read(scope: &Scope) -> Option<Self> {
        let numbers = scope.numbers();
        let [cutoff_hertz, q, filter_place, filter_level, ..] = numbers;
        let [_, _, _, _, sweep_turns, sweep, ..] = numbers;
        let [
            ..,
            volume_place,
            volume_level,
            bend,
            v1,
            v2,
            v3,
            v4,
            hertz,
            note,
            _,
        ] = numbers;
        (cutoff_hertz > 0.0).then_some(Self {
            cutoff_hertz,
            q,
            filter_place,
            filter_level,
            sweep_turns,
            sweep,
            volume_place,
            volume_level,
            bend,
            vibrato: [v1, v2, v3, v4],
            hertz,
            note,
        })
    }

    fn numbers(self) -> [f32; NUMBERS] {
        let [v1, v2, v3, v4] = self.vibrato;
        [
            self.cutoff_hertz,
            self.q,
            self.filter_place,
            self.filter_level,
            self.sweep_turns,
            self.sweep,
            self.volume_place,
            self.volume_level,
            self.bend,
            v1,
            v2,
            v3,
            v4,
            self.hertz,
            self.note,
            0.0,
        ]
    }
}

#[derive(Clone, Copy, Default)]
struct Wheels {
    /// From -1 to 1.
    bend: f32,
    /// From 0 to 1.
    modulation: f32,
    /// From 0 to 1.
    pressure: f32,
}

impl Wheels {
    /// How far notes are bent, in semitones.
    fn semitones(&self, values: &Values) -> f32 {
        self.bend * values.get(BEND_RANGE).round()
    }

    /// The vibrato that is added, in semitones.
    fn vibrato(&self) -> f32 {
        self.modulation * WHEEL_VIBRATO
    }
}

impl Default for Synth {
    fn default() -> Self {
        Self::new()
    }
}

impl Synth {
    /// Every control starts at its default, which is the first preset.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them as `PlayerControls::set_parameter`
    /// does, and ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        let mut synth = Self {
            descriptor: Arc::new(controls::descriptor()),
            values: Values(array::from_fn(|i| CONTROLS[i].default_value())),
            wheels: Wheels::default(),
            voices: Voices::new(),
            sound: None,
            scope: Arc::default(),
        };
        for (id, value) in values {
            synth.set(*id, *value);
        }
        synth
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        let Some(place) = place(id) else { return };
        let Some(value) = CONTROLS[place].limit(value) else {
            return;
        };
        self.values.0[place] = value;
        let mut sound = self.sound.as_mut();
        match id {
            ONE_NOTE | SLIDE_PANEL => {
                let on = self.values.get(ONE_NOTE) * plays(self.values.get(SLIDE_PANEL)) > 0.0;
                self.voices.set_one_at_a_time(on, |change| {
                    if let Some(sound) = &mut sound {
                        sound.apply(change, &self.values, &self.wheels);
                    }
                });
            }
            ALWAYS_GLIDE => self.voices.set_always_glide(value > 0.0),
            BEND_RANGE => self.move_wheels(),
            _ => {
                if let Some(sound) = sound {
                    sound.follow(place, &self.values);
                }
            }
        }
    }

    /// Starts gliding to where the wheels are now.
    fn move_wheels(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.follow_wheels(&self.values, &self.wheels);
        }
    }

    fn handle(&mut self, event: DeviceEvent) {
        let (sound, values, wheels) = (&mut self.sound, &self.values, &self.wheels);
        match event {
            DeviceEvent::SetParameter { id, value } => self.set(id, value),
            DeviceEvent::Bend { amount } if amount.is_finite() => {
                self.wheels.bend = amount.clamp(-1.0, 1.0);
                self.move_wheels();
            }
            DeviceEvent::Wheel { amount } if amount.is_finite() => {
                self.wheels.modulation = amount.clamp(0.0, 1.0);
                self.move_wheels();
            }
            DeviceEvent::Pressure { amount } if amount.is_finite() => {
                self.wheels.pressure = amount.clamp(0.0, 1.0);
                if let Some(sound) = sound {
                    sound.pressure = self.wheels.pressure;
                }
            }
            DeviceEvent::Bend { .. }
            | DeviceEvent::Wheel { .. }
            | DeviceEvent::Pressure { .. }
            | DeviceEvent::Join { .. }
            | DeviceEvent::LetGoKept => {}
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                if let Some(sound) = sound {
                    sound.free_silent(&mut self.voices);
                    let loudness = sound.loudness();
                    let apply = |change| sound.apply(change, values, wheels);
                    self.voices.note_on(key, pitch, velocity, &loudness, apply);
                }
            }
            DeviceEvent::NoteOff { key } => {
                if let Some(sound) = sound {
                    self.voices.note_off(key, |change| {
                        sound.apply(change, values, wheels);
                    });
                    sound.keys.remove(key);
                }
            }
            DeviceEvent::MoveNote {
                key,
                control,
                from,
                to,
                samples,
            } => {
                if let Some(sound) = sound
                    && self.voices.is_down(key)
                    && let Some(line) = Line::new(control, from, to, samples, sound.clock)
                {
                    sound.keys.set(key, control, line);
                    if let Some(place) = self.voices.place_of(key) {
                        sound.move_voice(place, control, line);
                    }
                }
            }
            DeviceEvent::Cut => {
                if let Some(sound) = sound {
                    sound.free_silent(&mut self.voices);
                    self.voices
                        .cut_all(|change| sound.apply(change, values, wheels));
                }
            }
        }
    }
}

impl Device for Synth {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.voices.reset();
        self.sound = Some(Box::new(Sound::new(
            config.sample_rate as f32,
            &self.values,
            &self.wheels,
        )));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (left, right) = (context.output.left, context.output.right);
        left.fill(0.0);
        right.fill(0.0);
        let frames = left.len().min(right.len());
        let watched = self.scope.is_watched();
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            let frame = (*frame).clamp(done, frames);
            if let Some(sound) = &mut self.sound {
                let scope = watched.then_some(&*self.scope);
                sound.render(&mut left[done..frame], &mut right[done..frame], scope);
            }
            done = frame;
            self.handle(*event);
        }
        if let Some(sound) = &mut self.sound {
            let scope = watched.then_some(&*self.scope);
            sound.render(&mut left[done..frames], &mut right[done..frames], scope);
            sound.free_silent(&mut self.voices);
            if let Some(scope) = scope {
                let now = sound.note_now();
                // The picture of the wave needs up to 0.175 s of it, or two turns of one that
                // takes longer. This leaves some to spare.
                let seconds = now.map_or(0.0, |now| f32::max(0.2, 2.5 / now.hertz));
                if seconds * sound.rate > KEPT_AT_FIRST as f32 {
                    scope.keep_longer();
                }
                scope.note(now.map(NoteNow::numbers).unwrap_or_default());
            }
        }
    }

    fn reset(&mut self) {
        self.voices.reset();
        if let Some(sound) = &mut self.sound {
            sound.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        Oscillator::LATENCY_SAMPLES
    }

    fn tail(&self) -> Tail {
        let Some(sound) = &self.sound else {
            return Tail::Samples(0);
        };
        Tail::Samples(sound.tail(&self.values))
    }

    fn scope(&self) -> Option<Arc<Scope>> {
        Some(Arc::clone(&self.scope))
    }
}

/// The value of every control, in the order of [`CONTROLS`].
#[derive(Clone)]
struct Values([f32; COUNT]);

impl Values {
    /// Every id used here is in the table, and a test checks that.
    fn get(&self, id: ParameterId) -> f32 {
        place(id).map_or(0.0, |place| self.0[place])
    }

    /// A simple dial, from -1 to 1.
    fn dial(&self, id: ParameterId) -> Dial {
        Dial::new(self.get(id) / 100.0)
    }

    /// The vibrato with the Movement dial included, but not the modulation wheel.
    fn vibrato_cents(&self) -> f32 {
        let movement = self.dial(MOVEMENT);
        self.get(VIBRATO) * movement.down + 15.0 * movement.up
    }

    fn release_seconds(&self) -> f32 {
        let release = self.get(VOLUME_RELEASE) / 1_000.0 * 8_f32.powf(self.dial(LENGTH).x);
        release.min(LONGEST_SECONDS)
    }
}

/// `up` goes from 0 to 1 as it turns right, and `down` from 1 to 0 as it turns left.
struct Dial {
    x: f32,
    up: f32,
    down: f32,
}

impl Dial {
    fn new(x: f32) -> Self {
        Self {
            x,
            up: x.max(0.0),
            down: 1.0 + x.min(0.0),
        }
    }
}

/// For each wave, a number.
type Waves = [f32; MOST_WAVES];

const SHAPES: [ParameterId; MOST_WAVES] = [WAVE_1, WAVE_2, WAVE_3, WAVE_4];
/// The choices of waves, of the filter and of Movement.
const CHOICES: [ParameterId; 2] = [FILTER_WAVES, MOVEMENT_WAVES];

/// How much of a panel plays, for its choice.
fn plays(choice: f32) -> f32 {
    f32::from(choice < PANEL_OFF)
}

/// How much of each wave a panel changes, which is all or nothing. One that is not there counts
/// as changed, so that the waves can go together.
fn shares(choice: ParameterId, values: &Values) -> Waves {
    let added = |state| values.get(state) != WAVE_NOT_ADDED;
    let there = [true, true, added(WAVE_3_STATE), added(WAVE_4_STATE)];
    let has_pair = !(there[2] || there[3]);
    let chosen = values.get(choice) as u32;
    let has = |wave: usize| chosen & (1 << wave) != 0;
    // Without Wave 2, a sound of two waves has nothing to choose.
    let is_every = has_pair && values.get(WAVE_2_ON) == 0.0;
    if is_every || !(0..MOST_WAVES).any(|wave| there[wave] && has(wave)) {
        return [1.0; MOST_WAVES];
    }
    array::from_fn(|wave| f32::from(!there[wave] || has(wave)))
}

/// The value that a control glides towards: octaves for frequencies, how much of it plays for
/// a panel or a wave, and otherwise the control's own unit.
fn glides_to(place: usize, value: f32) -> f32 {
    match CONTROLS[place].id {
        CUTOFF | LFO_SPEED | SWEEP_SPEED => value.log2(),
        FILTER_PANEL | MOVEMENT_PANEL | SLIDE_PANEL | SPREAD_PANEL => plays(value),
        WAVE_3_STATE | WAVE_4_STATE => f32::from(value == WAVE_ON),
        TUNING_1 | TUNING_2 | TUNING_3 | TUNING_4 => value.round(),
        _ => value,
    }
}

/// The value of [`LFO_WAVE`].
fn lfo_shape(wave: u8) -> LfoShape {
    match wave {
        0 => LfoShape::Sine,
        1 => LfoShape::Triangle,
        2 => LfoShape::RampDown,
        _ => LfoShape::Square,
    }
}

/// This part of the way, which is exact at both ends.
fn towards_part(from: f32, to: f32, part: f32) -> f32 {
    if part >= 1.0 {
        to
    } else {
        from + (to - from) * part
    }
}

/// What pressing harder adds: vibrato in semitones, how far the filter opens in octaves, and
/// loudness as in [`lines::gain`].
type Pressure = [f32; 3];

/// What pressing a key as hard as possible does. `amount` is from 0 to 1.
fn pressure(changes: f32, amount: f32) -> Pressure {
    let to = |choice, most: f32| {
        if changes == choice {
            most * amount
        } else {
            0.0
        }
    };
    [
        to(PRESSURE_WOBBLE, PRESSURE_VIBRATO),
        to(PRESSURE_BRIGHTNESS, BRIGHTNESS_OCTAVES),
        to(PRESSURE_LOUDNESS, 1.0),
    ]
}

/// What every voice shares, worked out from the controls and the dials.
#[derive(Clone)]
struct Settings {
    /// How far each tone is from the note, in semitones.
    tuning: Waves,
    /// How loud each tone is on the left and right, before the filter.
    tones: [[f32; 2]; MOST_WAVES],
    /// In octaves, where 0 is 1 Hz.
    cutoff: f32,
    q: f32,
    /// How many octaves the cutoff moves for each semitone.
    follow_pitch: f32,
    /// In octaves.
    shape_amount: f32,
    filter: EnvelopeSettings,
    volume: EnvelopeSettings,
    /// How much of the sound goes through the filter. The rest goes past it.
    filtered: f32,
    /// How much of each wave the filter is for. The rest always goes past it.
    through: Waves,
    lfo_shape: LfoShape,
    lfo_hertz: f32,
    /// The shape and speed of the filter's own sweep, or `None` if it goes with the vibrato.
    sweep: Option<(LfoShape, f32)>,
    /// Of each wave, in semitones.
    vibrato: Waves,
    /// In octaves.
    wobble: f32,
    /// In dB.
    touch_volume: f32,
    /// In octaves.
    touch_brightness: f32,
    /// What pressing a key as hard as possible adds.
    pressure: Pressure,
    output: f32,
}

impl Settings {
    /// `through` and `bent` are how much of each wave the filter and Movement change.
    fn new(v: &Values, [through, bent]: [Waves; 2]) -> Self {
        let brightness = v.dial(BRIGHTNESS);
        let softness = v.dial(SOFTNESS);
        let length = v.dial(LENGTH);
        let movement = v.dial(MOVEMENT);
        let spreads = v.get(SPREAD_PANEL);
        let thickness = Dial::new(v.dial(THICKNESS).x * spreads);
        let width = Dial::new(v.dial(WIDTH).x * spreads);

        let first = amplitude(v.get(LEVEL_1));
        let second = amplitude(v.get(LEVEL_2));
        let thicker = (second * thickness.down + 0.8 * thickness.up).min(1.0);
        let before = first * first + second * second;
        let after = first * first + thicker * thicker;
        // Keeps the loudness about the same.
        let scale = if before == 0.0 {
            1.0
        } else if after == 0.0 {
            2.0
        } else {
            (before / after).sqrt().min(2.0)
        };
        // Without Wave 2, Wave 1 is as loud as it was, and in the middle.
        let pair = [first * scale, thicker * scale * v.get(WAVE_2_ON)];
        let added = [(WAVE_3_STATE, LEVEL_3), (WAVE_4_STATE, LEVEL_4)].map(|(state, level)| {
            let on = v.get(state);
            if on == 0.0 {
                0.0
            } else {
                amplitude(v.get(level)) * on
            }
        });
        let spread = (v.get(SPREAD) * spreads / 100.0 * width.down + width.up).min(1.0);
        let angles = spread_angles(pair, spread);
        // The other way round, so that the sound does not lean.
        let swapped = spread_angles(added, spread);
        let angles = [angles[0], angles[1], -swapped[0], -swapped[1]];
        let amplitudes = [pair[0], pair[1], added[0], added[1]];
        // The filter raises the peak, so turn its input down by half as much.
        let resonance = v.get(RESONANCE);
        let filtered = v.get(FILTER_PANEL);
        let quieter = 10_f32.powf(-resonance / 40.0);
        let tones = array::from_fn(|i| {
            if amplitudes[i] == 0.0 {
                return [0.0; 2];
            }
            let drive = towards_part(1.0, quieter, filtered * through[i]);
            let (right, left) = (FRAC_PI_4 + angles[i]).sin_cos();
            [amplitudes[i] * drive * left, amplitudes[i] * drive * right]
        });
        let vibrato = v.vibrato_cents() / 100.0 * v.get(MOVEMENT_PANEL);

        let stretch = 8_f32.powf(length.x);
        let shape = |attack, decay, sustain, release| EnvelopeSettings {
            attack: (v.get(attack) * softness.down + 250.0 * softness.up) / 1_000.0,
            decay: v.get(decay) / 1_000.0 * stretch,
            sustain: v.get(sustain) / 100.0 * length.down,
            release: v.get(release) / 1_000.0 * stretch,
        };
        Self {
            tuning: [
                v.get(TUNING_1) + v.get(FINE_1) / 100.0,
                v.get(TUNING_2) + (v.get(FINE_2) * thickness.down + 20.0 * thickness.up) / 100.0,
                v.get(TUNING_3) + v.get(FINE_3) / 100.0,
                v.get(TUNING_4) + v.get(FINE_4) / 100.0,
            ],
            tones,
            cutoff: v.get(CUTOFF) + BRIGHTNESS_OCTAVES * brightness.x - softness.x,
            q: 0.707 * from_db(resonance),
            follow_pitch: v.get(FOLLOW_PITCH) / 100.0 / 12.0,
            shape_amount: v.get(SHAPE_AMOUNT),
            filter: shape(FILTER_ATTACK, FILTER_DECAY, FILTER_SUSTAIN, FILTER_RELEASE),
            volume: shape(VOLUME_ATTACK, VOLUME_DECAY, VOLUME_SUSTAIN, VOLUME_RELEASE),
            filtered,
            through,
            lfo_shape: lfo_shape(v.get(LFO_WAVE) as u8),
            lfo_hertz: v.get(LFO_SPEED).exp2(),
            sweep: (v.get(SWEEP_WAVE) as u8)
                .checked_sub(1)
                .map(|wave| (lfo_shape(wave), v.get(SWEEP_SPEED).exp2())),
            vibrato: bent.map(|share| vibrato * share),
            wobble: v.get(WOBBLE) * movement.down + 1.5 * movement.up,
            touch_volume: v.get(TOUCH_VOLUME),
            touch_brightness: v.get(TOUCH_BRIGHTNESS),
            pressure: pressure(v.get(PRESSURE_CHANGES), v.get(PRESSURE_AMOUNT) / 100.0),
            output: amplitude(v.get(OUTPUT_LEVEL)),
        }
    }
}

/// What the filter does, how each note goes and what moves, once the six simple dials have had
/// their say. For drawing, and for the controls that show it. How hard a key is hit changes the
/// cutoff further, and is left out. So is whether each panel is on, and for which waves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heard {
    pub cutoff_hertz: f32,
    pub q: f32,
    pub volume: EnvelopeSettings,
    /// How the filter moves during each note.
    pub filter: EnvelopeSettings,
    /// In cents.
    pub vibrato: f32,
    /// How far the filter sweeps up and down, in octaves.
    pub sweep: f32,
    /// How loud each wave is. 0 is silent.
    pub waves: [f32; MOST_WAVES],
}

/// `value` gives the value of a control, or `None` for its default. Values are limited as
/// the synth limits them. Not for the audio thread.
pub fn heard(value: impl Fn(ParameterId) -> Option<f32>) -> Heard {
    let values = Values(array::from_fn(|place| {
        let control = &CONTROLS[place];
        let value = match control.id {
            FILTER_PANEL | MOVEMENT_PANEL | SPREAD_PANEL | SLIDE_PANEL | FILTER_WAVES
            | MOVEMENT_WAVES => None,
            id => value(id).and_then(|value| control.limit(value)),
        };
        glides_to(place, value.unwrap_or(control.default_value()))
    }));
    let settings = Settings::new(&values, [[1.0; MOST_WAVES]; 2]);
    Heard {
        cutoff_hertz: settings.cutoff.exp2().clamp(20.0, 20_000.0),
        q: settings.q,
        volume: settings.volume,
        filter: settings.filter,
        vibrato: values.vibrato_cents(),
        sweep: settings.wobble,
        waves: settings.tones.map(|[left, right]| left.hypot(right)),
    }
}

impl Heard {
    /// How much louder or quieter the filter makes this frequency, in dB.
    pub fn filter_db(&self, hertz: f32) -> f32 {
        let ratio = (hertz / self.cutoff_hertz).powi(2);
        let power = (1.0 - ratio).powi(2) + ratio / (self.q * self.q);
        -10.0 * power.log10()
    }

    /// How much of a decay or a release is left after this part of it.
    pub fn left_after(part: f32) -> f32 {
        fq_dsp::envelope::left_after(part)
    }
}

/// How far each tone moves to the right, from 0 in the middle to 45° at one side. The
/// louder tone moves less, so that the sound never leans.
fn spread_angles([first, second]: [f32; 2], spread: f32) -> [f32; 2] {
    let quieter = FRAC_PI_4 * spread;
    let (low, high) = (first.min(second), first.max(second));
    let ratio = if high > 0.0 { low / high } else { 0.0 };
    // At most 1, so there is always an answer.
    let louder = (ratio * ratio * (2.0 * quieter).sin()).asin() / 2.0;
    if first >= second {
        [-louder, quieter]
    } else {
        [-quieter, louder]
    }
}

/// The wave of one tone. A new wave would click, so the tone fades out, changes and
/// fades in again.
struct Wave {
    now: f32,
    wanted: f32,
    /// Goes from the number of steps in a fade down to 0, which is silent.
    level: u32,
}

impl Wave {
    /// Moves on by one step.
    fn advance(&mut self, steps: u32) {
        if self.now == self.wanted {
            self.level = (self.level + 1).min(steps);
        } else if self.level > 0 {
            self.level -= 1;
        } else {
            self.now = self.wanted;
            self.level = 1;
        }
    }

    fn waveform(&self) -> Waveform {
        match self.now as u8 {
            0 => Waveform::Sine,
            1 => Waveform::Triangle,
            2 => Waveform::Saw,
            _ => Waveform::Square,
        }
    }

    /// Makes every wave sound equally loud.
    fn gain(&self) -> f32 {
        match self.waveform() {
            Waveform::Sine => 0.816,
            Waveform::Triangle | Waveform::Saw => 1.0,
            Waveform::Square => 0.577,
        }
    }
}

/// A level that moves in a straight line during each step.
#[derive(Clone, Copy, Default)]
struct Ramp {
    from: f32,
    to: f32,
}

impl Ramp {
    /// Starts the next step.
    fn advance(&mut self, to: f32) {
        self.from = self.to;
        self.to = to;
    }

    fn jump(&mut self, to: f32) {
        *self = Self { from: to, to };
    }

    /// The level at a sample of the step, from 0. The last one reaches the end.
    fn at(&self, sample: usize) -> f32 {
        self.from + (self.to - self.from) * ((sample + 1) as f32 / STEP as f32)
    }
}

/// What both wheels do to every voice, in semitones.
#[derive(Clone, Copy, Default)]
struct Pull {
    bend: f32,
    vibrato: f32,
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    smoothers: [Smoother; COUNT],
    /// Where the smoothers are now.
    now: Values,
    /// Whether a smoother or a wave is still moving.
    moving: bool,
    settings: Settings,
    /// Whether the envelopes have not been told of new settings.
    shapes_changed: bool,
    waves: [Wave; MOST_WAVES],
    /// How many steps a wave takes to fade out.
    fade_steps: u32,
    /// How loud each tone is on the left and right.
    tones: [[Ramp; 2]; MOST_WAVES],
    /// Which of them can be heard in this step. The others cost next to nothing.
    heard: [bool; MOST_WAVES],
    output: Ramp,
    /// How much of the sound goes through the filter.
    filtered: Ramp,
    /// How much of each wave the filter is for.
    through: [Ramp; MOST_WAVES],
    /// How much of each wave the filter and Movement change, in the order of [`CHOICES`].
    share_smoothers: [[Smoother; MOST_WAVES]; 2],
    /// Where these are now.
    shares: [Waves; 2],
    /// How far notes are bent, in semitones.
    bend: Smoother,
    /// The vibrato from the modulation wheel, in semitones.
    vibrato: Smoother,
    /// Where these two are now.
    pull: Pull,
    /// How hard the keyboard is pressed, from 0 to 1. Each voice glides there by itself.
    pressure: f32,
    /// The sample within the current step.
    sample: usize,
    /// How many samples there have been, for `Line`.
    clock: u64,
    /// How the notes whose keys are down move by themselves.
    keys: KeyLines,
    /// One for each place in `Voices`.
    voices: Vec<Voice>,
    /// How often a note has started or gone to another key, for drawing.
    notes: u64,
}

impl Sound {
    fn new(rate: f32, values: &Values, wheels: &Wheels) -> Self {
        let step_rate = rate / STEP as f32;
        let mut sound = Self {
            rate,
            smoothers: array::from_fn(|i| {
                let seconds = match CONTROLS[i].id {
                    // `Envelope` glides to a new level itself.
                    FILTER_SUSTAIN | VOLUME_SUSTAIN => 0.0,
                    // These would click.
                    WAVE_2_ON | WAVE_3_STATE | WAVE_4_STATE | FILTER_PANEL | MOVEMENT_PANEL
                    | SPREAD_PANEL => FADE_SECONDS,
                    _ => CONTROLS[i].smoothing_seconds(),
                };
                Smoother::new(step_rate, seconds, 0.0)
            }),
            now: values.clone(),
            moving: false,
            settings: Settings::new(values, [[1.0; MOST_WAVES]; 2]),
            shapes_changed: false,
            waves: SHAPES.map(|id| Wave {
                now: values.get(id),
                wanted: values.get(id),
                level: 0,
            }),
            fade_steps: ((FADE_SECONDS * step_rate).ceil() as u32).max(1),
            tones: Default::default(),
            heard: [false; MOST_WAVES],
            output: Ramp::default(),
            filtered: Ramp::default(),
            through: Default::default(),
            share_smoothers: array::from_fn(|_| {
                array::from_fn(|_| Smoother::new(step_rate, FADE_SECONDS, 1.0))
            }),
            shares: [[1.0; MOST_WAVES]; 2],
            bend: Smoother::new(step_rate, WHEEL_SECONDS, 0.0),
            vibrato: Smoother::new(step_rate, WHEEL_SECONDS, 0.0),
            pull: Pull::default(),
            pressure: wheels.pressure,
            sample: 0,
            clock: 0,
            keys: KeyLines::new(),
            voices: vec![Voice::new(rate); PLACES],
            notes: 0,
        };
        sound.jump(values, wheels);
        sound
    }

    fn reset(&mut self) {
        self.sample = 0;
        self.keys.clear();
        for voice in &mut self.voices {
            voice.silence();
        }
    }

    fn is_quiet(&self) -> bool {
        !self.voices.iter().any(|voice| voice.playing)
    }

    /// Goes to the value of every control at once, because nothing can be heard.
    fn jump(&mut self, values: &Values, wheels: &Wheels) {
        for (i, smoother) in self.smoothers.iter_mut().enumerate() {
            let value = glides_to(i, values.0[i]);
            smoother.jump(value);
            self.now.0[i] = value;
        }
        for (wave, id) in self.waves.iter_mut().zip(SHAPES) {
            wave.wanted = values.get(id);
            wave.now = wave.wanted;
            wave.level = self.fade_steps;
        }
        for (panel, choice) in CHOICES.into_iter().enumerate() {
            self.shares[panel] = shares(choice, values);
            for (smoother, share) in self.share_smoothers[panel]
                .iter_mut()
                .zip(self.shares[panel])
            {
                smoother.jump(share);
            }
        }
        self.moving = false;
        self.settings = Settings::new(&self.now, self.shares);
        for tone in 0..MOST_WAVES {
            for side in 0..2 {
                self.tones[tone][side].jump(self.tone_gain(tone, side));
            }
        }
        self.heard = self.tones.map(can_be_heard);
        self.output.jump(self.settings.output);
        self.filtered.jump(self.settings.filtered);
        for (ramp, to) in self.through.iter_mut().zip(self.settings.through) {
            ramp.jump(to);
        }
        self.pull = Pull {
            bend: wheels.semitones(values),
            vibrato: wheels.vibrato(),
        };
        self.bend.jump(self.pull.bend);
        self.vibrato.jump(self.pull.vibrato);
    }

    /// Starts gliding to where the wheels are now.
    fn follow_wheels(&mut self, values: &Values, wheels: &Wheels) {
        // The next note goes there at once.
        if !self.is_quiet() {
            self.bend.set_target(wheels.semitones(values));
            self.vibrato.set_target(wheels.vibrato());
        }
    }

    /// Starts gliding to a control's new value.
    fn follow(&mut self, place: usize, values: &Values) {
        // The next note goes to every value at once.
        if self.is_quiet() {
            return;
        }
        let value = glides_to(place, values.0[place]);
        match CONTROLS[place].id {
            WAVE_1 => self.waves[0].wanted = value,
            WAVE_2 => self.waves[1].wanted = value,
            WAVE_3 => self.waves[2].wanted = value,
            WAVE_4 => self.waves[3].wanted = value,
            // A note may start or end on this sample, so do not wait for the next step.
            FILTER_ATTACK | FILTER_DECAY | FILTER_SUSTAIN | FILTER_RELEASE | VOLUME_ATTACK
            | VOLUME_DECAY | VOLUME_SUSTAIN | VOLUME_RELEASE | GLIDE | PRESSURE_CHANGES => {
                self.smoothers[place].jump(value);
                self.now.0[place] = value;
                self.shapes_changed = true;
                return;
            }
            FILTER_WAVES | MOVEMENT_WAVES => self.follow_shares(values),
            WAVE_2_ON | WAVE_3_STATE | WAVE_4_STATE => {
                self.smoothers[place].set_target(value);
                self.follow_shares(values);
            }
            _ => self.smoothers[place].set_target(value),
        }
        self.moving = true;
    }

    /// Starts gliding to the waves that each panel changes now.
    fn follow_shares(&mut self, values: &Values) {
        for (smoothers, choice) in self.share_smoothers.iter_mut().zip(CHOICES) {
            for (smoother, share) in smoothers.iter_mut().zip(shares(choice, values)) {
                smoother.set_target(share);
            }
        }
    }

    /// Tells the envelopes about new settings.
    fn update_shapes(&mut self) {
        if !self.shapes_changed {
            return;
        }
        self.shapes_changed = false;
        self.settings = Settings::new(&self.now, self.shares);
        for voice in self.voices.iter_mut().filter(|voice| voice.playing) {
            voice.volume.set(self.settings.volume);
            voice.filter_shape.set(self.settings.filter);
        }
    }

    /// Returns whether the voice is silent, and so free.
    fn apply(&mut self, change: Change, values: &Values, wheels: &Wheels) -> bool {
        self.update_shapes();
        let place = match change {
            Change::Start { place, .. }
            | Change::Move { place, .. }
            | Change::Release { place }
            | Change::Cut { place } => place,
        };
        if let Change::Start { place, .. } = change {
            // It may be reusing a voice that still sounds.
            if let Some(voice) = self.voices.get_mut(place) {
                voice.playing = false;
            }
            if self.is_quiet() {
                self.jump(values, wheels);
            }
        }
        let glide_steps = self.now.get(GLIDE) / 1_000.0 * self.rate / STEP as f32;
        let glide_steps = glide_steps.round() as u32;
        let Some(voice) = self.voices.get_mut(place) else {
            return true;
        };
        match change {
            Change::Start {
                pitch,
                velocity,
                glide_from,
                ..
            } => {
                voice.start(pitch, velocity, &self.settings, &self.waves);
                if let Some(from) = glide_from {
                    voice.pitch = f32::from(from);
                    voice.glide(pitch, glide_steps);
                }
                voice.changed_key = self.clock;
                self.notes += 1;
                (voice.order, voice.number) = (self.notes, self.notes as u16);
                voice.press(self.pressure, &self.settings, self.clock);
                voice.move_on(&self.settings, self.pull, self.heard, self.clock);
                voice.gain.jump(voice.gain.to);
            }
            Change::Move { key, pitch, .. } => {
                voice.glide(pitch, glide_steps);
                voice.follow_key(self.keys.get(key), self.clock);
                self.notes += 1;
                voice.order = self.notes;
            }
            Change::Release { .. } => {
                voice.stay(self.clock);
                voice.release(&self.settings);
            }
            Change::Cut { .. } => {
                if voice.level() == 0.0 {
                    voice.playing = false;
                } else {
                    voice.cut_left = Some(voice.cut_samples);
                }
            }
        }
        !voice.playing
    }

    /// Moves a voice that plays a note whose key is down.
    fn move_voice(&mut self, place: usize, control: NoteControl, line: Line) {
        if let Some(voice) = self.voices.get_mut(place) {
            voice.move_note(control, line, self.clock);
            if control == NoteControl::Pressure {
                voice.press(self.pressure, &self.settings, self.clock);
            }
        }
    }

    /// Tells `Voices` which places are free.
    fn free_silent(&mut self, voices: &mut Voices) {
        for (place, voice) in self.voices.iter_mut().enumerate() {
            voice.stop_if_silent();
            if !voice.playing {
                voices.finished(place);
            }
        }
    }

    /// How loud each place is. A voice that is still in its attack counts at its full
    /// level. Otherwise each note of a slow pad would cut off the one before it.
    fn loudness(&self) -> [f32; PLACES] {
        let mut loudness = [0.0; PLACES];
        for (loudness, voice) in loudness.iter_mut().zip(&self.voices) {
            if voice.playing {
                let in_attack = voice.attack_left > 0 && voice.release_left.is_none();
                let level = if in_attack { 1.0 } else { voice.volume_level };
                *loudness = level * voice.gain.to * voice.cut_gain();
            }
        }
        loudness
    }

    fn tone_gain(&self, tone: usize, side: usize) -> f32 {
        let wave = &self.waves[tone];
        let fade = wave.level as f32 / self.fade_steps as f32;
        self.settings.tones[tone][side] * wave.gain() * fade
    }

    /// Works out everything for the next 16 samples.
    fn next_step(&mut self) {
        if self.moving {
            self.moving = false;
            for (smoother, now) in self.smoothers.iter_mut().zip(&mut self.now.0) {
                if smoother.is_moving() {
                    *now = smoother.next_sample();
                    self.moving |= smoother.is_moving();
                }
            }
            let smoothers = self.share_smoothers.as_flattened_mut().iter_mut();
            for (smoother, now) in smoothers.zip(self.shares.as_flattened_mut()) {
                if smoother.is_moving() {
                    *now = smoother.next_sample();
                    self.moving |= smoother.is_moving();
                }
            }
            for wave in &mut self.waves {
                wave.advance(self.fade_steps);
                self.moving |= wave.level != self.fade_steps || wave.now != wave.wanted;
            }
            self.shapes_changed = true;
        }
        let was_moving = self.shapes_changed;
        self.update_shapes();
        for tone in 0..MOST_WAVES {
            for side in 0..2 {
                let gain = self.tone_gain(tone, side);
                self.tones[tone][side].advance(gain);
            }
        }
        let before = std::mem::replace(&mut self.heard, self.tones.map(can_be_heard));
        if was_moving {
            for (i, wave) in self.waves.iter().enumerate() {
                if !is_tuned(i, self.heard) {
                    continue;
                }
                for voice in self.voices.iter_mut().filter(|voice| voice.playing) {
                    voice.tones[i].set_waveform(wave.waveform());
                    if !is_tuned(i, before) {
                        // It stood still, so it starts as in a new note.
                        voice.tones[i].reset(0.0);
                    }
                }
            }
        }
        self.output.advance(self.settings.output);
        self.filtered.advance(self.settings.filtered);
        for (ramp, to) in self.through.iter_mut().zip(self.settings.through) {
            ramp.advance(to);
        }
        self.pull = Pull {
            bend: self.bend.next_sample(),
            vibrato: self.vibrato.next_sample(),
        };
        for voice in self.voices.iter_mut().filter(|voice| voice.playing) {
            voice.press(self.pressure, &self.settings, self.clock);
            voice.move_on(&self.settings, self.pull, self.heard, self.clock);
        }
    }

    /// Where the newest note is, of those that can still be heard.
    fn note_now(&self) -> Option<NoteNow> {
        let playing = self.voices.iter().filter(|voice| voice.playing);
        let voice = playing.max_by_key(|voice| voice.order)?;
        let (cutoff, q) = voice.filter_setting;
        Some(NoteNow {
            cutoff_hertz: cutoff.exp2().clamp(20.0, 20_000.0),
            q,
            filter_place: voice.filter_shape.place(),
            filter_level: voice.filter_level,
            sweep_turns: voice.sweep_turns as f32 + voice.sweep.place(),
            sweep: voice.sweep_now,
            volume_place: voice.volume.place(),
            volume_level: voice.volume_level,
            bend: self.pull.bend + voice.lines.pitch.at(self.clock),
            vibrato: voice.vibrato,
            hertz: hertz(self.main_pitch(voice)),
            note: f32::from(voice.number),
        })
    }

    /// The pitch that the whole sound of a note repeats with, or nearly: that of its lowest wave
    /// that is not much quieter than the loudest. Of two that are only a little apart, it is
    /// the louder one's.
    fn main_pitch(&self, voice: &Voice) -> f32 {
        let gains = self.tones.map(|[left, right]| left.to + right.to);
        let waves = gains.into_iter().zip(voice.tone_pitches).zip(self.heard);
        let waves = || {
            waves
                .clone()
                .filter(|(_, heard)| *heard)
                .map(|(wave, _)| wave)
        };
        let loudest = waves().fold(0.0, |most, (gain, _)| f32::max(most, gain));
        let counts = waves().filter(|(gain, _)| *gain >= 0.25 * loudest);
        let Some(lowest) = counts.map(|(_, pitch)| pitch).reduce(f32::min) else {
            return voice.pitch;
        };
        let near = waves().filter(|(_, pitch)| (pitch - lowest).abs() < 1.0);
        let first = near.reduce(|best, next| if next.0 > best.0 { next } else { best });
        first.map_or(lowest, |(_, pitch)| pitch)
    }

    /// Adds the sound to two blocks of the same length, which must be silent. Sends what the
    /// filters do to `scope`.
    fn render(&mut self, left: &mut [f32], right: &mut [f32], scope: Option<&Scope>) {
        let mut rest = (left, right);
        while !rest.0.is_empty() {
            if self.is_quiet() {
                self.sample = (self.sample + rest.0.len()) % STEP;
                self.clock += rest.0.len() as u64;
                if let Some(scope) = scope {
                    scope.write_silence(rest.0.len());
                }
                return;
            }
            if self.sample == 0 {
                self.next_step();
            }
            self.update_shapes();
            let frames = rest.0.len().min(STEP - self.sample);
            let (left, right) = rest;
            let (left, more_left) = left.split_at_mut(frames);
            let (right, more_right) = right.split_at_mut(frames);
            self.render_within_step(left, right, scope);
            rest = (more_left, more_right);
            self.sample = (self.sample + frames) % STEP;
            self.clock += frames as u64;
        }
    }

    fn render_within_step(&mut self, left: &mut [f32], right: &mut [f32], scope: Option<&Scope>) {
        // The voices share these, so work them out once.
        let at = |ramp: Ramp| array::from_fn(|i| ramp.at(self.sample + i));
        let mut gains = [[[0.0; STEP]; 2]; MOST_WAVES];
        let is_all = |ramp: &Ramp| ramp.from == 1.0 && ramp.to == 1.0;
        let filtered = (!is_all(&self.filtered)).then(|| at(self.filtered));
        let mut is_apart = false;
        for (wave, gains) in gains.iter_mut().enumerate() {
            if self.heard[wave] {
                *gains = self.tones[wave].map(at);
                is_apart |= !is_all(&self.through[wave]);
            }
        }
        let past = is_apart.then(|| {
            let mut past = [[[0.0; STEP]; 2]; MOST_WAVES];
            for wave in (0..MOST_WAVES).filter(|wave| self.heard[*wave]) {
                let through: [f32; STEP] = at(self.through[wave]);
                for side in 0..2 {
                    for i in 0..STEP {
                        let gain = gains[wave][side][i];
                        let part = filtered.as_ref().map_or(1.0, |filtered| filtered[i]);
                        past[wave][side][i] = gain * (1.0 - through[i] * part);
                        gains[wave][side][i] = gain * through[i];
                    }
                }
            }
            past
        });
        let mix = Mix {
            heard: self.heard,
            gains,
            past,
            filtered,
        };
        let mut seen = scope.map(|_| Seen::default());
        for voice in self.voices.iter_mut().filter(|voice| voice.playing) {
            let (sample, now) = (self.sample, self.clock);
            voice.render(left, right, &mix, seen.as_mut(), sample, now);
            voice.stop_if_silent();
        }
        let output: [f32; STEP] = at(self.output);
        for ((left, right), output) in left.iter_mut().zip(right.iter_mut()).zip(output) {
            *left = ceiling(*left * output);
            *right = ceiling(*right * output);
        }
        if let (Some(scope), Some(mut seen)) = (scope, seen) {
            let both = seen.before.iter_mut().zip(&mut seen.after);
            for ((before, after), output) in both.zip(output) {
                // Half, for the middle of the two sides.
                *before *= 0.5 * output;
                *after *= 0.5 * output;
            }
            let frames = left.len().min(STEP);
            let mut whole = [0.0; STEP];
            let sides = left.iter().zip(&*right);
            for (whole, (left, right)) in whole.iter_mut().zip(sides) {
                *whole = 0.5 * (left + right);
            }
            let Seen { before, after } = &seen;
            scope.write(&before[..frames], &after[..frames], &whole[..frames]);
        }
    }

    /// How many samples until everything is silent, once every key is up.
    fn tail(&self, values: &Values) -> u64 {
        // The controls may still be gliding, so take the longer of the two.
        let mut from = self.now.clone();
        from.0[place(LENGTH).unwrap_or(0)] = values.get(LENGTH);
        let seconds = values
            .release_seconds()
            .max(self.now.release_seconds())
            .max(from.release_seconds());
        let release = samples(seconds, self.rate);
        let voices = self.voices.iter().filter(|voice| voice.playing);
        let left = voices.filter_map(|voice| voice.release_left);
        left.fold(release, u64::max)
            .max(samples(FADE_SECONDS, self.rate))
    }
}

/// Leaves quiet sounds alone and rounds off loud ones, so that nothing passes 1.
fn ceiling(sample: f32) -> f32 {
    let size = sample.abs();
    if size <= 0.5 {
        sample
    } else {
        (0.5 + 0.5 * ((size - 0.5) / 0.5).tanh()).copysign(sample)
    }
}

/// The same as `Envelope` uses for the length of a stage.
fn samples(seconds: f32, rate: f32) -> u64 {
    let seconds = seconds.min(LONGEST_SECONDS);
    ((f64::from(seconds) * f64::from(rate)).round() as u64).max(1)
}

/// The pitch is in semitones, where 69 is 440 Hz.
fn hertz(pitch: f32) -> f32 {
    440.0 * ((pitch - 69.0) / 12.0).exp2()
}

/// Whether a wave with these levels for the left and right makes any sound in this step.
fn can_be_heard(levels: [Ramp; 2]) -> bool {
    levels.iter().any(|ramp| ramp.from != 0.0 || ramp.to != 0.0)
}

/// Whether the pitch of a wave follows the note. Waves 1 and 2 keep their place in the cycle
/// while they are silent. Waves 3 and 4 stand still, because most sounds do not have them.
fn is_tuned(wave: usize, heard: [bool; MOST_WAVES]) -> bool {
    wave < 2 || heard[wave]
}

/// For each wave, then each side, then each sample of a step.
type Gains = [[[f32; STEP]; 2]; MOST_WAVES];

/// How much of every wave each sample of a step has.
struct Mix {
    /// The others have no gain.
    heard: [bool; MOST_WAVES],
    /// What the filter gets.
    gains: Gains,
    /// What goes past it, if the waves go different ways. Otherwise it is what the filter gets
    /// and `filtered` leaves out.
    past: Option<Gains>,
    /// How much of what the filter gives is heard, or `None` for all of it.
    filtered: Option<[f32; STEP]>,
}

/// One side of one sample, with the waves in `HEARD` added together.
fn add_waves<const HEARD: u8>(
    gains: &Gains,
    waves: &[f32; MOST_WAVES],
    side: usize,
    i: usize,
) -> f32 {
    let mut sum = waves[0] * gains[0][side][i];
    for wave in 1..MOST_WAVES {
        if HEARD & (1 << wave) != 0 {
            sum += waves[wave] * gains[wave][side][i];
        }
    }
    sum
}

/// What goes into the filters of every note in a step, and what comes out, with both sides
/// added.
#[derive(Default)]
struct Seen {
    before: [f32; STEP],
    after: [f32; STEP],
}

/// How a note would sound in this step, if it did not move by itself.
#[derive(Clone, Copy, Default)]
struct Still {
    /// How far each tone is from the pitch of the note, in semitones.
    tuning: Waves,
    /// In octaves.
    cutoff: f32,
    q: f32,
    /// As in `Settings`.
    follow_pitch: f32,
    gain: f32,
}

#[derive(Clone)]
struct Voice {
    rate: f32,
    playing: bool,
    /// In semitones, where 69 is 440 Hz. It moves while the note glides.
    pitch: f32,
    glide_to: f32,
    /// How many steps of the glide are left.
    glide_left: u32,
    /// From 0 for the softest note to 1 for the loudest.
    velocity: f32,
    tones: [Oscillator; MOST_WAVES],
    /// Which of these follow the pitch of the note.
    tuned: [bool; MOST_WAVES],
    /// The pitch that each tone was last set to.
    tone_pitches: Waves,
    /// Where each tone is on its way along the line of the note, for the next sample.
    hertz: Waves,
    /// Left and right.
    filters: [Filter; 2],
    /// The cutoff, in octaves, and `q` that the filters were last set to.
    filter_setting: (f32, f32),
    volume: Envelope,
    /// The last sample from `volume`.
    volume_level: f32,
    /// Runs at one sample for each step.
    filter_shape: Envelope,
    /// These replace the two above for each new note.
    fresh_volume: Envelope,
    fresh_filter_shape: Envelope,
    /// Runs at one sample for each step.
    lfo: Lfo,
    /// Rounds off the jumps in the LFO's waves.
    lfo_level: Smoother,
    /// The same two for the sweep of the filter. They do what the LFO does until the sweep has a
    /// wave of its own, and then carry on from there.
    sweep: Lfo,
    sweep_level: Smoother,
    /// For drawing: where the two that move the filter are now, and how many whole turns the
    /// sweep has made.
    filter_level: f32,
    sweep_now: f32,
    sweep_turns: u32,
    /// For drawing too: how far vibrato moves each wave now, in semitones.
    vibrato: Waves,
    /// And which note is the newest, and a number for each.
    order: u64,
    number: u16,
    starting: bool,
    /// From how hard the key was pressed, and how loud the note is by itself.
    gain: Ramp,
    /// The first of these, and what the cutoff would be, if the note did not move by itself.
    still: Still,
    /// How the note moves by itself.
    lines: Lines,
    /// Whether it ever did. If not, it sounds exactly as if notes could not.
    has_moved: bool,
    /// Where its brightness and its loudness have got to.
    brightness: f32,
    loudness: f32,
    /// How far these may go in one step.
    most_move: f32,
    /// What pressing its key harder adds to it now.
    pressed: Pressed<3>,
    /// Nothing of the note was heard yet, so everything can jump.
    is_new: bool,
    /// When it started or last went to another key.
    changed_key: u64,
    /// Samples until the attack ends.
    attack_left: u64,
    /// Samples until the sound ends, once the key is up.
    release_left: Option<u64>,
    /// Samples until a voice that must make way is silent.
    cut_left: Option<u32>,
    /// How many samples a cut takes.
    cut_samples: u32,
}

impl Voice {
    fn new(rate: f32) -> Self {
        let step_rate = rate / STEP as f32;
        let volume = Envelope::new(rate);
        let filter_shape = Envelope::new(step_rate);
        Self {
            rate,
            playing: false,
            pitch: 0.0,
            glide_to: 0.0,
            glide_left: 0,
            velocity: 0.0,
            tones: array::from_fn(|_| Oscillator::new(rate)),
            tuned: [true; MOST_WAVES],
            tone_pitches: [f32::NAN; MOST_WAVES],
            hertz: [0.0; MOST_WAVES],
            filters: [Filter::new(rate), Filter::new(rate)],
            filter_setting: (f32::NAN, f32::NAN),
            volume: volume.clone(),
            volume_level: 0.0,
            filter_shape: filter_shape.clone(),
            fresh_volume: volume,
            fresh_filter_shape: filter_shape,
            lfo: Lfo::new(step_rate),
            lfo_level: Smoother::new(step_rate, FADE_SECONDS, 0.0),
            sweep: Lfo::new(step_rate),
            sweep_level: Smoother::new(step_rate, FADE_SECONDS, 0.0),
            filter_level: 0.0,
            sweep_now: 0.0,
            sweep_turns: 0,
            vibrato: [0.0; MOST_WAVES],
            order: 0,
            number: 0,
            starting: false,
            gain: Ramp::default(),
            still: Still::default(),
            lines: Lines::default(),
            has_moved: false,
            brightness: 0.0,
            loudness: 0.0,
            most_move: 1.0 / (lines::LEAST_SECONDS * step_rate),
            pressed: Pressed::new(step_rate),
            is_new: false,
            changed_key: 0,
            attack_left: 0,
            release_left: None,
            cut_left: None,
            cut_samples: samples(FADE_SECONDS, rate) as u32,
        }
    }

    fn silence(&mut self) {
        self.playing = false;
        self.volume = self.fresh_volume.clone();
        self.filter_shape = self.fresh_filter_shape.clone();
        self.volume_level = 0.0;
    }

    /// Everything starts at the beginning, so the same note always sounds the same.
    fn start(&mut self, pitch: u8, velocity: u8, settings: &Settings, waves: &[Wave; MOST_WAVES]) {
        self.silence();
        self.playing = true;
        self.starting = true;
        self.pitch = f32::from(pitch);
        self.glide_to = self.pitch;
        self.glide_left = 0;
        self.velocity = f32::from(velocity.min(127)) / 127.0;
        for (tone, wave) in self.tones.iter_mut().zip(waves) {
            tone.reset(0.0);
            tone.set_waveform(wave.waveform());
        }
        for filter in &mut self.filters {
            filter.reset();
        }
        self.lfo.reset(0.0);
        self.sweep.reset(0.0);
        self.sweep_turns = 0;
        self.volume.set(settings.volume);
        self.volume.press();
        self.filter_shape.set(settings.filter);
        self.filter_shape.press();
        self.attack_left = samples(settings.volume.attack, self.rate);
        self.release_left = None;
        self.cut_left = None;
        self.lines = Lines::default();
        self.has_moved = false;
        self.brightness = 0.0;
        self.loudness = 0.0;
        self.is_new = true;
    }

    /// Starts gliding to how hard the keyboard or the key of the note is pressed, whichever is
    /// harder. Once the key is up, the note keeps what it had.
    fn press(&mut self, keyboard: f32, settings: &Settings, now: u64) {
        if self.release_left.is_some() {
            return;
        }
        let pressure = keyboard.max(self.lines.pressure.at(now));
        let to = settings.pressure.map(|most| most * pressure);
        if self.is_new {
            self.pressed.jump(to);
        } else {
            self.pressed.go_to(to);
        }
    }

    /// Moves one control of the note along a line from now on.
    fn move_note(&mut self, control: NoteControl, line: Line, now: u64) {
        let before = self.lines.pitch.at(now);
        self.lines.set(control, line);
        if control == NoteControl::Pressure {
            return;
        }
        self.has_moved = true;
        if self.changed_key == now {
            self.keep_gliding(before, now);
        }
        if self.is_new {
            self.brightness = self.lines.brightness.at(now);
            self.loudness = self.lines.loudness.at(now);
            self.gain.jump(self.still.gain * lines::gain(self.loudness));
            self.set_filter(now);
        }
        self.tune(now);
    }

    /// Moves as another key does from now on. Call this after `glide`.
    fn follow_key(&mut self, lines: Lines, now: u64) {
        let before = self.lines.pitch.at(now);
        self.changed_key = now;
        self.lines = lines;
        self.has_moved |= !lines.are_still();
        if self.has_moved {
            self.keep_gliding(before, now);
            self.tune(now);
        }
    }

    /// The note stops moving by itself.
    fn stay(&mut self, now: u64) {
        if self.has_moved {
            self.lines.stop(now);
            self.tune(now);
        }
    }

    /// The glide starts from where the note was, with how far it had bent by itself.
    fn keep_gliding(&mut self, before: f32, now: u64) {
        if self.glide_left > 0 {
            self.pitch += before - self.lines.pitch.at(now);
        }
    }

    /// Sets the pitch of a note that moves by itself.
    fn tune(&mut self, now: u64) {
        let pitch = self.pitch + self.lines.pitch.at(now);
        for i in (0..MOST_WAVES).filter(|i| self.tuned[*i]) {
            self.tone_pitches[i] = pitch + self.still.tuning[i];
            self.hertz[i] = hertz(self.tone_pitches[i]);
            self.tones[i].set_frequency(self.hertz[i]);
        }
    }

    /// Sets the filter of a note that moves by itself.
    fn set_filter(&mut self, now: u64) {
        let Still {
            cutoff,
            q,
            follow_pitch,
            ..
        } = self.still;
        let opened = BRIGHTNESS_OCTAVES * self.brightness;
        self.open_filter(cutoff + opened + self.lines.pitch.at(now) * follow_pitch, q);
    }

    /// `cutoff` is in octaves.
    fn open_filter(&mut self, cutoff: f32, q: f32) {
        if self.filter_setting != (cutoff, q) {
            self.filter_setting = (cutoff, q);
            let hertz = cutoff.exp2().clamp(20.0, 20_000.0);
            for filter in &mut self.filters {
                filter.set(hertz, q);
            }
        }
    }

    /// Moves to another pitch in a straight line, from the one it has reached.
    fn glide(&mut self, to: u8, steps: u32) {
        self.glide_to = f32::from(to);
        self.glide_left = steps;
        if steps == 0 {
            self.pitch = self.glide_to;
        }
    }

    fn release(&mut self, settings: &Settings) {
        self.volume.release();
        self.filter_shape.release();
        self.release_left = Some(samples(settings.volume.release, self.rate));
    }

    fn cut_gain(&self) -> f32 {
        let left = |left| left as f32 / self.cut_samples as f32;
        self.cut_left.map_or(1.0, left)
    }

    fn level(&self) -> f32 {
        // One that has just gone quiet may still be heard until the end of the step.
        let gain = if self.has_moved {
            self.gain.to.max(self.gain.from)
        } else {
            self.gain.to
        };
        self.volume_level * gain * self.cut_gain()
    }

    /// A held note that has faded to a sustain of 0 can come back, so it goes on.
    fn stop_if_silent(&mut self) {
        let faded = self.release_left.is_some() && !self.volume.is_active();
        if faded || self.cut_left == Some(0) {
            self.playing = false;
        }
    }

    /// Works out the pitch, filter and gain for the next step, which starts `now`.
    fn move_on(&mut self, settings: &Settings, pull: Pull, heard: [bool; MOST_WAVES], now: u64) {
        self.tuned = array::from_fn(|i| is_tuned(i, heard));
        if self.glide_left > 0 {
            self.pitch += (self.glide_to - self.pitch) / self.glide_left as f32;
            self.glide_left -= 1;
            if self.glide_left == 0 {
                self.pitch = self.glide_to;
            }
        }
        self.lfo.set_shape(settings.lfo_shape);
        self.lfo.set_frequency(settings.lfo_hertz);
        let lfo = self.lfo.next_sample();
        let place = self.sweep.place();
        let sweep = if let Some((shape, hertz)) = settings.sweep {
            self.sweep.set_shape(shape);
            self.sweep.set_frequency(hertz);
            self.sweep.next_sample()
        } else {
            self.sweep.clone_from(&self.lfo);
            lfo
        };
        self.sweep_turns += u32::from(self.sweep.place() < place);
        if std::mem::take(&mut self.starting) {
            self.lfo_level.jump(lfo);
            self.sweep_level.jump(sweep);
        } else {
            self.lfo_level.set_target(lfo);
            self.sweep_level.set_target(sweep);
        }
        let lfo = self.lfo_level.next_sample();
        let sweep = self.sweep_level.next_sample();
        self.sweep_now = sweep;
        self.filter_level = self.filter_shape.next_sample();

        // The wheel and pressure are for every wave, whichever Movement has.
        let [wobbled, opened, louder] = self.pressed.next_step();
        let vibrato = (settings.vibrato).map(|own| (own + pull.vibrato + wobbled) * lfo);
        self.vibrato = vibrato;
        let bent = self.pitch + pull.bend;
        self.still.tuning = array::from_fn(|i| pull.bend + settings.tuning[i] + vibrato[i]);
        if self.has_moved {
            self.tune(now);
        } else {
            for i in (0..MOST_WAVES).filter(|i| self.tuned[*i]) {
                let pitch = bent + settings.tuning[i] + vibrato[i];
                if self.tone_pitches[i] != pitch {
                    self.tone_pitches[i] = pitch;
                    self.tones[i].set_frequency(hertz(pitch));
                }
            }
        }

        let softer = 1.0 - self.velocity;
        let cutoff =
            settings.cutoff + self.filter_level * settings.shape_amount + sweep * settings.wobble
                - softer * settings.touch_brightness
                + (bent - 60.0) * settings.follow_pitch
                + opened;
        let gain = if self.velocity == 0.0 {
            0.0
        } else {
            VOICE_GAIN * from_db(-softer * settings.touch_volume) * lines::gain(louder)
        };
        self.still.cutoff = cutoff;
        self.still.q = settings.q;
        self.still.follow_pitch = settings.follow_pitch;
        self.still.gain = gain;
        if self.has_moved {
            let (lines, most) = (&self.lines, self.most_move);
            self.brightness = towards(self.brightness, lines.brightness.at(now), most);
            // The level gets there at the end of the step.
            let loudness = lines.loudness.at(now + STEP as u64);
            self.loudness = towards(self.loudness, loudness, most);
            self.set_filter(now);
            self.gain.advance(gain * lines::gain(self.loudness));
        } else {
            self.open_filter(cutoff, settings.q);
            self.gain.advance(gain);
        }
    }

    /// Adds what goes into the filter and comes out to `seen`.
    fn render(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mix: &Mix,
        seen: Option<&mut Seen>,
        sample: usize,
        now: u64,
    ) {
        // Each has its own copy of the loops, so that nobody pays for a picture that is not
        // there.
        match seen {
            Some(seen) => self.render_for::<true>(left, right, mix, seen, sample, now),
            None => {
                self.render_for::<false>(left, right, mix, &mut Seen::default(), sample, now);
            }
        }
    }

    fn render_for<const SEEN: bool>(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mix: &Mix,
        seen: &mut Seen,
        sample: usize,
        now: u64,
    ) {
        self.is_new = false;
        let bending = self.lines.pitch.left(now).min(left.len() as u64) as usize;
        if bending > 0 {
            // The same step in pitch is the same ratio in frequency.
            let ratio = (self.lines.pitch.slope() / 12.0).exp2();
            // `tune` puts it exactly on the line again at the start of each step.
            let (left, right) = (&mut left[..bending], &mut right[..bending]);
            self.render_part::<SEEN>(left, right, mix, seen, (0, sample), Some(ratio));
            let now = now + bending as u64;
            if self.lines.pitch.left(now) == 0 {
                self.tune(now);
            }
        }
        if bending < left.len() {
            let (left, right) = (&mut left[bending..], &mut right[bending..]);
            self.render_part::<SEEN>(left, right, mix, seen, (bending, sample), None);
        }
        let frames = left.len() as u64;
        self.attack_left = self.attack_left.saturating_sub(frames);
        if let Some(release) = &mut self.release_left {
            *release = release.saturating_sub(frames);
        }
    }

    /// `mix` and `seen` start this many samples earlier, at `sample` of the step. With a `ratio`, the
    /// frequency grows by that much from each sample to the next.
    fn render_part<const SEEN: bool>(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mix: &Mix,
        seen: &mut Seen,
        place: (usize, usize),
        ratio: Option<f32>,
    ) {
        // Each set of waves has its own copy of the loop, so that the others cost nothing.
        match mix.heard {
            [_, false, false, false] => {
                self.render_waves::<1, SEEN>(left, right, mix, seen, place, ratio);
            }
            [_, true, false, false] => {
                self.render_waves::<3, SEEN>(left, right, mix, seen, place, ratio)
            }
            [_, false, true, false] => {
                self.render_waves::<5, SEEN>(left, right, mix, seen, place, ratio)
            }
            [_, true, true, false] => {
                self.render_waves::<7, SEEN>(left, right, mix, seen, place, ratio)
            }
            [_, false, false, true] => {
                self.render_waves::<9, SEEN>(left, right, mix, seen, place, ratio)
            }
            [_, true, false, true] => {
                self.render_waves::<11, SEEN>(left, right, mix, seen, place, ratio)
            }
            [_, false, true, true] => {
                self.render_waves::<13, SEEN>(left, right, mix, seen, place, ratio)
            }
            [_, true, true, true] => {
                self.render_waves::<15, SEEN>(left, right, mix, seen, place, ratio)
            }
        }
        if !mix.heard[1] {
            self.tones[1].skip(left.len() as u32);
        }
    }

    /// `HEARD` is a sum of 1, 2, 4 and 8, for Waves 1 to 4. It always has Wave 1.
    fn render_waves<const HEARD: u8, const SEEN: bool>(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mix: &Mix,
        seen: &mut Seen,
        (earlier, sample): (usize, usize),
        ratio: Option<f32>,
    ) {
        for (i, (left, right)) in (earlier..).zip(left.iter_mut().zip(right)) {
            let mut waves = [0.0; MOST_WAVES];
            for wave in 0..MOST_WAVES {
                if HEARD & (1 << wave) == 0 {
                    continue;
                }
                let tone = &mut self.tones[wave];
                if let Some(ratio) = ratio {
                    tone.slide_to(self.hertz[wave]);
                    self.hertz[wave] *= ratio;
                }
                waves[wave] = tone.next_sample();
            }
            self.volume_level = self.volume.next_sample();
            if let Some(cut) = &mut self.cut_left {
                *cut = cut.saturating_sub(1);
            }
            let gain = self.volume_level * self.gain.at(sample + i) * self.cut_gain();
            let [l, r] = [0, 1].map(|side| add_waves::<HEARD>(&mix.gains, &waves, side, i));
            // They always run, so that the sound is there when it goes through them again.
            let (mut low_l, mut low_r) = (self.filters[0].process(l), self.filters[1].process(r));
            if SEEN {
                seen.before[i] += (l + r) * gain;
                seen.after[i] += (low_l + low_r) * gain;
            }
            if let Some(past) = &mix.past {
                let part = mix.filtered.as_ref().map_or(1.0, |filtered| filtered[i]);
                low_l = low_l * part + add_waves::<HEARD>(past, &waves, 0, i);
                low_r = low_r * part + add_waves::<HEARD>(past, &waves, 1, i);
            } else if let Some(filtered) = &mix.filtered {
                let part = filtered[i];
                low_l = low_l * part + l * (1.0 - part);
                low_r = low_r * part + r * (1.0 - part);
            }
            *left += low_l * gain;
            *right += low_r * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_engine::device::{EventBuffer, NoteKey, Transport};
    use fq_engine::plan::StereoMut;

    use super::*;

    /// The pitch of a held note in each step, while the wheel moves to each of these places,
    /// 10 ms apart.
    fn pitches(rate: f64, places: &[f32]) -> Vec<f32> {
        let mut synth = Synth::new();
        synth.prepare(&ProcessConfig {
            sample_rate: rate,
            max_frames: STEP,
        });
        let note = DeviceEvent::NoteOn {
            key: NoteKey(0),
            pitch: 69,
            velocity: 100,
        };
        // The wheel is at the first place before the note starts.
        let first = DeviceEvent::Bend { amount: places[0] };
        let mut events = [first, note]
            .map(|event| TimedEvent { frame: 0, event })
            .to_vec();
        let mut pitches = Vec::new();
        let steps = (rate * 0.01 * (places.len() + 2) as f64) as usize / STEP;
        let mut places = places.iter().enumerate().peekable();
        for step in 0..steps {
            let start = step * STEP;
            let due = |i: usize| (i as f64 * rate * 0.01) as usize;
            while let Some((i, amount)) = places.next_if(|(i, _)| due(*i) < start + STEP) {
                let event = DeviceEvent::Bend { amount: *amount };
                let frame = due(i) - start;
                events.push(TimedEvent { frame, event });
            }
            synth.process(ProcessContext {
                inputs: &[],
                output: StereoMut {
                    left: &mut [0.0; STEP],
                    right: &mut [0.0; STEP],
                },
                events: &events,
                sent: &mut EventBuffer::new(0),
                transport: Transport {
                    playing: false,
                    bpm: 120.0,
                    position: 0.0,
                },
            });
            events.clear();
            let sound = synth.sound.as_ref().unwrap();
            pitches.extend(
                sound
                    .voices
                    .iter()
                    .find(|v| v.playing)
                    .map(|v| v.tone_pitches[0]),
            );
        }
        pitches
    }

    #[test]
    fn a_sweep_of_the_wheel_is_smooth() {
        // From end to end in 1 second.
        let place = |i: i32| (-8_192.0 + 16_383.0 * i as f32 / 100.0).round();
        let amount = |place: f32| place / if place < 0.0 { 8_192.0 } else { 8_191.0 };
        let places: Vec<_> = (0..=100).map(|i| amount(place(i))).collect();
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            let pitches = pitches(rate, &places);
            let ends = [pitches[0], pitches[pitches.len() - 1]];
            assert_eq!(ends, [67.0, 71.0], "{rate}");
            let steps = pitches
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs() * 100.0);
            let most = steps.fold(0.0, f32::max);
            println!("{rate} Hz: at most {most:.3} cents between two steps");
            assert!(most < 0.3, "{rate}: {most}");
        }
    }

    fn on(key: u32, pitch: u8) -> DeviceEvent {
        DeviceEvent::NoteOn {
            key: NoteKey(key),
            pitch,
            velocity: 100,
        }
    }

    /// Renders this many samples after an event.
    fn run(synth: &mut Synth, events: &[DeviceEvent], frames: usize) {
        let events: Vec<_> = (events.iter())
            .map(|event| TimedEvent {
                frame: 0,
                event: *event,
            })
            .collect();
        synth.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut vec![0.0; frames],
                right: &mut vec![0.0; frames],
            },
            events: &events,
            sent: &mut EventBuffer::new(0),
            transport: Transport {
                playing: false,
                bpm: 120.0,
                position: 0.0,
            },
        });
    }

    #[test]
    fn the_pitch_is_on_the_line_at_every_sample() {
        let mut worst = 0.0_f64;
        for (from, to, samples) in [
            (0.0, 2.0, 1_000.4),
            (0.0, 48.0, 100.0),
            (48.0, -48.0, 333.3),
            (1.0, -1.0, 7.7),
        ] {
            let mut synth = Synth::new();
            synth.prepare(&ProcessConfig {
                sample_rate: 48_000.0,
                max_frames: 64,
            });
            run(&mut synth, &[on(0, 60)], 5);
            let line = DeviceEvent::MoveNote {
                key: NoteKey(0),
                control: NoteControl::Pitch,
                from,
                to,
                samples,
            };
            run(&mut synth, &[line], 0);
            let tuning = Settings::new(&synth.values, [[1.0; MOST_WAVES]; 2]).tuning[0];
            for sample in 0..1_100 {
                let done = (f64::from(sample) / f64::from(samples)).min(1.0);
                let line = f64::from(from) + f64::from(to - from) * done;
                let pitch = f64::from(tuning) + 60.0 + line;
                let ideal = 440.0 * ((pitch - 69.0) / 12.0).exp2();
                // Where the next sample is.
                let step = synth.sound.as_ref().unwrap().sample;
                if step == 0 {
                    // This is worked out when the step begins, and then used at once.
                    run(&mut synth, &[], 1);
                    continue;
                }
                let found = synth.sound.as_ref().unwrap().voices[0].hertz[0];
                worst = worst.max((1_200.0 * (f64::from(found) / ideal).log2()).abs());
                run(&mut synth, &[], 1);
            }
        }
        println!("at most {worst:.4} cents from the line");
        assert!(worst < 0.05, "{worst}");
    }

    #[test]
    fn a_bend_leaves_the_other_voices_of_a_chord_alone() {
        let play = |bends: bool| {
            let mut synth = Synth::new();
            synth.prepare(&ProcessConfig {
                sample_rate: 48_000.0,
                max_frames: 64,
            });
            run(&mut synth, &[on(0, 60), on(1, 64), on(2, 67)], 64);
            let slide = |control, to| DeviceEvent::MoveNote {
                key: NoteKey(1),
                control,
                from: 0.0,
                to,
                samples: 900.0,
            };
            if bends {
                let all = [
                    slide(NoteControl::Pitch, 2.0),
                    slide(NoteControl::Brightness, 1.0),
                    slide(NoteControl::Loudness, 1.0),
                ];
                run(&mut synth, &all, 0);
            }
            let mut voices = [vec![], vec![], vec![]];
            for _ in 0..200 {
                let sound = synth.sound.as_mut().unwrap();
                sound.next_step();
                for (place, heard) in voices.iter_mut().enumerate() {
                    let (mut left, mut right) = ([0.0; STEP], [0.0; STEP]);
                    let mix = Mix {
                        heard: [true, true, false, false],
                        gains: [[[1.0; STEP]; 2]; MOST_WAVES],
                        past: None,
                        filtered: None,
                    };
                    let now = sound.clock;
                    sound.voices[place].render(&mut left, &mut right, &mix, None, 0, now);
                    heard.extend(left.into_iter().chain(right));
                }
                sound.clock += STEP as u64;
            }
            voices
        };
        let (still, bent) = (play(false), play(true));
        assert!(still[0] == bent[0] && still[2] == bent[2]);
        assert!(still[1] != bent[1]);
    }
}
