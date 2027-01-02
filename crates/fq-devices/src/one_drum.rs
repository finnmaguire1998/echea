//! One drum on its own, for a pad of a drum rack.
//!
//! There is one instrument for each kind of drum, so that no control ever changes its
//! meaning. The six of the drum kit sound exactly as they do there. There is no Level,
//! because the pad's volume does that.
//!
//! Every sound is original, and released under CC0 1.0.

use std::sync::Arc;

use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, ParameterDescriptor, ParameterId,
    ParameterKind, ProcessConfig, ProcessContext, Tail, TimedEvent,
};

use crate::drum::{Drum, DrumKind, Hit};
use crate::drum_kit::{CONTROLS, Control, PLACES, Place, details, place, shape};

/// Every drum that a pad can have: those of the drum kit in its order, and then the cymbals
/// and percussion. With each is the note of the pad it goes to first.
pub const DRUMS: [Place; 12] = {
    let [kick, snare, clap, closed, open, tom] = PLACES;
    [
        kick,
        snare,
        clap,
        closed,
        open,
        tom,
        place(DrumKind::Rim, 37, "Rim"),
        place(DrumKind::Shaker, 44, "Shaker"),
        place(DrumKind::Cowbell, 47, "Cowbell"),
        place(DrumKind::Crash, 49, "Crash"),
        place(DrumKind::Ride, 51, "Ride"),
        place(DrumKind::HandDrum, 48, "Hand drum"),
    ]
};

/// Every kind of drum, with its ID, in the order of [`DRUMS`]. Permanent, because saved songs
/// use them.
pub const IDS: [(DrumKind, &str); DRUMS.len()] = [
    (DrumKind::Kick, "freequency.kick"),
    (DrumKind::Snare, "freequency.snare"),
    (DrumKind::Clap, "freequency.clap"),
    (DrumKind::ClosedHat, "freequency.closed-hat"),
    (DrumKind::OpenHat, "freequency.open-hat"),
    (DrumKind::Tom, "freequency.tom"),
    (DrumKind::Rim, "freequency.rim"),
    (DrumKind::Shaker, "freequency.shaker"),
    (DrumKind::Cowbell, "freequency.cowbell"),
    (DrumKind::Crash, "freequency.crash"),
    (DrumKind::Ride, "freequency.ride"),
    (DrumKind::HandDrum, "freequency.hand-drum"),
];

/// How many controls it shares with the drum kit. Their ids count from 1: Pitch, Length,
/// Attack, Tone, Dirt and the drum's own. They are those of the kit, without Level.
const COUNT: usize = CONTROLS.len() - 1;

/// How much harder hits change the tone, in %. Only a drum on a pad has it. It comes after
/// the others. Its default changes nothing, so that an older song sounds as it did; the app
/// sets a new drum to half.
pub const FORCE: ParameterId = ParameterId(COUNT as u32 + 1);

const FORCE_CONTROL: Control = Control {
    unit: "%",
    range: (0.0, 100.0),
    default: 0.0,
    curve: Curve::Linear,
};

/// One drum. Any note plays it.
pub struct OneDrum {
    kind: DrumKind,
    descriptor: Arc<DeviceDescriptor>,
    values: [f32; COUNT],
    force: f32,
    /// Made by `prepare`.
    drum: Option<Box<Drum>>,
}

impl OneDrum {
    /// Every control starts at its default.
    pub fn new(kind: DrumKind) -> Self {
        let mut values = [0.0; COUNT];
        for (value, control) in values.iter_mut().zip(&CONTROLS[1..]) {
            *value = control.default;
        }
        Self {
            kind,
            descriptor: Arc::new(descriptor(kind)),
            values,
            force: 0.0,
            drum: None,
        }
    }

    /// The drum with this ID, or `None` if there is none.
    pub fn with_id(id: &str) -> Option<Self> {
        let kind = IDS.iter().find(|(_, other)| *other == id);
        kind.map(|(kind, _)| Self::new(*kind))
    }

    /// Only the next hit uses it.
    fn set(&mut self, parameter: ParameterId, value: f32) {
        if parameter == FORCE && value.is_finite() {
            self.force = value.clamp(0.0, 100.0);
        }
        let id = parameter.0 as usize;
        let place = id.checked_sub(1).and_then(|i| self.values.get_mut(i));
        if let (Some(place), Some(control)) = (place, CONTROLS.get(id))
            && value.is_finite()
        {
            *place = value.max(control.range.0).min(control.range.1);
        }
    }

    fn handle(&mut self, event: DeviceEvent) {
        let Some(drum) = &mut self.drum else {
            if let DeviceEvent::SetParameter { id, value } = event {
                self.set(id, value);
            }
            return;
        };
        match event {
            DeviceEvent::NoteOn { velocity, .. } => {
                let [semitones, length, details @ ..] = self.values;
                drum.hit(Hit {
                    velocity,
                    level_db: 0.0,
                    semitones,
                    length: length / 100.0,
                    shape: shape(details),
                    force: self.force / 100.0,
                });
            }
            DeviceEvent::SetParameter { id, value } => self.set(id, value),
            // A drum plays to its end.
            DeviceEvent::NoteOff { .. }
            | DeviceEvent::Bend { .. }
            | DeviceEvent::Wheel { .. }
            | DeviceEvent::MoveNote { .. } => {}
            DeviceEvent::Cut => drum.cut(),
        }
    }

    fn add_to(&mut self, output: &mut [f32]) {
        if let Some(drum) = &mut self.drum {
            drum.add_to(output);
        }
    }
}

fn descriptor(kind: DrumKind) -> DeviceDescriptor {
    let id = IDS.iter().find(|(other, _)| *other == kind);
    let place = DRUMS.iter().find(|place| place.kind == kind);
    let name = place.map_or("Drum", |place: &Place| place.name);
    let controls = CONTROLS.iter().enumerate().skip(1);
    let shared = controls
        .zip(details(kind, name))
        .map(|((id, control), (name, help))| (ParameterId(id as u32), control, name, help));
    let help = "How much harder hits change the tone.".into();
    let force = (FORCE, &FORCE_CONTROL, "Force", help);
    let parameters = shared.chain([force]).map(|(id, control, name, help)| {
        let Control {
            unit,
            range: (min, max),
            default,
            curve,
        } = *control;
        ParameterDescriptor {
            id,
            name: name.into(),
            group: "".into(),
            main: true,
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
    });
    DeviceDescriptor {
        id: id.map_or("", |(_, id)| id).into(),
        name: name.into(),
        kind: DeviceKind::Instrument,
        parameters: parameters.collect(),
    }
}

impl Device for OneDrum {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.drum = Some(Box::new(Drum::new(self.kind, config.sample_rate as f32)));
    }

    /// Extreme settings can pass full level. Nothing is lost, because the pad's volume can
    /// bring it down again.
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
            self.handle(*event);
        }
        self.add_to(&mut left[done..frames]);
        for (left, right) in left.iter().zip(right) {
            *right = *left;
        }
    }

    fn reset(&mut self) {
        if let Some(drum) = &mut self.drum {
            drum.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let [_, length, .., own] = self.values;
        Tail::Samples(self.drum.as_ref().map_or(0, |drum| {
            drum.lasts(length / 100.0, own / 100.0)
                .max(drum.remaining())
        }))
    }
}
