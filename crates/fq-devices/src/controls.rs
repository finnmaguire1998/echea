//! The synth's controls: what each is called, and which values it can have.
//!
//! **Ids, defaults and the meaning of each value are permanent,** because songs
//! store them.

use fq_engine::device::{
    Curve::{self, Exponential, Linear},
    DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
};

pub const BRIGHTNESS: ParameterId = ParameterId(1);
pub const SOFTNESS: ParameterId = ParameterId(2);
pub const LENGTH: ParameterId = ParameterId(3);
pub const MOVEMENT: ParameterId = ParameterId(4);
pub const THICKNESS: ParameterId = ParameterId(5);
pub const WIDTH: ParameterId = ParameterId(6);
pub const WAVE_1: ParameterId = ParameterId(10);
pub const TUNING_1: ParameterId = ParameterId(11);
pub const FINE_1: ParameterId = ParameterId(12);
pub const LEVEL_1: ParameterId = ParameterId(13);
/// How much of each cycle the square of Wave 1 is high. 50% is the plain square.
pub const PULSE_WIDTH_1: ParameterId = ParameterId(14);
pub const WAVE_2: ParameterId = ParameterId(20);
pub const TUNING_2: ParameterId = ParameterId(21);
pub const FINE_2: ParameterId = ParameterId(22);
pub const LEVEL_2: ParameterId = ParameterId(23);
/// Whether Wave 2 sounds. A switch, on by default.
pub const WAVE_2_ON: ParameterId = ParameterId(24);
pub const PULSE_WIDTH_2: ParameterId = ParameterId(25);
pub const CUTOFF: ParameterId = ParameterId(30);
pub const RESONANCE: ParameterId = ParameterId(31);
pub const FOLLOW_PITCH: ParameterId = ParameterId(32);
pub const SHAPE_AMOUNT: ParameterId = ParameterId(33);
/// One of [`PANEL_CHOICES`], as for each of the other three panels.
pub const FILTER_PANEL: ParameterId = ParameterId(34);
/// Which waves go through the filter. One of [`WAVE_CHOICES`]. While Waves 3 and 4 are not
/// added and Wave 2 is off, every wave counts.
pub const FILTER_WAVES: ParameterId = ParameterId(35);
pub const FILTER_ATTACK: ParameterId = ParameterId(40);
pub const FILTER_DECAY: ParameterId = ParameterId(41);
pub const FILTER_SUSTAIN: ParameterId = ParameterId(42);
pub const FILTER_RELEASE: ParameterId = ParameterId(43);
/// The filter's own sweep. 0 follows Movement, and each other value is one more than that of
/// the same wave in [`LFO_WAVE`].
pub const SWEEP_WAVE: ParameterId = ParameterId(44);
/// Not used while the wave is "As Movement".
pub const SWEEP_SPEED: ParameterId = ParameterId(45);
pub const VOLUME_ATTACK: ParameterId = ParameterId(50);
pub const VOLUME_DECAY: ParameterId = ParameterId(51);
pub const VOLUME_SUSTAIN: ParameterId = ParameterId(52);
pub const VOLUME_RELEASE: ParameterId = ParameterId(53);
pub const LFO_WAVE: ParameterId = ParameterId(60);
pub const LFO_SPEED: ParameterId = ParameterId(61);
pub const VIBRATO: ParameterId = ParameterId(62);
pub const WOBBLE: ParameterId = ParameterId(63);
pub const MOVEMENT_PANEL: ParameterId = ParameterId(64);
/// Which waves Movement bends. One of [`WAVE_CHOICES`], as for the filter.
pub const MOVEMENT_WAVES: ParameterId = ParameterId(65);
/// How far Movement changes the width of the squares.
pub const PULSE_SWEEP: ParameterId = ParameterId(66);
/// Where the pitch of a note starts, from the pitch that it then arrives at.
pub const SWOOP: ParameterId = ParameterId(67);
pub const SWOOP_TIME: ParameterId = ParameterId(68);
/// How long a note is held before its vibrato has faded in.
pub const VIBRATO_AFTER: ParameterId = ParameterId(69);
pub const ONE_NOTE: ParameterId = ParameterId(70);
pub const GLIDE: ParameterId = ParameterId(71);
pub const ALWAYS_GLIDE: ParameterId = ParameterId(72);
pub const BEND_RANGE: ParameterId = ParameterId(73);
pub const SLIDE_PANEL: ParameterId = ParameterId(74);
pub const TOUCH_VOLUME: ParameterId = ParameterId(80);
pub const TOUCH_BRIGHTNESS: ParameterId = ParameterId(81);
/// How much each note differs from the others.
pub const VARIATION: ParameterId = ParameterId(84);
pub const SPREAD: ParameterId = ParameterId(90);
pub const OUTPUT_LEVEL: ParameterId = ParameterId(91);
pub const SPREAD_PANEL: ParameterId = ParameterId(92);
/// How many of each wave play together. One of 1, 3, 5 and 7.
pub const COPIES: ParameterId = ParameterId(93);
/// How far the copies are from each other in tuning.
pub const APART: ParameterId = ParameterId(94);
pub const WAVE_3: ParameterId = ParameterId(100);
pub const TUNING_3: ParameterId = ParameterId(101);
pub const FINE_3: ParameterId = ParameterId(102);
pub const LEVEL_3: ParameterId = ParameterId(103);
/// Whether Wave 3 is there, and sounds. One of [`WAVE_STATES`].
pub const WAVE_3_STATE: ParameterId = ParameterId(104);
pub const PULSE_WIDTH_3: ParameterId = ParameterId(105);
pub const WAVE_4: ParameterId = ParameterId(110);
pub const TUNING_4: ParameterId = ParameterId(111);
pub const FINE_4: ParameterId = ParameterId(112);
pub const LEVEL_4: ParameterId = ParameterId(113);
pub const WAVE_4_STATE: ParameterId = ParameterId(114);
pub const PULSE_WIDTH_4: ParameterId = ParameterId(115);

/// Values of the choice of each panel. With the first two, the panel's controls play. With the
/// others, the synth sounds as if the panel were not there.
pub const PANEL_AS_CONTROLS: f32 = 0.0;
pub const PANEL_ON: f32 = 1.0;
pub const PANEL_OFF: f32 = 2.0;
pub const PANEL_REMOVED: f32 = 3.0;

/// The most waves that a sound can have.
pub const MOST_WAVES: usize = 4;

/// Values of which waves a panel changes. Any other is a sum: 1 for Wave 1, 2 for Wave 2,
/// 4 for Wave 3 and 8 for Wave 4.
pub const EVERY_WAVE: f32 = 0.0;
pub const ONLY_WAVE_1: f32 = 1.0;
pub const ONLY_WAVE_2: f32 = 2.0;

/// Values of whether Wave 3 or 4 is there.
pub const WAVE_NOT_ADDED: f32 = 0.0;
pub const WAVE_ON: f32 = 1.0;
pub const WAVE_OFF: f32 = 2.0;

/// Permanent. Add names only at the end.
const WAVES: [&str; 5] = ["Sine", "Triangle", "Saw", "Square", "Noise"];
/// The value of each wave's shape that is noise, which has no pitch.
pub const NOISE: f32 = 4.0;
/// The value of each wave's shape that is the square, which has a width.
pub const SQUARE: f32 = 3.0;
/// Permanent.
const COPY_CHOICES: [&str; 4] = ["1", "3", "5", "7"];
const LFO_WAVES: [&str; 4] = ["Sine", "Triangle", "Falling", "Square"];
/// Permanent. Add names only at the end.
const SWEEP_WAVES: [&str; 5] = ["As Movement", "Sine", "Triangle", "Falling", "Square"];
/// Permanent.
const PANEL_CHOICES: [&str; 4] = ["As the controls say", "On", "Off", "Removed"];

/// Permanent. Each place is the sum of its waves, where 0 is every wave.
const WAVE_CHOICES: [&str; 16] = [
    "Every wave",
    "Wave 1",
    "Wave 2",
    "Waves 1 and 2",
    "Wave 3",
    "Waves 1 and 3",
    "Waves 2 and 3",
    "Waves 1, 2 and 3",
    "Wave 4",
    "Waves 1 and 4",
    "Waves 2 and 4",
    "Waves 1, 2 and 4",
    "Waves 3 and 4",
    "Waves 1, 3 and 4",
    "Waves 2, 3 and 4",
    "Waves 1, 2, 3 and 4",
];

/// Permanent.
const WAVE_STATES: [&str; 3] = ["Not added", "On", "Off"];

const PANEL_HELP: &str = "Whether this part of the synth shapes the sound.";

/// The sampler has this control too.
pub(crate) const BEND_RANGE_HELP: &str = "How far the pitch wheel bends notes, up and down.";

/// How many controls there are.
pub(crate) const COUNT: usize = 68;

pub(crate) struct Control {
    pub(crate) id: ParameterId,
    group: &'static str,
    name: &'static str,
    kind: Kind,
    help: &'static str,
}

/// Like [`ParameterKind`], but it needs no memory of its own.
enum Kind {
    Number {
        unit: &'static str,
        min: f32,
        max: f32,
        default: f32,
        curve: Curve,
        smoothing_ms: f32,
    },
    Switch(bool),
    Choice(&'static [&'static str], usize),
}

const fn number(
    unit: &'static str,
    min: f32,
    max: f32,
    default: f32,
    curve: Curve,
    smoothing_ms: f32,
) -> Kind {
    Kind::Number {
        unit,
        min,
        max,
        default,
        curve,
        smoothing_ms,
    }
}

const fn control(
    id: ParameterId,
    group: &'static str,
    name: &'static str,
    kind: Kind,
    help: &'static str,
) -> Control {
    Control {
        id,
        group,
        name,
        kind,
        help,
    }
}

/// The simple dials, then the rest in the order that the sound travels.
#[rustfmt::skip]
pub(crate) static CONTROLS: [Control; COUNT] = [
    control(BRIGHTNESS, "Simple", "Brightness", number("%", -100.0, 100.0, 0.0, Linear, 20.0),
        "Darker and muffled, to bright and sharp."),
    control(SOFTNESS, "Simple", "Softness", number("%", -100.0, 100.0, 0.0, Linear, 20.0),
        "Starts at once, to swelling in gently."),
    control(LENGTH, "Simple", "Length", number("%", -100.0, 100.0, 0.0, Linear, 20.0),
        "Short and plucked, to long and ringing."),
    control(MOVEMENT, "Simple", "Movement", number("%", -100.0, 100.0, 0.0, Linear, 20.0),
        "Still, to wobbling and alive."),
    control(THICKNESS, "Simple", "Thickness", number("%", -100.0, 100.0, 0.0, Linear, 20.0),
        "One thin wave, to two rich ones. It changes Wave 2."),
    control(WIDTH, "Simple", "Width", number("%", -100.0, 100.0, 0.0, Linear, 20.0),
        "In the middle, to spread between the speakers."),
    control(WAVE_1, "Wave 1", "Wave", Kind::Choice(&WAVES, 2),
        "The basic character of this wave. Sine is the plainest, and saw the brightest."),
    control(TUNING_1, "Wave 1", "Tuning", number("semitones", -24.0, 24.0, 0.0, Linear, 20.0),
        "Moves this wave up or down in semitones. 12 is an octave."),
    control(FINE_1, "Wave 1", "Fine tuning", number("cents", -100.0, 100.0, 0.0, Linear, 20.0),
        "Moves this wave by a small part of a semitone. A slight difference between the waves sounds richer."),
    control(LEVEL_1, "Wave 1", "Level", number("dB", -60.0, 0.0, 0.0, Linear, 20.0),
        "How loud this wave is. The lowest setting is silent."),
    control(PULSE_WIDTH_1, "Wave 1", "Width", number("%", 5.0, 50.0, 50.0, Linear, 20.0),
        "How much of each cycle the square is high. 50% is hollow, and 5% thin and nasal."),
    control(WAVE_2, "Wave 2", "Wave", Kind::Choice(&WAVES, 2),
        "The basic character of this wave. Sine is the plainest, and saw the brightest."),
    control(TUNING_2, "Wave 2", "Tuning", number("semitones", -24.0, 24.0, 0.0, Linear, 20.0),
        "Moves this wave up or down in semitones. 12 is an octave."),
    control(FINE_2, "Wave 2", "Fine tuning", number("cents", -100.0, 100.0, 2.0, Linear, 20.0),
        "Moves this wave by a small part of a semitone. A slight difference between the waves sounds richer."),
    control(LEVEL_2, "Wave 2", "Level", number("dB", -60.0, 0.0, -6.0, Linear, 20.0),
        "How loud this wave is. The lowest setting is silent."),
    control(PULSE_WIDTH_2, "Wave 2", "Width", number("%", 5.0, 50.0, 50.0, Linear, 20.0),
        "How much of each cycle the square is high. 50% is hollow, and 5% thin and nasal."),
    control(WAVE_2_ON, "Wave 2", "On", Kind::Switch(true),
        "Whether this wave sounds."),
    control(WAVE_3, "Wave 3", "Wave", Kind::Choice(&WAVES, 0),
        "The basic character of this wave. Sine is the plainest, and saw the brightest."),
    control(TUNING_3, "Wave 3", "Tuning", number("semitones", -24.0, 24.0, -12.0, Linear, 20.0),
        "Moves this wave up or down in semitones. 12 is an octave."),
    control(FINE_3, "Wave 3", "Fine tuning", number("cents", -100.0, 100.0, 0.0, Linear, 20.0),
        "Moves this wave by a small part of a semitone. A slight difference between the waves sounds richer."),
    control(LEVEL_3, "Wave 3", "Level", number("dB", -60.0, 0.0, -6.0, Linear, 20.0),
        "How loud this wave is. The lowest setting is silent."),
    control(PULSE_WIDTH_3, "Wave 3", "Width", number("%", 5.0, 50.0, 50.0, Linear, 20.0),
        "How much of each cycle the square is high. 50% is hollow, and 5% thin and nasal."),
    control(WAVE_3_STATE, "Wave 3", "State", Kind::Choice(&WAVE_STATES, 0),
        "Whether this wave is part of the sound, and whether it sounds."),
    control(WAVE_4, "Wave 4", "Wave", Kind::Choice(&WAVES, 2),
        "The basic character of this wave. Sine is the plainest, and saw the brightest."),
    control(TUNING_4, "Wave 4", "Tuning", number("semitones", -24.0, 24.0, 12.0, Linear, 20.0),
        "Moves this wave up or down in semitones. 12 is an octave."),
    control(FINE_4, "Wave 4", "Fine tuning", number("cents", -100.0, 100.0, 0.0, Linear, 20.0),
        "Moves this wave by a small part of a semitone. A slight difference between the waves sounds richer."),
    control(LEVEL_4, "Wave 4", "Level", number("dB", -60.0, 0.0, -12.0, Linear, 20.0),
        "How loud this wave is. The lowest setting is silent."),
    control(PULSE_WIDTH_4, "Wave 4", "Width", number("%", 5.0, 50.0, 50.0, Linear, 20.0),
        "How much of each cycle the square is high. 50% is hollow, and 5% thin and nasal."),
    control(WAVE_4_STATE, "Wave 4", "State", Kind::Choice(&WAVE_STATES, 0),
        "Whether this wave is part of the sound, and whether it sounds."),
    control(CUTOFF, "Filter", "Cutoff", number("Hz", 20.0, 20000.0, 2500.0, Exponential, 20.0),
        "The filter takes away what is higher than this. Lower is darker."),
    control(RESONANCE, "Filter", "Resonance", number("dB", 0.0, 24.0, 2.0, Linear, 20.0),
        "Emphasises the sound around the cutoff."),
    control(FOLLOW_PITCH, "Filter", "Follow pitch", number("%", 0.0, 100.0, 50.0, Linear, 20.0),
        "Opens the filter for higher notes, so that they do not sound dull."),
    control(SHAPE_AMOUNT, "Filter", "Shape amount", number("octaves", -6.0, 6.0, 1.0, Linear, 20.0),
        "How far the filter shape moves the cutoff during each note."),
    control(FILTER_PANEL, "Filter", "Filter panel", Kind::Choice(&PANEL_CHOICES, 0), PANEL_HELP),
    control(FILTER_WAVES, "Filter", "Waves", Kind::Choice(&WAVE_CHOICES, 0),
        "Which waves go through the filter. The others go past it."),
    control(FILTER_ATTACK, "Filter shape", "Attack", number("ms", 1.0, 10000.0, 2.0, Exponential, 0.0),
        "How long the filter takes to rise when a note starts."),
    control(FILTER_DECAY, "Filter shape", "Decay", number("ms", 5.0, 10000.0, 400.0, Exponential, 0.0),
        "How long the filter then takes to fall to the sustain level."),
    control(FILTER_SUSTAIN, "Filter shape", "Sustain", number("%", 0.0, 100.0, 30.0, Linear, 20.0),
        "Where the filter stays while a note is held."),
    control(FILTER_RELEASE, "Filter shape", "Release", number("ms", 5.0, 10000.0, 150.0, Exponential, 0.0),
        "How long the filter takes to fall when a note ends."),
    control(SWEEP_WAVE, "Filter sweep", "Wave", Kind::Choice(&SWEEP_WAVES, 0),
        "The path that the sweep of the filter follows."),
    control(SWEEP_SPEED, "Filter sweep", "Speed", number("Hz", 0.05, 20.0, 5.0, Exponential, 20.0),
        "How fast the filter sweeps up and down."),
    control(VOLUME_ATTACK, "Volume shape", "Attack", number("ms", 1.0, 10000.0, 5.0, Exponential, 0.0),
        "How long the volume takes to rise when a note starts."),
    control(VOLUME_DECAY, "Volume shape", "Decay", number("ms", 5.0, 10000.0, 400.0, Exponential, 0.0),
        "How long the volume then takes to fall to the sustain level."),
    control(VOLUME_SUSTAIN, "Volume shape", "Sustain", number("%", 0.0, 100.0, 70.0, Linear, 20.0),
        "Where the volume stays while a note is held."),
    control(VOLUME_RELEASE, "Volume shape", "Release", number("ms", 5.0, 10000.0, 150.0, Exponential, 0.0),
        "How long the volume takes to fall when a note ends."),
    control(LFO_WAVE, "Movement", "Wave", Kind::Choice(&LFO_WAVES, 0),
        "The path that the slow movement follows."),
    control(LFO_SPEED, "Movement", "Speed", number("Hz", 0.05, 20.0, 5.0, Exponential, 20.0),
        "How fast the slow movement goes."),
    control(VIBRATO, "Movement", "Vibrato", number("cents", 0.0, 200.0, 0.0, Linear, 20.0),
        "How far the pitch moves up and down."),
    control(WOBBLE, "Movement", "Filter wobble", number("octaves", 0.0, 4.0, 0.0, Linear, 20.0),
        "How far the brightness moves up and down."),
    control(PULSE_SWEEP, "Movement", "Width amount", number("%", 0.0, 100.0, 0.0, Linear, 20.0),
        "How far the width of a square wave moves, so that it sounds alive."),
    control(SWOOP, "Movement", "Swoop", number("semitones", -24.0, 24.0, 0.0, Linear, 20.0),
        "Where the pitch of each note starts. It then arrives at the note."),
    control(SWOOP_TIME, "Movement", "Swoop time", number("ms", 5.0, 2000.0, 100.0, Exponential, 0.0),
        "How long a swoop takes to arrive."),
    control(VIBRATO_AFTER, "Movement", "Comes in after", number("ms", 0.0, 3000.0, 0.0, Linear, 0.0),
        "How long a note is held before its vibrato has faded in."),
    control(MOVEMENT_PANEL, "Movement", "Movement panel", Kind::Choice(&PANEL_CHOICES, 0), PANEL_HELP),
    control(MOVEMENT_WAVES, "Movement", "Waves", Kind::Choice(&WAVE_CHOICES, 0),
        "Which waves the vibrato of Movement bends."),
    control(ONE_NOTE, "Playing", "One note at a time", Kind::Switch(false),
        "For bass lines and leads. Overlapping notes slide into each other."),
    control(GLIDE, "Playing", "Glide", number("ms", 0.0, 1000.0, 60.0, Linear, 0.0),
        "How long a slide between notes takes. Works with one note at a time."),
    control(ALWAYS_GLIDE, "Playing", "Always glide", Kind::Switch(false),
        "Slides between all notes, and not only overlapping ones. Works with one note at a time."),
    control(BEND_RANGE, "Playing", "Bend range", number("semitones", 0.0, 24.0, 2.0, Linear, 10.0),
        BEND_RANGE_HELP),
    control(SLIDE_PANEL, "Playing", "Slide panel", Kind::Choice(&PANEL_CHOICES, 0), PANEL_HELP),
    control(TOUCH_VOLUME, "Touch", "Volume", number("dB", 0.0, 40.0, 18.0, Linear, 20.0),
        "How much quieter the softest notes are."),
    control(TOUCH_BRIGHTNESS, "Touch", "Brightness", number("octaves", 0.0, 4.0, 1.0, Linear, 20.0),
        "How much darker the softest notes are."),
    control(VARIATION, "Touch", "Variation", number("%", 0.0, 100.0, 0.0, Linear, 20.0),
        "How much each note differs from the others in pitch, brightness and loudness."),
    control(SPREAD, "Output", "Stereo spread", number("%", 0.0, 100.0, 0.0, Linear, 20.0),
        "Moves the waves of each pair apart, and the copies of each wave, towards the left and right speakers."),
    control(OUTPUT_LEVEL, "Output", "Level", number("dB", -60.0, 6.0, 0.0, Linear, 20.0),
        "How loud the whole synth is. The lowest setting is silent."),
    control(SPREAD_PANEL, "Output", "Spread panel", Kind::Choice(&PANEL_CHOICES, 0), PANEL_HELP),
    control(COPIES, "Output", "Copies", Kind::Choice(&COPY_CHOICES, 0),
        "How many of each wave play together, for a wider and bigger sound."),
    control(APART, "Output", "Apart", number("%", 0.0, 100.0, 25.0, Linear, 20.0),
        "How far the copies are from each other in tuning."),
];

/// For each id, its place in [`CONTROLS`]. Others have a place past the end.
static PLACES: [u8; 116] = {
    let mut places = [u8::MAX; 116];
    let mut i = 0;
    while i < COUNT {
        places[CONTROLS[i].id.0 as usize] = i as u8;
        i += 1;
    }
    places
};

/// A control's place in [`CONTROLS`]. Real-time safe.
pub(crate) fn place(id: ParameterId) -> Option<usize> {
    let place = usize::from(*PLACES.get(id.0 as usize)?);
    (place < COUNT).then_some(place)
}

impl Control {
    pub(crate) fn default_value(&self) -> f32 {
        match self.kind {
            Kind::Number { default, .. } => default,
            Kind::Switch(on) => f32::from(on),
            Kind::Choice(_, default) => default as f32,
        }
    }

    /// The same as [`ParameterDescriptor::limit`]. Real-time safe.
    pub(crate) fn limit(&self, value: f32) -> Option<f32> {
        if !value.is_finite() {
            return None;
        }
        Some(match self.kind {
            Kind::Number { min, max, .. } => value.max(min).min(max),
            Kind::Switch(_) => f32::from(value >= 0.5),
            Kind::Choice(names, _) => value
                .round()
                .max(0.0)
                .min(names.len().saturating_sub(1) as f32),
        })
    }

    /// How long to glide to a new value. 0 for switches and choices.
    pub(crate) fn smoothing_seconds(&self) -> f32 {
        match self.kind {
            Kind::Number { smoothing_ms, .. } => smoothing_ms / 1_000.0,
            Kind::Switch(_) | Kind::Choice(..) => 0.0,
        }
    }

    fn describe(&self) -> ParameterDescriptor {
        ParameterDescriptor {
            id: self.id,
            name: self.name.into(),
            group: self.group.into(),
            main: self.group == "Simple",
            help: Some(self.help.into()),
            kind: match self.kind {
                Kind::Number {
                    unit,
                    min,
                    max,
                    default,
                    curve,
                    smoothing_ms,
                } => ParameterKind::Number {
                    unit: unit.into(),
                    min,
                    max,
                    default,
                    curve,
                    smoothing_ms,
                },
                Kind::Switch(default) => ParameterKind::Switch { default },
                Kind::Choice(names, default) => ParameterKind::Choice {
                    names: names.iter().map(|name| (*name).into()).collect(),
                    default,
                },
            },
        }
    }
}

pub(crate) fn descriptor() -> DeviceDescriptor {
    DeviceDescriptor {
        id: crate::synth::ID.into(),
        name: "Synth".into(),
        kind: DeviceKind::Instrument,
        parameters: CONTROLS.iter().map(Control::describe).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written out again on purpose. Changing one of these changes saved songs.
    #[test]
    fn ids_ranges_and_defaults_are_permanent() {
        // Each place is a sum of 1, 2, 4 and 8, for Waves 1 to 4.
        let waves = "Every wave, Wave 1, Wave 2, Waves 1 and 2, Wave 3, Waves 1 and 3, \
            Waves 2 and 3, Waves 1, 2 and 3, Wave 4, Waves 1 and 4, Waves 2 and 4, \
            Waves 1, 2 and 4, Waves 3 and 4, Waves 1, 3 and 4, Waves 2, 3 and 4, \
            Waves 1, 2, 3 and 4, 0";
        let expected = [
            (
                1,
                "Simple: Brightness",
                "-100.0 to 100.0 %, 0.0, Linear, 20.0",
            ),
            (
                2,
                "Simple: Softness",
                "-100.0 to 100.0 %, 0.0, Linear, 20.0",
            ),
            (3, "Simple: Length", "-100.0 to 100.0 %, 0.0, Linear, 20.0"),
            (
                4,
                "Simple: Movement",
                "-100.0 to 100.0 %, 0.0, Linear, 20.0",
            ),
            (
                5,
                "Simple: Thickness",
                "-100.0 to 100.0 %, 0.0, Linear, 20.0",
            ),
            (6, "Simple: Width", "-100.0 to 100.0 %, 0.0, Linear, 20.0"),
            (10, "Wave 1: Wave", "Sine Triangle Saw Square Noise, 2"),
            (
                11,
                "Wave 1: Tuning",
                "-24.0 to 24.0 semitones, 0.0, Linear, 20.0",
            ),
            (
                12,
                "Wave 1: Fine tuning",
                "-100.0 to 100.0 cents, 0.0, Linear, 20.0",
            ),
            (13, "Wave 1: Level", "-60.0 to 0.0 dB, 0.0, Linear, 20.0"),
            (14, "Wave 1: Width", "5.0 to 50.0 %, 50.0, Linear, 20.0"),
            (20, "Wave 2: Wave", "Sine Triangle Saw Square Noise, 2"),
            (
                21,
                "Wave 2: Tuning",
                "-24.0 to 24.0 semitones, 0.0, Linear, 20.0",
            ),
            (
                22,
                "Wave 2: Fine tuning",
                "-100.0 to 100.0 cents, 2.0, Linear, 20.0",
            ),
            (23, "Wave 2: Level", "-60.0 to 0.0 dB, -6.0, Linear, 20.0"),
            (25, "Wave 2: Width", "5.0 to 50.0 %, 50.0, Linear, 20.0"),
            (24, "Wave 2: On", "switch, on"),
            (100, "Wave 3: Wave", "Sine Triangle Saw Square Noise, 0"),
            (
                101,
                "Wave 3: Tuning",
                "-24.0 to 24.0 semitones, -12.0, Linear, 20.0",
            ),
            (
                102,
                "Wave 3: Fine tuning",
                "-100.0 to 100.0 cents, 0.0, Linear, 20.0",
            ),
            (103, "Wave 3: Level", "-60.0 to 0.0 dB, -6.0, Linear, 20.0"),
            (105, "Wave 3: Width", "5.0 to 50.0 %, 50.0, Linear, 20.0"),
            (104, "Wave 3: State", "Not added On Off, 0"),
            (110, "Wave 4: Wave", "Sine Triangle Saw Square Noise, 2"),
            (
                111,
                "Wave 4: Tuning",
                "-24.0 to 24.0 semitones, 12.0, Linear, 20.0",
            ),
            (
                112,
                "Wave 4: Fine tuning",
                "-100.0 to 100.0 cents, 0.0, Linear, 20.0",
            ),
            (113, "Wave 4: Level", "-60.0 to 0.0 dB, -12.0, Linear, 20.0"),
            (115, "Wave 4: Width", "5.0 to 50.0 %, 50.0, Linear, 20.0"),
            (114, "Wave 4: State", "Not added On Off, 0"),
            (
                30,
                "Filter: Cutoff",
                "20.0 to 20000.0 Hz, 2500.0, Exponential, 20.0",
            ),
            (31, "Filter: Resonance", "0.0 to 24.0 dB, 2.0, Linear, 20.0"),
            (
                32,
                "Filter: Follow pitch",
                "0.0 to 100.0 %, 50.0, Linear, 20.0",
            ),
            (
                33,
                "Filter: Shape amount",
                "-6.0 to 6.0 octaves, 1.0, Linear, 20.0",
            ),
            (
                34,
                "Filter: Filter panel",
                "As the controls say On Off Removed, 0",
            ),
            (35, "Filter: Waves", waves),
            (
                40,
                "Filter shape: Attack",
                "1.0 to 10000.0 ms, 2.0, Exponential, 0.0",
            ),
            (
                41,
                "Filter shape: Decay",
                "5.0 to 10000.0 ms, 400.0, Exponential, 0.0",
            ),
            (
                42,
                "Filter shape: Sustain",
                "0.0 to 100.0 %, 30.0, Linear, 20.0",
            ),
            (
                43,
                "Filter shape: Release",
                "5.0 to 10000.0 ms, 150.0, Exponential, 0.0",
            ),
            (
                44,
                "Filter sweep: Wave",
                "As Movement Sine Triangle Falling Square, 0",
            ),
            (
                45,
                "Filter sweep: Speed",
                "0.05 to 20.0 Hz, 5.0, Exponential, 20.0",
            ),
            (
                50,
                "Volume shape: Attack",
                "1.0 to 10000.0 ms, 5.0, Exponential, 0.0",
            ),
            (
                51,
                "Volume shape: Decay",
                "5.0 to 10000.0 ms, 400.0, Exponential, 0.0",
            ),
            (
                52,
                "Volume shape: Sustain",
                "0.0 to 100.0 %, 70.0, Linear, 20.0",
            ),
            (
                53,
                "Volume shape: Release",
                "5.0 to 10000.0 ms, 150.0, Exponential, 0.0",
            ),
            (60, "Movement: Wave", "Sine Triangle Falling Square, 0"),
            (
                61,
                "Movement: Speed",
                "0.05 to 20.0 Hz, 5.0, Exponential, 20.0",
            ),
            (
                62,
                "Movement: Vibrato",
                "0.0 to 200.0 cents, 0.0, Linear, 20.0",
            ),
            (
                63,
                "Movement: Filter wobble",
                "0.0 to 4.0 octaves, 0.0, Linear, 20.0",
            ),
            (
                66,
                "Movement: Width amount",
                "0.0 to 100.0 %, 0.0, Linear, 20.0",
            ),
            (
                67,
                "Movement: Swoop",
                "-24.0 to 24.0 semitones, 0.0, Linear, 20.0",
            ),
            (
                68,
                "Movement: Swoop time",
                "5.0 to 2000.0 ms, 100.0, Exponential, 0.0",
            ),
            (
                69,
                "Movement: Comes in after",
                "0.0 to 3000.0 ms, 0.0, Linear, 0.0",
            ),
            (
                64,
                "Movement: Movement panel",
                "As the controls say On Off Removed, 0",
            ),
            (65, "Movement: Waves", waves),
            (70, "Playing: One note at a time", "switch, off"),
            (71, "Playing: Glide", "0.0 to 1000.0 ms, 60.0, Linear, 0.0"),
            (72, "Playing: Always glide", "switch, off"),
            (
                73,
                "Playing: Bend range",
                "0.0 to 24.0 semitones, 2.0, Linear, 10.0",
            ),
            (
                74,
                "Playing: Slide panel",
                "As the controls say On Off Removed, 0",
            ),
            (80, "Touch: Volume", "0.0 to 40.0 dB, 18.0, Linear, 20.0"),
            (
                81,
                "Touch: Brightness",
                "0.0 to 4.0 octaves, 1.0, Linear, 20.0",
            ),
            (84, "Touch: Variation", "0.0 to 100.0 %, 0.0, Linear, 20.0"),
            (
                90,
                "Output: Stereo spread",
                "0.0 to 100.0 %, 0.0, Linear, 20.0",
            ),
            (91, "Output: Level", "-60.0 to 6.0 dB, 0.0, Linear, 20.0"),
            (
                92,
                "Output: Spread panel",
                "As the controls say On Off Removed, 0",
            ),
            (93, "Output: Copies", "1 3 5 7, 0"),
            (94, "Output: Apart", "0.0 to 100.0 %, 25.0, Linear, 20.0"),
        ];
        let found = descriptor().parameters;
        assert_eq!(found.len(), expected.len());
        for (found, (id, name, range)) in found.iter().zip(expected) {
            assert_eq!(found.id, ParameterId(id));
            assert_eq!(format!("{}: {}", found.group, found.name), name);
            let text = match &found.kind {
                ParameterKind::Number {
                    unit,
                    min,
                    max,
                    default,
                    curve,
                    smoothing_ms,
                } => format!("{min:?} to {max:?} {unit}, {default:?}, {curve:?}, {smoothing_ms:?}"),
                ParameterKind::Switch { default: false } => "switch, off".into(),
                ParameterKind::Switch { default: true } => "switch, on".into(),
                ParameterKind::Choice { names, default } => {
                    let between = if names.len() > 5 { ", " } else { " " };
                    format!("{}, {default}", names.join(between))
                }
            };
            assert_eq!(text, range, "{name}");
        }
    }

    #[test]
    fn the_description_makes_sense() {
        let parameters = descriptor().parameters;
        assert_eq!(parameters.iter().filter(|p| p.main).count(), 6);
        assert!(parameters[..6].iter().all(|p| p.main), "the dials go first");
        for (i, parameter) in parameters.iter().enumerate() {
            assert_eq!(place(parameter.id), Some(i), "ids are unique");
            let default = parameter.default_value();
            assert_eq!(parameter.limit(default), Some(default));
            assert!(parameter.help.is_some());
            if let ParameterKind::Number { min, curve, .. } = parameter.kind {
                assert!(curve == Linear || min > 0.0);
            }
            // The two ways to limit a value agree.
            for value in [f32::NAN, f32::INFINITY, -1e9, -0.4, 0.5, 2.5, 7.0, 1e9] {
                assert_eq!(CONTROLS[i].limit(value), parameter.limit(value));
            }
        }
        for id in [0, 7, 95, 99, 106, 116, u32::MAX] {
            assert_eq!(place(ParameterId(id)), None);
        }
    }
}
