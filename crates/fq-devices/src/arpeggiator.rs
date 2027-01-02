//! Plays the keys that are held one after another, in time with the song.
//!
//! It changes notes and makes no sound, so it goes before an instrument. See
//! [`note_stage`](fq_engine::note_stage).
//!
//! While the song plays, every step is on its grid, and swings as written notes do. Otherwise
//! the first step comes with the first key, and the others follow from there.

use std::sync::Arc;

use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, EventBuffer, NoteKey,
    ParameterDescriptor, ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail,
    TimedEvent, Transport,
};
use fq_engine::note_stage::own_key;

use crate::effect::Controls;
use crate::swing::Swing;

/// Permanent, because songs store it.
pub const ID: &str = "freequency.arpeggiator";

pub const ORDER: ParameterId = ParameterId(1);
pub const SPEED: ParameterId = ParameterId(2);
pub const OCTAVES: ParameterId = ParameterId(3);
pub const LENGTH: ParameterId = ParameterId(4);
pub const KEEP_GOING: ParameterId = ParameterId(5);
/// Plays the pattern below in place of [`ORDER`]. It is a switch of its own, so that an older
/// version of the app, which does not know it, plays the order that is set.
pub const OWN: ParameterId = ParameterId(9);
/// How many steps the pattern has, as a choice from 1 to [`PATTERN_STEPS`].
pub const PATTERN_LENGTH: ParameterId = ParameterId(10);

/// The most steps that a pattern can have.
pub const PATTERN_STEPS: usize = 16;
/// The highest note of the chord that a step can name.
pub const HIGHEST_NOTE: u8 = 8;
/// How many steps a new pattern has.
const USUAL_STEPS: usize = 8;

/// Which note of the chord a step plays, from 1 for the lowest. 0 is a rest.
pub const fn note_id(step: usize) -> ParameterId {
    ParameterId(100 + step as u32)
}

/// How loud a step is, compared with how its key was played.
pub const fn loudness_id(step: usize) -> ParameterId {
    ParameterId(200 + step as u32)
}

/// Whether the note of a step lasts through the next one.
pub const fn join_id(step: usize) -> ParameterId {
    ParameterId(300 + step as u32)
}

/// The controls before those of the steps, and all of them.
const BEFORE_STEPS: usize = 7;
const CONTROLS: usize = BEFORE_STEPS + 3 * PATTERN_STEPS;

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

    /// The pitch and velocity of each note, as they were played, and how many there are.
    fn notes(&self) -> ([(u8, u8); KEYS], usize) {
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
        (notes, count)
    }

    /// The note with this number, counted from 1 for the lowest. A number past the last one
    /// goes on an octave higher. `up` is how many octaves higher still.
    fn numbered(&self, number: usize, up: usize) -> Option<(u8, u8)> {
        let (mut notes, count) = self.notes();
        let notes = notes.get_mut(..count).filter(|notes| !notes.is_empty())?;
        notes.sort_unstable();
        let place = number.checked_sub(1)?;
        let (pitch, velocity) = *notes.get(place % notes.len())?;
        let pitch = usize::from(pitch) + 12 * (place / notes.len() + up);
        let pitch = u8::try_from(pitch)
            .ok()
            .filter(|pitch| *pitch <= HIGHEST_PITCH)?;
        Some((pitch, velocity))
    }

    /// The pitch and velocity that play at this step, if any do.
    fn at(&self, step: usize, order: Order, octaves: usize) -> Option<(u8, u8)> {
        let (mut notes, count) = self.notes();
        let notes = notes.get_mut(..count)?;
        if order != Order::AsPlayed {
            // This never uses the heap.
            notes.sort_unstable();
        }
        let mut all = [(0_u8, 0_u8); MOST_NOTES];
        let mut count = 0;
        for octave in 0..octaves.min(MOST_OCTAVES) {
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
        all.get(order.place(step, count)).copied()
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

/// Keeps a step from playing twice when the swing moves it. Places are in quarter notes.
#[derive(Clone, Copy)]
struct Played {
    /// Where the last step would be without swing. Before every step if there is none.
    step: f64,
    /// Where the song was at the end of the last call.
    until: f64,
}

impl Played {
    const NOTHING: Self = Self {
        step: f64::NEG_INFINITY,
        until: f64::NEG_INFINITY,
    };
}

/// An arpeggiator: it plays the notes of a chord one after another.
pub struct Arpeggiator {
    controls: Controls<CONTROLS>,
    sample_rate: f64,
    chord: Chord,
    /// How many steps the chord has played.
    step: usize,
    sounding: Option<Sounding>,
    free: Option<FreeRun>,
    swing: Swing,
    played: Played,
    /// For the next note.
    next_key: u32,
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
            swing: Swing::STRAIGHT,
            played: Played::NOTHING,
            next_key: 0,
        }
    }

    fn settings(&self, bpm: f64) -> Settings {
        let [order, speed, octaves, length, ..] = self.controls.values;
        // `limit` keeps the choice in the list.
        let quarters = STEPS.get(speed as usize).copied().unwrap_or(0.25);
        Settings {
            order: Order::of(order),
            octaves: octaves as usize + 1,
            quarters,
            samples: (quarters * 60.0 / bpm * self.sample_rate).max(1.0),
            length: f64::from(length) / 100.0,
        }
    }

    fn take(&mut self, event: DeviceEvent, frame: usize, sent: &mut EventBuffer) {
        match event {
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                if !self.chord.is_held() {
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
            DeviceEvent::Cut => {
                self.chord.clear();
                self.played = Played::NOTHING;
                self.end_without_keys(frame, sent);
            }
            DeviceEvent::SetParameter { id, value } => {
                self.controls.set(id, value);
                if !self.keeps_going() {
                    self.chord.retain(|key| key.key.is_some());
                    self.end_without_keys(frame, sent);
                }
            }
            DeviceEvent::Swing { .. } => self.swing = Swing::of(event).unwrap_or(self.swing),
            // These go straight to the instrument.
            DeviceEvent::Bend { .. } | DeviceEvent::Wheel { .. } | DeviceEvent::MoveNote { .. } => {
            }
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

    /// The value of a control of a step.
    fn of_step(&self, kind: usize, step: usize) -> f32 {
        let place = BEFORE_STEPS + kind * PATTERN_STEPS + step;
        self.controls.values.get(place).copied().unwrap_or(0.0)
    }

    fn joined(&self, step: usize) -> bool {
        self.of_step(2, step) >= 0.5
    }

    /// Plays what is next. Returns how many steps the note that began lasts, or `None` if
    /// none began.
    fn play(&mut self, settings: &Settings, frame: usize, sent: &mut EventBuffer) -> Option<f64> {
        let [.., own, steps] = self.first_controls();
        let (note, steps) = if own >= 0.5 {
            let steps = (steps as usize + 1).min(PATTERN_STEPS);
            let place = self.step % steps;
            let up = self.step / steps % settings.octaves.max(1);
            self.step = self.step.wrapping_add(1);
            // The note before lasts through this step, and ends by itself.
            if place > 0 && self.joined(place - 1) {
                return None;
            }
            let mut joins = 0;
            while place + joins + 1 < steps && self.joined(place + joins) {
                joins += 1;
            }
            let number = self.of_step(0, place) as usize;
            let loudness = self.of_step(1, place) / 100.0;
            let note = self.chord.numbered(number, up).map(|(pitch, velocity)| {
                let velocity = (f32::from(velocity) * loudness).round();
                (pitch, velocity.clamp(1.0, 127.0) as u8)
            });
            (note, joins as f64 + settings.length)
        } else {
            let note = self.chord.at(self.step, settings.order, settings.octaves);
            self.step = self.step.wrapping_add(1);
            (note, settings.length)
        };
        self.end(frame, sent);
        let (pitch, velocity) = note.filter(|_| self.sounding.is_none())?;
        let key = own_key(self.next_key);
        self.next_key = self.next_key.wrapping_add(1);
        let event = DeviceEvent::NoteOn {
            key,
            pitch,
            velocity,
        };
        sent.push(TimedEvent { frame, event }).ok()?;
        let left = (steps * settings.samples).round() as usize;
        let left = left.max(1);
        self.sounding = Some(Sounding { key, left });
        Some(steps)
    }

    fn first_controls(&self) -> [f32; BEFORE_STEPS] {
        let mut first = [0.0; BEFORE_STEPS];
        for (to, from) in first.iter_mut().zip(&self.controls.values) {
            *to = *from;
        }
        first
    }

    /// With swing, the note that has just begun at this place ends where swing puts its end.
    /// `steps` is how long the note lasts.
    fn swing_end(
        &mut self,
        (place, steps): (f64, f64),
        frame: usize,
        settings: &Settings,
        song: &Transport,
    ) {
        if let Some(note) = &mut self.sounding
            // Otherwise there was no room, and this is the note before.
            && note.left > 0
            && !self.swing.is_straight()
        {
            let end = place + steps * settings.quarters;
            let end = sample_of(end, &self.swing, settings, song) as usize;
            note.left = end.saturating_sub(frame).max(1);
        }
    }
}

/// How many samples after the start of the call something at this place on the even grid is
/// heard. The place is in quarter notes.
fn sample_of(place: f64, swing: &Swing, settings: &Settings, transport: &Transport) -> f64 {
    let per_quarter = settings.samples / settings.quarters;
    let now = transport.position * per_quarter;
    (swing.heard(place) * per_quarter - now + 0.5 + ROUNDING).floor()
}

/// How many samples after the start of the call the first step on the song's grid is that is
/// not before `from`, and its place on the even grid.
fn next_on_grid(
    settings: &Settings,
    (swing, played): (&Swing, &Played),
    transport: &Transport,
    from: usize,
) -> (usize, f64) {
    let per_quarter = settings.samples / settings.quarters;
    let now = transport.position * per_quarter;
    let sample_of = |line: f64| sample_of(line * settings.quarters, swing, settings, transport);
    let from = from as f64;
    let mut line = if swing.is_straight() {
        ((now + from) / settings.samples).floor() - 1.0
    } else {
        let written = swing.written((now + from) / per_quarter);
        // Swing that has just grown can put steps that have played ahead again.
        let after = ((played.step + ROUNDING) / settings.quarters).floor() + 1.0;
        ((written / settings.quarters).floor() - 1.0).max(after)
    };
    // Two lines may be too early, and rounding can add another.
    for _ in 0..4 {
        if sample_of(line) >= from && line >= 0.0 {
            break;
        }
        line += 1.0;
    }
    // Saturates, and is never negative.
    (sample_of(line).max(from) as usize, line * settings.quarters)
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
        let quarters_per_sample = transport.bpm / (60.0 * self.sample_rate);
        // The song jumps back at the end of the loop, and then the same steps play again.
        if !transport.playing || transport.position + quarters_per_sample < self.played.until {
            self.played = Played::NOTHING;
        }
        self.played.until = transport.position + frames as f64 * quarters_per_sample;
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
                    let swing = self.swing;
                    let grid = (&swing, &self.played);
                    let (mut next, place) =
                        next_on_grid(&settings, grid, &transport, from.max(done));
                    if next == done {
                        let began = self.play(&settings, done, sent);
                        self.played.step = place;
                        if let Some(steps) = began {
                            self.swing_end((place, steps), done, &settings, &transport);
                        }
                        from = done + 1;
                        let grid = (&swing, &self.played);
                        (next, _) = next_on_grid(&settings, grid, &transport, from);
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
        self.played = Played::NOTHING;
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }
}

fn descriptor() -> DeviceDescriptor {
    let parameter = |id, name: &str, help: &str, kind| ParameterDescriptor {
        id,
        name: name.to_owned().into(),
        group: "".into(),
        main: false,
        help: Some(help.to_owned().into()),
        kind,
    };
    let choice = |names: &[&'static str], default| ParameterKind::Choice {
        names: names.iter().map(|name| (*name).into()).collect(),
        default,
    };
    let mut descriptor = DeviceDescriptor {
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
                OWN,
                "Your own",
                "Plays your pattern of steps in place of the order.",
                ParameterKind::Switch { default: false },
            ),
            parameter(
                PATTERN_LENGTH,
                "Steps",
                "How many steps your pattern has before it starts again.",
                ParameterKind::Choice {
                    names: (1..=PATTERN_STEPS).map(|n| n.to_string().into()).collect(),
                    default: USUAL_STEPS - 1,
                },
            ),
        ],
    };
    // In the order of the places that `of_step` works out.
    let steps = 0..PATTERN_STEPS;
    let notes = steps.clone().map(|step| {
        let names = (0..=HIGHEST_NOTE).map(|note| match note {
            0 => "Rest".into(),
            note => note.to_string().into(),
        });
        parameter(
            note_id(step),
            &format!("Step {} note", step + 1),
            "Which note of the chord this step plays. 1 is the lowest.",
            ParameterKind::Choice {
                names: names.collect(),
                // It goes up, and starts again after the usual steps.
                default: step % USUAL_STEPS + 1,
            },
        )
    });
    let loudness = steps.clone().map(|step| {
        parameter(
            loudness_id(step),
            &format!("Step {} loudness", step + 1),
            "How loud this step is, compared with how the key was played.",
            ParameterKind::Number {
                unit: "%".into(),
                min: 10.0,
                max: 200.0,
                default: 100.0,
                curve: Curve::Linear,
                smoothing_ms: 0.0,
            },
        )
    });
    let joins = steps.map(|step| {
        parameter(
            join_id(step),
            &format!("Step {} join", step + 1),
            "Makes the note of this step last through the next one.",
            ParameterKind::Switch { default: false },
        )
    });
    let mut parameters = descriptor.parameters;
    parameters.extend(notes.chain(loudness).chain(joins));
    descriptor.parameters = parameters;
    descriptor
}
