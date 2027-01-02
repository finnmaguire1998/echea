//! Plays lines that move controls while the song plays.
//!
//! The value of a control follows one rule:
//!
//! 1. A value that someone set by hand, until they let the line go on.
//! 2. Otherwise its line, at this place in the song.
//! 3. Otherwise the value that the song stores.
//!
//! [`Automated`] applies it around any [`Device`], and [`AutomatedChannel`] around a track's
//! volume and pan. Both look at each line again every [`STEP`] samples, and always exactly where
//! a line has a point. In between, the device glides as it does for a turned knob. To be in time
//! all the same, each value is the one that the line has when that glide ends.
//!
//! Places are in quarter notes from the start of the song, as in [`Transport::position`].

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::channel::Channel;
use crate::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, EventBuffer, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};
use crate::meter::Readings;
use crate::plan::{Node, Stereo, StereoMut};
use crate::sample::{Recordings, Runs, Sample};
use crate::song_time::SongTime;
use crate::spsc::{Consumer, Producer, channel};

/// The volume of an [`AutomatedChannel`], in decibels.
pub const VOLUME: ParameterId = ParameterId(1);
/// Its pan, from -1 to 1.
pub const PAN: ParameterId = ParameterId(2);
/// This volume and below is silence.
const SILENT_DB: f32 = -60.0;
/// How many samples pass before a moving line is looked at again. At 48 kHz this is every 1.3 ms.
/// It counts from the start of the song, so the size of the blocks makes no difference.
pub const STEP: usize = 64;
/// How long a channel takes to glide to a new volume or pan.
const CHANNEL_GLIDE_SECONDS: f64 = 0.01;
/// How sharp the strongest bend is.
const SHARPEST: f64 = 6.0;
/// How many new sets of lines can wait.
const WAITING: usize = 8;
/// How many events a device is given at once, apart from those for its controls.
const EVENTS: usize = 256;
/// More inputs than any device has.
const MOST_INPUTS: usize = 8;
/// A place this close to a point counts as being there, in samples. It hides rounding.
const NEAR: f64 = 0.01;

/// How a control's value follows from how far along it is, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scale {
    Number {
        min: f32,
        max: f32,
        curve: Curve,
    },
    /// A switch or a list, from 0 to this. It never stops between two places, so its line has
    /// steps and no slopes.
    Places(u32),
}

impl Scale {
    pub fn of(kind: &ParameterKind) -> Self {
        match kind {
            ParameterKind::Number {
                min, max, curve, ..
            } => {
                // An exponential range cannot start at 0.
                let curve = if *min > 0.0 { *curve } else { Curve::Linear };
                let (min, max) = (*min, *max);
                Self::Number { min, max, curve }
            }
            ParameterKind::Switch { .. } => Self::Places(1),
            ParameterKind::Choice { names, .. } => {
                Self::Places(names.len().saturating_sub(1) as u32)
            }
        }
    }

    /// Whether a line can slope, and not only step.
    pub fn slopes(&self) -> bool {
        matches!(self, Self::Number { .. })
    }

    /// How far along this value is, from 0 to 1. Real-time safe.
    pub fn along(&self, value: f32) -> f64 {
        let value = f64::from(value);
        let (from, to) = match *self {
            Self::Number {
                min,
                max,
                curve: Curve::Exponential,
            } => {
                let (min, max) = (f64::from(min).ln(), f64::from(max).ln());
                // This is not a number below 0, and then counts as the start.
                return within((value.ln() - min) / (max - min));
            }
            Self::Number { min, max, .. } => (f64::from(min), f64::from(max)),
            Self::Places(last) => (0.0, f64::from(last.max(1))),
        };
        within((value - from) / (to - from))
    }

    /// The value this far along. Real-time safe.
    pub fn value(&self, along: f64) -> f32 {
        let along = within(along);
        match *self {
            Self::Number { min, max, curve } => {
                let (low, high) = (f64::from(min), f64::from(max));
                let value = match curve {
                    Curve::Linear => low + (high - low) * along,
                    Curve::Exponential => low * ((high / low).ln() * along).exp(),
                };
                (value as f32).max(min).min(max)
            }
            Self::Places(last) => (along * f64::from(last)).round() as f32,
        }
    }

    /// The nearest value that it can have.
    pub fn limit(&self, value: f32) -> f32 {
        match *self {
            Self::Number { min, max, .. } => value.max(min).min(max),
            Self::Places(last) => value.round().max(0.0).min(last as f32),
        }
    }
}

/// How far a bent line has got, from 0 to 1, this far along its way. A bend of 0 is straight.
/// Above 0 it starts slowly, and below 0 it starts fast. Real-time safe.
///
/// Any part of a bent line has the same form, with a bend that is smaller by its share of the
/// length. So a line can be cut anywhere without a change.
pub fn bent(along: f64, bend: f32) -> f64 {
    let sharp = f64::from(bend) * SHARPEST;
    if sharp.abs() < 1e-6 {
        along
    } else {
        (sharp * along).exp_m1() / sharp.exp_m1()
    }
}

/// A place that a [`Line`] goes through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinePoint {
    /// In quarter notes from the start of the song.
    pub place: f64,
    /// In the real unit of the control.
    pub value: f32,
    /// How the line bends from here to the next point, from -1 to 1. See [`bent`].
    pub bend: f32,
    /// The value stays until the next point.
    pub hold: bool,
}

/// How one control moves during the song, prepared for the audio thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// In order of time. Never empty.
    points: Vec<(LinePoint, f64)>,
    scale: Scale,
}

impl Line {
    /// Limits every value to what the control allows. `None` without points, or if they are not
    /// in order.
    pub fn new(points: impl IntoIterator<Item = LinePoint>, scale: Scale) -> Option<Self> {
        let points: Vec<_> = points
            .into_iter()
            .map(|point| {
                let value = scale.limit(point.value);
                (LinePoint { value, ..point }, scale.along(value))
            })
            .collect();
        let sound = |(point, _): &(LinePoint, f64)| {
            point.place.is_finite() && point.value.is_finite() && point.bend.is_finite()
        };
        let in_order = points.is_sorted_by(|(a, _), (b, _)| a.place < b.place);
        (!points.is_empty() && in_order && points.iter().all(sound))
            .then_some(Self { points, scale })
    }

    pub fn scale(&self) -> Scale {
        self.scale
    }

    /// The value at this place. Real-time safe.
    pub fn at(&self, place: f64) -> f32 {
        self.aim(place, 0.0)
    }

    /// The value that someone should go to who gets there this many quarter notes after the
    /// place. It never looks past the next point, so that a jump is never early. Real-time safe.
    fn aim(&self, place: f64, ahead: f64) -> f32 {
        let next = self.next(place);
        let after = self.points.get(next);
        let before = next.checked_sub(1).and_then(|last| self.points.get(last));
        match (before, after) {
            (Some((from, start)), Some((to, end))) => {
                if from.hold || !self.scale.slopes() || from.value == to.value {
                    return from.value;
                }
                let along = (place + ahead - from.place) / (to.place - from.place);
                if along >= 1.0 {
                    return to.value;
                }
                let gone = bent(along.max(0.0), from.bend);
                self.scale.value(start + (end - start) * gone)
            }
            (Some((only, _)), None) | (None, Some((only, _))) => only.value,
            // There is always a point.
            (None, None) => 0.0,
        }
    }

    /// Whether the value changes between here and the next point. Real-time safe.
    fn slopes_at(&self, place: f64) -> bool {
        let next = self.next(place);
        let pair = next.checked_sub(1).and_then(|last| {
            let (from, _) = self.points.get(last)?;
            Some((from, &self.points.get(next)?.0))
        });
        pair.is_some_and(|(from, to)| !from.hold && self.scale.slopes() && from.value != to.value)
    }

    /// The place of the first point after this place. Real-time safe.
    fn next_point(&self, place: f64) -> Option<f64> {
        self.points
            .get(self.next(place))
            .map(|(point, _)| point.place)
    }

    fn next(&self, place: f64) -> usize {
        self.points
            .partition_point(|(point, _)| point.place <= place)
    }
}

/// From 0 to 1, also if this is not a number.
fn within(along: f64) -> f64 {
    if along > 0.0 { along.min(1.0) } else { 0.0 }
}

/// What decides the value of a control, instead of the one that the song stores.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Someone set this by hand, so its line waits.
    Hand(f32),
    Line(Arc<Line>),
}

/// Every control that something else than the song decides.
pub type Sources = Vec<(ParameterId, Source)>;

/// Where the song will start from while it is stopped, for everyone who plays lines. They take
/// the value that each line has there, so that what is heard fits what is seen.
#[derive(Debug, Default)]
pub struct Rest {
    /// The bits of an `f64`.
    place: AtomicU64,
    /// Goes up with each new place. 0 means that there was none yet.
    version: AtomicU32,
}

impl Rest {
    /// Counts from the next time that the song is stopped, and until it has played. While it
    /// plays, this changes nothing. Afterwards, everyone stays where it stopped.
    pub fn set(&self, place: f64) {
        // Relaxed: whoever sees the new version also sees the place, because of the line below.
        self.place
            .store(place.max(0.0).to_bits(), Ordering::Relaxed);
        // Relaxed: only one thread changes this.
        let next = self.version.load(Ordering::Relaxed).wrapping_add(1).max(1);
        self.version.store(next, Ordering::Release);
    }

    /// With its version. Real-time safe.
    fn get(&self) -> (u32, f64) {
        let version = self.version.load(Ordering::Acquire);
        // Relaxed: see `set`. A place that is newer than its version comes again with its own.
        (version, f64::from_bits(self.place.load(Ordering::Relaxed)))
    }
}

/// Whoever plays the lines has not kept up. Try again later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutomationBusy;

impl fmt::Display for AutomationBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the automation is not keeping up")
    }
}

impl std::error::Error for AutomationBusy {}

/// Gives lines to an [`Automated`] or an [`AutomatedChannel`] from another thread.
pub struct AutomationControls {
    messages: Producer<Box<Sources>>,
    old: Consumer<Box<Sources>>,
}

impl AutomationControls {
    /// Takes the place of everything that was given before. A control that is not in this list
    /// goes back to the value that the song stores.
    pub fn set(&mut self, sources: Sources) -> Result<(), AutomationBusy> {
        // This frees what has come back.
        while self.old.pop().is_some() {}
        let sent = self.messages.push(Box::new(sources));
        sent.map_err(|_| AutomationBusy)
    }
}

/// What the audio thread knows of the lines of one owner.
struct Follower {
    sources: Box<Sources>,
    messages: Consumer<Box<Sources>>,
    old: Producer<Box<Sources>>,
    rest: Arc<Rest>,
    /// The version of `rest` that was last seen.
    seen: u32,
    /// Where the song was last, or where it will start.
    place: f64,
    /// Where it is next if it just plays on. `None` while it is stopped.
    expected: Option<f64>,
    /// Nothing was played yet. So the first values are not reached by gliding, and must be those
    /// of the very start.
    fresh: bool,
    sample_rate: f64,
}

/// What a follower found out about a stretch of time.
struct Now {
    place: f64,
    /// How long a quarter note lasts.
    samples_per_quarter: f64,
    samples_per_second: f64,
    /// How many samples are left until [`STEP`] have passed.
    until_step: usize,
    playing: bool,
    /// The song has just started, or has just gone somewhere else.
    jumped: bool,
    /// Nothing was played yet, so whoever gets a value does not glide to it.
    fresh: bool,
}

/// How far someone has followed one source.
#[derive(Clone, Copy, Default)]
struct Track {
    /// Which point comes next. `None` if the source is new.
    next: Option<usize>,
    /// The place where the source needs another look.
    look: f64,
}

impl Track {
    /// The value to go to now, if it needs one, and how many samples can pass until the next
    /// look. `glide` is how many seconds it takes to get to a value.
    ///
    /// After a jump or a corner, it leaves time for one whole glide, which then ends exactly on
    /// the line. To aim again earlier would start the glide again, and blur the jump. Real-time
    /// safe.
    fn aim(&mut self, source: &Source, now: &Now, glide: f64) -> (Option<f32>, usize) {
        let line = match source {
            Source::Hand(value) => return (Some(*value), usize::MAX),
            Source::Line(line) => line,
        };
        if !now.playing {
            *self = Self::default();
            return (Some(line.at(now.place)), usize::MAX);
        }
        let until = |look: f64| {
            // A float this large becomes the largest whole number, and one below 0 becomes 0.
            ((look - now.place) * now.samples_per_quarter - NEAR).ceil() as usize
        };
        let left = until(self.look);
        if !now.jumped && self.next.is_some() && left > 0 {
            return (None, left);
        }
        if now.fresh {
            self.next = None;
            return (Some(line.at(now.place)), 1);
        }
        let next = Some(line.next(now.place));
        let is_past_point = now.jumped || self.next != next;
        self.next = next;
        let ahead = glide * now.samples_per_second / now.samples_per_quarter;
        self.look = line.next_point(now.place).unwrap_or(f64::INFINITY);
        if line.slopes_at(now.place) {
            let step = now.until_step as f64 / now.samples_per_quarter;
            let pause = if is_past_point { ahead.max(step) } else { step };
            self.look = self.look.min(now.place + pause);
        }
        (Some(line.aim(now.place, ahead)), until(self.look).max(1))
    }
}

impl Follower {
    fn new(sample_rate: f64, rest: Arc<Rest>) -> (Self, AutomationControls) {
        let (messages, waiting) = channel(WAITING);
        // One more, so that there is always room for what was in use.
        let (old, returned) = channel(WAITING + 1);
        let follower = Self {
            sources: Box::default(),
            messages: waiting,
            old,
            rest,
            seen: 0,
            place: 0.0,
            expected: None,
            fresh: true,
            sample_rate,
        };
        let controls = AutomationControls {
            messages,
            old: returned,
        };
        (follower, controls)
    }

    /// Takes the newest lines. Returns whether there were any. Real-time safe.
    fn read(&mut self) -> bool {
        let mut any = false;
        for _ in 0..WAITING {
            if !self.old.has_room(1) {
                break;
            }
            let Some(new) = self.messages.pop() else {
                break;
            };
            let old = std::mem::replace(&mut self.sources, new);
            // There is room, so this never comes back, and nothing is freed here.
            if let Err(old) = self.old.push(old) {
                std::mem::forget(old);
            }
            any = true;
        }
        any
    }

    /// Where the song is this many samples after `transport`. Real-time safe.
    fn now(&mut self, transport: Transport, frame: usize) -> Now {
        let (version, rest) = self.rest.get();
        let is_new = std::mem::replace(&mut self.seen, version) != version;
        let samples_per_quarter = 60.0 * self.sample_rate / transport.bpm;
        if transport.playing {
            self.place = transport.position + frame as f64 / samples_per_quarter;
        } else if is_new {
            self.place = rest;
        }
        let jumped = self
            .expected
            .is_none_or(|place| ((self.place - place) * samples_per_quarter).abs() > 1.0);
        let samples = self.place * samples_per_quarter;
        let into = (samples + NEAR).rem_euclid(STEP as f64);
        Now {
            // Just past a point that the rounding would put just ahead.
            place: self.place + NEAR / samples_per_quarter,
            samples_per_quarter,
            samples_per_second: self.sample_rate,
            until_step: ((STEP as f64 - into).round() as usize).max(1),
            playing: transport.playing,
            jumped,
            fresh: self.fresh,
        }
    }

    /// Says that this many samples have been played since then. Real-time safe.
    fn played(&mut self, now: &Now, samples: usize) {
        self.fresh &= samples == 0;
        let next = self.place + samples as f64 / now.samples_per_quarter;
        self.expected = now.playing.then_some(next);
    }
}

/// A control of a device.
struct Entry {
    id: ParameterId,
    /// The value that the song stores.
    stored: f32,
    /// The value that the device has.
    given: f32,
    glide_seconds: f64,
    /// Its place in the list of sources.
    source: Option<usize>,
    track: Track,
}

/// A device whose controls follow lines. It works with any device, and needs to know nothing
/// about it but its description.
///
/// Values that are sent to the device as [`DeviceEvent::SetParameter`] are those that the song
/// stores. They wait here while something else decides.
pub struct Automated {
    device: Box<dyn Device>,
    follower: Follower,
    entries: Box<[Entry]>,
    events: EventBuffer,
    sent: EventBuffer,
}

impl Automated {
    /// The sample rate is in hertz.
    // Without controls it would do nothing.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(
        sample_rate: f64,
        device: Box<dyn Device>,
        rest: Arc<Rest>,
    ) -> (Self, AutomationControls) {
        let (follower, controls) = Follower::new(sample_rate, rest);
        let descriptor = device.descriptor();
        let entries: Box<[_]> = (descriptor.parameters.iter())
            .map(|parameter| {
                let glide_ms = match parameter.kind {
                    ParameterKind::Number { smoothing_ms, .. } => smoothing_ms,
                    _ => 0.0,
                };
                Entry {
                    id: parameter.id,
                    stored: parameter.default_value(),
                    given: parameter.default_value(),
                    glide_seconds: f64::from(glide_ms) / 1_000.0,
                    source: None,
                    track: Track::default(),
                }
            })
            .collect();
        let automated = Self {
            device,
            follower,
            events: EventBuffer::new(entries.len() + EVENTS),
            sent: EventBuffer::new(EVENTS),
            entries,
        };
        (automated, controls)
    }

    /// Finds the source of each control again. Real-time safe.
    fn link(&mut self) {
        for entry in &mut self.entries {
            let mut sources = self.follower.sources.iter();
            entry.source = sources.position(|(id, _)| *id == entry.id);
            entry.track = Track::default();
        }
    }

    /// Adds an event for each control whose value differs from that of the device. Returns how
    /// many samples can pass until the next look.
    fn aim(&mut self, now: &Now) -> usize {
        let mut until = usize::MAX;
        for entry in &mut self.entries {
            let source = entry.source.and_then(|at| self.follower.sources.get(at));
            let value = match source {
                Some((_, source)) => {
                    let (value, rest) = entry.track.aim(source, now, entry.glide_seconds);
                    until = until.min(rest);
                    value.unwrap_or(entry.given)
                }
                None => entry.stored,
            };
            if value != entry.given {
                let event = DeviceEvent::SetParameter {
                    id: entry.id,
                    value,
                };
                // There is room for every control, because the list was empty.
                if self.events.push(TimedEvent { frame: 0, event }).is_ok() {
                    entry.given = value;
                }
            }
        }
        until
    }

    /// Notes a value from the song. Returns whether the device should get it now.
    fn store(&mut self, id: ParameterId, value: f32) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return true;
        };
        entry.stored = value;
        if entry.source.is_none() {
            entry.given = value;
        }
        entry.source.is_none()
    }
}

impl Device for Automated {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        self.device.descriptor()
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.device.prepare(config);
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let is_new = self.follower.read();
        if is_new {
            self.link();
        }
        if self.follower.sources.is_empty() && !is_new {
            for event in context.events {
                if let DeviceEvent::SetParameter { id, value } = event.event {
                    self.store(id, value);
                }
            }
            // Keeps the place, for lines that come later.
            let frames = context.output.left.len();
            let now = self.follower.now(context.transport, 0);
            self.follower.played(&now, frames);
            self.device.process(context);
            return;
        }
        let ProcessContext {
            inputs,
            mut output,
            mut events,
            sent,
            transport,
        } = context;
        let frames = output.len();
        let mut done = 0;
        loop {
            let left = frames - done;
            let now = self.follower.now(transport, done);
            self.events.clear();
            let mut length = self.aim(&now).min(left);
            while let Some((next, rest)) = events.split_first() {
                let frame = next.frame.saturating_sub(done);
                // The last part also has what happens right at the end.
                let fits = frame < length || (length == left && frame <= left);
                if !fits {
                    break;
                }
                let wanted = match next.event {
                    DeviceEvent::SetParameter { id, value } => self.store(id, value),
                    _ => true,
                };
                let event = TimedEvent {
                    frame,
                    event: next.event,
                };
                if wanted && self.events.push(event).is_err() {
                    // The rest follows from this very sample on.
                    length = frame;
                    break;
                }
                events = rest;
            }
            let mut parts = [Stereo {
                left: &[],
                right: &[],
            }; MOST_INPUTS];
            for (part, input) in parts.iter_mut().zip(inputs) {
                let range = done..done + length;
                part.left = input.left.get(range.clone()).unwrap_or(&[]);
                part.right = input.right.get(range).unwrap_or(&[]);
            }
            self.sent.clear();
            self.device.process(ProcessContext {
                inputs: parts.get(..inputs.len()).unwrap_or(&parts),
                output: output.take(length),
                events: self.events.events(),
                sent: &mut self.sent,
                transport: Transport {
                    position: if transport.playing {
                        transport.position + done as f64 / now.samples_per_quarter
                    } else {
                        transport.position
                    },
                    ..transport
                },
            });
            for event in self.sent.events() {
                let frame = event.frame + done;
                // If there is no room, the device itself would have had none either.
                let _ = sent.push(TimedEvent { frame, ..*event });
            }
            self.follower.played(&now, length);
            done += length;
            if done >= frames && events.is_empty() {
                return;
            }
        }
    }

    fn reset(&mut self) {
        self.device.reset();
    }

    fn latency_samples(&self) -> u32 {
        self.device.latency_samples()
    }

    fn tail(&self) -> Tail {
        self.device.tail()
    }

    fn set_sample(&mut self, sample: Option<Sample>) {
        self.device.set_sample(sample);
    }

    fn set_recordings(&mut self, recordings: Option<Recordings>) {
        self.device.set_recordings(recordings);
    }

    fn set_runs(&mut self, runs: Option<Runs>) {
        self.device.set_runs(runs);
    }

    fn readings(&self) -> Option<Arc<Readings>> {
        self.device.readings()
    }
}

/// A [`Channel`] whose [`VOLUME`] and [`PAN`] follow lines.
///
/// A channel whose own volume is 0 stays silent whatever its line says, so that mute still
/// works. Give it any other volume while its track is heard.
pub struct AutomatedChannel {
    channel: Channel,
    follower: Follower,
    time: Arc<SongTime>,
    /// Of the volume, and the one that the channel has.
    volume: (Track, Option<f32>),
    /// Of the pan.
    pan: (Track, Option<f32>),
}

impl AutomatedChannel {
    /// In the graph, it must run after the player that writes this time. The sample rate is in
    /// hertz.
    // Without controls it would do nothing.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(
        sample_rate: f64,
        channel: Channel,
        time: Arc<SongTime>,
        rest: Arc<Rest>,
    ) -> (Self, AutomationControls) {
        let (follower, controls) = Follower::new(sample_rate, rest);
        let automated = Self {
            channel,
            follower,
            time,
            volume: Default::default(),
            pan: Default::default(),
        };
        (automated, controls)
    }

    /// Gives the channel its values. Returns how many samples can pass until the next look.
    fn aim(&mut self, now: &Now) -> usize {
        let mut until = usize::MAX;
        for (id, source) in self.follower.sources.iter() {
            let (track, value) = match *id {
                VOLUME => &mut self.volume,
                PAN => &mut self.pan,
                _ => continue,
            };
            let (new, rest) = track.aim(source, now, CHANNEL_GLIDE_SECONDS);
            *value = new.or(*value);
            until = until.min(rest);
        }
        let gain = self.volume.1.map(|value| match value {
            _ if value <= SILENT_DB => 0.0,
            value => 10_f32.powf(value / 20.0),
        });
        self.channel.automate(gain, self.pan.1);
        until
    }
}

impl Node for AutomatedChannel {
    fn process(&mut self, inputs: &[Stereo<'_>], mut output: StereoMut<'_>) {
        if self.follower.read() {
            (self.volume, self.pan) = Default::default();
            if self.follower.sources.is_empty() {
                self.channel.automate(None, None);
            }
        }
        let frames = output.len();
        let time = Arc::clone(&self.time);
        let mut parts = time.parts().peekable();
        let mut done = 0;
        while let Some((start, transport)) = parts.next() {
            // The last part lasts until the end.
            let end = parts.peek().map_or(frames, |(frame, _)| *frame);
            let end = end.clamp(done, frames);
            if self.follower.sources.is_empty() {
                let now = self.follower.now(transport, 0);
                self.follower.played(&now, end.saturating_sub(start));
                continue;
            }
            while done < end {
                let now = self.follower.now(transport, done.saturating_sub(start));
                let length = self.aim(&now).min(end - done);
                let input = inputs.first().map(|input| Stereo {
                    left: input.left.get(done..done + length).unwrap_or(&[]),
                    right: input.right.get(done..done + length).unwrap_or(&[]),
                });
                self.channel.process(input.as_slice(), output.take(length));
                done += length;
                self.follower.played(&now, length);
            }
        }
        if self.follower.sources.is_empty() {
            self.channel.process(inputs, output);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::device::{DeviceKind, NoteKey, ParameterDescriptor};
    use crate::engine::tests::heap_calls;

    const RATE: f64 = 48_000.0;
    const BPM: f64 = 120.0;
    /// At 120 beats per minute.
    const QUARTER: usize = 24_000;
    const LEVEL: ParameterId = ParameterId(7);
    const SWITCH: ParameterId = ParameterId(8);
    const GLIDE_MS: f32 = 20.0;
    const UNIT: Scale = Scale::Number {
        min: 0.0,
        max: 1.0,
        curve: Curve::Linear,
    };

    fn point(place: f64, value: f32) -> LinePoint {
        LinePoint {
            place,
            value,
            bend: 0.0,
            hold: false,
        }
    }

    fn held(place: f64, value: f32) -> LinePoint {
        LinePoint {
            hold: true,
            ..point(place, value)
        }
    }

    fn line(points: &[LinePoint], scale: Scale) -> Arc<Line> {
        Arc::new(Line::new(points.iter().copied(), scale).unwrap())
    }

    #[test]
    fn any_part_of_a_bent_line_is_a_bent_line() {
        for bend in [-1.0, -0.3, 0.0, 0.5, 1.0] {
            assert_eq!(bent(0.0, bend), 0.0);
            assert!((bent(1.0, bend) - 1.0).abs() < 1e-12);
            let middle = bent(0.5, bend);
            assert!(if bend > 0.0 {
                middle < 0.5
            } else {
                middle >= 0.5
            });
            // From a quarter to three quarters of the way.
            let (from, to) = (bent(0.25, bend), bent(0.75, bend));
            for i in 0..=10 {
                let along = f64::from(i) / 10.0;
                let whole = bent(0.25 + along / 2.0, bend);
                let part = from + (to - from) * bent(along, bend / 2.0);
                assert!((whole - part).abs() < 1e-7, "{bend} at {along}");
            }
        }
    }

    #[test]
    fn a_line_follows_the_travel_of_its_control() {
        let hertz = Scale::Number {
            min: 20.0,
            max: 20_000.0,
            curve: Curve::Exponential,
        };
        for value in [20.0, 440.0, 2_500.0, 20_000.0] {
            let back = hertz.value(hertz.along(value));
            assert!((back / value - 1.0).abs() < 1e-5, "{back} is not {value}");
        }
        let sweep = line(&[point(1.0, 200.0), point(3.0, 3_200.0)], hertz);
        // Two octaves of four are half the way.
        assert!((sweep.at(2.0) - 800.0).abs() < 0.1);
        assert_eq!(
            [0.0, 1.0, 3.0, 9.0].map(|at| sweep.at(at)),
            [200.0, 200.0, 3_200.0, 3_200.0]
        );
        let steps = line(&[held(0.0, 0.2), point(1.0, 0.8), point(2.0, 0.4)], UNIT);
        assert_eq!(steps.at(0.999), 0.2);
        assert_eq!(steps.at(1.0), 0.8);
        assert!((steps.at(1.5) - 0.6).abs() < 1e-6);
        // A switch has no slopes, and values that it cannot have become ones that it can.
        let switch = line(&[point(0.0, 0.1), point(1.0, 3.0)], Scale::Places(1));
        assert_eq!([0.0, 0.9, 1.0].map(|at| switch.at(at)), [0.0, 0.0, 1.0]);
        // It starts below 0, so it cannot be exponential.
        let odd = ParameterKind::Number {
            unit: "".into(),
            min: 0.0,
            max: 2.0,
            default: 0.0,
            curve: Curve::Exponential,
            smoothing_ms: 0.0,
        };
        assert_eq!(Scale::of(&odd).value(0.5), 1.0);
    }

    #[test]
    fn a_line_needs_points_in_order() {
        assert_eq!(Line::new([], UNIT), None);
        assert_eq!(Line::new([point(1.0, 0.0), point(1.0, 0.0)], UNIT), None);
        assert_eq!(Line::new([point(f64::NAN, 0.0)], UNIT), None);
    }

    /// Everything that the probe was told and played, from the first sample on.
    #[derive(Default)]
    struct Log {
        frames: usize,
        events: Vec<(usize, DeviceEvent)>,
        /// Of each part, with the frame it starts at.
        positions: Vec<(usize, f64)>,
    }

    /// Plays its level, to which it glides in a straight line, as the built-in devices do.
    struct Probe {
        log: Arc<Mutex<Log>>,
        now: f32,
        target: f32,
        left: usize,
    }

    const GLIDE: usize = 960;

    impl Device for Probe {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            let parameter = |id, kind| ParameterDescriptor {
                id,
                name: "Level".into(),
                group: "".into(),
                main: true,
                help: None,
                kind,
            };
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Probe".into(),
                kind: DeviceKind::Effect,
                parameters: vec![
                    parameter(
                        LEVEL,
                        ParameterKind::Number {
                            unit: "".into(),
                            min: 0.0,
                            max: 1.0,
                            default: 0.5,
                            curve: Curve::Linear,
                            smoothing_ms: GLIDE_MS,
                        },
                    ),
                    parameter(SWITCH, ParameterKind::Switch { default: false }),
                ],
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut log = self.log.lock().unwrap();
            let frames = context.output.left.len();
            assert!(
                context
                    .inputs
                    .iter()
                    .all(|input| input.left.len() == frames)
            );
            if frames > 0 {
                let start = log.frames;
                log.positions.push((start, context.transport.position));
            }
            let mut events = context.events.iter().peekable();
            for frame in 0..=frames {
                while let Some(next) = events.next_if(|next| next.frame == frame) {
                    let at = log.frames + frame;
                    log.events.push((at, next.event));
                    match next.event {
                        DeviceEvent::SetParameter { id: LEVEL, value } => {
                            (self.target, self.left) = (value, GLIDE);
                            if log.frames + frame == 0 {
                                self.left = 1;
                            }
                        }
                        // It answers with another, as an arpeggiator does.
                        DeviceEvent::NoteOn { .. } => context.sent.push(*next).unwrap(),
                        _ => {}
                    }
                }
                if let Some(sample) = context.output.left.get_mut(frame) {
                    if self.left > 0 {
                        self.now += (self.target - self.now) / self.left as f32;
                        self.left -= 1;
                    }
                    *sample = self.now;
                }
            }
            assert!(events.next().is_none(), "an event came outside its block");
            log.frames += frames;
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    fn automated() -> (Automated, AutomationControls, Arc<Mutex<Log>>, Arc<Rest>) {
        let (log, rest) = (Arc::<Mutex<Log>>::default(), Arc::<Rest>::default());
        let probe = Probe {
            log: Arc::clone(&log),
            now: 0.5,
            target: 0.5,
            left: 0,
        };
        let (device, controls) = Automated::new(RATE, Box::new(probe), Arc::clone(&rest));
        (device, controls, log, rest)
    }

    fn transport(position: Option<f64>) -> Transport {
        Transport {
            playing: position.is_some(),
            bpm: BPM,
            position: position.unwrap_or(0.0),
        }
    }

    /// Runs one block. `position` is `None` while the song is stopped.
    fn block(
        device: &mut Automated,
        frames: usize,
        position: Option<f64>,
        events: &[TimedEvent],
    ) -> (Vec<f32>, Vec<TimedEvent>) {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let input = vec![0.0; frames];
        let mut sent = EventBuffer::new(8);
        device.process(ProcessContext {
            inputs: &[Stereo {
                left: &input,
                right: &input,
            }],
            output: StereoMut {
                left: &mut left,
                right: &mut right,
            },
            events,
            sent: &mut sent,
            transport: transport(position),
        });
        (left, sent.events().to_vec())
    }

    fn play(device: &mut Automated, from: f64, frames: usize, size: usize) -> Vec<f32> {
        let mut all = Vec::new();
        while all.len() < frames {
            let position = from + all.len() as f64 / QUARTER as f64;
            let size = size.min(frames - all.len());
            all.extend(block(device, size, Some(position), &[]).0);
        }
        all
    }

    fn set_level(value: f32) -> TimedEvent {
        let id = LEVEL;
        TimedEvent {
            frame: 0,
            event: DeviceEvent::SetParameter { id, value },
        }
    }

    /// How early or late any value may be heard, in quarter notes: 10 ms. A device smooths a
    /// corner of the line for about that long.
    const MOST_AWAY: f64 = 0.02;

    #[test]
    fn a_device_follows_a_line_closely_and_without_steps_in_blocks_of_any_size() {
        let bends = LinePoint {
            bend: 0.6,
            ..point(1.0, 1.0)
        };
        let sweep = line(
            &[point(0.0, 0.0), bends, point(2.0, 0.2), point(3.0, 0.9)],
            UNIT,
        );
        let frames = 3 * QUARTER;
        let mut first: Option<Vec<f32>> = None;
        for size in [256, 1, 37, 64, 1_024] {
            let (mut device, mut controls, ..) = automated();
            controls
                .set(vec![(LEVEL, Source::Line(Arc::clone(&sweep)))])
                .unwrap();
            let heard = play(&mut device, 0.0, frames, size);
            for (i, value) in heard.iter().enumerate() {
                let now = (i + 1) as f64 / QUARTER as f64;
                let near =
                    (-20..=20).map(|part| sweep.at(now + MOST_AWAY * f64::from(part) / 20.0));
                let (low, high) = near.fold((1.0_f32, 0.0_f32), |(low, high), value| {
                    (low.min(value), high.max(value))
                });
                assert!(
                    (low - 0.001..=high + 0.001).contains(value),
                    "{value} at {i}"
                );
            }
            let steps = heard.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            let step = steps.fold(0.0, f32::max);
            // The steepest place of the line itself moves by 0.00013 each sample.
            assert!(step < 0.000_3, "a step of {step}");
            let first = first.get_or_insert_with(|| heard.clone());
            let differs = heard.iter().zip(first).map(|(a, b)| (a - *b).abs());
            assert!(differs.fold(0.0, f32::max) < 1e-4, "blocks of {size}");
        }
    }

    #[test]
    fn a_jump_comes_on_its_exact_sample_and_glides() {
        let jump = QUARTER / 2 + 13;
        let place = jump as f64 / QUARTER as f64;
        let (mut device, mut controls, log, _) = automated();
        let points = [held(0.0, 0.0), held(place, 1.0)];
        let level = Source::Line(line(&points, UNIT));
        let switch = Source::Line(line(&points, Scale::Places(1)));
        controls
            .set(vec![(LEVEL, level), (SWITCH, switch)])
            .unwrap();
        let heard = play(&mut device, 0.0, QUARTER, 256);
        assert_eq!(heard[jump - 1], 0.0);
        assert!(heard[jump] > 0.0 && heard[jump] < 0.01);
        assert!(heard[jump + GLIDE] > 0.999);
        let log = log.lock().unwrap();
        let times = log.events.iter().map(|(frame, event)| (*frame, *event));
        let set = |id, value| DeviceEvent::SetParameter { id, value };
        assert!(times.eq([
            (0, set(LEVEL, 0.0)),
            (jump, set(LEVEL, 1.0)),
            (jump, set(SWITCH, 1.0)),
        ]));
    }

    #[test]
    fn a_hand_wins_over_the_line_and_the_line_over_what_is_stored() {
        let (mut device, mut controls, ..) = automated();
        let level = |device: &mut Automated, place, events: &[TimedEvent]| {
            let mut last = 0.0;
            for (i, events) in [events, &[], &[], &[]].into_iter().enumerate() {
                let (heard, _) = block(device, 512, Some(place + i as f64 * 0.02), events);
                last = heard[511];
            }
            (last * 100.0).round() / 100.0
        };
        assert_eq!(level(&mut device, 0.0, &[set_level(0.3)]), 0.3);
        let flat = Source::Line(line(&[point(0.0, 0.8)], UNIT));
        controls.set(vec![(LEVEL, flat.clone())]).unwrap();
        assert_eq!(level(&mut device, 0.0, &[]), 0.8);
        // The song stores another value meanwhile, and nobody hears it.
        assert_eq!(level(&mut device, 0.0, &[set_level(0.4)]), 0.8);
        controls.set(vec![(LEVEL, Source::Hand(0.1))]).unwrap();
        assert_eq!(level(&mut device, 0.0, &[set_level(0.6)]), 0.1);
        controls.set(vec![(LEVEL, flat)]).unwrap();
        assert_eq!(level(&mut device, 0.0, &[]), 0.8);
        controls.set(vec![]).unwrap();
        assert_eq!(level(&mut device, 0.0, &[]), 0.6);
    }

    #[test]
    fn while_stopped_a_line_has_the_value_of_the_place_to_play_from() {
        let (mut device, mut controls, log, rest) = automated();
        let sweep = line(&[point(0.0, 0.0), point(4.0, 1.0)], UNIT);
        controls.set(vec![(LEVEL, Source::Line(sweep))]).unwrap();
        let last = || match log.lock().unwrap().events.last() {
            Some((_, DeviceEvent::SetParameter { value, .. })) => *value,
            other => panic!("{other:?}"),
        };
        let near = |value: f32| (last() - value).abs() < 1e-4;
        rest.set(2.0);
        block(&mut device, 64, None, &[]);
        assert!(near(0.5), "{}", last());
        rest.set(1.0);
        block(&mut device, 64, None, &[]);
        assert!(near(0.25), "{}", last());
        // While it plays, the place to play from says nothing.
        rest.set(3.9);
        block(&mut device, 1, Some(2.0), &[]);
        // Once it has stopped, it stays there until there is a new place.
        block(&mut device, 64, None, &[]);
        assert!(near(0.5), "{}", last());
        rest.set(3.9);
        block(&mut device, 64, None, &[]);
        assert!(near(0.975), "{}", last());
    }

    #[test]
    fn every_other_event_arrives_on_its_sample_and_so_does_what_a_device_sends() {
        let (mut device, mut controls, log, _) = automated();
        let sweep = line(&[point(0.0, 0.0), point(1.0, 1.0)], UNIT);
        controls.set(vec![(LEVEL, Source::Line(sweep))]).unwrap();
        let on = |frame, key| TimedEvent {
            frame,
            event: DeviceEvent::NoteOn {
                key: NoteKey(key),
                pitch: 60,
                velocity: 1,
            },
        };
        let notes = [on(0, 1), on(63, 2), on(64, 3), on(100, 4), on(256, 5)];
        let (_, sent) = block(&mut device, 256, Some(0.0), &notes);
        assert_eq!(sent, notes);
        // More than there is room for at once.
        let many: Vec<_> = (0..1_000)
            .map(|key| TimedEvent {
                frame: if key < 600 { 5 } else { 256 },
                event: DeviceEvent::NoteOff { key: NoteKey(key) },
            })
            .collect();
        block(&mut device, 256, Some(0.1), &many);
        let log = log.lock().unwrap();
        let others = log.events.iter().filter_map(|(frame, event)| {
            let frame = *frame;
            (!matches!(event, DeviceEvent::SetParameter { .. })).then_some(TimedEvent {
                frame,
                event: *event,
            })
        });
        let many = many.iter().map(|event| TimedEvent {
            frame: event.frame + 256,
            ..*event
        });
        assert!(others.eq(notes.into_iter().chain(many)));
        assert_eq!(log.frames, 512);
        // Each part is told its own time.
        let parts = (log.positions.iter()).filter(|(start, _)| *start < 256);
        for (start, position) in parts.clone() {
            assert!((position - *start as f64 / QUARTER as f64).abs() < 1e-9);
        }
        assert!(parts.count() > 1);
    }

    #[test]
    fn playing_lines_never_uses_the_heap() {
        struct Quiet(Arc<DeviceDescriptor>);
        impl Device for Quiet {
            fn descriptor(&self) -> Arc<DeviceDescriptor> {
                Arc::clone(&self.0)
            }
            fn prepare(&mut self, _: &ProcessConfig) {}
            fn process(&mut self, context: ProcessContext<'_>) {
                context.output.both(|output| output.fill(0.1));
            }
            fn reset(&mut self) {}
            fn latency_samples(&self) -> u32 {
                0
            }
            fn tail(&self) -> Tail {
                Tail::Samples(0)
            }
        }
        let descriptor = automated().0.descriptor();
        let quiet = Box::new(Quiet(descriptor));
        let (mut device, mut controls) = Automated::new(RATE, quiet, Arc::default());
        let sweep = || Source::Line(line(&[point(0.0, 0.0), point(1.0, 1.0)], UNIT));
        let (mut left, mut right) = ([0.0; 512], [0.0; 512]);
        let mut sent = EventBuffer::new(8);
        let time = Arc::new(SongTime::new());
        let (channel, _channel_controls) = Channel::new(RATE, 1.0, 0.0);
        let (mut mixer, mut mix) =
            AutomatedChannel::new(RATE, channel, Arc::clone(&time), Arc::default());
        for i in 0..20 {
            controls.set(vec![(LEVEL, sweep())]).unwrap();
            mix.set(vec![(VOLUME, sweep()), (PAN, sweep())]).unwrap();
            let calls = heap_calls(|| {
                let transport = transport(Some(f64::from(i) * 0.05));
                device.process(ProcessContext {
                    inputs: &[],
                    output: StereoMut {
                        left: &mut left,
                        right: &mut right,
                    },
                    events: &[set_level(0.2)],
                    sent: &mut sent,
                    transport,
                });
                time.begin(transport);
                let output = StereoMut {
                    left: &mut left,
                    right: &mut right,
                };
                mixer.process(&[], output);
            });
            assert_eq!(calls, 0);
        }
        // Nobody takes these, so they pile up until there is no room.
        let sent = (0..100).take_while(|_| controls.set(vec![]).is_ok());
        assert_eq!(sent.count(), WAITING);
    }

    /// Plays a steady sound through a channel, and returns both sides. The song starts at 0 and
    /// jumps back there after `end`.
    fn mixed(sources: Sources, gain: f32, frames: usize, end: usize) -> [Vec<f32>; 2] {
        let time = Arc::new(SongTime::new());
        let (channel, _controls) = Channel::new(RATE, gain, 0.0);
        let rest = Arc::<Rest>::default();
        rest.set(0.0);
        let (mut channel, mut controls) =
            AutomatedChannel::new(RATE, channel, Arc::clone(&time), rest);
        controls.set(sources).unwrap();
        let mut sides = [Vec::new(), Vec::new()];
        let position = |frame: usize| (frame % end) as f64 / QUARTER as f64;
        for start in (0..frames).step_by(256) {
            time.begin(transport(Some(position(start))));
            let jump = end - start % end;
            if jump < 256 {
                time.add(jump, transport(Some(0.0)));
            }
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            let input = Stereo {
                left: &[1.0; 256],
                right: &[1.0; 256],
            };
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            channel.process(&[input], output);
            sides[0].extend(left);
            sides[1].extend(right);
        }
        sides
    }

    fn steepest(sound: &[f32]) -> f32 {
        let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0, f32::max)
    }

    #[test]
    fn a_fader_follows_its_line_without_steps_and_around_a_loop() {
        let decibels = Scale::Number {
            min: -60.0,
            max: 6.0,
            curve: Curve::Linear,
        };
        let fade = line(&[point(0.0, -24.0), point(1.0, 0.0)], decibels);
        let sources = vec![(VOLUME, Source::Line(Arc::clone(&fade)))];
        let [left, right] = mixed(sources.clone(), 0.3, 2 * QUARTER, QUARTER);
        assert_eq!(left, right);
        // From the very first sample on, and not from the volume that the song stores.
        assert!((20.0 * left[0].log10() + 24.0).abs() < 0.1, "{}", left[0]);
        for (i, sample) in left.iter().enumerate().take(QUARTER) {
            let wanted = fade.at((i + 1) as f64 / QUARTER as f64);
            let away = (20.0 * sample.log10() - wanted).abs();
            assert!(away < 0.1, "{away} dB at {i}");
        }
        // The loop jumps back by 24 dB, over 10 ms.
        let after = &left[QUARTER..];
        let wanted = fade.at(500.0 / QUARTER as f64);
        assert!((20.0 * after[499].log10() - wanted).abs() < 0.01);
        assert!(steepest(&left) < 1.0 / 400.0, "{}", steepest(&left));
        // Mute still works.
        let [left, _] = mixed(sources, 0.0, QUARTER, QUARTER);
        assert!(left.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_pan_line_moves_the_sound_across_and_a_hand_holds_it() {
        let sides = Scale::Number {
            min: -1.0,
            max: 1.0,
            curve: Curve::Linear,
        };
        let across = line(&[point(0.0, -1.0), point(1.0, 1.0)], sides);
        let [left, right] = mixed(vec![(PAN, Source::Line(across))], 1.0, QUARTER, 2 * QUARTER);
        assert!(left[0] > 1.0 && right[0] < 0.01, "{} {}", left[0], right[0]);
        assert!(left[QUARTER - 1] < 0.01 && right[QUARTER - 1] > 1.0);
        assert!(steepest(&left) < 0.000_2 && steepest(&right) < 0.000_2);
        let [left, right] = mixed(vec![(PAN, Source::Hand(-1.0))], 1.0, QUARTER, 2 * QUARTER);
        assert!(left.iter().all(|sample| *sample > 1.0));
        assert!(right.iter().all(|sample| sample.abs() < 1e-6));
    }
}
