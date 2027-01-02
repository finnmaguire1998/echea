//! A simple drum kit: six drums, each on its own note.
//!
//! This is a thin layer that sends each note to its [`Drum`] and adds the six
//! together. The drum rack will replace it, with one `Drum` on each pad, so do not add
//! anything more to it, such as effects or pan.
//!
//! Every sound is original, and released under CC0 1.0.

use std::array;
use std::sync::Arc;

use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, ParameterDescriptor, ParameterId,
    ParameterKind, ProcessConfig, ProcessContext, Tail, TimedEvent,
};

use crate::drum::{Drum, DrumKind, Hit, LENGTH, LEVEL, PITCH, Shape};

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.drum-kit";

pub struct Place {
    pub kind: DrumKind,
    pub pitch: u8,
    pub name: &'static str,
}

pub(crate) const fn place(kind: DrumKind, pitch: u8, name: &'static str) -> Place {
    Place { kind, pitch, name }
}

/// Which note plays which drum. Permanent.
///
/// The order is permanent too. The controls of the first drum have ids from 10, those
/// of the second from 20, and so on.
pub const PLACES: [Place; 6] = [
    place(DrumKind::Kick, 36, "Kick"),
    place(DrumKind::Snare, 38, "Snare"),
    place(DrumKind::Clap, 39, "Clap"),
    place(DrumKind::ClosedHat, 42, "Closed hat"),
    place(DrumKind::OpenHat, 46, "Open hat"),
    place(DrumKind::Tom, 45, "Tom"),
];

/// The drum that a control belongs to.
pub fn place_of(ParameterId(control): ParameterId) -> Option<&'static Place> {
    let drum = (control / 10).checked_sub(1)?;
    let place = PLACES.get(drum as usize)?;
    (((control % 10) as usize) < CONTROLS.len()).then_some(place)
}

/// This note also cuts off the open hat.
const CLOSED_HAT_PITCH: u8 = PLACES[3].pitch;

/// One control, which every drum has. Its place in [`CONTROLS`] is the last digit of
/// its id.
pub(crate) struct Control {
    pub unit: &'static str,
    pub range: (f32, f32),
    pub default: f32,
    pub curve: Curve,
}

/// From -100 to 100 %, where 0 is the drum's own sound.
const BOTH_WAYS: Control = Control {
    unit: "%",
    range: (-100.0, 100.0),
    default: 0.0,
    curve: Curve::Linear,
};

/// Level, Pitch, Length, Attack, Tone, Dirt, and the drum's own control.
pub(crate) const CONTROLS: [Control; 7] = [
    Control {
        unit: "dB",
        range: LEVEL,
        default: 0.0,
        curve: Curve::Linear,
    },
    Control {
        unit: "semitones",
        range: PITCH,
        default: 0.0,
        curve: Curve::Linear,
    },
    Control {
        unit: "%",
        range: (100.0 * LENGTH.0, 100.0 * LENGTH.1),
        default: 100.0,
        curve: Curve::Exponential,
    },
    BOTH_WAYS,
    BOTH_WAYS,
    Control {
        range: (0.0, 100.0),
        ..BOTH_WAYS
    },
    BOTH_WAYS,
];

/// From the last four controls, in %.
pub(crate) fn shape(controls: [f32; 4]) -> Shape {
    let [attack, tone, dirt, own] = controls.map(|percent| percent / 100.0);
    Shape {
        attack,
        tone,
        dirt,
        own,
    }
}

/// The name and the help of every control except Level, in the order of [`CONTROLS`]. `name`
/// is the drum's.
pub(crate) fn details(kind: DrumKind, name: &str) -> [(&'static str, String); 6] {
    let drum = name.to_lowercase();
    let pitch = format!("Makes the {drum} higher or lower. 12 semitones is an octave.");
    let length = format!("How long the {drum} rings, compared with its usual length.");
    [
        ("Pitch", pitch),
        ("Length", length),
        ("Attack", "A soft start, to a hard hit.".into()),
        ("Tone", "Darker, to brighter.".into()),
        ("Dirt", "Clean, to warm and distorted.".into()),
        (kind.own_name(), kind.own_help().into()),
    ]
}

/// Those of one drum, in the order of [`CONTROLS`].
type Values = [f32; CONTROLS.len()];

/// Six drums, each on its own note.
pub struct DrumKit {
    descriptor: Arc<DeviceDescriptor>,
    /// In the order of [`PLACES`], as the drums are.
    values: [Values; PLACES.len()],
    /// Made by `prepare`.
    drums: Option<Box<[Drum; PLACES.len()]>>,
}

impl Default for DrumKit {
    fn default() -> Self {
        Self::new()
    }
}

impl DrumKit {
    /// Every control starts at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them as `PlayerControls::set_parameter`
    /// does, and ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        let mut kit = Self {
            descriptor: Arc::new(descriptor()),
            values: [CONTROLS.map(|control| control.default); PLACES.len()],
            drums: None,
        };
        for (id, value) in values {
            kit.set(*id, *value);
        }
        kit
    }

    /// Only the next hit uses it.
    fn set(&mut self, ParameterId(id): ParameterId, value: f32) {
        let Some(drum) = (id / 10).checked_sub(1) else {
            return;
        };
        let (drum, control) = (drum as usize, (id % 10) as usize);
        let place = self.values.get_mut(drum).and_then(|v| v.get_mut(control));
        if let (Some(place), Some(control)) = (place, CONTROLS.get(control))
            && value.is_finite()
        {
            *place = value.max(control.range.0).min(control.range.1);
        }
    }

    fn hit(&mut self, pitch: u8, velocity: u8) {
        let Some(drums) = &mut self.drums else { return };
        for ((drum, place), values) in drums.iter_mut().zip(&PLACES).zip(&self.values) {
            if place.pitch == pitch {
                let [level_db, semitones, length, details @ ..] = *values;
                drum.hit(Hit {
                    velocity,
                    level_db,
                    semitones,
                    length: length / 100.0,
                    shape: shape(details),
                });
            } else if place.kind == DrumKind::OpenHat && pitch == CLOSED_HAT_PITCH {
                drum.cut();
            }
        }
    }

    fn cut(&mut self) {
        for drum in self.drums.iter_mut().flat_map(|drums| drums.iter_mut()) {
            drum.cut();
        }
    }

    fn add_to(&mut self, output: &mut [f32]) {
        for drum in self.drums.iter_mut().flat_map(|drums| drums.iter_mut()) {
            drum.add_to(output);
        }
    }
}

fn descriptor() -> DeviceDescriptor {
    let describe = |drum: usize, control: usize, group, name, help: String| {
        let Control {
            unit,
            range: (min, max),
            default,
            curve,
        } = CONTROLS[control];
        ParameterDescriptor {
            id: ParameterId((10 * (drum + 1) + control) as u32),
            name,
            group,
            main: control == 0,
            help: Some(help.into()),
            kind: ParameterKind::Number {
                unit: unit.into(),
                min,
                max,
                default,
                curve,
                // A ringing drum does not change, so there is nothing to smooth.
                smoothing_ms: 0.0,
            },
        }
    };
    let mut parameters = Vec::new();
    for (i, place) in PLACES.iter().enumerate() {
        let help = format!(
            "How loud the {} is. The lowest setting is silent.",
            place.name.to_lowercase()
        );
        parameters.push(describe(i, 0, "Levels".into(), place.name.into(), help));
    }
    for (i, place) in PLACES.iter().enumerate() {
        for (control, (name, help)) in (1..).zip(details(place.kind, place.name)) {
            parameters.push(describe(i, control, place.name.into(), name.into(), help));
        }
    }
    DeviceDescriptor {
        id: ID.into(),
        name: "Drum kit".into(),
        kind: DeviceKind::Instrument,
        parameters,
    }
}

impl Device for DrumKit {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let rate = config.sample_rate as f32;
        self.drums = Some(Box::new(array::from_fn(|i| {
            Drum::new(PLACES[i].kind, rate)
        })));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (left, right) = (context.output.left, context.output.right);
        left.fill(0.0);
        right.fill(0.0);
        let frames = left.len().min(right.len());
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            let frame = (*frame).clamp(done, frames);
            self.add_to(&mut left[done..frame]);
            done = frame;
            match *event {
                DeviceEvent::NoteOn {
                    pitch, velocity, ..
                } => self.hit(pitch, velocity),
                DeviceEvent::SetParameter { id, value } => self.set(id, value),
                // A drum plays to its end.
                DeviceEvent::NoteOff { .. }
                | DeviceEvent::Bend { .. }
                | DeviceEvent::Wheel { .. }
                | DeviceEvent::Pressure { .. }
                | DeviceEvent::MoveNote { .. }
                | DeviceEvent::Join { .. }
                | DeviceEvent::LetGoKept => {}
                DeviceEvent::Cut => self.cut(),
            }
        }
        self.add_to(&mut left[done..frames]);
        for (left, right) in left.iter_mut().zip(right) {
            // Only extreme settings reach this.
            *left = left.clamp(-1.0, 1.0);
            *right = *left;
        }
    }

    fn reset(&mut self) {
        for drum in self.drums.iter_mut().flat_map(|drums| drums.iter_mut()) {
            drum.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let drums = self.drums.iter().flat_map(|drums| drums.iter());
        let tails = drums
            .zip(&self.values)
            .map(|(drum, [_, _, length, .., own])| {
                let next = drum.lasts(length / 100.0, own / 100.0);
                next.max(drum.remaining())
            });
        Tail::Samples(tails.max().unwrap_or(0))
    }
}
