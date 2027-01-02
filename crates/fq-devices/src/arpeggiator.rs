//! Plays the keys that are held one after another, in time with the song.
//!
//! It changes notes and makes no sound, so it goes before an instrument. See
//! [`note_stage`](fq_engine::note_stage).
//!
//! While the song plays, every step is on its grid. Otherwise the first step comes with the
//! first key, and the others follow from there.

use std::sync::Arc;

use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, EventBuffer, NoteKey,
    ParameterDescriptor, ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail,
    TimedEvent, Transport,
};
use fq_engine::note_stage::own_key;

use crate::effect::Controls;

/// Permanent, because songs store it.
pub const ID: &str = "freequency.arpeggiator";

pub const ORDER: ParameterId = ParameterId(1);
pub const SPEED: ParameterId = ParameterId(2);
pub const OCTAVES: ParameterId = ParameterId(3);
pub const LENGTH: ParameterId = ParameterId(4);
pub const KEEP_GOING: ParameterId = ParameterId(5);
pub const START: ParameterId = ParameterId(6);
pub const REPEATS: ParameterId = ParameterId(7);
pub const FADE: ParameterId = ParameterId(8);

/// How long a step of each speed lasts, in quarter notes.
pub const STEPS: [f64; 7] = [0.125, 1.0 / 6.0, 0.25, 1.0 / 3.0, 0.5, 0.75, 1.0];
/// The place of 1/16 in that list.
const USUAL_SPEED: usize = 2;
/// How many keys count. A player has at most 160, but nobody holds so many. Later ones are
/// ignored.
const KEYS: usize = 64;
/// Each key in every octave.
const MOST_NOTES: usize = KEYS * MOST_OCTAVES;
const MOST_OCTAVES: usize = 4;
const HIGHEST_PITCH: u8 = 127;
/// Places are worked out from fractions, so they can be wrong by far less than this many
/// samples. A step that is exactly between two samples is always on the later one.
const ROUNDING: f64 = 1e-4;

/// In which order the notes play. The numbers are those of the control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Up,
    Down,
    /// The highest and the lowest play once each time.
    UpAndDown,
    AsPlayed,
}

impl Order {
    /// What a value of [`ORDER`] means.
    pub fn of(value: f32) -> Self {
        match value as u8 {
            0 => Self::Up,
            1 => Self::Down,
            2 => Self::UpAndDown,
            _ => Self::AsPlayed,
        }
    }

    /// Which of `count` notes plays at this step. They go up, or are as they were played. The
    /// count must not be 0. Real-time safe.
    pub fn place(self, step: usize, count: usize) -> usize {
        let count = count.max(1);
        let last = count - 1;
        match self {
            Self::Up | Self::AsPlayed => step % count,
            Self::Down => last - step % count,
            Self::UpAndDown => {
                let at = step % (2 * last).max(1);
                if at > last { 2 * last - at } else { at }
            }
        }
    }
}

/// A key that counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Key {
    key: Option<NoteKey>,
    pitch: u8,
    velocity: u8,
}

/// The keys of the chord, in the order that they were played. A key that came up stays here
/// without its [`NoteKey`] while the chord keeps going.
struct Chord {
    keys: [Key; KEYS],
    count: usize,
}

impl Chord {
    fn keys(&self) -> &[Key] {
        self.keys.get(..self.count).unwrap_or(&[])
    }

    /// Whether any key is still down.
    fn is_held(&self) -> bool {
        self.keys().iter().any(|key| key.key.is_some())
    }

    fn clear(&mut self) {
        self.count = 0;
    }

    fn add(&mut self, key: Key) {
        if let Some(free) = self.keys.get_mut(self.count) {
            *free = key;
            self.count += 1;
        }
    }

    /// Takes out the keys for which this is false. The others stay in order.
    fn retain(&mut self, keep: impl Fn(&Key) -> bool) {
        let mut kept = 0;
        for place in 0..self.count {
            let Some(key) = self.keys.get(place).copied() else {
                break;
            };
            if keep(&key)
                && let Some(to) = self.keys.get_mut(kept)
            {
                *to = key;
                kept += 1;
            }
        }
        self.count = kept;
    }

    /// The pitch and velocity that play at this step, if any do, and how many steps one round
    /// of the chord takes.
    fn at(&self, step: usize, settings: &Settings) -> Option<(u8, u8, usize)> {
        // The pattern and someone who plays along can hold the same pitch. It plays once.
        let mut notes = [(0_u8, 0_u8); KEYS];
        let mut count = 0;
        for key in self.keys() {
            let others = notes.get(..count).unwrap_or(&[]);
            if !others.iter().any(|(pitch, _)| *pitch == key.pitch)
                && let Some(free) = notes.get_mut(count)
            {
                *free = (key.pitch, key.velocity);
                count += 1;
            }
        }
        let notes = notes.get_mut(..count)?;
        if settings.order != Order::AsPlayed {
            // This never uses the heap.
            notes.sort_unstable();
        }
        let mut all = [(0_u8, 0_u8); MOST_NOTES];
        let mut count = 0;
        for octave in 0..settings.octaves.min(MOST_OCTAVES) {
            for (pitch, velocity) in notes.iter() {
                let pitch = usize::from(*pitch) + 12 * octave;
                if let Ok(pitch) = u8::try_from(pitch)
                    && pitch <= HIGHEST_PITCH
                    && let Some(free) = all.get_mut(count)
                {
                    *free = (pitch, *velocity);
                    count += 1;
                }
            }
        }
        if count == 0 {
            return None;
        }
        let cycle = match settings.order {
            Order::UpAndDown => count.saturating_sub(1).saturating_mul(2).max(1),
            _ => count,
        };
        let which = step / settings.repeats.max(1);
        let which = which.wrapping_add(settings.start);
        let (pitch, velocity) = all.get(settings.order.place(which, count)).copied()?;
        Some((
            pitch,
            velocity,
            cycle.saturating_mul(settings.repeats.max(1)),
        ))
    }
}

/// The note that plays now.
#[derive(Clone, Copy)]
struct Sounding {
    key: NoteKey,
    /// How many samples are left of it.
    left: usize,
}

/// Counts the steps while the song does not play.
#[derive(Clone, Copy)]
struct FreeRun {
    /// Since step 0.
    samples: u64,
    /// The next step.
    next: u64,
    /// How many samples a step lasts.
    step: f64,
}

impl FreeRun {
    /// Its first step is now.
    fn new(step: f64) -> Self {
        Self {
            samples: 0,
            next: 0,
            step,
        }
    }

    fn sample_of(&self, step: u64) -> u64 {
        // Never negative, and a whole number.
        (step as f64 * self.step).round() as u64
    }

    fn wait(&self) -> usize {
        let wait = self.sample_of(self.next).saturating_sub(self.samples);
        usize::try_from(wait).unwrap_or(usize::MAX)
    }

    /// Carries on from the last step at another speed.
    fn change(&mut self, step: f64) {
        if self.step == step {
            return;
        }
        if let Some(last) = self.next.checked_sub(1) {
            self.samples = self.samples.saturating_sub(self.sample_of(last));
            self.next = 1;
        }
        self.step = step;
    }
}

/// An arpeggiator: it plays the notes of a chord one after another.
pub struct Arpeggiator {
    controls: Controls<8>,
    sample_rate: f64,
    chord: Chord,
    /// How many steps the chord has played.
    step: usize,
    sounding: Option<Sounding>,
    free: Option<FreeRun>,
    /// For the next note.
    next_key: u32,
    /// How many steps there have been since a key last went down, for the fade.
    faded: usize,
    /// The next note with this key joins or leaves the chord.
    joining: Option<NoteKey>,
}

/// What a call plays with.
struct Settings {
    order: Order,
    octaves: usize,
    /// Of a step, in quarter notes.
    quarters: f64,
    /// Of a step.
    samples: f64,
    /// How much of its step a note lasts, up to 1.
    length: f64,
    /// Which note of the order comes first, from 0.
    start: usize,
    /// How often each note plays before the next one.
    repeats: usize,
    /// How much of the first round's strength each round loses, up to 1.
    fade: f32,
}

impl Arpeggiator {
    /// Every control at its default.
    pub fn new() -> Self {
        Self {
            controls: Controls::new(descriptor(), &[]),
            sample_rate: 48_000.0,
            chord: Chord {
                keys: [Key::default(); KEYS],
                count: 0,
            },
            step: 0,
            sounding: None,
            free: None,
            next_key: 0,
            faded: 0,
            joining: None,
        }
    }

    fn settings(&self, bpm: f64) -> Settings {
        let [order, speed, octaves, length, _, start, repeats, fade] = self.controls.values;
        // `limit` keeps the choice in the list.
        let quarters = STEPS.get(speed as usize).copied().unwrap_or(0.25);
        Settings {
            order: Order::of(order),
            octaves: octaves as usize + 1,
            quarters,
            samples: (quarters * 60.0 / bpm * self.sample_rate).max(1.0),
            length: f64::from(length) / 100.0,
            start: start as usize,
            repeats: repeats as usize + 1,
            fade: fade / 100.0,
        }
    }

    fn take(&mut self, event: DeviceEvent, frame: usize, sent: &mut EventBuffer) {
        match event {
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                let joins = self.joining.take() == Some(key) && self.keeps_going();
                self.faded = 0;
                if joins && self.chord.keys().iter().any(|other| other.pitch == pitch) {
                    self.chord.retain(|other| other.pitch != pitch);
                    self.end_without_keys(frame, sent);
                    return;
                }
                if !joins && !self.chord.is_held() {
                    // A new chord begins. One that kept going is over.
                    self.chord.clear();
                    self.step = 0;
                }
                // It may have been let go of while the chord keeps going.
                (self.chord).retain(|other| other.key.is_some() || other.pitch != pitch);
                self.chord.add(Key {
                    key: Some(key),
                    pitch,
                    velocity,
                });
            }
            DeviceEvent::NoteOff { key } => {
                if self.keeps_going() {
                    let mut keys = self.chord.keys.iter_mut().take(self.chord.count);
                    if let Some(up) = keys.find(|other| other.key == Some(key)) {
                        up.key = None;
                    }
                } else {
                    self.chord.retain(|other| other.key != Some(key));
                    self.end_without_keys(frame, sent);
                }
            }
            DeviceEvent::Join { key } => self.joining = Some(key),
            DeviceEvent::LetGoKept => {
                self.chord.retain(|key| key.key.is_some());
                self.end_without_keys(frame, sent);
            }
            DeviceEvent::Cut => {
                self.joining = None;
                self.chord.clear();
                self.end_without_keys(frame, sent);
            }
            DeviceEvent::SetParameter { id, value } => {
                self.controls.set(id, value);
                if !self.keeps_going() {
                    self.chord.retain(|key| key.key.is_some());
                    self.end_without_keys(frame, sent);
                }
            }
            // These go straight to the instrument.
            DeviceEvent::Bend { .. }
            | DeviceEvent::Wheel { .. }
            | DeviceEvent::Pressure { .. }
            | DeviceEvent::MoveNote { .. } => {}
        }
    }

    fn keeps_going(&self) -> bool {
        let [_, _, _, _, keep_going, ..] = self.controls.values;
        keep_going >= 0.5
    }

    /// Ends the note at once if there is no chord any more.
    fn end_without_keys(&mut self, frame: usize, sent: &mut EventBuffer) {
        if self.chord.count == 0 {
            self.free = None;
            self.end(frame, sent);
        }
    }

    /// Ends the note that plays. Without room, it plays on, and ends in the next call.
    fn end(&mut self, frame: usize, sent: &mut EventBuffer) {
        if let Some(Sounding { key, .. }) = self.sounding {
            let event = DeviceEvent::NoteOff { key };
            let sent = sent.push(TimedEvent { frame, event });
            self.sounding = sent.is_err().then_some(Sounding { key, left: 0 });
        }
    }

    /// Plays the next note of the chord.
    fn play(&mut self, settings: &Settings, frame: usize, sent: &mut EventBuffer) {
        self.end(frame, sent);
        let note = self.chord.at(self.step, settings);
        self.step = self.step.wrapping_add(1);
        let since = self.faded;
        self.faded = since.saturating_add(1);
        let Some((pitch, velocity, round)) = note.filter(|_| self.sounding.is_none()) else {
            return;
        };
        let velocity = if settings.fade > 0.0 {
            let left = 1.0 - (since / round.max(1)) as f32 * settings.fade;
            // Never negative, and no more than it was.
            let faded = (f32::from(velocity) * left.max(0.0)).round() as u8;
            if faded == 0 {
                return;
            }
            faded
        } else {
            velocity
        };
        let key = own_key(self.next_key);
        self.next_key = self.next_key.wrapping_add(1);
        let event = DeviceEvent::NoteOn {
            key,
            pitch,
            velocity,
        };
        if sent.push(TimedEvent { frame, event }).is_ok() {
            let left = (settings.length * settings.samples).round() as usize;
            let left = left.max(1);
            self.sounding = Some(Sounding { key, left });
        }
    }
}

/// How many samples after the start of the call the first step on the song's grid is that is
/// not before `from`.
fn next_on_grid(settings: &Settings, transport: &Transport, from: usize) -> usize {
    let per_quarter = settings.samples / settings.quarters;
    let now = transport.position * per_quarter;
    let sample_of = |line: f64| {
        let quarters = line * settings.quarters;
        (quarters * per_quarter - now + 0.5 + ROUNDING).floor()
    };
    let from = from as f64;
    let mut line = ((now + from) / settings.samples).floor() - 1.0;
    // Two lines may be too early, and rounding can add another.
    for _ in 0..4 {
        if sample_of(line) >= from && line >= 0.0 {
            break;
        }
        line += 1.0;
    }
    // Saturates, and is never negative.
    sample_of(line).max(from) as usize
}

impl Default for Arpeggiator {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Arpeggiator {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sample_rate = config.sample_rate;
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (sent, transport) = (context.sent, context.transport);
        let frames = context.output.left.len().min(context.output.right.len());
        let mut events = context.events.iter().peekable();
        let mut done = 0;
        // Where the last step was, so that none plays twice.
        let mut from = 0;
        loop {
            // First what happens on this sample, then the end of a note, and then a step.
            while let Some(event) = events.next_if(|event| event.frame <= done) {
                self.take(event.event, done, sent);
            }
            if self.sounding.is_some_and(|note| note.left == 0) {
                self.end(done, sent);
            }
            if done >= frames {
                break;
            }
            let settings = self.settings(transport.bpm);
            let mut wait = usize::MAX;
            if self.chord.count > 0 {
                if transport.playing {
                    self.free = None;
                    let mut next = next_on_grid(&settings, &transport, from.max(done));
                    if next == done {
                        self.play(&settings, done, sent);
                        from = done + 1;
                        next = next_on_grid(&settings, &transport, from);
                    }
                    wait = next.saturating_sub(done);
                } else {
                    let mut free = self.free.unwrap_or(FreeRun::new(settings.samples));
                    free.change(settings.samples);
                    if free.wait() == 0 {
                        self.play(&settings, done, sent);
                        free.next = free.next.saturating_add(1);
                    }
                    wait = free.wait();
                    self.free = Some(free);
                }
            }
            let event = events.peek().map_or(usize::MAX, |event| event.frame);
            let note = match self.sounding {
                // There was no room for its end.
                Some(Sounding { left: 0, .. }) | None => usize::MAX,
                Some(Sounding { left, .. }) => left,
            };
            // None of these is 0, so this always moves on.
            let step = (frames - done)
                .min(event.saturating_sub(done))
                .min(wait)
                .min(note)
                .max(1);
            done += step;
            if let Some(note) = &mut self.sounding {
                note.left = note.left.saturating_sub(step);
            }
            if let Some(free) = &mut self.free {
                free.samples = free.samples.saturating_add(step as u64);
            }
        }
        // None is later than the call, but all of them must arrive.
        for event in events {
            self.take(event.event, frames, sent);
        }
    }

    fn reset(&mut self) {
        self.chord.clear();
        (self.step, self.sounding, self.free) = (0, None, None);
        (self.faded, self.joining) = (0, None);
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }
}

fn descriptor() -> DeviceDescriptor {
    let parameter = |id, name: &'static str, help: &'static str, kind| ParameterDescriptor {
        id,
        name: name.into(),
        group: "".into(),
        main: false,
        help: Some(help.into()),
        kind,
    };
    let choice = |names: &[&'static str], default| ParameterKind::Choice {
        names: names.iter().map(|name| (*name).into()).collect(),
        default,
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Arpeggiator".into(),
        kind: DeviceKind::Notes,
        parameters: vec![
            parameter(
                ORDER,
                "Order",
                "Which note comes next: the next one up, the next one down, up and then down \
                 again, or in the order you pressed the keys.",
                choice(&["Up", "Down", "Up and down", "As played"], 0),
            ),
            parameter(
                SPEED,
                "Speed",
                "How long each step lasts. The steps keep time with the song.",
                choice(
                    &[
                        "1/32",
                        "1/16 triplet",
                        "1/16",
                        "1/8 triplet",
                        "1/8",
                        "1/8 dotted",
                        "1/4",
                    ],
                    USUAL_SPEED,
                ),
            ),
            parameter(
                OCTAVES,
                "Range",
                "How many octaves the pattern climbs through before it starts again.",
                choice(&["1 octave", "2 octaves", "3 octaves", "4 octaves"], 0),
            ),
            parameter(
                LENGTH,
                "Note length",
                "How much of its step each note lasts. Low is short and separate, and 100% \
                 joins the notes up.",
                ParameterKind::Number {
                    unit: "%".into(),
                    min: 5.0,
                    max: 100.0,
                    default: 60.0,
                    curve: Curve::Linear,
                    smoothing_ms: 0.0,
                },
            ),
            parameter(
                KEEP_GOING,
                "Keep going",
                "Carries on after you let go of the keys, until you press others, stop the \
                 song or turn this off.",
                ParameterKind::Switch { default: false },
            ),
            parameter(
                START,
                "Start at step",
                "Which note of the order plays first.",
                choice(&["1", "2", "3", "4", "5", "6", "7", "8"], 0),
            ),
            parameter(
                REPEATS,
                "Each note plays",
                "How often each note repeats before the next one.",
                choice(
                    &[
                        "Once", "2 times", "3 times", "4 times", "5 times", "6 times", "7 times",
                        "8 times",
                    ],
                    0,
                ),
            ),
            parameter(
                FADE,
                "Fade",
                "Makes each round softer than the one before, until it is silent. A new key \
                 starts it again.",
                ParameterKind::Number {
                    unit: "%".into(),
                    min: 0.0,
                    max: 100.0,
                    default: 0.0,
                    curve: Curve::Linear,
                    smoothing_ms: 0.0,
                },
            ),
        ],
    }
}
