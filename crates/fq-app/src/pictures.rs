//! What the pictures of the Sound tab show, and which controls their points change.
//!
//! They show what is heard, with the synth's Softness and Length included. A point changes only
//! the control that it stands for. Those of the synth get its sound as its widgets show it
//! (see [`synth_panels::view`](crate::synth_panels::view)).

use std::f32::consts::TAU;
use std::sync::LazyLock;

use fq_devices::{
    arpeggiator::{self, Order},
    controls::{
        CUTOFF, FILTER_ATTACK, FILTER_DECAY, FILTER_RELEASE, FILTER_SUSTAIN, RESONANCE,
        SHAPE_AMOUNT, SWEEP_SPEED, SWEEP_WAVE, VOLUME_ATTACK, VOLUME_DECAY, VOLUME_RELEASE,
        VOLUME_SUSTAIN, WAVE_1, WOBBLE,
    },
    drum::{self, Drum, Hit},
    drum_kit::PLACES,
    echo, filter, halo, metal, motion, pulse, reverb, smear,
    synth::{self, EnvelopeSettings, Heard, heard},
    tone,
};
use fq_engine::device::{Curve, ParameterDescriptor, ParameterId, ParameterKind};
use fq_ui::graph::{Drawing, Graph, Point};

use crate::{
    control::{SILENT_DB, shown},
    synth_panels::{WAVE_CONTROLS, WAVE_NAMES},
    usual_names::also_called,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// One of the synth's waves.
    Wave(usize),
    /// What the synth's filter lets through.
    Kept,
    /// Where the cutoff of that filter goes during a note.
    NoteFilter,
    /// Where its sweep takes the cutoff in a second.
    Sweep,
    /// How a note of the synth starts, holds and fades.
    Note,
    /// The order in which the arpeggiator plays a chord.
    Steps,
    Echo,
    /// What the Filter effect lets through.
    Filter,
    /// What the Tone effect turns up and down.
    Bands,
    /// How the Reverb effect fades.
    Room,
    /// How the Halo effect fades, with a layer for each octave.
    Layers,
    /// What the Smear effect makes of one hit.
    Hit,
    /// The one at this place in [`PLACES`].
    Drum(usize),
    /// The notches or the copies that Motion makes, where its sweep is.
    Motion,
    /// One turn of the movement of Pulse, for each speaker.
    Pulse,
    /// The overtones of a note before and after Metal.
    Metal,
}

/// Where 100 Hz, 1 kHz and 10 kHz are from left to right.
pub const MARKS: &[(f32, &str)] = &[(0.23299, "100"), (0.56632, "1k"), (0.89966, "10k")];

/// Where the pictures of a filter end, in hertz and in dB.
const LOWEST: f32 = 20.0;
const OCTAVES_TEN: f32 = 3.0;
const FLOOR_DB: f32 = -45.0;
const TOP_DB: f32 = 27.0;
const LINE_STEPS: usize = 160;
/// A sharp peak of the Filter effect needs finer steps.
const FILTER_STEPS: usize = 320;
/// A point that is this close to where it was has not moved.
const STILL: f32 = 1e-4;
/// How many more there are on each side of its cutoff, 128 to the octave.
const PEAK_STEPS: i32 = 12;
/// The curves of the effects are worked out for this, the usual rate of a sound device. At
/// 44.1 kHz only the very top differs a little.
pub const CURVE_RATE: f32 = 48_000.0;
/// How far the Tone effect's picture goes up and down, in dB.
const BANDS_DB: f32 = 24.0;
/// Where the points of its low and high shelf are, well inside what each changes.
const LOW_POINT_HERTZ: f32 = 90.0;
const HIGH_POINT_HERTZ: f32 = 12_000.0;

/// The speeds from left to right in the picture of a sweep, in hertz.
const SPEEDS: [f32; 2] = [0.05, 20.0];
const SWEEP_STEPS: usize = 400;
/// How many times a wave repeats in its picture, if its tuning is 0.
const WAVE_COUNT: f32 = 2.0;
const WAVE_STEPS: usize = 240;
/// A wave fills this much of its picture's height.
const WAVE_HEIGHT: f32 = 0.84;

/// How much of the note picture each of the attack, decay and release can take. The held
/// part has the rest.
const SHARE: f32 = 0.28;
const HELD: f32 = 1.0 - 3.0 * SHARE;
/// The shortest time in that picture, in seconds, and how many times longer the longest is.
const SHORTEST: f32 = 0.001;
const LONGER: f32 = 10_000.0;
const FALL_STEPS: usize = 28;

/// How long each of [`echo::TIME`]'s choices is, in beats.
const ECHO_BEATS: [f32; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
const LAST_BEAT: f32 = 4.0;
/// Where the first and the last beat of that picture are.
const FIRST_AT: f32 = 0.04;
const LAST_AT: f32 = 0.94;

/// The chord in the picture of the arpeggiator, from its lowest note and in the order that
/// "As played" has, in semitones.
const CHORD: [f32; 3] = [0.0, 4.0, 7.0];
const CHORD_AS_PLAYED: [f32; 3] = [0.0, 7.0, 4.0];
const OCTAVE: f32 = 12.0;
/// Where the lowest note is, just above the line at the bottom.
const LOWEST_NOTE: f32 = 0.08;

/// How long the picture of a room is, in seconds. The start has more space, because most
/// rooms are short. It holds the longest wait and the longest room.
const ROOM_SECONDS: f32 = 12.5;
const ROOM_STEPS: usize = 60;
/// How long the choices of [`reverb::WAIT_AS`] are after the first, in seconds. The picture
/// does not know the tempo, so this is at 120 beats a minute.
const ROOM_WAITS: [f32; 4] = [0.031_25, 0.062_5, 0.125, 0.25];
/// How strong the colour of each layer of a halo is: the sound's own pitch, and one and two
/// octaves away.
const LAYERS: [f32; 3] = [0.5, 0.22, 0.0];

/// How long the picture of one hit is, in seconds. The start has more space here too.
const HIT_SECONDS: f32 = 4.0;
/// It shows this many times Spread, in this many steps.
const HIT_TIMES: f32 = 6.0;
const HIT_STEPS: usize = 48;
/// How long the hit itself is, in seconds. It is as loud as it can be at the top of the
/// picture, and the bottom is this much quieter.
const HIT_LONG: f32 = 0.03;
const HIT_DB: f32 = 50.0;

/// How long a drum's picture is, in seconds. The start of it is stretched, because that is
/// where the most happens.
const DRUM_SECONDS: f32 = 1.7;
/// High enough for every filter that the drums use.
const DRUM_RATE: f32 = 24_000.0;
const DRUM_STEPS: usize = 120;
/// Longer than half a wave of the lowest drum, so that waves do not show.
const HOLD_SECONDS: f32 = 0.012;
/// A drum is as good as over once it is this quiet, compared with its loudest moment.
const OVER: f32 = 0.12;
/// In percent.
const USUAL_LENGTH: f32 = 100.0;
/// What the last digit of a drum's control means.
const LEVEL: u32 = 0;
const PITCH: u32 = 1;
const LENGTH: u32 = 2;
const ATTACK: u32 = 3;
const TONE: u32 = 4;
const DIRT: u32 = 5;
/// What it is called depends on the drum.
const OWN: u32 = 6;

/// A drum's control. The kit's ids are permanent.
pub fn of_drum(place: usize, control: u32) -> ParameterId {
    ParameterId(10 * (place as u32 + 1) + control)
}

/// The value of any control of the device.
pub type Values<'a> = &'a dyn Fn(ParameterId) -> f32;
/// Finds the description of one of the device's controls.
pub type Find<'a> = &'a dyn Fn(ParameterId) -> Option<&'a ParameterDescriptor>;

impl Picture {
    /// Words for people who cannot see it, and what is written below it.
    pub fn words(self) -> (&'static str, [&'static str; 2]) {
        match self {
            Self::Wave(place) => (WAVE_NAMES[place], ["", ""]),
            Self::Kept => ("What the filter keeps", ["", ""]),
            Self::NoteFilter => ("The filter during each note", ["", ""]),
            Self::Sweep => ("The sweep of the filter", ["", ""]),
            Self::Note => ("Each note", ["", ""]),
            Self::Steps => ("A chord, note by note", ["Now", "4 beats later"]),
            Self::Echo => ("Repeats", ["Now", "4 beats later"]),
            Self::Filter => ("What the filter keeps", ["Low", "High"]),
            Self::Bands => ("Lows, mids and highs", ["Low", "High"]),
            Self::Room => ("How the room fades", ["Now", "12 seconds later"]),
            Self::Layers => ("The tail, octave by octave", ["Now", "12 seconds later"]),
            Self::Hit => ("One hit, before and after", ["Now", "4 seconds later"]),
            Self::Drum(_) => ("The drum", ["Drag the points, or turn the dials", ""]),
            Self::Motion => ("What Motion does to the sound", ["", ""]),
            Self::Pulse => ("One turn, left and right", ["Left filled", "Right dashed"]),
            Self::Metal => (
                "A note, before and after",
                ["Before dashed", "After filled"],
            ),
        }
    }

    /// A new widget for it.
    pub fn graph(self) -> Graph {
        let (label, ends) = self.words();
        let usual = match self {
            Self::Wave(_) => Some(WAVE_1),
            Self::NoteFilter => Some(FILTER_ATTACK),
            Self::Sweep => Some(SWEEP_WAVE),
            Self::Note => Some(VOLUME_ATTACK),
            _ => None,
        };
        let also = usual.and_then(|id| also_called(synth::ID, id));
        let graph = Graph::new(label, ends).also(also.unwrap_or_default());
        match self {
            Self::Filter | Self::Kept => graph.anywhere(MARKS),
            Self::NoteFilter | Self::Sweep => graph.upright(MARKS),
            // Its name is above it.
            Self::Wave(_) => graph.anywhere(&[]),
            _ => graph,
        }
    }

    /// The most points that it has.
    pub fn most_points(self) -> usize {
        match self {
            Self::Wave(_)
            | Self::Steps
            | Self::Layers
            | Self::Hit
            | Self::Motion
            | Self::Pulse
            | Self::Metal => 0,
            Self::Kept | Self::Sweep | Self::Filter => 1,
            Self::Echo | Self::Room | Self::Drum(_) => 2,
            Self::Note | Self::NoteFilter | Self::Bands => 3,
        }
    }

    /// The control that an arrow key turns: sideways and upright. A point with one control
    /// has it both ways.
    pub fn arrows(self, point: usize) -> [ParameterId; 2] {
        let [across, up] = match (self, point) {
            (
                Self::Wave(_)
                | Self::Steps
                | Self::Layers
                | Self::Hit
                | Self::Motion
                | Self::Pulse
                | Self::Metal,
                _,
            ) => {
                unreachable!("it has no points")
            }
            (Self::Kept, _) => [Some(CUTOFF), Some(RESONANCE)],
            (Self::NoteFilter, 0) => [Some(FILTER_ATTACK), Some(SHAPE_AMOUNT)],
            (Self::NoteFilter, 1) => [Some(FILTER_DECAY), Some(FILTER_SUSTAIN)],
            (Self::NoteFilter, _) => [Some(FILTER_RELEASE), None],
            (Self::Sweep, _) => [Some(SWEEP_SPEED), Some(WOBBLE)],
            (Self::Note, 0) => [Some(VOLUME_ATTACK), None],
            (Self::Note, 1) => [Some(VOLUME_DECAY), Some(VOLUME_SUSTAIN)],
            (Self::Note, _) => [Some(VOLUME_RELEASE), None],
            (Self::Echo, 0) => [None, Some(echo::AMOUNT)],
            (Self::Echo, _) => [None, Some(echo::REPEATS)],
            (Self::Filter, _) => [Some(filter::CUTOFF), Some(filter::RESONANCE)],
            (Self::Bands, 0) => [None, Some(tone::LOW)],
            (Self::Bands, 1) => [Some(tone::MID_AT), Some(tone::MID)],
            (Self::Bands, _) => [None, Some(tone::HIGH)],
            (Self::Room, 0) => [None, Some(reverb::AMOUNT)],
            (Self::Room, _) => [Some(reverb::LENGTH), None],
            (Self::Drum(place), 0) => [None, Some(of_drum(place, LEVEL))],
            (Self::Drum(place), _) => [Some(of_drum(place, LENGTH)), None],
        };
        let either = across.or(up).expect("every point has a control");
        [across.unwrap_or(either), up.unwrap_or(either)]
    }

    /// `hit` is the sound of the drum, if it is one.
    pub fn draw(self, value: Values, find: Find, hit: Option<&Shape>) -> (Drawing, Vec<Point>) {
        let words = |id| {
            let parameter = find(id);
            parameter.map_or(String::new(), |parameter| {
                words(parameter, value(parameter.id))
            })
        };
        match self {
            Self::Wave(place) => (wave(place, value), Vec::new()),
            Self::Kept => kept(value, words),
            Self::NoteFilter => note_filter(value, |id| named(find(id), value(id))),
            Self::Sweep => sweep(value, |id| named(find(id), value(id))),
            Self::Note => note(value, find, words),
            Self::Steps => (steps(value), Vec::new()),
            Self::Echo => repeats(value, words),
            Self::Filter => filtered(value, |id| named(find(id), value(id))),
            Self::Bands => bands(value, |id| named(find(id), value(id))),
            Self::Room => room(value, words),
            Self::Layers => (layers(value), Vec::new()),
            Self::Hit => (one_hit(value), Vec::new()),
            Self::Motion => (movement(value), Vec::new()),
            Self::Pulse => (one_turn(value), Vec::new()),
            Self::Metal => (overtones(value), Vec::new()),
            Self::Drum(place) => {
                let Some(hit) = hit else {
                    return (Drawing::Empty, Vec::new());
                };
                let height = level_along(place, value, find);
                let drawn: Vec<_> = hit.levels.iter().map(|part| part * height).collect();
                let last = (DRUM_STEPS - 1) as f32;
                let at = |x: f32| {
                    let level = drawn.get((x * last).round() as usize).unwrap_or(&0.0);
                    [x, 0.5 + level / 2.0]
                };
                let points = vec![
                    Point {
                        at: at(loudest(&hit.levels) as f32 / last),
                        words: words(of_drum(place, LEVEL)),
                    },
                    Point {
                        at: at(hit.end_at(value(of_drum(place, LENGTH)))),
                        words: words(of_drum(place, LENGTH)),
                    },
                ];
                (Drawing::Wave(drawn), points)
            }
        }
    }

    /// The new values of the controls after a point is dragged to this place. Empty if
    /// nothing there would change what is heard.
    pub fn moved(
        self,
        point: usize,
        [x, y]: [f32; 2],
        value: Values,
        find: Find,
        hit: Option<&Shape>,
    ) -> Vec<(ParameterId, f32)> {
        let mut made = Vec::new();
        let mut set = |id, new: Option<f32>| made.extend(new.map(|new| (id, new)));
        let solve = |id, target, what: fn(&Heard) -> f32| {
            solve(find(id)?, target, |new| {
                what(&heard(|other| {
                    Some(if other == id { new } else { value(other) })
                }))
            })
        };
        match (self, point) {
            (
                Self::Wave(_)
                | Self::Steps
                | Self::Layers
                | Self::Hit
                | Self::Motion
                | Self::Pulse
                | Self::Metal,
                _,
            ) => {}
            (Self::Kept, _) => {
                set(CUTOFF, Some(hertz_at(x)));
                let level = FLOOR_DB + y * (TOP_DB - FLOOR_DB);
                // Rounded, so that a drag along leaves the resonance as it was.
                set(RESONANCE, Some(rounded(level - peak_db(0.0))));
            }
            (Self::NoteFilter, _) => {
                let times = heard(|id| Some(value(id))).filter;
                let attack = SHARE * along(times.attack);
                let decay = SHARE * along(times.decay);
                let (cutoff, amount) = (value(CUTOFF), value(SHAPE_AMOUNT));
                let octaves = (hertz_at(y) / cutoff).log2();
                // A point at the edge may stand for more than the picture has room for, which
                // a drag sideways leaves alone.
                let is_new = |level: f32| (y - sweep_height(cutoff, amount * level)).abs() > STILL;
                match point {
                    0 => {
                        let seconds = seconds(x / SHARE);
                        let attack = solve(FILTER_ATTACK, seconds, |heard| heard.filter.attack);
                        set(FILTER_ATTACK, attack);
                        set(SHAPE_AMOUNT, is_new(1.0).then(|| rounded(octaves)));
                    }
                    1 => {
                        let seconds = seconds((x - attack) / SHARE);
                        let decay = solve(FILTER_DECAY, seconds, |heard| heard.filter.decay);
                        set(FILTER_DECAY, decay);
                        if amount != 0.0 && is_new(times.sustain) {
                            let level = (octaves / amount).clamp(0.0, 1.0);
                            let level = solve(FILTER_SUSTAIN, level, |h| h.filter.sustain);
                            set(FILTER_SUSTAIN, level);
                        }
                    }
                    _ => {
                        let seconds = seconds((x - attack - decay - HELD) / SHARE);
                        let release = solve(FILTER_RELEASE, seconds, |h| h.filter.release);
                        set(FILTER_RELEASE, release);
                    }
                }
            }
            (Self::Sweep, _) => {
                let [slowest, fastest] = SPEEDS;
                if (x - speed_along(value(SWEEP_SPEED))).abs() > STILL {
                    set(SWEEP_SPEED, Some(slowest * (fastest / slowest).powf(x)));
                }
                let cutoff = value(CUTOFF);
                if (y - sweep_height(cutoff, value(WOBBLE))).abs() > STILL {
                    let octaves = (hertz_at(y) / cutoff).log2();
                    set(WOBBLE, Some(rounded(octaves).max(0.0)));
                }
            }
            (Self::Note, _) => {
                let now = heard(|id| Some(value(id))).volume;
                let attack = SHARE * along(now.attack);
                let decay = SHARE * along(now.decay);
                match point {
                    0 => {
                        let seconds = seconds(x / SHARE);
                        let attack = solve(VOLUME_ATTACK, seconds, |heard| heard.volume.attack);
                        set(VOLUME_ATTACK, attack);
                    }
                    1 => {
                        let seconds = seconds((x - attack) / SHARE);
                        let decay = solve(VOLUME_DECAY, seconds, |heard| heard.volume.decay);
                        set(VOLUME_DECAY, decay);
                        let sustain = solve(VOLUME_SUSTAIN, y, |heard| heard.volume.sustain);
                        set(VOLUME_SUSTAIN, sustain);
                    }
                    _ => {
                        let seconds = seconds((x - attack - decay - HELD) / SHARE);
                        let release = solve(VOLUME_RELEASE, seconds, |heard| heard.volume.release);
                        set(VOLUME_RELEASE, release);
                    }
                }
            }
            (Self::Echo, 0) => set(echo::AMOUNT, Some(100.0 * y)),
            (Self::Echo, _) => {
                let first = value(echo::AMOUNT) / 100.0;
                set(echo::REPEATS, (first > 0.0).then_some(100.0 * y / first));
            }
            (Self::Filter, _) => {
                set(filter::CUTOFF, Some(hertz_at(x)));
                let level = FLOOR_DB + y * (TOP_DB - FLOOR_DB);
                // Rounded, so that a drag along leaves the resonance as it was.
                set(filter::RESONANCE, Some(rounded(level - peak_db(0.0))));
            }
            (Self::Bands, _) => {
                let gain = Some(rounded((2.0 * y - 1.0) * BANDS_DB));
                match point {
                    0 => set(tone::LOW, gain),
                    1 => {
                        set(tone::MID_AT, Some(hertz_at(x)));
                        set(tone::MID, gain);
                    }
                    _ => set(tone::HIGH, gain),
                }
            }
            (Self::Room, 0) => set(reverb::AMOUNT, Some(100.0 * y)),
            (Self::Room, _) => {
                let part = ((x - FIRST_AT) / (LAST_AT - FIRST_AT)).max(0.0);
                let end = ROOM_SECONDS * part * part;
                set(reverb::LENGTH, Some(end - room_wait(value)));
            }
            (Self::Drum(place), 0) => {
                let id = of_drum(place, LEVEL);
                let level = find(id).and_then(range);
                let level = level.map(|(min, max)| min + (2.0 * y - 1.0).max(0.0) * (max - min));
                set(id, level);
            }
            (Self::Drum(place), _) => {
                let length = hit.map(|hit| hit.length_at(x));
                set(of_drum(place, LENGTH), length);
            }
        }
        made
    }

    /// The controls that a point changes.
    pub fn controls(self, point: usize) -> &'static [u32] {
        match (self, point) {
            (
                Self::Wave(_)
                | Self::Steps
                | Self::Layers
                | Self::Hit
                | Self::Motion
                | Self::Pulse
                | Self::Metal,
                _,
            ) => &[],
            (Self::Kept, _) => &[CUTOFF.0, RESONANCE.0],
            (Self::NoteFilter, 0) => &[FILTER_ATTACK.0, SHAPE_AMOUNT.0],
            (Self::NoteFilter, 1) => &[FILTER_DECAY.0, FILTER_SUSTAIN.0],
            (Self::NoteFilter, _) => &[FILTER_RELEASE.0],
            (Self::Sweep, _) => &[SWEEP_SPEED.0, WOBBLE.0],
            (Self::Note, 0) => &[VOLUME_ATTACK.0],
            (Self::Note, 1) => &[VOLUME_DECAY.0, VOLUME_SUSTAIN.0],
            (Self::Note, _) => &[VOLUME_RELEASE.0],
            (Self::Echo, 0) => &[echo::AMOUNT.0],
            (Self::Echo, _) => &[echo::REPEATS.0],
            (Self::Filter, _) => &[filter::CUTOFF.0, filter::RESONANCE.0],
            (Self::Bands, 0) => &[tone::LOW.0],
            (Self::Bands, 1) => &[tone::MID_AT.0, tone::MID.0],
            (Self::Bands, _) => &[tone::HIGH.0],
            (Self::Room, 0) => &[reverb::AMOUNT.0],
            (Self::Room, _) => &[reverb::LENGTH.0],
            (Self::Drum(_), 0) => &[LEVEL],
            (Self::Drum(_), _) => &[LENGTH],
        }
    }

    /// Those that a double click on a point puts back.
    pub fn resets(self, point: usize) -> Vec<ParameterId> {
        let ids = self.controls(point).iter();
        ids.map(|id| match self {
            Self::Drum(place) => of_drum(place, *id),
            _ => ParameterId(*id),
        })
        .collect()
    }
}

/// A control's name and value, such as "Attack 5 ms".
fn words(parameter: &ParameterDescriptor, value: f32) -> String {
    let ParameterKind::Number { unit, min, .. } = &parameter.kind else {
        return parameter.name.to_string();
    };
    let name = if parameter.main && unit == "dB" {
        "Level"
    } else {
        &*parameter.name
    };
    format!("{name} {}", shown(value.into(), unit, *min == -60.0))
}

/// A control's own name and value, such as "Low 3 dB".
fn named(parameter: Option<&ParameterDescriptor>, value: f32) -> String {
    let Some(parameter) = parameter else {
        return String::new();
    };
    let ParameterKind::Number { unit, .. } = &parameter.kind else {
        return parameter.name.to_string();
    };
    format!("{} {}", parameter.name, shown(value.into(), unit, false))
}

/// The frequency at this place from left to right.
pub fn hertz_at(x: f32) -> f32 {
    LOWEST * 10_f32.powf(OCTAVES_TEN * x)
}

/// Where a frequency is from left to right.
pub fn across(hertz: f32) -> f32 {
    (hertz / LOWEST).log10() / OCTAVES_TEN
}

/// To a tenth of a dB, which is finer than anyone hears.
pub fn rounded(db: f32) -> f32 {
    (db * 10.0).round() / 10.0
}

/// How high the Filter effect's curve is at its cutoff, for Cut highs and Cut lows.
fn peak_db(resonance: f32) -> f32 {
    // A flat filter is 3 dB down there.
    resonance - 3.0
}

/// The points of a line through what `height` gives at each frequency, and through those in `also`, where
/// the curve turns sharply.
pub fn curve(
    steps: usize,
    also: impl IntoIterator<Item = f32>,
    height: impl Fn(f32) -> f32,
) -> Vec<[f32; 2]> {
    let mut line: Vec<_> = (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            [x, height(hertz_at(x))]
        })
        .collect();
    for hertz in also {
        let x = across(hertz);
        if (0.0..=1.0).contains(&x) {
            let place = line.partition_point(|point| point[0] < x);
            line.insert(place, [x, height(hertz)]);
        }
    }
    line
}

fn filtered(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let (cutoff, resonance) = (value(filter::CUTOFF), value(filter::RESONANCE));
    let response = filter::response(value(filter::TYPE), cutoff, resonance, CURVE_RATE);
    let height = |db: f32| ((db - FLOOR_DB) / (TOP_DB - FLOOR_DB)).clamp(0.0, 1.0);
    // Near the top of the range, a sharp peak is very narrow.
    let near = (-PEAK_STEPS..=PEAK_STEPS).map(|i| cutoff * 2_f32.powf(i as f32 / 128.0));
    let line = curve(FILTER_STEPS, near, |hertz| height(response(hertz)));
    // The same height for every type, so that it always shows the resonance. "Keep middle"
    // has its peak at 0 dB whatever that is.
    let point = Point {
        at: [across(cutoff), height(peak_db(resonance))],
        words: format!(
            "{}, {}",
            words(filter::CUTOFF),
            words(filter::RESONANCE).to_lowercase().replace("db", "dB")
        ),
    };
    (Drawing::Line(line), vec![point])
}

fn bands(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let mid_at = value(tone::MID_AT);
    let [low, mid, high] = [tone::LOW, tone::MID, tone::HIGH].map(value);
    let settings = [low, mid, mid_at, high, value(tone::RUMBLE)];
    let response = tone::response(settings, CURVE_RATE);
    // The middle of the picture is no change.
    let height = |db: f32| (0.5 + db / (2.0 * BANDS_DB)).clamp(0.0, 1.0);
    let line = curve(LINE_STEPS, [mid_at], |hertz| height(response(hertz)));
    let point = |hertz, gain, words| Point {
        at: [across(hertz), height(gain)],
        words,
    };
    let points = vec![
        point(LOW_POINT_HERTZ, low, words(tone::LOW)),
        point(
            mid_at,
            mid,
            format!(
                "{}, at {}",
                words(tone::MID),
                shown(mid_at.into(), "Hz", false)
            ),
        ),
        point(HIGH_POINT_HERTZ, high, words(tone::HIGH)),
    ];
    (Drawing::Line(line), points)
}

fn range(parameter: &ParameterDescriptor) -> Option<(f32, f32)> {
    match parameter.kind {
        ParameterKind::Number { min, max, .. } => Some((min, max)),
        _ => None,
    }
}

/// Which value of a control makes `heard` reach the target, or come closest to it. `heard`
/// never falls as the value rises. `None` if it stays the same, because a simple dial
/// decides it alone.
fn solve(parameter: &ParameterDescriptor, target: f32, heard: impl Fn(f32) -> f32) -> Option<f32> {
    let (min, max) = range(parameter)?;
    let exponential = matches!(
        parameter.kind,
        ParameterKind::Number {
            curve: Curve::Exponential,
            ..
        }
    );
    let at = |along: f32| {
        if exponential {
            min * (max / min).powf(along)
        } else {
            min + (max - min) * along
        }
    };
    let (lowest, highest) = (heard(min), heard(max));
    if lowest >= highest {
        return None;
    }
    if target <= lowest {
        return Some(min);
    }
    if target >= highest {
        return Some(max);
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if heard(at(middle)) < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(at(high))
}

/// Two or so turns of a wave, as high as it is loud.
fn wave(place: usize, value: Values) -> Drawing {
    let [shape, tuning, _, level] = WAVE_CONTROLS[place];
    let count = WAVE_COUNT * (value(tuning) / 12.0).exp2();
    let level = value(level);
    let height = if level <= SILENT_DB {
        0.0
    } else {
        WAVE_HEIGHT / 2.0 * 10_f32.powf(level / 20.0)
    };
    let shape = value(shape) as usize;
    let line = turns(count, WAVE_STEPS, |part| match shape {
        0 => (TAU * part).sin(),
        1 => triangle(part),
        2 => 1.0 - 2.0 * part,
        _ => square(part),
    });
    let line = line.into_iter().map(|[x, y]| [x, 0.5 + height * y]);
    Drawing::Around(line.collect(), 0.5)
}

/// From 0 up, then down and back, as a part goes from 0 to 1.
fn triangle(part: f32) -> f32 {
    1.0 - 4.0 * ((part + 0.25).fract() - 0.5).abs()
}

fn square(part: f32) -> f32 {
    if part < 0.5 { 1.0 } else { -1.0 }
}

/// A line of this many turns. `height` is for a part of a turn, from 0 up to 1. Where a turn
/// ends or is half done, the line has both heights, so that a jump is upright.
fn turns(count: f32, steps: usize, height: impl Fn(f32) -> f32) -> Vec<[f32; 2]> {
    const JUST_BEFORE: f32 = 0.999_99;
    let mut line: Vec<_> = (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            [x, height((x * count).fract())]
        })
        .collect();
    for half in 1..(2.0 * count).ceil() as usize {
        let x = half as f32 / (2.0 * count);
        let (before, after) = if half.is_multiple_of(2) {
            (JUST_BEFORE, 0.0)
        } else {
            (0.5 * JUST_BEFORE, 0.5)
        };
        let place = line.partition_point(|point| point[0] < x);
        // One that is at the jump already would draw it twice.
        let end = line.partition_point(|point| point[0] <= x);
        line.splice(place..end, [before, after].map(|part| [x, height(part)]));
    }
    line
}

/// Where the cutoff is from the bottom to the top, this many octaves away.
fn sweep_height(cutoff: f32, octaves: f32) -> f32 {
    across(cutoff * octaves.exp2()).clamp(0.0, 1.0)
}

fn kept(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let height = |db: f32| ((db - FLOOR_DB) / (TOP_DB - FLOOR_DB)).clamp(0.0, 1.0);
    let line = |cutoff: f32| {
        // What the widgets show as the cutoff has Softness in it already.
        let heard = Heard {
            cutoff_hertz: cutoff,
            ..heard(|id| Some(value(id)))
        };
        let near = (-PEAK_STEPS..=PEAK_STEPS).map(|i| cutoff * (i as f32 / 64.0).exp2());
        curve(LINE_STEPS, near, |hertz| height(heard.filter_db(hertz)))
    };
    let (cutoff, amount) = (value(CUTOFF), value(SHAPE_AMOUNT));
    let point = Point {
        at: [across(cutoff), height(peak_db(value(RESONANCE)))],
        words: format!(
            "{}, {}",
            words(CUTOFF),
            words(RESONANCE).to_lowercase().replace("db", "dB")
        ),
    };
    let now = line(cutoff);
    let drawing = if amount == 0.0 {
        Drawing::Line(now)
    } else {
        let furthest = (cutoff * amount.exp2()).clamp(LOWEST, hertz_at(1.0));
        Drawing::Two(now, line(furthest))
    };
    (drawing, vec![point])
}

fn note_filter(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let times = heard(|id| Some(value(id))).filter;
    let (cutoff, amount) = (value(CUTOFF), value(SHAPE_AMOUNT));
    let base = sweep_height(cutoff, 0.0);
    let (line, places) = shape_line(times, |level| sweep_height(cutoff, amount * level));
    let lower = |id| words(id).to_lowercase();
    let words = [
        // The dial below calls it only "Amount".
        format!(
            "{}, amount {}",
            words(FILTER_ATTACK),
            shown(amount.into(), "octaves", false)
        ),
        format!("{}, {}", words(FILTER_DECAY), lower(FILTER_SUSTAIN)),
        words(FILTER_RELEASE),
    ];
    let points = places.into_iter().zip(words);
    let points = points.map(|(at, words)| Point { at, words });
    (Drawing::Around(line, base), points.collect())
}

/// Where a speed is from left to right.
fn speed_along(hertz: f32) -> f32 {
    let [slowest, fastest] = SPEEDS;
    (hertz / slowest).ln() / (fastest / slowest).ln()
}

fn sweep(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let (cutoff, amount, speed) = (value(CUTOFF), value(WOBBLE), value(SWEEP_SPEED));
    let shape = value(SWEEP_WAVE) as usize;
    let line = turns(speed, SWEEP_STEPS, |part| {
        let level = match shape {
            0 | 1 => (TAU * part).sin(),
            2 => triangle(part),
            3 => 1.0 - 2.0 * part,
            _ => square(part),
        };
        sweep_height(cutoff, amount * level)
    });
    let point = Point {
        at: [speed_along(speed), sweep_height(cutoff, amount)],
        words: format!(
            "{}, amount {}",
            words(SWEEP_SPEED),
            shown(amount.into(), "octaves", false)
        ),
    };
    let base = sweep_height(cutoff, 0.0);
    (Drawing::Around(line, base), vec![point])
}

/// The line of a note that starts, holds and ends, and where its three points are. `height`
/// is for a level from 0 to 1.
fn shape_line(
    times: EnvelopeSettings,
    height: impl Fn(f32) -> f32,
) -> (Vec<[f32; 2]>, [[f32; 2]; 3]) {
    let attack = SHARE * along(times.attack);
    let decay = attack + SHARE * along(times.decay);
    let held = decay + HELD;
    let end = held + SHARE * along(times.release);
    let sustain = times.sustain.clamp(0.0, 1.0);
    let mut line = vec![[0.0, height(0.0)]];
    let mut fall = |from: f32, to: f32, high: f32, low: f32| {
        line.extend((0..=FALL_STEPS).map(|i| {
            let part = i as f32 / FALL_STEPS as f32;
            let level = low + (high - low) * Heard::left_after(part);
            [from + (to - from) * part, height(level)]
        }));
    };
    fall(attack, decay, 1.0, sustain);
    fall(held, end, sustain, 0.0);
    let points = [
        [attack, height(1.0)],
        [decay, height(sustain)],
        [end, height(0.0)],
    ];
    (line, points)
}

/// How far along its share a time is, from 0 to 1.
fn along(seconds: f32) -> f32 {
    ((seconds / SHORTEST).max(1.0).ln() / LONGER.ln()).min(1.0)
}

fn seconds(along: f32) -> f32 {
    SHORTEST * LONGER.powf(along.clamp(0.0, 1.0))
}

fn note(value: Values, find: Find, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let heard_now = heard(|id| Some(value(id))).volume;
    let (line, [start, held, end]) = shape_line(heard_now, |level| level);
    // Some dials leave a control nothing to change.
    let decided = |id: ParameterId, what: fn(&Heard) -> f32, dial: &str| {
        let with = |new| {
            what(&heard(|other| {
                Some(if other == id { new } else { value(other) })
            }))
        };
        let (min, max) = find(id).and_then(range)?;
        (with(min) >= with(max)).then(|| format!("{dial} decides this now"))
    };
    let first = decided(VOLUME_ATTACK, |heard| heard.volume.attack, "Softness");
    let sustain_words = decided(VOLUME_SUSTAIN, |heard| heard.volume.sustain, "Length")
        .unwrap_or_else(|| words(VOLUME_SUSTAIN).to_lowercase());
    let points = vec![
        Point {
            at: start,
            words: first.unwrap_or_else(|| words(VOLUME_ATTACK)),
        },
        Point {
            at: held,
            words: format!("{}, {sustain_words}", words(VOLUME_DECAY)),
        },
        Point {
            at: end,
            words: words(VOLUME_RELEASE),
        },
    ];
    (Drawing::Line(line), points)
}

/// What the arpeggiator plays in four beats, while a chord of three notes is held.
fn steps(value: Values) -> Drawing {
    let order = Order::of(value(arpeggiator::ORDER));
    let chord = match order {
        Order::AsPlayed => CHORD_AS_PLAYED,
        _ => CHORD,
    };
    let speed = value(arpeggiator::SPEED).max(0.0) as usize;
    let beats = arpeggiator::STEPS[speed.min(arpeggiator::STEPS.len() - 1)] as f32;
    let octaves = value(arpeggiator::OCTAVES).max(1.0);
    let count = chord.len() * octaves as usize;
    let long = beats * value(arpeggiator::LENGTH) / 100.0;
    let highest = CHORD[2] + OCTAVE * (octaves - 1.0);
    let many = (LAST_BEAT / beats).round() as usize;
    let notes = (0..many).map(|step| {
        let place = order.place(step, count);
        let octave = (place / chord.len()) as f32;
        let pitch = chord[place % chord.len()] + OCTAVE * octave;
        let start = step as f32 * beats / LAST_BEAT;
        // The last of an uneven speed ends with the picture.
        let long = (long / LAST_BEAT).min(1.0 - start);
        [
            start,
            LOWEST_NOTE + (1.0 - LOWEST_NOTE) * pitch / highest,
            long,
        ]
    });
    Drawing::Notes(notes.collect())
}

/// A bar for each echo of both sides. The points are on the first two that Time sets.
fn repeats(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let beats = |choice: usize| ECHO_BEATS[choice.min(ECHO_BEATS.len() - 1)];
    let left = beats(value(echo::TIME).max(0.0) as usize);
    // The first choice is "Same".
    let right = (value(echo::RIGHT_TIME).max(0.0) as usize).checked_sub(1);
    let right = right.map_or(left, beats);
    let in_turn = value(echo::SIDE_TO_SIDE) >= 0.5;
    let again = value(echo::REPEATS) / 100.0;
    let amount = value(echo::AMOUNT) / 100.0;
    let at = |beat: f32| FIRST_AT + (LAST_AT - FIRST_AT) * beat / LAST_BEAT;
    // The beat and the height of each echo, when they wait for these times in turn.
    let echoes = |waits: [f32; 2]| {
        let mut echoes = Vec::new();
        let (mut beat, mut level) = (waits[0], amount);
        for wait in waits.into_iter().cycle().skip(1) {
            if beat > LAST_BEAT {
                break;
            }
            echoes.push([beat, level]);
            beat += wait;
            level *= again;
        }
        echoes
    };
    let first = echoes(if in_turn { [left, right] } else { [left; 2] });
    let mut points = vec![Point {
        at: [at(first[0][0]), first[0][1]],
        words: words(echo::AMOUNT),
    }];
    if amount > 0.0 {
        points.push(Point {
            at: [at(first[1][0]), first[1][1]],
            words: words(echo::REPEATS),
        });
    }
    let mut all = first;
    if !in_turn {
        all.extend(echoes([right; 2]));
    }
    // The louder of two at the same time hides the other.
    all.sort_by(|a, b| a[0].total_cmp(&b[0]).then(b[1].total_cmp(&a[1])));
    all.dedup_by_key(|echo| echo[0]);
    let echoes = all.into_iter().map(|[beat, level]| [at(beat), level]);
    let bars = std::iter::once([at(0.0), 1.0]).chain(echoes).collect();
    (Drawing::Bars(bars), points)
}

/// How long the room waits, in seconds.
fn room_wait(value: Values) -> f32 {
    let choice = value(reverb::WAIT_AS).max(0.0) as usize;
    let note = choice.checked_sub(1).and_then(|note| ROOM_WAITS.get(note));
    note.copied().unwrap_or(value(reverb::WAIT) / 1_000.0)
}

/// It falls evenly in dB, from Amount to 60 dB below.
fn room(value: Values, words: impl Fn(ParameterId) -> String) -> (Drawing, Vec<Point>) {
    let at = |seconds: f32| FIRST_AT + (LAST_AT - FIRST_AT) * (seconds / ROOM_SECONDS).sqrt();
    let (wait, length) = (room_wait(value), value(reverb::LENGTH));
    let amount = value(reverb::AMOUNT) / 100.0;
    let falling = (0..=ROOM_STEPS).map(|step| {
        let part = step as f32 / ROOM_STEPS as f32;
        [at(wait + part * length), amount * (1.0 - part)]
    });
    let points = vec![
        Point {
            at: [at(wait), amount],
            words: words(reverb::AMOUNT),
        },
        Point {
            at: [at(wait + length), 0.0],
            words: words(reverb::LENGTH),
        },
    ];
    let line = [[at(wait), 0.0]].into_iter().chain(falling);
    (Drawing::Line(line.collect()), points)
}

/// How loud a part of a sound is, from 0 to 1, as Mix makes it. Both effects mix so.
fn mixed(mix: f32) -> f32 {
    (mix / 100.0 * TAU / 4.0).sin()
}

/// Not a control: where the sweep of Motion is, from 0 up to 1.
pub const SWEEP_AT: ParameterId = ParameterId(u32::MAX);
/// The longest delay that the picture of Motion shows, in seconds.
const COPIES_SECONDS: f64 = 0.022;
const NOTCH_STEPS: usize = 160;

/// Chorus, Ensemble and Vibrato show the sound and its copies, later to the right. Flanger
/// and Phaser show what they keep, from low to high, with its notches.
fn movement(value: Values) -> Drawing {
    let mode = value(motion::MODE);
    let depth = f64::from(value(motion::DEPTH)) / 100.0;
    let mix = value(motion::MIX) / 100.0;
    let turn = f64::from(value(SWEEP_AT));
    if mode == motion::FLANGER || mode == motion::PHASER {
        let feedback = value(motion::FEEDBACK) / 100.0;
        // Where the moved sound is turned to at this frequency, in radians.
        let turned = |hertz: f64| {
            if mode == motion::FLANGER {
                let (delays, _) = motion::voices(mode, depth, turn, 0.0);
                -std::f64::consts::TAU * hertz * delays[0]
            } else {
                let at = motion::phaser_octaves(depth, turn, 0.0).exp2();
                -12.0 * (hertz / at).atan()
            }
        };
        let line = (0..=NOTCH_STEPS).map(|step| {
            let x = step as f32 / NOTCH_STEPS as f32;
            let angle = turned(f64::from(hertz_at(x))) as f32;
            let (sin, cos) = angle.sin_cos();
            // The moved sound with its feedback, mixed with the sound as it is.
            let below = 1.0 - 2.0 * feedback * cos + feedback * feedback;
            let softer = (1.0 - 0.5 * feedback) / below;
            let real = 1.0 - mix + mix * softer * (cos - feedback);
            let imaginary = mix * softer * sin;
            let size = real.hypot(imaginary).max(1e-3);
            let level = 20.0 * size.log10();
            [x, ((level + 30.0) / 45.0).clamp(0.0, 1.0)]
        });
        Drawing::Line(line.collect())
    } else {
        let (delays, level) = motion::voices(mode, depth, turn, 0.0);
        let at = |seconds: f64| {
            (FIRST_AT + (LAST_AT - FIRST_AT) * (seconds / COPIES_SECONDS) as f32).min(1.0)
        };
        let dry = [at(0.0), 0.9 * (1.0 - mix)];
        let copies = delays.into_iter().filter(|delay| *delay > 0.0);
        let copies = copies.map(|delay| [at(delay), 0.9 * mix * level as f32]);
        Drawing::Bars(std::iter::once(dry).chain(copies).collect())
    }
}

/// The level of each speaker through one turn of Pulse.
fn one_turn(value: Values) -> Drawing {
    let depth = f64::from(value(pulse::DEPTH)) / 100.0;
    let shape = f64::from(value(pulse::SHAPE)) / 100.0;
    let pump = value(pulse::PUMP) >= 0.5;
    let sides = f64::from(value(pulse::WHAT));
    let lines = [0, 1].map(|side| {
        let line = (0..=NOTCH_STEPS).map(|step| {
            let x = step as f64 / NOTCH_STEPS as f64;
            let level = pulse::levels(x % 1.0, depth, shape, pump, 0.01, sides)[side];
            [x as f32, (level * 0.65) as f32]
        });
        line.collect()
    });
    let [left, right] = lines;
    Drawing::Two(left, right)
}

/// A spike for each overtone of a note, before and after Metal. Ring gives the sum and the
/// difference of each with the pitch, and Shift moves each by it.
fn overtones(value: Values) -> Drawing {
    const NOTE: f32 = 220.0;
    const LOW: f32 = 30.0;
    const HIGH: f32 = 16_000.0;
    let mut pitch = value(metal::PITCH);
    if value(metal::WHOLE_NOTES) >= 0.5 {
        pitch = metal::nearest_note(pitch.into()) as f32;
    }
    if value(metal::FOLLOW) >= 0.5 {
        pitch = NOTE;
    }
    let mix = value(metal::MIX) / 100.0;
    let shift = value(metal::WHAT) == metal::SHIFT;
    let way = if value(metal::DOWN) >= 0.5 { -1.0 } else { 1.0 };
    let before: Vec<[f32; 2]> = (1..=5).map(|n| [NOTE * n as f32, 0.9 / n as f32]).collect();
    let mut after = Vec::new();
    for &[hertz, high] in &before {
        after.push([hertz, high * (1.0 - mix)]);
        if shift {
            after.push([(hertz + way * pitch).abs(), high * mix]);
        } else {
            for made in [hertz + pitch, (hertz - pitch).abs()] {
                after.push([made, high * mix / 2.0]);
            }
        }
    }
    let spikes = |mut all: Vec<[f32; 2]>| {
        all.retain(|[hertz, high]| *hertz >= LOW && *hertz <= HIGH && *high > 0.0);
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut line = vec![[0.0, 0.0]];
        let mut last = 0.0_f32;
        for [hertz, high] in all {
            let x = (hertz / LOW).ln() / (HIGH / LOW).ln();
            let start = (x - 0.008).max(last);
            line.extend([[start, 0.0], [x.max(start), high]]);
            last = (x + 0.008).min(1.0).max(x);
            line.push([last, 0.0]);
        }
        line.push([1.0, 0.0]);
        line
    };
    Drawing::Two(spikes(after), spikes(before))
}

/// As high as the whole tail is loud in dB, down to 60 dB below. Each octave has its share of
/// the energy, and the lowest is at the bottom.
fn layers(value: Values) -> Drawing {
    let at = |seconds: f32| FIRST_AT + (LAST_AT - FIRST_AT) * (seconds / ROOM_SECONDS).sqrt();
    let (length, climb) = (value(halo::LENGTH), value(halo::CLIMB) / 100.0);
    let direction = value(halo::DIRECTION);
    let both = direction == halo::BOTH;
    let amount = mixed(value(halo::MIX));
    // Which octave is at each place, from the lowest.
    let order = if both {
        [2, 0, 1]
    } else if direction == halo::DOWN {
        [2, 1, 0]
    } else {
        [0, 1, 2]
    };
    let mut lines = order.map(|octave| {
        let strength = if both && octave == 2 { 1 } else { octave };
        (vec![[at(0.0), 0.0]], LAYERS[strength])
    });
    for step in 0..=ROOM_STEPS {
        let part = step as f32 / ROOM_STEPS as f32;
        let now = part * length;
        let energies = halo::layers(length, climb, both, now).map(|level| level * level);
        let all = energies.iter().sum::<f32>().max(f32::MIN_POSITIVE);
        let height = amount * (1.0 + 10.0 * all.log10() / 60.0).clamp(0.0, 1.0);
        let mut below = 0.0;
        for ((line, _), octave) in lines.iter_mut().zip(order) {
            below += energies[octave] / all;
            line.push([at(now), height * below]);
        }
    }
    Drawing::Layers(lines.into())
}

/// One hit, dashed, and what the Smear effect makes of it.
fn one_hit(value: Values) -> Drawing {
    // It is the same for every Spread, only longer or shorter.
    static AFTER: LazyLock<Vec<f32>> = LazyLock::new(|| smear::after_a_hit(HIT_TIMES, HIT_STEPS));
    let at = |seconds: f32| {
        let part = (seconds / HIT_SECONDS).min(1.0);
        FIRST_AT + (LAST_AT - FIRST_AT) * part.sqrt()
    };
    let wet = mixed(value(smear::MIX));
    let step = value(smear::SPREAD) / 1_000.0 * HIT_TIMES / HIT_STEPS as f32;
    // How loud it is for as long as the hit was, and not in a step that Spread makes longer.
    let long = (HIT_LONG / step).sqrt().min(1.0);
    let height = |place: usize| {
        // Each with those beside it, so that the line is calm.
        let near = AFTER[place.saturating_sub(1)..(place + 2).min(HIT_STEPS)].iter();
        let count = near.len() as f32;
        let level = (near.map(|level| level * level).sum::<f32>() / count).sqrt();
        (1.0 + 20.0 * (level * long * wet).log10() / HIT_DB).clamp(0.0, 1.0)
    };
    let after = (0..HIT_STEPS).map(|place| (place as f32 * step, height(place)));
    let after = after.take_while(|(seconds, _)| *seconds <= HIT_SECONDS);
    let after = after.map(|(seconds, height)| [at(seconds), height]);
    let start = [[at(0.0), 0.0]];
    let before = [[at(0.0), 0.0], [at(0.0), 1.0], [at(HIT_LONG), 0.0]];
    Drawing::Two(start.into_iter().chain(after).collect(), before.into())
}

fn level_along(place: usize, value: Values, find: Find) -> f32 {
    let id = of_drum(place, LEVEL);
    let range = find(id).and_then(range);
    range.map_or(0.0, |(min, max)| (value(id) - min) / (max - min))
}

/// What a drum sounds like.
#[derive(Clone, Default)]
pub struct Shape {
    /// How loud it is from its start to [`DRUM_SECONDS`], compared with its loudest moment.
    pub levels: Vec<f32>,
    /// Where it would end at its usual length, from 0 to 1.
    usual_end: f32,
}

impl Shape {
    /// It comes from the real sound, at full level. Not for the audio thread.
    pub fn new(place: usize, value: Values) -> Self {
        let length = of_drum(place, LENGTH);
        let usual = |id| {
            if id == length {
                USUAL_LENGTH
            } else {
                value(id)
            }
        };
        let levels = drum_shape(place, value);
        let usual_end = if value(length) == USUAL_LENGTH {
            end(&levels)
        } else {
            end(&drum_shape(place, &usual))
        };
        Self {
            levels,
            usual_end: usual_end.max(1) as f32 / (DRUM_STEPS - 1) as f32,
        }
    }

    /// Where a drum of this length ends. All of it takes that much longer, and the picture
    /// is stretched as in [`drum_shape`]. It has to be the reverse of
    /// [`length_at`](Self::length_at), or a point would move by itself while it is held.
    fn end_at(&self, percent: f32) -> f32 {
        (self.usual_end * (percent / USUAL_LENGTH).max(0.0).sqrt()).min(1.0)
    }

    /// The length of a drum that ends there, in percent.
    fn length_at(&self, x: f32) -> f32 {
        USUAL_LENGTH * (x / self.usual_end).powi(2)
    }
}

/// How loud a drum is from its start to [`DRUM_SECONDS`], compared with its loudest moment.
/// It comes from the real sound, at full level. Not for the audio thread.
fn drum_shape(place: usize, value: Values) -> Vec<f32> {
    let mut drum = Drum::new(PLACES[place].kind, DRUM_RATE);
    drum.hit(Hit {
        velocity: 127,
        level_db: 0.0,
        semitones: value(of_drum(place, PITCH)),
        length: value(of_drum(place, LENGTH)) / 100.0,
        shape: drum::Shape {
            attack: value(of_drum(place, ATTACK)) / 100.0,
            tone: value(of_drum(place, TONE)) / 100.0,
            dirt: value(of_drum(place, DIRT)) / 100.0,
            own: value(of_drum(place, OWN)) / 100.0,
        },
    });
    let mut sound = vec![0.0; (DRUM_SECONDS * DRUM_RATE) as usize];
    drum.add_to(&mut sound);
    let hold = (HOLD_SECONDS * DRUM_RATE) as usize;
    let last = sound.len() - 1;
    let from = |i: usize| {
        let x = i as f32 / (DRUM_STEPS - 1) as f32;
        ((x * x * sound.len() as f32) as usize).min(last)
    };
    let peaks: Vec<f32> = (0..DRUM_STEPS)
        .map(|i| {
            let end = (from(i + 1).max(from(i) + hold)).min(sound.len());
            let part = sound[from(i)..end].iter();
            part.fold(0.0, |most: f32, sample| most.max(sample.abs()))
        })
        .collect();
    let most = peaks.iter().fold(0.0, |most: f32, peak| most.max(*peak));
    if most <= 0.0 {
        return vec![0.0; DRUM_STEPS];
    }
    let smooth = |i: usize| {
        let near = &peaks[i.saturating_sub(1)..(i + 2).min(DRUM_STEPS)];
        near.iter().sum::<f32>() / near.len() as f32 / most
    };
    (0..DRUM_STEPS).map(smooth).collect()
}

/// Which step of a shape is the loudest.
fn loudest(levels: &[f32]) -> usize {
    let mut best = 0;
    for (i, part) in levels.iter().enumerate() {
        if *part > levels[best] {
            best = i;
        }
    }
    best
}

/// The last step at which a drum can still be heard clearly.
fn end(levels: &[f32]) -> usize {
    levels.iter().rposition(|part| *part >= OVER).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fq_devices::{
        controls::{LENGTH as NOTE_LENGTH, SOFTNESS},
        create, drum_kit,
    };
    use fq_model::Track;

    use super::*;

    /// A device with some values of its own.
    struct Test {
        parameters: Vec<ParameterDescriptor>,
        values: BTreeMap<u32, f32>,
        picture: Picture,
    }

    impl Test {
        fn new(picture: Picture) -> Self {
            let kind = match picture {
                Picture::Wave(_)
                | Picture::Kept
                | Picture::NoteFilter
                | Picture::Sweep
                | Picture::Note => Track::SYNTH,
                Picture::Steps => arpeggiator::ID,
                Picture::Echo => echo::ID,
                Picture::Filter => filter::ID,
                Picture::Bands => tone::ID,
                Picture::Room => reverb::ID,
                Picture::Layers => halo::ID,
                Picture::Hit => smear::ID,
                Picture::Drum(_) => drum_kit::ID,
                Picture::Motion => motion::ID,
                Picture::Pulse => pulse::ID,
                Picture::Metal => metal::ID,
            };
            let device = create(kind).unwrap().descriptor();
            Self {
                parameters: device.parameters.to_vec(),
                values: BTreeMap::new(),
                picture,
            }
        }

        fn find(&self, id: ParameterId) -> Option<&ParameterDescriptor> {
            self.parameters.iter().find(|p| p.id == id)
        }

        fn value(&self, id: ParameterId) -> f32 {
            let usual = || self.find(id).unwrap().default_value();
            self.values.get(&id.0).copied().unwrap_or_else(usual)
        }

        fn hit(&self) -> Option<Shape> {
            match self.picture {
                Picture::Drum(place) => Some(Shape::new(place, &|id| self.value(id))),
                _ => None,
            }
        }

        fn draw(&self) -> (Drawing, Vec<Point>) {
            let hit = self.hit();
            self.picture
                .draw(&|id| self.value(id), &|id| self.find(id), hit.as_ref())
        }

        /// Drags a point there. Returns the controls that changed.
        fn drag(&mut self, point: usize, to: [f32; 2]) -> Vec<ParameterId> {
            let hit = self.hit();
            let made = self.picture.moved(
                point,
                to,
                &|id| self.value(id),
                &|id| self.find(id),
                hit.as_ref(),
            );
            for (id, value) in &made {
                let value = self.find(*id).unwrap().limit(*value).unwrap();
                self.values.insert(id.0, value);
            }
            made.into_iter().map(|(id, _)| id).collect()
        }
    }

    const ALL: [Picture; 19] = [
        Picture::Steps,
        Picture::Filter,
        Picture::Bands,
        Picture::Room,
        Picture::Wave(0),
        Picture::Wave(1),
        Picture::Wave(2),
        Picture::Wave(3),
        Picture::Kept,
        Picture::NoteFilter,
        Picture::Sweep,
        Picture::Note,
        Picture::Echo,
        Picture::Drum(0),
        Picture::Drum(1),
        Picture::Drum(2),
        Picture::Drum(3),
        Picture::Drum(4),
        Picture::Drum(5),
    ];

    #[test]
    fn a_point_goes_where_it_is_dragged() {
        // Each place can be reached, and only along the ways that the point can go.
        let cases = [
            (Picture::Kept, 0, [0.4, 0.8], [true, true]),
            (Picture::NoteFilter, 0, [0.15, 0.3], [true, true]),
            (Picture::NoteFilter, 0, [0.15, 0.9], [true, true]),
            (Picture::NoteFilter, 1, [0.25, 0.75], [true, true]),
            (Picture::NoteFilter, 2, [0.6, 0.6], [true, false]),
            (Picture::Sweep, 0, [0.3, 0.9], [true, true]),
            (Picture::Note, 0, [0.15, 0.2], [true, false]),
            (Picture::Note, 1, [0.25, 0.3], [true, true]),
            (Picture::Note, 2, [0.6, 0.6], [true, false]),
            (Picture::Echo, 0, [0.9, 0.7], [false, true]),
            (Picture::Echo, 1, [0.9, 0.2], [false, true]),
            (Picture::Filter, 0, [0.4, 0.8], [true, true]),
            (Picture::Bands, 0, [0.9, 0.7], [false, true]),
            (Picture::Bands, 1, [0.6, 0.3], [true, true]),
            (Picture::Bands, 2, [0.1, 0.6], [false, true]),
            (Picture::Room, 0, [0.9, 0.7], [false, true]),
            (Picture::Room, 1, [0.5, 0.7], [true, false]),
        ];
        for (picture, point, to, ways) in cases {
            let mut test = Test::new(picture);
            assert!(!test.drag(point, to).is_empty());
            let at = test.draw().1[point].at;
            for way in [0, 1].into_iter().filter(|way| ways[*way]) {
                let far = (at[way] - to[way]).abs();
                assert!(far < 0.02, "{picture:?} {point}: {at:?}, not {to:?}");
            }
        }
        for place in 0..PLACES.len() {
            let mut test = Test::new(Picture::Drum(place));
            test.drag(0, [0.0, 0.75]);
            let height = level_along(place, &|id| test.value(id), &|id| test.find(id));
            assert!((height - 0.5).abs() < 0.01);
        }
    }

    #[test]
    fn a_drums_length_depends_only_on_where_its_point_is() {
        for place in 0..PLACES.len() {
            let mut test = Test::new(Picture::Drum(place));
            let id = of_drum(place, LENGTH);
            let start = test.draw().1[1].at[0];
            for part in [0.8, 1.15, 1.03, 1.0] {
                let to = start * part;
                test.drag(1, [to, 0.5]);
                let (length, at) = (test.value(id), test.draw().1[1].at[0]);
                assert!((at - to).abs() < 0.001, "drum {place}: {at}, not {to}");
                assert!((length - 100.0 * part * part).abs() < 0.01, "{length}");
                // The same place again, as when the pointer moves only up and down.
                for y in [0.4, 0.5, 0.6] {
                    test.drag(1, [to, y]);
                    assert_eq!(test.value(id), length);
                }
            }
        }
    }

    #[test]
    fn a_drums_point_is_near_its_end_at_every_length() {
        for place in 0..PLACES.len() {
            let mut test = Test::new(Picture::Drum(place));
            for length in [50.0, 75.0, 100.0, 150.0, 200.0] {
                test.values.insert(of_drum(place, LENGTH).0, length);
                let real = end(&test.hit().unwrap().levels) as f32 / (DRUM_STEPS - 1) as f32;
                let at = test.draw().1[1].at[0];
                assert!(
                    (at - real).abs() < 0.08,
                    "drum {place}, {length}: {at}, {real}"
                );
            }
        }
    }

    /// Between its corners too, the line stays close to the filter that plays.
    #[test]
    fn the_filters_line_is_its_response() {
        let mut test = Test::new(Picture::Filter);
        let height = |db: f32| (db - FLOOR_DB) / (TOP_DB - FLOOR_DB);
        for kind in 0..3 {
            for cutoff in [30.0, 250.0, 1_234.0, 8_000.0, 18_000.0] {
                for resonance in [0.0, 9.0, 24.0] {
                    let kind = kind as f32;
                    test.values.insert(filter::TYPE.0, kind);
                    test.values.insert(filter::CUTOFF.0, cutoff);
                    test.values.insert(filter::RESONANCE.0, resonance);
                    let response = filter::response(kind, cutoff, resonance, CURVE_RATE);
                    let Drawing::Line(line) = test.draw().0 else {
                        panic!("a filter is a line");
                    };
                    for two in line.windows(2) {
                        for part in [0.0, 0.25, 0.5, 0.75] {
                            let [x, y] =
                                [0, 1].map(|way| two[0][way] + part * (two[1][way] - two[0][way]));
                            let real = response(hertz_at(x));
                            // Above the floor of the picture, and well inside its width.
                            if real > FLOOR_DB + 1.0 {
                                let far = (y - height(real)).abs() * (TOP_DB - FLOOR_DB);
                                assert!(far < 0.5, "{kind} {cutoff} {resonance} at {x}: {far}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_a_filter_sideways_leaves_its_resonance() {
        for resonance in [0.0, 5.6, 18.0] {
            let mut test = Test::new(Picture::Filter);
            test.values.insert(filter::RESONANCE.0, resonance);
            let [_, y] = test.draw().1[0].at;
            test.drag(0, [0.4, y]);
            assert_eq!(test.value(filter::RESONANCE), resonance);
        }
    }

    #[test]
    fn the_tones_points_say_which_dial_they_are() {
        let mut test = Test::new(Picture::Bands);
        test.values.insert(tone::LOW.0, 3.0);
        let words: Vec<_> = test.draw().1.into_iter().map(|p| p.words).collect();
        assert_eq!(
            words,
            ["Low 3.0 dB", "Mid 0.0 dB, at 1.0 kHz", "High 0.0 dB"]
        );
    }

    #[test]
    fn dragging_the_tone_sideways_leaves_its_height() {
        for resonance in [0.0, 5.6, 18.0] {
            let mut test = Test::new(Picture::Kept);
            test.values.insert(RESONANCE.0, resonance);
            let [_, y] = test.draw().1[0].at;
            test.drag(0, [0.4, y]);
            assert!((test.value(RESONANCE) - resonance).abs() < 0.0002);
        }
    }

    #[test]
    fn every_point_is_safe_anywhere() {
        let corners = [[0.0, 0.0], [1.0, 1.0], [0.0, 1.0], [1.0, 0.0]];
        for picture in ALL {
            let mut test = Test::new(picture);
            for round in 0..2 {
                for to in corners {
                    for point in 0..test.draw().1.len() {
                        if point >= test.draw().1.len() {
                            continue;
                        }
                        let changed = test.drag(point, to);
                        let own = picture.resets(point);
                        assert!(changed.iter().all(|id| own.contains(id)));
                        let (drawing, points) = test.draw();
                        let mut places: Vec<_> = points.iter().map(|point| point.at).collect();
                        match drawing {
                            Drawing::Line(line)
                            | Drawing::Bars(line)
                            | Drawing::Level(line, _)
                            | Drawing::Around(line, _) => places.extend(line),
                            Drawing::Two(line, other) => {
                                places.extend(line.into_iter().chain(other));
                            }
                            Drawing::Wave(wave) => {
                                places.extend(wave.iter().map(|part| [0.0, *part]));
                            }
                            Drawing::Notes(notes) => {
                                places.extend(notes.iter().map(|[x, y, _]| [*x, *y]));
                            }
                            Drawing::Layers(layers) => {
                                places.extend(layers.into_iter().flat_map(|(line, _)| line));
                            }
                            Drawing::Empty => panic!("{picture:?} shows nothing"),
                        }
                        let inside = |part: &f32| (0.0..=1.0001).contains(part);
                        assert!(
                            places.iter().flatten().all(inside),
                            "{picture:?} {point} {to:?} in round {round}"
                        );
                        assert!(points.iter().all(|point| !point.words.is_empty()));
                    }
                }
            }
        }
    }

    #[test]
    fn the_steps_are_those_that_the_arpeggiator_plays() {
        let mut test = Test::new(Picture::Steps);
        let notes = |test: &Test| match test.draw().0 {
            Drawing::Notes(notes) => notes,
            _ => panic!("it draws notes"),
        };
        let order = |test: &Test| {
            let notes = notes(test);
            let mut heights: Vec<_> = notes.iter().map(|[_, y, _]| *y).collect();
            heights.truncate(4);
            let mut all = heights.clone();
            all.sort_by(f32::total_cmp);
            all.dedup();
            let place = |y: &f32| all.iter().position(|other| other == y).unwrap();
            heights.iter().map(place).collect::<Vec<_>>()
        };
        assert_eq!(notes(&test).len(), 16);
        for (value, expected) in [[0, 1, 2, 0], [2, 1, 0, 2], [0, 1, 2, 1], [0, 2, 1, 0]]
            .into_iter()
            .enumerate()
        {
            test.values.insert(arpeggiator::ORDER.0, value as f32);
            assert_eq!(order(&test), expected, "{value}");
        }
        // Each speed fills the picture, and no note sticks out.
        for speed in 0..arpeggiator::STEPS.len() {
            test.values.insert(arpeggiator::SPEED.0, speed as f32);
            test.values.insert(arpeggiator::LENGTH.0, 100.0);
            test.values.insert(arpeggiator::OCTAVES.0, 4.0);
            let notes = notes(&test);
            assert!(notes.iter().all(|[x, y, w]| x + w <= 1.0001 && *y <= 1.0));
            assert!(notes.last().unwrap()[0] >= 0.7, "{speed}");
        }
    }

    #[test]
    fn a_halo_has_a_layer_for_each_octave_that_ends_with_length() {
        let mut test = Test::new(Picture::Layers);
        for direction in [halo::UP, halo::DOWN, halo::BOTH] {
            test.values.insert(halo::DIRECTION.0, direction);
            for (length, climb, mix) in [(1.0, 0.0, 100.0), (5.0, 50.0, 35.0), (12.0, 100.0, 0.0)] {
                test.values.insert(halo::LENGTH.0, length);
                test.values.insert(halo::CLIMB.0, climb);
                test.values.insert(halo::MIX.0, mix);
                let Drawing::Layers(layers) = test.draw().0 else {
                    panic!("it draws layers");
                };
                assert_eq!(layers.len(), 3);
                // Each is on top of the one below it, and none sticks out.
                for two in layers.windows(2) {
                    let both = two[0].0.iter().zip(&two[1].0);
                    assert!(both.into_iter().all(|(low, high)| low[1] <= high[1]));
                }
                let top = &layers[2].0;
                assert!(top.iter().flatten().all(|at| (0.0..=1.0).contains(at)));
                let end = FIRST_AT + (LAST_AT - FIRST_AT) * (length / ROOM_SECONDS).sqrt();
                let [x, y] = top[top.len() - 1];
                assert!((x - end).abs() < 1e-3 && y < 0.03, "{length}: {x} {y}");
                let most = top.iter().fold(0.0, |most: f32, at| most.max(at[1]));
                assert!((most - mixed(mix)).abs() < 0.01, "{mix}: {most}");
                // Without Climb there is only the sound's own pitch.
                let own = layers.iter().position(|(_, it)| *it == LAYERS[0]).unwrap();
                let below = own.checked_sub(1).map_or(0.0, |it| layers[it].0[30][1]);
                let others = top[30][1] - (layers[own].0[30][1] - below);
                assert_eq!(others > 0.01, climb > 0.0 && mix > 0.0, "{others}");
            }
        }
    }

    #[test]
    fn a_hit_is_drawn_out_as_far_as_spread() {
        let mut test = Test::new(Picture::Hit);
        let mut ends = Vec::new();
        for spread in [20.0, 100.0, 400.0, 1_500.0] {
            test.values.insert(smear::SPREAD.0, spread);
            let Drawing::Two(after, before) = test.draw().0 else {
                panic!("it draws two lines");
            };
            let all = after.iter().chain(&before).flatten();
            assert!(all.into_iter().all(|at| (0.0..=1.0).contains(at)));
            // Lower than the hit, and longer.
            assert!(after.iter().all(|[_, y]| *y < 0.97), "{spread}");
            let heard = after.iter().filter(|[_, y]| *y > 0.3);
            ends.push(heard.fold(0.0, |end: f32, [x, _]| end.max(*x)));
        }
        assert!(ends.windows(2).all(|two| two[0] < two[1]), "{ends:?}");
        test.values.insert(smear::MIX.0, 0.0);
        let Drawing::Two(after, _) = test.draw().0 else {
            panic!("it draws two lines");
        };
        assert!(after.iter().all(|[_, y]| *y == 0.0));
    }

    #[test]
    fn a_dial_that_decides_alone_is_named() {
        let mut test = Test::new(Picture::Note);
        assert_eq!(test.draw().1[0].words, "Attack 5 ms");
        // The least attack that this dial allows is more than the control can give.
        test.values.insert(NOTE_LENGTH.0, 100.0);
        test.values.insert(SOFTNESS.0, 100.0);
        for (point, id) in [(0, VOLUME_ATTACK), (1, VOLUME_SUSTAIN)] {
            let changed = test.drag(point, [0.1, 0.2]);
            let words = &test.draw().1[point].words;
            assert_eq!(!changed.contains(&id), words.contains("decides this now"));
        }
    }

    #[test]
    fn echoes_show_when_they_are_heard() {
        let mut test = Test::new(Picture::Echo);
        let choices = test.find(echo::TIME).unwrap();
        let ParameterKind::Choice { names, .. } = &choices.kind else {
            panic!("the time is a list");
        };
        assert_eq!(names.len(), ECHO_BEATS.len());
        for (choice, beats) in ECHO_BEATS.iter().enumerate() {
            test.values.insert(echo::TIME.0, choice as f32);
            let Drawing::Bars(bars) = test.draw().0 else {
                panic!("echoes are bars");
            };
            let beat = (LAST_AT - FIRST_AT) / LAST_BEAT;
            assert!((bars[1][0] - bars[0][0] - beats * beat).abs() < 0.001);
            assert_eq!(bars.len(), 1 + (LAST_BEAT / beats) as usize);
            assert!((bars[2][1] - bars[1][1] * 0.4).abs() < 0.001);
        }
    }

    #[test]
    fn echoes_show_the_time_of_each_side() {
        let mut test = Test::new(Picture::Echo);
        let choices = test.find(echo::RIGHT_TIME).unwrap();
        let ParameterKind::Choice { names, .. } = &choices.kind else {
            panic!("the time is a list");
        };
        assert_eq!(names.len(), 1 + ECHO_BEATS.len());
        let beats = |test: &Test| {
            let Drawing::Bars(bars) = test.draw().0 else {
                panic!("echoes are bars");
            };
            let beat = (LAST_AT - FIRST_AT) / LAST_BEAT;
            let bars = bars.iter().map(|[x, level]| {
                let level = (level * 1_000.0).round() / 1_000.0;
                ((x - FIRST_AT) / beat, level)
            });
            bars.map(|(at, level)| ((at * 4.0).round() / 4.0, level))
                .collect::<Vec<_>>()
        };
        // A quarter on the left, and a dotted one on the right.
        test.values.insert(echo::TIME.0, 3.0);
        test.values.insert(echo::RIGHT_TIME.0, 5.0);
        test.values.insert(echo::AMOUNT.0, 100.0);
        test.values.insert(echo::REPEATS.0, 50.0);
        let expected = [
            (0.0, 1.0),
            (1.0, 1.0),
            (1.5, 1.0),
            (2.0, 0.5),
            // The left has its third here, which is quieter than the second on the right.
            (3.0, 0.5),
            (4.0, 0.125),
        ];
        assert_eq!(beats(&test), expected);
        // In turn, they wait for one and then the other.
        test.values.insert(echo::SIDE_TO_SIDE.0, 1.0);
        let expected = [(0.0, 1.0), (1.0, 1.0), (2.5, 0.5), (3.5, 0.25)];
        assert_eq!(beats(&test), expected);
        let points = test.draw().1;
        let Drawing::Bars(bars) = test.draw().0 else {
            panic!("echoes are bars");
        };
        assert_eq!([points[0].at, points[1].at], [bars[1], bars[2]]);
        // The points stay on the left side, which Time sets.
        test.values.insert(echo::SIDE_TO_SIDE.0, 0.0);
        test.values.insert(echo::RIGHT_TIME.0, 1.0);
        let points = test.draw().1;
        let beat = (LAST_AT - FIRST_AT) / LAST_BEAT;
        for (point, at) in points.iter().zip([1.0, 2.0]) {
            assert!((point.at[0] - FIRST_AT - at * beat).abs() < 0.001);
        }
    }

    #[test]
    fn a_room_starts_after_its_wait_and_ends_after_its_length() {
        let mut test = Test::new(Picture::Room);
        let choices = test.find(reverb::WAIT_AS).unwrap();
        let ParameterKind::Choice { names, .. } = &choices.kind else {
            panic!("it is a list");
        };
        assert_eq!(names.len(), 1 + ROOM_WAITS.len());
        test.values.insert(reverb::WAIT.0, 200.0);
        for (choice, wait) in [0.2].into_iter().chain(ROOM_WAITS).enumerate() {
            test.values.insert(reverb::WAIT_AS.0, choice as f32);
            for length in [0.2, 12.0] {
                test.values.insert(reverb::LENGTH.0, length);
                let points = test.draw().1;
                let seconds = |point: &Point| {
                    ROOM_SECONDS * ((point.at[0] - FIRST_AT) / (LAST_AT - FIRST_AT)).powi(2)
                };
                assert!((seconds(&points[0]) - wait).abs() < 0.001);
                assert!((seconds(&points[1]) - wait - length).abs() < 0.001);
            }
        }
    }

    #[test]
    fn a_longer_drum_looks_longer() {
        for (place, drum) in PLACES.iter().enumerate() {
            let mut test = Test::new(Picture::Drum(place));
            let usual = end(&test.hit().unwrap().levels);
            test.values.insert(of_drum(place, LENGTH).0, 200.0);
            assert!(end(&test.hit().unwrap().levels) > usual, "{}", drum.name);
        }
    }

    #[test]
    fn a_drum_shows_what_its_other_controls_do() {
        for (place, drum) in PLACES.iter().enumerate() {
            let usual = Test::new(Picture::Drum(place)).hit().unwrap().levels;
            for control in [ATTACK, TONE, DIRT, OWN] {
                let mut test = Test::new(Picture::Drum(place));
                test.values.insert(of_drum(place, control).0, 100.0);
                let levels = test.hit().unwrap().levels;
                assert!(levels != usual, "control {control} of {}", drum.name);
            }
        }
    }

    #[test]
    fn the_ids_of_the_kit_are_what_the_pictures_expect() {
        let kit = create(drum_kit::ID).unwrap().descriptor();
        for (place, drum) in PLACES.iter().enumerate() {
            let find = |control| {
                let id = of_drum(place, control);
                kit.parameters.iter().find(|p| p.id == id).unwrap()
            };
            assert!(find(LEVEL).main && find(LEVEL).name == drum.name);
            assert_eq!(
                (&*find(PITCH).name, &*find(PITCH).group),
                ("Pitch", drum.name)
            );
            assert_eq!(
                (&*find(LENGTH).name, &*find(LENGTH).group),
                ("Length", drum.name)
            );
        }
    }

    #[test]
    fn motion_shows_copies_or_notches_that_move_with_its_sweep() {
        let mut test = Test::new(Picture::Motion);
        let at = |test: &mut Test, turn: f32| {
            test.values.insert(SWEEP_AT.0, turn);
            test.draw().0
        };
        for mode in [
            0.0,
            motion::ENSEMBLE,
            motion::VIBRATO,
            motion::FLANGER,
            motion::PHASER,
        ] {
            test.values.insert(motion::MODE.0, mode);
            let first = at(&mut test, 0.0);
            assert_ne!(at(&mut test, 0.25), first, "{mode}");
        }
        test.values.insert(motion::MODE.0, motion::ENSEMBLE);
        let Drawing::Bars(bars) = at(&mut test, 0.0) else {
            panic!("copies are bars")
        };
        assert_eq!(bars.len(), 4);
    }

    #[test]
    fn pulse_shows_one_turn_for_each_speaker() {
        let mut test = Test::new(Picture::Pulse);
        let Drawing::Two(left, right) = test.draw().0 else {
            panic!("two lines")
        };
        assert_eq!(left, right);
        test.values.insert(pulse::WHAT.0, pulse::SIDE_TO_SIDE);
        let Drawing::Two(left, right) = test.draw().0 else {
            panic!("two lines")
        };
        assert_ne!(left, right);
        assert!(
            left.iter()
                .chain(&right)
                .all(|[_, y]| (0.0..=1.0).contains(y))
        );
    }

    #[test]
    fn metal_shows_a_note_before_and_after() {
        let mut test = Test::new(Picture::Metal);
        for what in [metal::RING, metal::SHIFT] {
            for pitch in [0.1, 440.0, 5_000.0] {
                test.values.insert(metal::WHAT.0, what);
                test.values.insert(metal::PITCH.0, pitch);
                let Drawing::Two(after, before) = test.draw().0 else {
                    panic!("two lines")
                };
                assert!(after != before, "{what} {pitch}");
                for line in [after, before] {
                    assert!(line.windows(2).all(|two| two[0][0] <= two[1][0]));
                    assert!(line.iter().all(|[_, y]| (0.0..=1.0).contains(y)));
                }
            }
        }
    }
}
