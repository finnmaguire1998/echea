//! Plays a pattern of notes through an instrument.
//!
//! The song belongs to another thread. It sends whole [`Pattern`]s through
//! [`PlayerControls`], and the player sends old ones back to be freed.

use std::fmt;
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

use crate::conductor::{Beat, ConductorControls, Course, Span};
use crate::cue::{Cue, Cueing, Due, Now};
use crate::device::{
    Device, DeviceDescriptor, DeviceEvent, EventBuffer, NoteControl, NoteKey, ParameterId,
    ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use crate::live::{LIVE_QUEUE, LiveReceiver};
use crate::meter::{Peak, Tap};
use crate::nodes::check_sample_rate;
use crate::note_stage::{NoteStage, StageFull};
use crate::phrase::{self, Phrase, PhrasePlace, Phrasing};
use crate::plan::{Node, Stereo, StereoMut};
use crate::sample::{Recordings, Runs, Sample, free_unused};
use crate::scope::Scope;
pub use crate::slides::PatternSlide;
use crate::slides::Slides;
use crate::song_time::SongTime;
use crate::spsc::{Consumer, Producer, channel};
use crate::swell::{FULL_SWELL, Pedals, Swell, swell_gain};

/// How many messages can wait for the next block.
const MESSAGE_QUEUE: usize = 64;
/// The published position while stopped.
const STOPPED: i64 = -1;
/// A click of a count is still played if it is at most this late.
const LATE_CLICK_SECONDS: f64 = 0.02;
const CLICK_VELOCITY: u8 = 127;
const PREVIEW_SECONDS: f64 = 0.25;
/// How many events a device is given at once, and how many it can send.
const EVENTS: usize = 256;
/// How many live notes can sound at once.
const LIVE_NOTES: usize = 32;
/// How much news of what was played can wait to be read.
const PLAYED_QUEUE: usize = 1024;
/// How much of that room must be free to report a movement. A moving wheel must never push out the end of
/// a note.
const ROOM_FOR_NOTES: usize = 256;
/// A live note cannot be further ahead of its block than this. Only a broken clock
/// would say so.
const MOST_AHEAD_NANOS: u64 = 1_000_000_000;
const SIXTEENTHS_PER_QUARTER: i64 = 4;
/// The tempo before there is a pattern, in quarter notes per minute.
const USUAL_BPM: f64 = 120.0;

/// A note in a [`Pattern`]. Times are in ticks from the start of the song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatternNote {
    /// A MIDI pitch from 0 to 127.
    pub pitch: u8,
    /// A MIDI velocity from 1 to 127.
    pub velocity: u8,
    pub start: i64,
    pub length: i64,
}

/// A movement of a wheel, of pressure or of the swell in a [`Pattern`]. The tick is from the
/// start of the song.
///
/// [`Movement::Pedal`] is refused: the compiler makes notes longer instead. So are
/// [`Movement::Volume`] and [`Movement::Expression`], because [`Movement::Swell`] has both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatternMove {
    pub tick: i64,
    pub movement: Movement,
}

/// Where a pattern has both wheels, and what else moves like them. They start at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wheels {
    /// As in [`Movement::Bend`].
    bend: i16,
    /// As in [`Movement::Wheel`].
    wheel: u8,
    /// As in [`Movement::Pressure`].
    pressure: u8,
    /// As in [`Movement::Swell`].
    swell: u16,
}

impl Default for Wheels {
    fn default() -> Self {
        Self {
            bend: 0,
            wheel: 0,
            pressure: 0,
            swell: FULL_SWELL,
        }
    }
}

impl Wheels {
    fn set(&mut self, movement: Movement) {
        match movement {
            // No pattern has these.
            Movement::Pedal(_) | Movement::Volume(_) | Movement::Expression(_) => {}
            Movement::Bend(place) => self.bend = place,
            Movement::Wheel(place) => self.wheel = place,
            Movement::Pressure(place) => self.pressure = place,
            Movement::Swell(place) => self.swell = place,
        }
    }
}

/// The notes that are under way at a place, by pitch, where 0 means none. And where both wheels
/// are.
#[derive(Clone, Copy)]
pub struct Sounding {
    velocities: [u8; 128],
    wheels: Wheels,
}

impl Default for Sounding {
    /// No notes, and both wheels at rest.
    fn default() -> Self {
        Self {
            velocities: [0; 128],
            wheels: Wheels::default(),
        }
    }
}

impl fmt::Debug for Sounding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.notes()).finish()
    }
}

impl Sounding {
    /// The pitch and velocity of each. Real-time safe.
    fn notes(&self) -> impl Iterator<Item = (u8, u8)> + '_ {
        let notes = (0..).zip(self.velocities);
        notes.filter(|(_, velocity)| *velocity > 0)
    }

    /// Leaves out every pitch that has no bit here. Real-time safe.
    fn keep(&mut self, pitches: u128) {
        for (pitch, velocity) in (0..).zip(&mut self.velocities) {
            if pitches & bit(pitch) == 0 {
                *velocity = 0;
            }
        }
    }
}

/// The notes of a song, how they move by themselves and the movements of its wheels, prepared
/// for the audio thread.
#[derive(Debug)]
pub struct Pattern {
    /// In the order they happen. At the same tick, notes end first, then wheels move, then
    /// notes start, and then they move by themselves.
    events: Vec<Event>,
    slides: Slides,
    /// For each event, a bit for every pitch that ends before it starts again, from
    /// that event on. So the audio thread does not have to search.
    ending: Vec<u128>,
    /// For each event, where both wheels are just before it. One more is for the end. Empty if
    /// they never move.
    wheels: Vec<Wheels>,
    /// Whether the swell ever moves. If not, it is where the pedals were left.
    has_swell: bool,
    /// Notes that end together do so in the order that they started in.
    oldest_first: bool,
    span: Span,
    /// The first event at the start of the part that repeats, or after it.
    repeat_next: usize,
    /// What is under way there.
    repeat_sounding: Sounding,
    samples_per_tick: f64,
    ticks_per_quarter: i64,
    /// The sounds of the timeline, if its track has them instead of notes.
    runs: Option<Runs>,
}

#[derive(Clone, Copy, Debug)]
struct Event {
    tick: i64,
    what: What,
}

/// In the order that these happen at the same tick.
#[derive(Clone, Copy, Debug)]
enum What {
    End {
        pitch: u8,
    },
    Move(Movement),
    Start {
        pitch: u8,
        velocity: u8,
    },
    /// A place in [`Pattern::slides`].
    Slide(u32),
}

impl Event {
    fn order(&self) -> (i64, u8) {
        let first = match self.what {
            What::End { .. } => 0,
            What::Move(_) => 1,
            What::Start { .. } => 2,
            What::Slide(_) => 3,
        };
        (self.tick, first)
    }
}

/// Why notes cannot be played as a [`Pattern`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatternError {
    /// The song or its loop lasts less than one sample, the loop is not inside the song, or a
    /// time is not a positive number.
    BadTiming,
    /// A note does not fit in the song.
    OutsideSong,
    /// A pitch above 127, or a velocity outside 1 to 127.
    OutsideMidi,
    /// Two notes of one pitch overlap.
    Overlap,
    /// A movement does not fit in the song, is out of range, or is of a pedal.
    BadMove,
    /// A movement of a single note does not fit in the song or is out of range.
    BadSlide,
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadTiming => "the loop is too short, or its timing makes no sense",
            Self::OutsideSong => "a note does not fit in the song",
            Self::OutsideMidi => "a note's pitch or velocity is out of range",
            Self::Overlap => "two notes of the same pitch overlap",
            Self::BadMove => "a wheel cannot move like that",
            Self::BadSlide => "a note cannot move like that",
        })
    }
}

impl std::error::Error for PatternError {}

impl Pattern {
    /// Notes between 0 and `end`, in ticks from the start of the song. Playing stops at `end`.
    /// With `repeat`, whoever reaches the end of that range goes back to its start. Someone who
    /// starts after it plays on to `end`.
    ///
    /// Every note is released at the end of the range. A note that is under way at its start
    /// is heard from there, if at least a sixteenth of it is left.
    pub fn new(
        notes: &[PatternNote],
        end: i64,
        repeat: Option<Range<i64>>,
        samples_per_tick: f64,
        ticks_per_quarter: i64,
    ) -> Result<Pattern, PatternError> {
        let span = Span::new(end, repeat).ok_or(PatternError::BadTiming)?;
        let shortest = span.repeat().map_or(end, |repeat| repeat.length());
        let sensible = samples_per_tick > 0.0
            && (end as f64 * samples_per_tick).is_finite()
            && shortest as f64 * samples_per_tick >= 1.0
            && ticks_per_quarter > 0;
        if !sensible {
            return Err(PatternError::BadTiming);
        }
        let mut events = Vec::with_capacity(notes.len() * 2);
        for note in notes {
            let fits = note.start >= 0
                && note.length > 0
                && note.length <= end
                && note.start <= end - note.length;
            if !fits {
                return Err(PatternError::OutsideSong);
            }
            if note.pitch > 127 || !(1..=127).contains(&note.velocity) {
                return Err(PatternError::OutsideMidi);
            }
            events.push(Event {
                tick: note.start,
                what: What::Start {
                    pitch: note.pitch,
                    velocity: note.velocity,
                },
            });
            events.push(Event {
                tick: note.start + note.length,
                what: What::End { pitch: note.pitch },
            });
        }
        let mut in_order: Vec<_> = notes.iter().collect();
        in_order.sort_by_key(|note| (note.pitch, note.start));
        let overlap = in_order.windows(2).any(|pair| {
            // The notes fit in the song, so this cannot overflow.
            pair[0].pitch == pair[1].pitch && pair[0].start + pair[0].length > pair[1].start
        });
        if overlap {
            return Err(PatternError::Overlap);
        }
        events.sort_by_key(Event::order);
        let mut pattern = Self {
            events,
            slides: Slides::default(),
            ending: Vec::new(),
            wheels: Vec::new(),
            has_swell: false,
            oldest_first: false,
            span,
            repeat_next: 0,
            repeat_sounding: Sounding::default(),
            samples_per_tick,
            ticks_per_quarter,
            runs: None,
        };
        pattern.prepare();
        Ok(pattern)
    }

    /// Adds movements to a pattern that has none. Where a wheel moves twice on one tick, the
    /// last one counts.
    pub fn with_moves(mut self, moves: &[PatternMove]) -> Result<Pattern, PatternError> {
        let fits = |new: &PatternMove| {
            (0..=self.span.end()).contains(&new.tick)
                && new.movement.is_for_pattern()
                && new.movement == new.movement.limited()
        };
        if !moves.iter().all(fits) {
            return Err(PatternError::BadMove);
        }
        if moves.is_empty() {
            return Ok(self);
        }
        self.events.extend(moves.iter().map(|new| Event {
            tick: new.tick,
            what: What::Move(new.movement),
        }));
        self.events.sort_by_key(Event::order);
        self.prepare();
        Ok(self)
    }

    /// Adds how single notes move, to a pattern where none does. Each slide must be within its
    /// note, and those of one control must not overlap.
    pub fn with_slides(mut self, slides: &[PatternSlide]) -> Result<Pattern, PatternError> {
        if !slides.iter().all(|slide| slide.fits(self.span.end())) {
            return Err(PatternError::BadSlide);
        }
        if slides.is_empty() {
            return Ok(self);
        }
        self.slides = Slides::new(slides);
        let places = (0..).zip(self.slides.iter());
        self.events.extend(places.map(|(place, slide)| Event {
            tick: slide.tick,
            what: What::Slide(place),
        }));
        self.events.sort_by_key(Event::order);
        self.prepare();
        Ok(self)
    }

    /// Adds the sounds of a track that has them instead of notes. Their places must be for the
    /// pattern's tempo.
    pub fn with_runs(mut self, runs: Runs) -> Pattern {
        self.runs = Some(runs);
        self
    }

    /// Notes that end together do so in the order that they started in. A pattern whose notes
    /// were made longer by the pedal needs this. Otherwise, a synth that plays one note at a
    /// time would slide back through the old ones as they end.
    pub fn ending_oldest_first(mut self) -> Pattern {
        self.oldest_first = true;
        // Where the note of each pitch started.
        let mut starts = [0; 128];
        let events = self.events.iter().enumerate();
        let mut in_order: Vec<_> = events
            .map(|(place, event)| {
                let since = match event.what {
                    What::Start { pitch, .. } => {
                        starts[usize::from(pitch)] = place;
                        0
                    }
                    What::End { pitch } => starts[usize::from(pitch)],
                    What::Move(_) | What::Slide(_) => 0,
                };
                (event.order(), since, *event)
            })
            .collect();
        in_order.sort_by_key(|(order, since, _)| (*order, *since));
        self.events = in_order.into_iter().map(|(.., event)| event).collect();
        self.prepare();
        self
    }

    /// Works out from the events what the audio thread should not have to search for.
    fn prepare(&mut self) {
        self.ending = vec![0; self.events.len()];
        let mut bits = 0;
        for (event, ending) in self.events.iter().zip(&mut self.ending).rev() {
            match event.what {
                What::Start { pitch, .. } => bits &= !bit(pitch),
                What::End { pitch } => bits |= bit(pitch),
                What::Move(_) | What::Slide(_) => {}
            }
            *ending = bits;
        }
        self.wheels.clear();
        let swells = |event: &Event| matches!(event.what, What::Move(Movement::Swell(_)));
        self.has_swell = self.events.iter().any(swells);
        let moves = |event: &Event| matches!(event.what, What::Move(_));
        if self.events.iter().any(moves) {
            let mut now = Wheels::default();
            self.wheels.reserve_exact(self.events.len() + 1);
            self.wheels.push(now);
            for event in &self.events {
                if let What::Move(movement) = event.what {
                    now.set(movement);
                }
                self.wheels.push(now);
            }
        }
        if let Some(repeat) = self.span.repeat() {
            self.repeat_next = self.first_at(repeat.start);
            self.repeat_sounding = self.sounding_at(repeat.start);
        }
    }

    /// The first event here or later.
    fn first_at(&self, tick: i64) -> usize {
        self.events.partition_point(|event| event.tick < tick)
    }

    /// The notes that began before this place and that someone who starts here should hear.
    /// That needs at least a sixteenth of them to be left, before they end or the song jumps
    /// back or stops. Also where the wheels are, with what they do at this very place. Not for
    /// the audio thread.
    pub fn sounding_at(&self, tick: i64) -> Sounding {
        let (past, coming) = self.events.split_at(self.first_at(tick));
        let mut under_way = Sounding::default();
        for event in past {
            match event.what {
                What::Start { pitch, velocity } => {
                    under_way.velocities[usize::from(pitch)] = velocity;
                }
                What::End { pitch } => under_way.velocities[usize::from(pitch)] = 0,
                What::Move(_) | What::Slide(_) => {}
            }
        }
        // Until something else is known, a note goes on for ever.
        let mut ends = [i64::MAX; 128];
        for event in coming.iter().rev() {
            // The last one here is the next to happen.
            if let What::Start { pitch, .. } | What::End { pitch } = event.what {
                ends[usize::from(pitch)] = event.tick;
            }
        }
        let edge = self.span.edge_after(tick);
        for (velocity, end) in under_way.velocities.iter_mut().zip(ends) {
            let left = end.min(edge).saturating_sub(tick);
            if left.saturating_mul(SIXTEENTHS_PER_QUARTER) < self.ticks_per_quarter {
                *velocity = 0;
            }
        }
        let after = coming.partition_point(|event| event.tick <= tick);
        under_way.wheels = self.wheels(past.len() + after);
        under_way
    }

    /// Where both wheels are, if `next` is the next event of all. Real-time safe.
    fn wheels(&self, next: usize) -> Wheels {
        self.wheels.get(next).copied().unwrap_or_default()
    }

    /// The pitches whose next event is an end, if `next` is the next event of all.
    /// Real-time safe.
    fn ending(&self, next: usize) -> u128 {
        self.ending.get(next).copied().unwrap_or(0)
    }
}

/// Identifies one press of a key, chosen by the sender. It must not reuse one that is
/// still down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LiveKey(pub u64);

impl LiveKey {
    /// Set in the key of a note that was played with Shift, which joins or leaves the chord
    /// that a note device keeps going, instead of starting a new one. The pedal does the
    /// same for every note.
    pub const JOINS: u64 = 1 << 62;

    /// Set in the key of a note that goes straight to the instrument, such as one held with
    /// the pointer to hear it. No note device takes it, and it does not rub anything out.
    pub const DIRECT: u64 = 1 << 61;
}

/// Something done on a keyboard. The time is when it happened, in nanoseconds on the
/// clock that [`BlockClock::set`] uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveNote {
    pub key: LiveKey,
    pub time_nanos: u64,
    pub action: LiveAction,
}

impl LiveNote {
    /// With its pitch and velocity in range. Real-time safe.
    pub(crate) fn limited(self) -> Self {
        let action = match self.action {
            LiveAction::Start { pitch, velocity } => LiveAction::Start {
                pitch: pitch.min(127),
                velocity: velocity.clamp(1, 127),
            },
            LiveAction::End => LiveAction::End,
            LiveAction::Press(pressure) => LiveAction::Press(pressure.min(Movement::HIGHEST)),
            LiveAction::Move(movement) => LiveAction::Move(movement.limited()),
        };
        Self { action, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveAction {
    /// Pitch 0 to 127, velocity 1 to 127. Other values are limited to these.
    Start {
        pitch: u8,
        velocity: u8,
    },
    End,
    /// How hard this one key is pressed now, from 0 to 127. Ignored if it is not down.
    Press(u8),
    /// Moves a pedal or a wheel, or presses the whole keyboard, for every note of the player.
    /// `LiveNote::key` is any key of the keyboard that it came from.
    Move(Movement),
}

/// What a pedal or a wheel moved to, or how hard a keyboard is pressed. Other values are
/// limited to these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    /// Whether it is down.
    Pedal(bool),
    /// From -8192 to 8191, where 0 is the centre.
    Bend(i16),
    /// The modulation wheel, from 0 to 127.
    Wheel(u8),
    /// How hard the whole keyboard is pressed after its keys are down, from 0 to 127. With no
    /// live key down, it is always 0.
    Pressure(u8),
    /// The volume pedal, from 0, which is silent, to 127, which is full level. It stays where it
    /// was left. [`Played`] has the swell instead.
    Volume(u8),
    /// The expression pedal. The same.
    Expression(u8),
    /// Both of those together, which is one times the other, up to [`FULL_SWELL`]. Only for a
    /// pattern, and for news of what was played.
    Swell(u16),
}

impl Movement {
    const LOWEST_BEND: i16 = -8192;
    const HIGHEST_BEND: i16 = 8191;
    const HIGHEST: u8 = 127;

    fn limited(self) -> Self {
        match self {
            Self::Pedal(_) => self,
            Self::Bend(place) => Self::Bend(place.clamp(Self::LOWEST_BEND, Self::HIGHEST_BEND)),
            Self::Wheel(place) => Self::Wheel(place.min(Self::HIGHEST)),
            Self::Pressure(place) => Self::Pressure(place.min(Self::HIGHEST)),
            Self::Volume(place) => Self::Volume(place.min(Self::HIGHEST)),
            Self::Expression(place) => Self::Expression(place.min(Self::HIGHEST)),
            Self::Swell(place) => Self::Swell(place.min(FULL_SWELL)),
        }
    }

    /// Whether a [`Pattern`] can have it.
    fn is_for_pattern(self) -> bool {
        match self {
            Self::Pedal(_) | Self::Volume(_) | Self::Expression(_) => false,
            Self::Bend(_) | Self::Wheel(_) | Self::Pressure(_) | Self::Swell(_) => true,
        }
    }

    /// What a device is told about it. `None` for the pedals, which only the player knows of.
    fn event(self) -> Option<DeviceEvent> {
        match self {
            Self::Pedal(_) | Self::Volume(_) | Self::Expression(_) | Self::Swell(_) => None,
            Self::Bend(place) => {
                // Each side has its own length, so that both ends reach the full range.
                let end = if place < 0 {
                    -f32::from(Self::LOWEST_BEND)
                } else {
                    f32::from(Self::HIGHEST_BEND)
                };
                let amount = f32::from(place) / end;
                Some(DeviceEvent::Bend { amount })
            }
            Self::Wheel(place) => {
                let amount = f32::from(place) / f32::from(Self::HIGHEST);
                Some(DeviceEvent::Wheel { amount })
            }
            Self::Pressure(place) => {
                let amount = f32::from(place) / f32::from(Self::HIGHEST);
                Some(DeviceEvent::Pressure { amount })
            }
        }
    }

    /// Whether it is where it goes back to when nobody touches it. The volume and expression
    /// pedals stay where they are left, so this is never true for them. Real-time safe.
    pub(crate) fn is_rest(self) -> bool {
        matches!(
            self,
            Self::Pedal(false) | Self::Bend(0) | Self::Wheel(0) | Self::Pressure(0)
        )
    }
}

/// Where in the music something was heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Ticks from the start of the song.
    pub tick: i64,
    /// Ticks since the song started to play, from 0. It never goes back until the next Play.
    /// During a [count](PlayerControls::count_in) it is below 0, and `tick` is where the song
    /// will start.
    pub total: i64,
    /// How many times it has gone back to the start of the loop since Play.
    pub pass: i64,
}

/// News of what was played, for recording it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Played {
    /// `place` is `None` if the song was not playing. A note ends when its key comes up,
    /// even if the pedal still holds it. If much news waits to be read, movements are left
    /// out.
    Note {
        note: LiveNote,
        place: Option<Place>,
    },
    /// The song stopped, reached its end, or was started again.
    Stopped { place: Place },
}

/// Tells the player when each block will be heard. Real-time safe.
///
/// Like the [`Player`], **never drop this on the audio thread**.
pub struct BlockClock {
    nanos: Arc<AtomicU64>,
}

impl BlockClock {
    pub(crate) fn new(nanos: Arc<AtomicU64>) -> Self {
        Self { nanos }
    }

    /// Call this before each block, with the time at which its first sample will be
    /// heard. A time of 0 means that nobody knows.
    pub fn set(&self, nanos: u64) {
        // Relaxed: this value stands alone.
        self.nanos.store(nanos, Ordering::Relaxed);
    }
}

/// The clicks of a count. They fall on the beats of the song, as if it had already begun, and
/// each is a note that ends at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clicks {
    /// How many ticks apart they are. At least 1.
    pub every: i64,
    /// The pitches, which come round again after `length` clicks. The first of them is at the
    /// start of the song.
    pub pitches: [u8; Clicks::MOST],
    /// How many of those are used, from 1 to [`Clicks::MOST`].
    pub length: usize,
}

impl Clicks {
    pub const MOST: usize = 16;

    /// The pitch of the click at this place.
    fn pitch(&self, tick: i64) -> Option<u8> {
        let nth = tick.div_euclid(self.every.max(1));
        let nth = nth.rem_euclid(i64::try_from(self.length).ok()?.max(1));
        self.pitches.get(usize::try_from(nth).ok()?).copied()
    }
}

/// The time before the song starts.
struct Count {
    /// What starts with the song.
    sounding: Sounding,
    /// With the place of the next one.
    clicks: Option<(Clicks, i64)>,
}

enum Message {
    Pattern(Box<Pattern>),
    Play {
        from: i64,
        sounding: Sounding,
        /// How many ticks to wait before that.
        count: i64,
        clicks: Option<Clicks>,
    },
    Join,
    /// Waits for the conductor to start, which it does on a live note.
    Wait(Sounding),
    Stop,
    Preview {
        pitch: u8,
        velocity: u8,
    },
    /// Takes the place of any other.
    Phrase(Phrasing),
    /// How many samples a step of it lasts.
    PhraseSpeed(f64),
    StopPhrase,
    Live(LiveNote),
    /// Whether live notes rub out from here on, in place of sounding.
    Rubbing(bool),
    EndLive {
        first: u64,
        last: u64,
        time_nanos: u64,
        /// Then the queue goes back too.
        stop_listening: bool,
    },
    Listen(LiveReceiver),
    Cue(Cue),
    Parameter {
        id: ParameterId,
        value: f32,
    },
    SwitchNotes(bool),
    NoteParameter {
        id: ParameterId,
        value: f32,
    },
    Sample(Option<Sample>),
    Recordings(Option<Recordings>),
}

/// The player has not kept up, or is not running. Try again later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerBusy;

impl fmt::Display for PlayerBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the player is not keeping up")
    }
}

impl std::error::Error for PlayerBusy {}

/// Controls a [`Player`] from another thread. Everything takes effect at the start
/// of the player's next block, in the order it was sent.
///
/// If the player has a conductor, everything waits for
/// [`commit`](ConductorControls::commit) first, except live notes, previews, phrases and controls.
/// Those only wait for what was sent before them.
pub struct PlayerControls {
    /// Each with the commit it belongs to, or 0 if it needs none.
    messages: Producer<(u64, Message)>,
    beat: Option<Arc<Beat>>,
    old: Consumer<Box<Pattern>>,
    old_queues: Consumer<LiveReceiver>,
    played: Consumer<Played>,
    position: Arc<AtomicI64>,
    descriptor: Arc<DeviceDescriptor>,
    /// Of the note device.
    note_descriptor: Option<Arc<DeviceDescriptor>>,
    latency: u32,
    /// The sound of the device.
    level: Arc<Tap>,
    /// Where the device sends its sound for a picture, if it does.
    scope: Option<Arc<Scope>>,
    /// Whether the last cue has started.
    cue_started: Arc<AtomicBool>,
    /// The last phrase that was sent.
    phrase: Option<SentPhrase>,
    /// See [`phrase::news`].
    phrase_news: Arc<AtomicU64>,
}

/// What a player was told about a phrase.
struct SentPhrase {
    id: u32,
    /// The first note to play.
    from: usize,
    samples_per_step: f64,
    stopped: bool,
}

impl PlayerControls {
    /// Whether to measure the sound of the device, for [`take_peak`](Self::take_peak). Never
    /// busy.
    pub fn watch(&self, on: bool) {
        self.level.watch(on);
    }

    /// The highest level of the device since the last call, while watched. Never busy.
    pub fn take_peak(&self) -> Peak {
        self.level.take()
    }

    /// Where the device sends its sound for a picture. `None` if it never does.
    pub fn scope(&self) -> Option<&Arc<Scope>> {
        self.scope.as_ref()
    }

    /// Changes the notes, the movements, the end, the loop or the tempo. While playing, the
    /// place in the song stays the same.
    pub fn set_pattern(&mut self, pattern: Pattern) -> Result<(), PlayerBusy> {
        self.collect_garbage();
        self.send(Message::Pattern(Box::new(pattern)))
    }

    /// Plays from here, in ticks from the start of the song. `sounding` is what
    /// [`Pattern::sounding_at`] says about this place. With a conductor, that must be told of
    /// the same tick in the same commit.
    pub fn play_from(&mut self, tick: i64, sounding: Sounding) -> Result<(), PlayerBusy> {
        self.count_in(tick, sounding, 0, None)
    }

    /// The same, after a count that lasts as long as `count` ticks. Until then the pattern and
    /// the effects wait, as while the song is stopped, but live notes are heard. A conductor
    /// must be told of the same count. With `clicks`, this player plays them during the count.
    pub fn count_in(
        &mut self,
        tick: i64,
        sounding: Sounding,
        count: i64,
        clicks: Option<Clicks>,
    ) -> Result<(), PlayerBusy> {
        self.send(Message::Play {
            from: tick.max(0),
            sounding,
            count: count.max(0),
            clicks: clicks
                .filter(|clicks| clicks.every > 0 && (1..=Clicks::MOST).contains(&clicks.length)),
        })
    }

    /// Starts at the place that the rest of the song has reached. For a track that is added
    /// while playing. Notes that have already started there are left out. Without a
    /// conductor, there is nothing to join, so it plays from the start.
    pub fn join(&mut self) -> Result<(), PlayerBusy> {
        self.send(Message::Join)
    }

    /// Stops, and starts when the conductor does, which was told to
    /// [wait for a note](crate::conductor::ConductorControls::start_on_note) in the same
    /// commit. `sounding` is as for [`play_from`](Self::play_from). Without a conductor, this
    /// only stops.
    pub fn wait_from(&mut self, sounding: Sounding) -> Result<(), PlayerBusy> {
        self.send(Message::Wait(sounding))
    }

    /// Releases every note of the pattern, and puts back its wheels.
    pub fn stop(&mut self) -> Result<(), PlayerBusy> {
        self.send(Message::Stop)
    }

    /// Plays one short note, whether or not the pattern is playing. It replaces
    /// the last preview.
    pub fn preview(&mut self, pitch: u8, velocity: u8) -> Result<(), PlayerBusy> {
        self.send_now(Message::Preview {
            pitch: pitch.min(127),
            velocity: velocity.min(127),
        })
    }

    /// Plays a phrase from this note on, whether or not the pattern is playing. It replaces the
    /// last phrase.
    pub fn play_phrase(
        &mut self,
        phrase: Phrase,
        from: usize,
        samples_per_step: f64,
    ) -> Result<(), PlayerBusy> {
        // Every id differs from the last, so old news is never taken for new.
        let id = self.phrase.as_ref().map_or(1, |p| p.id.wrapping_add(1));
        let phrasing = Phrasing::new(id, phrase, from, samples_per_step);
        self.send_now(Message::Phrase(phrasing))?;
        self.phrase = Some(SentPhrase {
            id,
            from,
            samples_per_step,
            stopped: false,
        });
        Ok(())
    }

    /// Changes the speed of the phrase from the next block on, if one plays.
    pub fn set_phrase_speed(&mut self, samples_per_step: f64) -> Result<(), PlayerBusy> {
        let playing = self.phrase.as_ref().filter(|phrase| !phrase.stopped);
        if playing.is_none_or(|phrase| phrase.samples_per_step == samples_per_step) {
            return Ok(());
        }
        self.send_now(Message::PhraseSpeed(samples_per_step))?;
        if let Some(phrase) = &mut self.phrase {
            phrase.samples_per_step = samples_per_step;
        }
        Ok(())
    }

    /// Ends the notes of the phrase, and plays no more of it. To carry on,
    /// [play it](Self::play_phrase) from its next note.
    pub fn stop_phrase(&mut self) -> Result<(), PlayerBusy> {
        if self.phrase.as_ref().is_none_or(|phrase| phrase.stopped) {
            return Ok(());
        }
        self.send_now(Message::StopPhrase)?;
        if let Some(phrase) = &mut self.phrase {
            phrase.stopped = true;
        }
        Ok(())
    }

    /// How far the last phrase has got, if there was one.
    pub fn phrase_place(&self) -> Option<PhrasePlace> {
        let sent = self.phrase.as_ref()?;
        // Relaxed: this value stands alone.
        let news = self.phrase_news.load(Ordering::Relaxed);
        // The player may not have begun it yet.
        Some(phrase::read_news(news, sent.id).unwrap_or(PhrasePlace {
            next: sent.from,
            ended: false,
        }))
    }

    /// Plays a sound by itself, in time with the pattern if it asks for that. It replaces the
    /// last cue, if that still waits or repeats.
    pub fn cue(&mut self, cue: Cue) -> Result<(), PlayerBusy> {
        // Relaxed: this value stands alone. An older cue may still set it, which only matters
        // to someone who sends several.
        self.cue_started.store(false, Ordering::Relaxed);
        self.send_now(Message::Cue(cue))
    }

    /// Whether the last cue has been heard, or at least its first sample.
    pub fn cue_started(&self) -> bool {
        // Relaxed: this value stands alone.
        self.cue_started.load(Ordering::Relaxed)
    }

    /// Starts or ends a live note, or moves the pedal or a wheel, whether or not the song is
    /// playing. The pedal holds live notes whose key came up. There is room for 32 notes at
    /// once: another one ends the oldest that only the pedal holds, or is ignored if there is
    /// none.
    pub fn play_live(&mut self, note: LiveNote) -> Result<(), PlayerBusy> {
        let starts = matches!(note.action, LiveAction::Start { .. });
        self.send_now(Message::Live(note.limited()))?;
        if starts && let Some(beat) = &self.beat {
            beat.note_started();
        }
        Ok(())
    }

    /// While this is on, a live note that starts makes no sound. It rubs out instead: the
    /// pattern's notes of its pitch are left out until its key comes up, and the pedal does
    /// not hold it. It is reported as any other. Turning this off lets the pattern be heard
    /// again, even while such a key is still down.
    pub fn set_rubbing(&mut self, on: bool) -> Result<(), PlayerBusy> {
        self.send_now(Message::Rubbing(on))
    }

    /// Ends every live note with a key in this range that was sent before now, and reports
    /// each `End` with this time. That includes notes from the queue that the player
    /// [listens](Self::listen) to, and those that only the pedal holds. If the pedal or a
    /// wheel was last moved with a key in this range, it goes back to rest.
    pub fn end_live(
        &mut self,
        keys: RangeInclusive<u64>,
        time_nanos: u64,
    ) -> Result<(), PlayerBusy> {
        let (first, last) = keys.into_inner();
        self.send_now(Message::EndLive {
            first,
            last,
            time_nanos,
            stop_listening: false,
        })
    }

    /// Also plays the notes from this queue, from the next block on. If this fails, the
    /// queue goes back to its keeper.
    pub fn listen(&mut self, notes: LiveReceiver) -> Result<(), PlayerBusy> {
        self.send_now(Message::Listen(notes))
    }

    /// Gives the queue back to its keeper, for another player. First this ends the notes
    /// with these keys, as [`end_live`](Self::end_live) does. The queue is back at the next
    /// [`collect_garbage`](Self::collect_garbage) after the player has done so.
    pub fn stop_listening(
        &mut self,
        keys: RangeInclusive<u64>,
        time_nanos: u64,
    ) -> Result<(), PlayerBusy> {
        let (first, last) = keys.into_inner();
        self.send_now(Message::EndLive {
            first,
            last,
            time_nanos,
            stop_listening: true,
        })
    }

    /// What was played since the last call, in order. If nobody asks for a long time,
    /// the newest is lost.
    pub fn next_played(&mut self) -> Option<Played> {
        self.played.pop()
    }

    /// The device's description, for drawing its controls.
    pub fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    /// How late the device's sound comes out. It never changes.
    pub fn latency_samples(&self) -> u32 {
        self.latency
    }

    /// Takes effect at the start of the next block, limited to what the parameter
    /// allows. This ignores a parameter that the device does not have, and a value
    /// that is not a number.
    pub fn set_parameter(&mut self, id: ParameterId, value: f32) -> Result<(), PlayerBusy> {
        let mut parameters = self.descriptor.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id == id);
        match parameter.and_then(|parameter| parameter.limit(value)) {
            Some(value) => self.send_now(Message::Parameter { id, value }),
            None => Ok(()),
        }
    }

    /// The description of the [note device](crate::note_stage), if there is one.
    pub fn note_descriptor(&self) -> Option<&DeviceDescriptor> {
        self.note_descriptor.as_deref()
    }

    /// Switches the note device, from the start of the next block. Once it is on, it also plays
    /// the keys that are down. When it goes off, every note that it plays ends.
    pub fn switch_notes(&mut self, on: bool) -> Result<(), PlayerBusy> {
        self.send_now(Message::SwitchNotes(on))
    }

    /// As [`set_parameter`](Self::set_parameter), for the note device.
    pub fn set_note_parameter(&mut self, id: ParameterId, value: f32) -> Result<(), PlayerBusy> {
        let descriptor = self.note_descriptor.iter();
        let mut parameters = descriptor.flat_map(|device| &device.parameters);
        let parameter = parameters.find(|parameter| parameter.id == id);
        match parameter.and_then(|parameter| parameter.limit(value)) {
            Some(value) => self.send_now(Message::NoteParameter { id, value }),
            None => Ok(()),
        }
    }

    /// Gives the device a sound to play, or takes it away. Takes effect as
    /// [`set_parameter`](Self::set_parameter) does.
    pub fn set_sample(&mut self, sample: Option<Sample>) -> Result<(), PlayerBusy> {
        self.collect_garbage();
        self.send_now(Message::Sample(sample))
    }

    /// As [`set_sample`](Self::set_sample), for an instrument made of many recordings.
    pub fn set_recordings(&mut self, recordings: Option<Recordings>) -> Result<(), PlayerBusy> {
        self.collect_garbage();
        self.send_now(Message::Recordings(recordings))
    }

    /// Where the song is, in ticks from its start, or `None` while stopped.
    pub fn position(&self) -> Option<i64> {
        // Relaxed: this value stands alone.
        let position = self.position.load(Ordering::Relaxed);
        (position != STOPPED).then_some(position)
    }

    /// Frees patterns and sounds that are no longer used, and gives back queues.
    pub fn collect_garbage(&mut self) {
        while self.old.pop().is_some() {}
        while self.old_queues.pop().is_some() {}
        free_unused();
    }

    /// Whether this many more messages can be sent now.
    pub fn has_room(&self, messages: usize) -> bool {
        self.messages.has_room(messages)
    }

    /// Sends a message that waits for the next commit, if there is a conductor.
    fn send(&mut self, message: Message) -> Result<(), PlayerBusy> {
        let commit = self.beat.as_ref().map_or(0, |beat| beat.next_commit());
        self.messages
            .push((commit, message))
            .map_err(|_| PlayerBusy)
    }

    /// Sends a message that needs no commit.
    fn send_now(&mut self, message: Message) -> Result<(), PlayerBusy> {
        self.messages.push((0, message)).map_err(|_| PlayerBusy)
    }
}

/// Plays a [`Pattern`] on a [`Device`]. It is silent until told to play.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct Player {
    device: Box<dyn Device>,
    /// What happens in the samples that the device has not rendered yet.
    events: EventBuffer,
    /// Notes from the instrument itself. Nothing receives them.
    sent: EventBuffer,
    /// Changes notes before the device gets them. Previews, phrases, cues and clicks go past it.
    notes: Option<NoteStage>,
    sample_rate: f64,
    messages: Consumer<(u64, Message)>,
    /// A message that belongs to a later commit.
    waiting: Option<(u64, Message)>,
    beat: Option<Arc<Beat>>,
    old: Producer<Box<Pattern>>,
    /// An old pattern that has not been sent back yet, because the queue was full.
    retired: Option<Box<Pattern>>,
    pattern: Option<Box<Pattern>>,
    /// Set while playing.
    clock: Option<Clock>,
    /// Set until the song starts, if there is a count before it.
    /// What starts once the conductor stops waiting.
    waits: Option<Sounding>,
    count: Option<Count>,
    /// The pitches the pattern is holding, one bit each.
    held: u128,
    /// The key of each note that `held` marks.
    held_keys: [NoteKey; 128],
    /// Which of them were told to move by themselves, one bit each, for each control in the
    /// order of [`NoteControl::ALL`].
    slid: [u128; NoteControl::ALL.len()],
    /// Notes of the pattern that end together do so in the order that they started in.
    oldest_first: bool,
    /// For the next note.
    next_key: u32,
    preview: Option<Preview>,
    /// A sound that waits for its time, or repeats.
    cue: Option<Cueing>,
    cue_started: Arc<AtomicBool>,
    phrase: Option<Phrasing>,
    phrase_news: Arc<AtomicU64>,
    /// How many samples a preview lasts.
    preview_samples: usize,
    /// The live notes that are down, or that the pedal holds.
    live: [Option<LiveSlot>; LIVE_NOTES],
    /// Live notes that start now rub out in place of sounding.
    rubbing: bool,
    /// Who holds the pedal down.
    pedal: Option<LiveKey>,
    /// The last live key that the note device was told of.
    noted: Option<LiveKey>,
    /// Who moved each wheel away from rest. While someone has, the device follows them.
    /// Otherwise it follows the pattern.
    bend: Option<LiveKey>,
    wheel: Option<LiveKey>,
    /// The same for who presses the keyboard.
    pressure: Option<LiveKey>,
    /// Where the pattern has both wheels now. At rest while stopped.
    wheels: Wheels,
    /// Where the volume and expression pedals were left.
    pedals: Arc<Pedals>,
    /// One of them moved since the song last started or stopped, so the sound follows them, and
    /// not the pattern.
    follows_pedals: bool,
    /// Where the sound goes, as in [`Movement::Swell`].
    swell_place: u16,
    swell: Swell,
    /// How long the current block is.
    block: usize,
    /// Where more live notes come from, such as MIDI keyboards.
    queue: Option<LiveReceiver>,
    /// How many of its notes can still be read in this block, so that a flood of them
    /// cannot hold up the sound.
    queue_left: usize,
    old_queues: Producer<LiveReceiver>,
    played: Producer<Played>,
    block_nanos: Arc<AtomicU64>,
    position: Arc<AtomicI64>,
    song_time: Arc<SongTime>,
    /// The sound of the device.
    level: Arc<Tap>,
}

/// A live note that sounds.
#[derive(Clone, Copy)]
struct LiveSlot {
    key: LiveKey,
    /// This ends it.
    note: NoteKey,
    /// Its key is up, and only the pedal holds it.
    sustained: bool,
    /// It was never started on the device. Instead, the pattern's notes of this pitch are
    /// left out while its key is down.
    rubs: Option<u8>,
    /// Its own key is pressed harder than at rest.
    pressed: bool,
}

struct Preview {
    key: NoteKey,
    samples_left: usize,
}

/// The part of a block that the device has not rendered yet.
struct Rest<'a> {
    output: StereoMut<'a>,
    /// How far the player has got in it. Events up to here are in its list.
    done: usize,
}

/// Where the player is in its pattern.
struct Clock {
    course: Course,
    /// The furthest place that was reported, in ticks since Play.
    reported: f64,
    /// The next event in the pattern. After the last one, this is how many there are.
    next: usize,
}

impl Clock {
    /// Carries on from a place. Anything that should have started before is left out.
    fn at(course: Course, pattern: Option<&Pattern>) -> Self {
        let mut clock = Self {
            course,
            reported: course.total(),
            next: 0,
        };
        if let Some(pattern) = pattern {
            clock.find_next(pattern);
        }
        clock
    }

    fn find_next(&mut self, pattern: &Pattern) {
        let past = |event: &Event| self.course.is_past(event.tick);
        self.next = pattern.events.partition_point(past);
    }

    /// The place this many samples from now, which may be negative.
    fn place(&mut self, pattern: Option<&Pattern>, samples: f64) -> Place {
        // The time stands still without a pattern.
        let Some(pattern) = pattern else {
            return Place {
                tick: self.course.from(),
                total: self.course.total().round() as i64,
                pass: 0,
            };
        };
        let total = self.course.total() + samples / self.course.samples_per_tick();
        // A note may have been played before a change of tempo, and is placed as if
        // it came after. That must not take the total back. Nor is there anything
        // before Play, which is where this starts.
        let total = total.max(self.reported);
        self.reported = total;
        self.course.place(total, &pattern.span)
    }
}

fn bit(pitch: u8) -> u128 {
    1 << (pitch & 127)
}

impl Player {
    /// Creates a player and its controls, and prepares the device. The sample rate is
    /// in hertz. Never ask the player for more than `max_frames` samples at once.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // A player without controls could never play.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(
        sample_rate: f64,
        max_frames: usize,
        device: Box<dyn Device>,
    ) -> (Player, PlayerControls) {
        Self::create(sample_rate, max_frames, device, None, None)
    }

    /// Creates a player that keeps time with others. In the graph, it must read from the
    /// [`Conductor`](crate::conductor::Conductor). It has the conductor's
    /// [`block_clock`](ConductorControls::block_clock).
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    pub fn with_conductor(
        sample_rate: f64,
        max_frames: usize,
        device: Box<dyn Device>,
        conductor: &ConductorControls,
    ) -> (Player, PlayerControls) {
        let beat = Arc::clone(conductor.beat());
        Self::create(sample_rate, max_frames, device, None, Some(beat))
    }

    /// The same, with a [note device](crate::note_stage) before the instrument. It is switched
    /// off until [`PlayerControls::switch_notes`].
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    pub fn with_note_device(
        sample_rate: f64,
        max_frames: usize,
        device: Box<dyn Device>,
        notes: Box<dyn Device>,
        conductor: &ConductorControls,
    ) -> (Player, PlayerControls) {
        let beat = Arc::clone(conductor.beat());
        Self::create(sample_rate, max_frames, device, Some(notes), Some(beat))
    }

    fn create(
        sample_rate: f64,
        max_frames: usize,
        mut device: Box<dyn Device>,
        notes: Option<Box<dyn Device>>,
        beat: Option<Arc<Beat>>,
    ) -> (Player, PlayerControls) {
        check_sample_rate(sample_rate);
        let config = ProcessConfig {
            sample_rate,
            max_frames,
        };
        device.prepare(&config);
        let note_descriptor = notes.as_ref().map(|device| device.descriptor());
        let notes = notes.map(|device| NoteStage::new(device, &config, EVENTS));
        let (messages_in, messages_out) = channel(MESSAGE_QUEUE);
        let (old_in, old_out) = channel(MESSAGE_QUEUE);
        let (queues_in, queues_out) = channel(1);
        let (played_in, played_out) = channel(PLAYED_QUEUE);
        let position = Arc::new(AtomicI64::new(STOPPED));
        let level = Arc::new(Tap::default());
        let cue_started = Arc::new(AtomicBool::new(false));
        let phrase_news = Arc::new(AtomicU64::new(0));
        let controls = PlayerControls {
            messages: messages_in,
            beat: beat.clone(),
            old: old_out,
            old_queues: queues_out,
            played: played_out,
            position: Arc::clone(&position),
            descriptor: device.descriptor(),
            note_descriptor,
            latency: device.latency_samples(),
            level: Arc::clone(&level),
            scope: device.scope(),
            cue_started: Arc::clone(&cue_started),
            phrase: None,
            phrase_news: Arc::clone(&phrase_news),
        };
        let player = Player {
            level,
            cue: None,
            cue_started,
            phrase: None,
            phrase_news,
            device,
            events: EventBuffer::new(EVENTS),
            sent: EventBuffer::new(EVENTS),
            notes,
            sample_rate,
            messages: messages_out,
            waiting: None,
            old: old_in,
            retired: None,
            pattern: None,
            clock: None,
            waits: None,
            count: None,
            held: 0,
            held_keys: [NoteKey(0); 128],
            slid: [0; NoteControl::ALL.len()],
            next_key: 0,
            preview: None,
            preview_samples: ((PREVIEW_SECONDS * sample_rate) as usize).max(1),
            live: [None; LIVE_NOTES],
            rubbing: false,
            pedal: None,
            noted: None,
            bend: None,
            wheel: None,
            pressure: None,
            wheels: Wheels::default(),
            pedals: Arc::default(),
            follows_pedals: false,
            swell_place: FULL_SWELL,
            swell: Swell::new(sample_rate),
            block: 0,
            oldest_first: false,
            queue: None,
            queue_left: 0,
            old_queues: queues_in,
            played: played_in,
            block_nanos: beat
                .as_ref()
                .map_or_else(Arc::default, |beat| Arc::clone(beat.nanos())),
            beat,
            position,
            song_time: Arc::default(),
        };
        (player, controls)
    }

    /// For telling this player when each block will be heard. Without it, live notes
    /// are placed where the player has got to.
    pub fn block_clock(&self) -> BlockClock {
        BlockClock::new(Arc::clone(&self.block_nanos))
    }

    /// Starts where the volume and expression pedals of the track were left, and writes there
    /// how they move. Two players may have the same only while one of them leaves.
    pub fn follow_pedals(&mut self, pedals: Arc<Pedals>) {
        self.pedals = pedals;
        self.swell_place = self.pedals.place();
    }

    /// What time it is, for the effects that run after this player.
    pub fn song_time(&self) -> Arc<SongTime> {
        Arc::clone(&self.song_time)
    }

    fn read_messages(&mut self, rest: &mut Rest<'_>) {
        let counted = self.beat.as_ref().map_or(u64::MAX, |beat| beat.counted());
        // The limit stops a busy sender from holding up the sound. One may be waiting.
        for _ in 0..=MESSAGE_QUEUE {
            // Without room for an old pattern, new messages have to wait.
            if !self.send_back_retired() {
                return;
            }
            let Some((commit, message)) = self.waiting.take().or_else(|| self.messages.pop())
            else {
                return;
            };
            if commit > counted {
                self.waiting = Some((commit, message));
                return;
            }
            match message {
                Message::Pattern(pattern) => self.change_pattern(pattern, rest),
                Message::Play {
                    from,
                    sounding,
                    count,
                    clicks,
                } => self.play(from, sounding, count, clicks, rest),
                Message::Join => self.join(rest),
                Message::Wait(sounding) => {
                    self.stop(rest);
                    self.waits = Some(sounding);
                }
                Message::Stop => self.stop(rest),
                Message::Preview { pitch, velocity } => {
                    self.start_preview(pitch, velocity, rest);
                }
                Message::Phrase(phrase) => {
                    self.end_phrase(rest);
                    self.phrase = Some(phrase);
                }
                Message::PhraseSpeed(samples_per_step) => {
                    if let Some(phrase) = &mut self.phrase {
                        phrase.set_speed(samples_per_step);
                    }
                }
                Message::StopPhrase => self.end_phrase(rest),
                Message::Live(note) => self.play_live(note, rest),
                Message::Rubbing(on) => self.rubbing = on,
                Message::EndLive {
                    first,
                    last,
                    time_nanos,
                    stop_listening,
                } => {
                    if !self.catch_up(rest) {
                        self.waiting = Some((commit, message));
                        return;
                    }
                    self.end_live(first..=last, time_nanos, !stop_listening, rest);
                    if stop_listening && !self.send_back_queue() {
                        self.waiting = Some((commit, message));
                        return;
                    }
                }
                Message::Listen(notes) => {
                    // The app has only one queue, so normally there is none to send back.
                    if !self.send_back_queue() {
                        self.waiting = Some((commit, Message::Listen(notes)));
                        return;
                    }
                    self.queue = Some(notes);
                }
                Message::Cue(cue) => {
                    self.end_cue(rest);
                    self.cue = Some(Cueing::new(cue, self.now()));
                }
                Message::Parameter { id, value } => {
                    self.add(DeviceEvent::SetParameter { id, value }, rest);
                }
                Message::SwitchNotes(on) => self.switch_notes(on, rest),
                Message::NoteParameter { id, value } => {
                    self.tell_notes(DeviceEvent::SetParameter { id, value }, rest);
                }
                Message::Sample(sample) => {
                    // What was sent before it goes first.
                    self.render(rest.done, rest);
                    // The old sound may be dropped here, which frees nothing. See `sample`.
                    self.device.set_sample(sample);
                }
                Message::Recordings(recordings) => {
                    self.render(rest.done, rest);
                    // As with a sample, dropping the old ones frees nothing.
                    self.device.set_recordings(recordings);
                }
            }
        }
    }

    /// Tries to send back the old pattern. Returns whether `retired` is now empty.
    fn send_back_retired(&mut self) -> bool {
        if let Some(old) = self.retired.take()
            && let Err(old) = self.old.push(old)
        {
            self.retired = Some(old);
        }
        self.retired.is_none()
    }

    /// Tries to send back the queue of live notes. Returns whether `queue` is now empty.
    fn send_back_queue(&mut self) -> bool {
        if let Some(queue) = self.queue.take()
            && let Err(queue) = self.old_queues.push(queue)
        {
            self.queue = Some(queue);
        }
        self.queue.is_none()
    }

    /// Stops the pattern, on this sample.
    fn stop(&mut self, rest: &mut Rest<'_>) {
        self.release(self.held, rest);
        self.cut_notes(rest);
        self.report_stopped();
        self.clock = None;
        self.count = None;
        self.waits = None;
        // A swell that the pattern made stays until the next note. The last ones may still ring,
        // and must not come back after they faded.
        self.keep_pedals();
        self.move_wheels(Wheels::default(), rest);
    }

    fn play(
        &mut self,
        from: i64,
        sounding: Sounding,
        count: i64,
        clicks: Option<Clicks>,
        rest: &mut Rest<'_>,
    ) {
        self.release(self.held, rest);
        if self.clock.is_some() {
            // To play from somewhere else is to stop first.
            self.cut_notes(rest);
        }
        self.report_stopped();
        self.waits = None;
        self.keep_pedals();
        self.clock = self.new_clock(from, count, self.pattern.as_deref());
        self.find_count(sounding, clicks);
        // If the rest of the song has already moved on, those notes are left out, as in `join`.
        let begins = (self.clock.as_ref()).is_some_and(|clock| clock.course.total() == 0.0);
        if begins && self.pattern.is_some() {
            self.start(&sounding, rest);
        } else {
            self.find_wheels(rest);
        }
    }

    /// Starts with the conductor, once it has stopped waiting. Call this at the start of a
    /// block.
    fn end_wait(&mut self, rest: &mut Rest<'_>) {
        let Some(sounding) = self.waits else { return };
        let Some(course) = self.beat.as_ref().and_then(|beat| beat.course()) else {
            return;
        };
        self.waits = None;
        self.clock = Some(Clock::at(course, self.pattern.as_deref()));
        if self.pattern.is_some() {
            self.start(&sounding, rest);
        }
    }

    /// Waits for the song if the clock is still in the count before it.
    fn find_count(&mut self, sounding: Sounding, clicks: Option<Clicks>) {
        let course = self.clock.as_ref().map(|clock| &clock.course);
        // One that joins the others a block or so late must not lose the first click.
        let late = (self.sample_rate * LATE_CLICK_SECONDS) as i64;
        self.count = course
            .filter(|course| course.count_left() > 0)
            .map(|course| Count {
                sounding,
                clicks: clicks.map(|clicks| (clicks, course.next_of(clicks.every, late))),
            });
    }

    fn join(&mut self, rest: &mut Rest<'_>) {
        self.waits = None;
        self.release(self.held, rest);
        let mut clock = self.new_clock(0, 0, self.pattern.as_deref());
        // If it was playing already, it may have missed a new tempo or loop. That is no news.
        let same = |old: &Clock, new: &Clock| old.course.play() == new.course.play();
        match (&self.clock, &mut clock) {
            (Some(old), Some(new)) if self.beat.is_some() && same(old, new) => {
                new.reported = new.reported.max(old.reported);
            }
            _ => self.report_stopped(),
        }
        self.clock = clock;
        self.find_count(Sounding::default(), None);
        self.find_wheels(rest);
    }

    /// A clock that starts where the conductor is, or `None` if that has stopped. Without a
    /// conductor, it starts here.
    fn new_clock(&self, from: i64, count: i64, pattern: Option<&Pattern>) -> Option<Clock> {
        let course = match (&self.beat, pattern) {
            (Some(beat), _) => beat.course()?,
            (None, Some(pattern)) => {
                Course::new(0, from, count, pattern.samples_per_tick, &pattern.span)
            }
            // `change_pattern` starts the clock again.
            (None, None) => Course::new(0, from, count, 1.0, &Span::default()),
        };
        Some(Clock::at(course, pattern))
    }

    /// Reports where the song is, if it is playing.
    fn report_stopped(&mut self) {
        if let Some(clock) = &mut self.clock {
            let place = clock.place(self.pattern.as_deref(), 0.0);
            // The recorder copes without this news if nobody has read the rest.
            let _ = self.played.push(Played::Stopped { place });
        }
    }

    /// Starts or ends a live note, or moves the pedal or a wheel, and reports it with the
    /// place that was heard at the time. Call this only at the start of a block.
    fn play_live(&mut self, note: LiveNote, rest: &mut Rest<'_>) {
        match note.action {
            LiveAction::Start { pitch, velocity } => {
                // This is a second start with the same key, or the pedal held the first.
                self.end_oldest(|live| live.key == note.key, rest);
                let free = self.live.iter().position(Option::is_none);
                let free = free.or_else(|| self.end_oldest(|live| live.sustained, rest));
                let Some(free) = free else {
                    return;
                };
                let direct = note.key.0 & LiveKey::DIRECT != 0;
                let rubs = (self.rubbing && !direct).then_some(pitch);
                let key = match rubs {
                    // No device hears of this one, so its note key ends nothing.
                    Some(_) => NoteKey(self.next_key),
                    None if direct => {
                        let (key, event) = self.new_note(pitch, velocity);
                        self.add(event, rest);
                        key
                    }
                    None => {
                        let joins = note.key.0 & LiveKey::JOINS != 0 || self.pedal.is_some();
                        let (key, event) = self.new_note(pitch, velocity);
                        if self.notes.as_ref().is_some_and(NoteStage::is_on) {
                            self.noted = Some(note.key);
                            if joins {
                                self.tell_notes(DeviceEvent::Join { key }, rest);
                            }
                        }
                        self.add_key(event, rest);
                        key
                    }
                };
                if let Some(slot) = self.live.get_mut(free) {
                    *slot = Some(LiveSlot {
                        key: note.key,
                        note: key,
                        sustained: false,
                        rubs,
                        pressed: false,
                    });
                }
            }
            LiveAction::End => {
                let mut slots = self.live.iter_mut();
                let slot = slots
                    .find(|slot| slot.is_some_and(|live| live.key == note.key && !live.sustained));
                let Some(slot) = slot else {
                    // It was ignored when it started.
                    return;
                };
                let mut pressed = None;
                if slot.is_some_and(|live| live.rubs.is_some()) {
                    // Nothing sounds, so there is nothing for the pedal to hold.
                    *slot = None;
                } else if let Some(live) = slot {
                    live.sustained = true;
                    pressed = live.pressed.then_some(live.note);
                    self.end_sustained(rest);
                }
                // The pedal may still hold the note, but nobody presses its key.
                if let Some(key) = pressed.filter(|_| self.pedal.is_some()) {
                    self.press_note(key, 0, rest);
                }
                self.report_live(note);
                // Many keyboards do not say so.
                if let Some(key) = self.pressure.filter(|_| !self.has_key_down()) {
                    let action = LiveAction::Move(Movement::Pressure(0));
                    self.play_live(
                        LiveNote {
                            key,
                            action,
                            ..note
                        },
                        rest,
                    );
                }
                return;
            }
            LiveAction::Press(pressure) => {
                let mut live = self.live.iter_mut().flatten();
                let Some(live) = live.find(|live| live.key == note.key && !live.sustained) else {
                    return;
                };
                if live.rubs.is_some() {
                    // Nothing sounds, and its note key is the next note's.
                    return;
                }
                live.pressed = pressure > 0;
                let key = live.note;
                self.press_note(key, pressure, rest);
                if !self.played.has_room(ROOM_FOR_NOTES) {
                    return;
                }
            }
            LiveAction::Move(Movement::Pressure(1..)) if !self.has_key_down() => {
                // Nothing is pressed any more, so nothing would put it back.
                return;
            }
            LiveAction::Move(movement) => {
                self.move_control(movement, note.key, rest);
                if !self.played.has_room(ROOM_FOR_NOTES) {
                    return;
                }
                if let Movement::Volume(_) | Movement::Expression(_) = movement {
                    let action = LiveAction::Move(Movement::Swell(self.pedals.place()));
                    self.report_live(LiveNote { action, ..note });
                    return;
                }
            }
        }
        self.report_live(note);
    }

    /// Whether any live key is down.
    fn has_key_down(&self) -> bool {
        self.live.iter().flatten().any(|live| !live.sustained)
    }

    /// Tells the device how hard the key of one note is pressed. It glides there by itself.
    fn press_note(&mut self, key: NoteKey, pressure: u8, rest: &mut Rest<'_>) {
        let to = f32::from(pressure) / f32::from(Movement::HIGHEST);
        let event = DeviceEvent::MoveNote {
            key,
            control: NoteControl::Pressure,
            from: to,
            to,
            samples: 0.0,
        };
        self.add(event, rest);
    }

    /// Reports something played with the place that was heard at the time.
    fn report_live(&mut self, note: LiveNote) {
        // Relaxed: this value stands alone.
        let block = self.block_nanos.load(Ordering::Relaxed);
        let samples = if block == 0 {
            0.0
        } else {
            let latest = block.saturating_add(MOST_AHEAD_NANOS);
            let nanos = i128::from(note.time_nanos.min(latest)) - i128::from(block);
            nanos as f64 * self.sample_rate / 1e9
        };
        let pattern = self.pattern.as_deref();
        let place = self.clock.as_mut().map(|c| c.place(pattern, samples));
        // The recorder copes without this news if nobody has read the rest.
        let _ = self.played.push(Played::Note { note, place });
    }

    /// Ends the oldest live note of this kind, and returns its place in `live`.
    fn end_oldest(
        &mut self,
        which: impl Fn(&LiveSlot) -> bool,
        rest: &mut Rest<'_>,
    ) -> Option<usize> {
        // The keys count up from one note to the next, and start again from 0 after the last.
        let age = |live: &LiveSlot| self.next_key.wrapping_sub(live.note.0);
        let notes = self.live.iter().enumerate();
        let notes = notes.filter_map(|(place, live)| live.as_ref().map(|live| (place, live)));
        let (place, _) = notes
            .filter(|(_, live)| which(live))
            .max_by_key(|(_, live)| age(live))?;
        let live = self.live.get_mut(place)?.take()?;
        if live.rubs.is_none() {
            let off = DeviceEvent::NoteOff { key: live.note };
            if live.key.0 & LiveKey::DIRECT != 0 {
                self.add(off, rest);
            } else {
                self.add_key(off, rest);
            }
        }
        Some(place)
    }

    /// Ends the notes whose keys are up, unless the pedal is down.
    fn end_sustained(&mut self, rest: &mut Rest<'_>) {
        // The oldest goes first. Otherwise, a synth that plays one note at a time would slide
        // back through the old ones as they end.
        while self.pedal.is_none() && self.end_oldest(|live| live.sustained, rest).is_some() {}
    }

    /// The last keyboard to move a control wins.
    fn move_control(&mut self, movement: Movement, key: LiveKey, rest: &mut Rest<'_>) {
        let from = (!movement.is_rest()).then_some(key);
        match movement {
            Movement::Pedal(_) => {
                self.pedal = from;
                self.end_sustained(rest);
            }
            Movement::Bend(_) => self.bend = from,
            Movement::Wheel(_) => self.wheel = from,
            Movement::Pressure(_) => self.pressure = from,
            Movement::Volume(place) => self.pedals.set_volume(place),
            Movement::Expression(place) => self.pedals.set_expression(place),
            // Only a pattern has this.
            Movement::Swell(_) => return,
        }
        if let Movement::Volume(_) | Movement::Expression(_) = movement {
            self.follows_pedals = true;
            self.follow_swell(rest);
        }
        // Back at rest, the wheel follows the pattern again.
        let follows = match movement {
            Movement::Bend(0) => Movement::Bend(self.wheels.bend),
            Movement::Wheel(0) => Movement::Wheel(self.wheels.wheel),
            Movement::Pressure(0) => Movement::Pressure(self.wheels.pressure),
            moved => moved,
        };
        if let Some(event) = follows.event() {
            self.add(event, rest);
        }
    }

    /// Does what the pattern does with a wheel. The device is told if nobody holds that wheel
    /// away from rest, and only if it changes.
    fn move_wheel(&mut self, movement: Movement, rest: &mut Rest<'_>) {
        let before = self.wheels;
        self.wheels.set(movement);
        let is_free = match movement {
            Movement::Pedal(_) | Movement::Volume(_) | Movement::Expression(_) => false,
            Movement::Bend(_) => self.bend.is_none(),
            Movement::Wheel(_) => self.wheel.is_none(),
            Movement::Pressure(_) => self.pressure.is_none(),
            Movement::Swell(_) => {
                if self.clock.is_some() {
                    self.follow_swell(rest);
                }
                return;
            }
        };
        if is_free
            && self.wheels != before
            && let Some(event) = movement.event()
        {
            self.add(event, rest);
        }
    }

    fn move_wheels(&mut self, to: Wheels, rest: &mut Rest<'_>) {
        self.move_wheel(Movement::Bend(to.bend), rest);
        self.move_wheel(Movement::Wheel(to.wheel), rest);
        self.move_wheel(Movement::Pressure(to.pressure), rest);
        self.move_wheel(Movement::Swell(to.swell), rest);
    }

    /// From the next start of the song on, its own swell counts again.
    fn keep_pedals(&mut self) {
        self.follows_pedals = false;
    }

    /// Where the swell should be now.
    fn wanted_swell(&self) -> u16 {
        let pattern = self.pattern.as_deref().filter(|pattern| pattern.has_swell);
        let is_playing = self.clock.is_some() && self.count.is_none();
        if pattern.is_some() && is_playing && !self.follows_pedals {
            self.wheels.swell
        } else {
            self.pedals.place()
        }
    }

    /// Lets the sound go to where the swell should be, from this sample on.
    fn follow_swell(&mut self, rest: &Rest<'_>) {
        let place = self.wanted_swell();
        if place != self.swell_place {
            self.swell_place = place;
            let left = rest.output.len().saturating_sub(rest.done);
            let frame = self.block.saturating_sub(left);
            self.song_time.swell.add(frame, swell_gain(place));
        }
    }

    /// Puts both wheels where the pattern has them at the place of the clock.
    fn find_wheels(&mut self, rest: &mut Rest<'_>) {
        let wheels = match (&self.clock, &self.pattern) {
            // They move when the song starts.
            _ if self.count.is_some() => Wheels::default(),
            (Some(clock), Some(pattern)) => pattern.wheels(clock.next),
            _ => Wheels::default(),
        };
        self.move_wheels(wheels, rest);
    }

    /// Plays what waits in the queue. Returns whether that was everything. Call this only
    /// at the start of a block.
    fn read_queue(&mut self, rest: &mut Rest<'_>) -> bool {
        while self.queue_left > 0 {
            let Some(note) = self.queue.as_mut().and_then(LiveReceiver::pop) else {
                return true;
            };
            self.queue_left -= 1;
            self.play_live(note, rest);
        }
        false
    }

    /// Plays every note that was already in the queue when this block began. Returns
    /// false if some have to wait for the next block.
    fn catch_up(&mut self, rest: &mut Rest<'_>) -> bool {
        // The queue holds no more than one whole block may read. Later notes can keep it
        // from ever being empty.
        let whole = self.queue_left == LIVE_QUEUE;
        self.read_queue(rest) || whole
    }

    /// Ends the live notes with these keys, held by the pedal or not, and puts back the
    /// controls that one of these keys moved. Call this only at the start of a block.
    fn end_live(
        &mut self,
        keys: RangeInclusive<u64>,
        time_nanos: u64,
        gone: bool,
        rest: &mut Rest<'_>,
    ) {
        for mut live in self.live {
            // The news is about keys that come up, and these are up already.
            if let Some(live) = live.take_if(|live| keys.contains(&live.key.0) && !live.sustained) {
                self.report_live(LiveNote {
                    key: live.key,
                    time_nanos,
                    action: LiveAction::End,
                });
            }
        }
        let moved = |from: &Option<LiveKey>| from.is_some_and(|key| keys.contains(&key.0));
        // If the pedal goes back up, this ends what it holds for other keyboards in the same
        // go, so that all of them end in order.
        let lifts = moved(&self.pedal);
        let ends = |live: &LiveSlot| keys.contains(&live.key.0) || lifts && live.sustained;
        while self.end_oldest(ends, rest).is_some() {}
        // Nothing may play on that only an unplugged keyboard could take away. A keyboard that
        // only moves to another track is still there to take it away.
        if gone && moved(&self.noted) && self.notes.as_ref().is_some_and(NoteStage::is_on) {
            self.tell_notes(DeviceEvent::LetGoKept, rest);
        }
        for (from, rests) in [
            (self.pedal, Movement::Pedal(false)),
            (self.bend, Movement::Bend(0)),
            (self.wheel, Movement::Wheel(0)),
            (self.pressure, Movement::Pressure(0)),
        ] {
            if let Some(key) = from.filter(|_| moved(&from)) {
                let action = LiveAction::Move(rests);
                self.play_live(
                    LiveNote {
                        key,
                        time_nanos,
                        action,
                    },
                    rest,
                );
            }
        }
    }

    /// Swaps the pattern. `retired` must be empty, so that this frees nothing.
    fn change_pattern(&mut self, new: Box<Pattern>, rest: &mut Rest<'_>) {
        // A held note belongs to the new pattern if its end comes before its next
        // start.
        let mut ending = self.held;
        if let Some(clock) = &mut self.clock {
            if let Some(old) = &self.pattern {
                (clock.course).change(&old.span, &new.span, new.samples_per_tick);
                clock.find_next(&new);
            } else {
                // Time stood still until now, so the whole count is left.
                let (from, count) = (clock.course.from(), -clock.course.total() as i64);
                self.clock = self.new_clock(from, count, Some(&new));
            }
            ending = (self.clock.as_ref()).map_or(0, |clock| new.ending(clock.next));
        }
        let has_runs = |pattern: &Pattern| pattern.runs.is_some();
        if has_runs(&new) || self.pattern.as_deref().is_some_and(has_runs) {
            // What was sent before goes first. Letting go of the old ones frees nothing. See
            // `sample`.
            self.render(rest.done, rest);
            self.device.set_runs(new.runs.clone());
        }
        let oldest_first = new.oldest_first;
        self.retired = self.pattern.replace(new);
        // These are the old pattern's, so they end in its order.
        self.release(self.held & !ending, rest);
        self.oldest_first = oldest_first;
        self.find_wheels(rest);
        self.find_slides(rest);
    }

    /// Ends these notes of the pattern. It must be holding them.
    fn release(&mut self, pitches: u128, rest: &mut Rest<'_>) {
        if pitches == 0 {
            return;
        }
        self.held &= !pitches;
        // With what decides the order of each.
        let mut ends = [(0, NoteKey(0)); 128];
        let mut count: usize = 0;
        let mut left = pitches;
        while left != 0 {
            let pitch = left.trailing_zeros() as u8;
            left &= !bit(pitch);
            if let (Some(&key), Some(end)) =
                (self.held_keys.get(usize::from(pitch)), ends.get_mut(count))
            {
                // The keys count up from one note to the next, and start again from 0 after the
                // last. So the oldest is the furthest back from the next.
                let age = self.next_key.wrapping_sub(key.0);
                let by_age = !age;
                *end = (
                    if self.oldest_first {
                        by_age
                    } else {
                        u32::from(pitch)
                    },
                    key,
                );
                count = count.saturating_add(1);
            }
        }
        let ends = ends.get_mut(..count).unwrap_or_default();
        // This never uses the heap.
        ends.sort_unstable_by_key(|(order, _)| *order);
        for (_, key) in ends {
            self.add_key(DeviceEvent::NoteOff { key: *key }, rest);
        }
    }

    /// Starts a note that goes straight to the instrument, and returns the key that ends it.
    fn start_note(&mut self, pitch: u8, velocity: u8, rest: &mut Rest<'_>) -> NoteKey {
        self.follow_swell(rest);
        let (key, event) = self.new_note(pitch, velocity);
        self.add(event, rest);
        key
    }

    /// Starts a note of the pattern or a live one, which the note device can change. Returns
    /// the key that ends it, with [`add_key`](Self::add_key).
    fn start_key(&mut self, pitch: u8, velocity: u8, rest: &mut Rest<'_>) -> NoteKey {
        self.follow_swell(rest);
        let (key, event) = self.new_note(pitch, velocity);
        self.add_key(event, rest);
        key
    }

    fn new_note(&mut self, pitch: u8, velocity: u8) -> (NoteKey, DeviceEvent) {
        let key = NoteKey(self.next_key);
        self.next_key = self.next_key.wrapping_add(1);
        let event = DeviceEvent::NoteOn {
            key,
            pitch,
            velocity,
        };
        (key, event)
    }

    /// Gives the start or the end of a note to the note device if that is on, and otherwise to
    /// the instrument.
    fn add_key(&mut self, event: DeviceEvent, rest: &mut Rest<'_>) {
        if !self.try_notes(rest, |notes, frame| notes.take(TimedEvent { frame, event })) {
            self.add(event, rest);
        }
    }

    /// Gives the note device something that is not a note.
    fn tell_notes(&mut self, event: DeviceEvent, rest: &mut Rest<'_>) {
        self.try_notes(rest, |notes, frame| {
            notes.tell(TimedEvent { frame, event }).map(|()| true)
        });
    }

    /// Does this with the note device on this sample. If that has no room, everything so far is
    /// rendered first. Returns false without a note device.
    fn try_notes(
        &mut self,
        rest: &mut Rest<'_>,
        mut give: impl FnMut(&mut NoteStage, usize) -> Result<bool, StageFull>,
    ) -> bool {
        let Some(notes) = &mut self.notes else {
            return false;
        };
        if let Ok(taken) = give(notes, rest.done) {
            return taken;
        }
        self.render(rest.done, rest);
        // Its list is empty now, so there is room.
        let notes = self.notes.as_mut();
        notes.is_some_and(|notes| give(notes, rest.done).unwrap_or(false))
    }

    /// Ends every note that the note device plays. It forgets the keys that are down.
    fn cut_notes(&mut self, rest: &mut Rest<'_>) {
        if self.notes.as_ref().is_some_and(NoteStage::is_on) {
            self.tell_notes(DeviceEvent::Cut, rest);
        }
    }

    /// Switches the note device. Once it is on, it plays the keys that are down. Once it is off,
    /// they are silent until they are pressed again.
    fn switch_notes(&mut self, on: bool, rest: &mut Rest<'_>) {
        let Some(notes) = self.notes.as_mut().filter(|notes| notes.is_on() != on) else {
            return;
        };
        if !on {
            self.cut_notes(rest);
            if let Some(notes) = &mut self.notes {
                notes.set_on(false);
            }
            return;
        }
        notes.set_on(true);
        for place in 0..NoteStage::PLACES {
            let down = self.notes.as_mut().and_then(|notes| notes.take_down(place));
            if let Some((event @ DeviceEvent::NoteOn { key, .. }, was_direct)) = down {
                if was_direct {
                    self.add(DeviceEvent::NoteOff { key }, rest);
                }
                self.tell_notes(event, rest);
                // A live key that it now has too, so that unplugging takes what it keeps.
                let mut live = self.live.iter().flatten();
                let held = live.find(|live| live.note == key && live.rubs.is_none());
                if let Some(held) = held {
                    self.noted = Some(held.key);
                }
            }
        }
    }

    /// The pitches that live notes are rubbing out, one bit each.
    fn rubbed(&self) -> u128 {
        if !self.rubbing {
            return 0;
        }
        let pitches = self.live.iter().flatten().filter_map(|live| live.rubs);
        pitches.fold(0, |rubbed, pitch| rubbed | bit(pitch))
    }

    /// Starts a note of the pattern, which `held` then marks.
    fn hold(&mut self, pitch: u8, velocity: u8, rest: &mut Rest<'_>) {
        // Only if `play_from` was given what sounds in another pattern. It must not stick.
        self.release(self.held & bit(pitch), rest);
        if self.rubbed() & bit(pitch) != 0 {
            return;
        }
        let key = self.start_key(pitch, velocity, rest);
        self.held |= bit(pitch);
        for slid in &mut self.slid {
            *slid &= !bit(pitch);
        }
        if let Some(held) = self.held_keys.get_mut(usize::from(pitch)) {
            *held = key;
        }
    }

    /// Moves the wheels to where they are, and starts the notes that are under way. The pattern
    /// must not be holding any.
    fn start(&mut self, sounding: &Sounding, rest: &mut Rest<'_>) {
        self.move_wheels(sounding.wheels, rest);
        for (pitch, velocity) in sounding.notes() {
            self.hold(pitch, velocity, rest);
        }
        self.find_slides(rest);
    }

    /// Tells the device how a note of the pattern moves from here on. Ignored if that note does
    /// not sound, as when playback began too close to its end.
    fn slide(&mut self, slide: &PatternSlide, rest: &mut Rest<'_>) {
        let bit = bit(slide.pitch);
        let key = self.held_keys.get(usize::from(slide.pitch));
        if let (Some(clock), Some(key)) = (&self.clock, key)
            && self.held & bit != 0
        {
            let (tick, speed) = (clock.course.tick(), clock.course.samples_per_tick());
            let event = slide.event(*key, tick, speed);
            if let Some(slid) = self.slid.get_mut(slide.control as usize) {
                *slid |= bit;
            }
            self.add(event, rest);
        }
    }

    /// Moves every note that the pattern holds to where the pattern has it at the place of the
    /// clock.
    fn find_slides(&mut self, rest: &mut Rest<'_>) {
        let (Some(clock), Some(pattern)) = (&self.clock, &self.pattern) else {
            return;
        };
        let slid = self.slid.iter().fold(0, |all, slid| all | slid);
        if pattern.slides.is_empty() && self.held & slid == 0 {
            return;
        }
        let tick = clock.course.tick();
        let mut left = self.held;
        while left != 0 {
            let pitch = left.trailing_zeros() as u8;
            left &= !bit(pitch);
            for (control, slid) in NoteControl::ALL.into_iter().zip(self.slid) {
                let pattern = self.pattern.as_ref();
                let slide = pattern.and_then(|p| p.slides.at(pitch, control, tick));
                if let Some(slide) = slide.copied() {
                    self.slide(&slide, rest);
                } else if slid & bit(pitch) != 0
                    && let Some(&key) = self.held_keys.get(usize::from(pitch))
                {
                    // An edit may have taken away what moved it.
                    let event = DeviceEvent::MoveNote {
                        key,
                        control,
                        from: 0.0,
                        to: 0.0,
                        samples: 0.0,
                    };
                    self.add(event, rest);
                }
            }
        }
    }

    fn start_preview(&mut self, pitch: u8, velocity: u8, rest: &mut Rest<'_>) {
        self.end_preview(rest);
        self.preview = Some(Preview {
            key: self.start_note(pitch, velocity, rest),
            samples_left: self.preview_samples,
        });
    }

    fn end_preview(&mut self, rest: &mut Rest<'_>) {
        if let Some(Preview { key, .. }) = self.preview.take() {
            self.add(DeviceEvent::NoteOff { key }, rest);
        }
    }

    /// Drops the phrase, which frees nothing, and ends its notes.
    fn end_phrase(&mut self, rest: &mut Rest<'_>) {
        if let Some(mut phrase) = self.phrase.take() {
            while let Some(key) = phrase.release() {
                self.add(DeviceEvent::NoteOff { key }, rest);
            }
        }
    }

    /// Does what the phrase does on this sample. Returns how many samples there are until
    /// something is due again, which is never 0.
    ///
    /// This cannot go on for ever, because each note of a phrase starts and ends once.
    fn play_phrase(&mut self, rest: &mut Rest<'_>) -> Option<usize> {
        let mut phrase = self.phrase.take()?;
        let wait = loop {
            match phrase.due() {
                phrase::Due::End(key) => self.add(DeviceEvent::NoteOff { key }, rest),
                phrase::Due::Start(note) => {
                    let key = self.start_note(note.pitch, note.velocity, rest);
                    phrase.hold(note, key);
                }
                phrase::Due::Nothing(wait) => break Some(wait),
                phrase::Due::Over => break None,
            }
        };
        // Relaxed: this value stands alone.
        let news = phrase.news(wait.is_none());
        self.phrase_news.store(news, Ordering::Relaxed);
        self.phrase = wait.is_some().then_some(phrase);
        wait
    }

    /// What a cue needs to know, or `None` without a pattern.
    fn now(&self) -> Option<Now<'_>> {
        let pattern = self.pattern.as_deref()?;
        Some(Now {
            course: self.clock.as_ref().map(|clock| &clock.course),
            span: &pattern.span,
            samples_per_tick: pattern.samples_per_tick,
            ticks_per_quarter: pattern.ticks_per_quarter,
        })
    }

    /// Drops the cue, which frees nothing, and ends its note.
    fn end_cue(&mut self, rest: &mut Rest<'_>) {
        if let Some(key) = self.cue.take().and_then(|cue| cue.key) {
            self.add(DeviceEvent::NoteOff { key }, rest);
        }
    }

    /// Starts the cue if it is due on this sample, after the song has jumped or stopped.
    /// Returns how many samples there are until it is due again, which is never 0.
    fn play_cue(&mut self, rest: &mut Rest<'_>) -> Option<usize> {
        let mut cue = self.cue.take()?;
        let (ticks, speed) = match cue.due(self.now()) {
            Due::Nothing(wait) => {
                self.cue = Some(cue);
                return wait;
            }
            Due::Over => {
                self.cue = Some(cue);
                self.end_cue(rest);
                return None;
            }
            Due::Start { ticks, speed } => (ticks, speed),
        };
        self.start_cue(&mut cue, ticks, speed, rest);
        // Relaxed: this value stands alone.
        self.cue_started.store(true, Ordering::Relaxed);
        cue.repeats()?;
        let wait = match cue.due(self.now()) {
            Due::Nothing(wait) => wait,
            // It lasts less than a sample, which no real one does.
            Due::Start { .. } | Due::Over => None,
        };
        self.cue = Some(cue);
        Some(wait.unwrap_or(1).max(1))
    }

    /// Ends the last note of the cue, and starts one this far into its sound.
    fn start_cue(&mut self, cue: &mut Cueing, ticks: i64, speed: f64, rest: &mut Rest<'_>) {
        let whole = &cue.cue.sample;
        let own = cue.repeats();
        // At its own speed, this many samples of the sound go by in that time.
        let rate = f64::from(whole.data.sample_rate()) / self.sample_rate;
        let ahead = own.map_or(0.0, |own| ticks as f64 * own.samples_per_tick * rate);
        let from = whole.start.saturating_add(ahead.round() as usize);
        let ended = from >= whole.end;
        if cue.from != Some(from) && !ended {
            let sample = Sample {
                start: from,
                ..whole.clone()
            };
            // What was sent before it goes first.
            self.render(rest.done, rest);
            // The old sound may be dropped here, which frees nothing. See `sample`.
            self.device.set_sample(Some(sample));
            cue.from = Some(from);
        }
        if let Some(key) = cue.key.take() {
            self.add(DeviceEvent::NoteOff { key }, rest);
        }
        let mut pitch = cue.cue.pitch;
        if let Some(own) = own {
            // The keys do the whole semitones, and the control does the rest.
            let semitones = 12.0 * speed.log2();
            let keys = semitones.floor();
            let value = (semitones - keys) as f32;
            self.add(
                DeviceEvent::SetParameter {
                    id: own.tune,
                    value,
                },
                rest,
            );
            pitch = (f64::from(pitch) + keys).clamp(0.0, 127.0) as u8;
        }
        if !ended {
            cue.key = Some(self.start_note(pitch, 127, rest));
        }
    }

    /// Does what the pattern does on this sample, and jumps back or stops if the song does.
    /// Returns how many samples there are until something is due again, if anything is.
    ///
    /// This cannot go on for ever, because the part that repeats lasts at least one sample.
    fn play_due_events(&mut self, rest: &mut Rest<'_>) -> Option<usize> {
        loop {
            let (clock, pattern) = (self.clock.as_mut()?, self.pattern.as_ref()?);
            if let Some(count) = &mut self.count {
                let left = clock.course.count_left();
                if left == 0 {
                    // Only what this pattern still holds here, in case it has changed.
                    let mut sounding = count.sounding;
                    sounding.keep(pattern.ending(clock.next));
                    // With whatever moves here, as in `sounding_at`.
                    let from = clock.course.from();
                    let after = pattern.events.partition_point(|event| event.tick <= from);
                    sounding.wheels = pattern.wheels(after);
                    self.count = None;
                    self.start(&sounding, rest);
                    continue;
                }
                let start = clock.course.from();
                let click = count.clicks.as_mut().filter(|(_, tick)| *tick < start);
                let Some((clicks, tick)) = click else {
                    return Some(left);
                };
                let wait = clock.course.wait(*tick);
                if wait > 0 {
                    return Some(wait.min(left));
                }
                let pitch = clicks.pitch(*tick);
                *tick = tick.saturating_add(clicks.every);
                if let Some(pitch) = pitch {
                    let key = self.start_note(pitch, CLICK_VELOCITY, rest);
                    self.add(DeviceEvent::NoteOff { key }, rest);
                }
                continue;
            }
            let edge = clock.course.edge(&pattern.span);
            let event = pattern.events.get(clock.next);
            // What happens at the edge or after it is not heard this time.
            if let Some(&event) = event.filter(|event| event.tick < edge) {
                let wait = clock.course.wait(event.tick);
                if wait > 0 {
                    return Some(wait);
                }
                clock.next += 1;
                match event.what {
                    What::Start { pitch, velocity } => self.hold(pitch, velocity, rest),
                    // The start may have been before playback began.
                    What::End { pitch } => self.release(self.held & bit(pitch), rest),
                    What::Move(movement) => self.move_wheel(movement, rest),
                    What::Slide(place) => {
                        // If the next one starts on this sample too, only that is heard.
                        let next = pattern.slides.after(place);
                        let is_heard = next.is_none_or(|next| clock.course.wait(next.tick) > 0);
                        if is_heard && let Some(slide) = pattern.slides.get(place).copied() {
                            self.slide(&slide, rest);
                        }
                    }
                }
                continue;
            }
            let wait = clock.course.wait(edge);
            if wait > 0 {
                return Some(wait);
            }
            if clock.course.pass_edge(&pattern.span) {
                clock.next = pattern.repeat_next;
                let sounding = pattern.repeat_sounding;
                self.release(self.held, rest);
                self.start(&sounding, rest);
            } else {
                self.stop(rest);
                return None;
            }
        }
    }

    /// How many samples there are until the song starts, jumps back or stops, if it is playing.
    /// This is never 0 once everything due has been played.
    fn edge(&self) -> Option<usize> {
        let (clock, pattern) = (self.clock.as_ref()?, self.pattern.as_ref()?);
        if self.count.is_some() {
            return Some(clock.course.count_left());
        }
        Some(clock.course.wait(clock.course.edge(&pattern.span)))
    }

    /// Adds an event on this sample. If the list is full, the device first renders up
    /// to the last event.
    fn add(&mut self, event: DeviceEvent, rest: &mut Rest<'_>) {
        let frame = rest.done;
        if self.events.push(TimedEvent { frame, event }).is_err() {
            let last = self.events.events().last();
            let last = last.map_or(0, |event| event.frame);
            // The note device may have a later one.
            let last = if self.notes.is_some() { frame } else { last };
            self.render(last, rest);
            // The list is empty now, so there is room.
            let frame = rest.done;
            let _ = self.events.push(TimedEvent { frame, event });
        }
    }

    /// Renders the first `frames` samples of `rest`, with every event in the list.
    /// None of them may be later. `frames` is at most `rest.done`.
    fn render(&mut self, frames: usize, rest: &mut Rest<'_>) {
        self.sent.clear();
        let transport = self.transport(rest.done);
        let exact = self.exact_position(rest.done);
        let mut part = rest.output.take(frames);
        let mut events = self.events.events();
        if let Some(notes) = &mut self.notes {
            let exact = exact.filter(|_| transport.playing);
            let transport = Transport {
                position: exact.unwrap_or(transport.position),
                ..transport
            };
            events = notes.run(events, part.reborrow(), transport);
        }
        self.device.process(ProcessContext {
            inputs: &[],
            output: part.reborrow(),
            events,
            sent: &mut self.sent,
            transport,
        });
        self.level.note(part.left, part.right);
        self.events.clear();
        rest.done = rest.done.saturating_sub(frames);
    }

    /// The time this many samples ago. The song must not have jumped or stopped since,
    /// and no message may have been read.
    fn transport(&self, ago: usize) -> Transport {
        let bpm = self.pattern.as_ref().map_or(USUAL_BPM, |pattern| {
            let quarter = pattern.samples_per_tick * pattern.ticks_per_quarter as f64;
            self.sample_rate * 60.0 / quarter
        });
        // The time stands still without a pattern.
        let playing = self.clock.as_ref().filter(|_| self.count.is_none());
        let position = playing.and_then(|clock| match &self.pattern {
            Some(pattern) => {
                let ticks = clock.course.heard(ago, &pattern.span)?;
                Some(ticks / pattern.ticks_per_quarter as f64)
            }
            None => Some(0.0),
        });
        Transport {
            playing: position.is_some(),
            bpm,
            position: position.unwrap_or(0.0),
        }
    }

    /// The position this many samples ago, for the note device. Just after a jump, it can be a
    /// little before the start of the part that repeats. Otherwise, notes would depend on where
    /// the blocks begin.
    fn exact_position(&self, ago: usize) -> Option<f64> {
        let (clock, pattern) = (self.clock.as_ref()?, self.pattern.as_ref()?);
        Some(clock.course.tick_ago(ago) / pattern.ticks_per_quarter as f64)
    }

    fn publish_position(&self) {
        let position = match (&self.clock, &self.pattern) {
            (None, _) => STOPPED,
            (Some(clock), None) => clock.course.from(),
            (Some(clock), Some(pattern)) => clock.course.position(&pattern.span),
        };
        // Relaxed: this value stands alone.
        self.position.store(position, Ordering::Relaxed);
    }
}

impl Node for Player {
    fn process(&mut self, _inputs: &[Stereo<'_>], mut output: StereoMut<'_>) {
        let mut rest = Rest {
            output: output.reborrow(),
            done: 0,
        };
        let block = rest.output.len();
        self.block = block;
        self.song_time.swell.begin(swell_gain(self.swell_place));
        self.queue_left = LIVE_QUEUE;
        // This comes first, so that the note which ends a wait finds the song playing.
        self.end_wait(&mut rest);
        // Messages go first. A note played just after Play then finds the song playing.
        self.read_messages(&mut rest);
        self.read_queue(&mut rest);
        self.song_time.begin(self.transport(0));
        // The last block may have ended where the song starts, jumps back or stops.
        let mut at_edge = self.edge() == Some(0);
        while rest.done < rest.output.len() {
            if self.preview.as_ref().is_some_and(|p| p.samples_left == 0) {
                self.end_preview(&mut rest);
            }
            // Move on to the next change.
            let next_event = self.play_due_events(&mut rest).unwrap_or(usize::MAX);
            let next_cue = self.play_cue(&mut rest).unwrap_or(usize::MAX);
            let next_phrase = self.play_phrase(&mut rest).unwrap_or(usize::MAX);
            if std::mem::take(&mut at_edge) {
                // The song has started, jumped or stopped by now, so the effects can be told.
                match block.saturating_sub(rest.output.len()) {
                    0 => self.song_time.begin(self.transport(0)),
                    frame => self.song_time.add(frame, self.transport(0)),
                }
            }
            let preview_end = self.preview.as_ref().map_or(usize::MAX, |p| p.samples_left);
            let edge = self.edge().unwrap_or(usize::MAX);
            // None of these is 0 here, so this always moves on.
            let left = rest.output.len().saturating_sub(rest.done);
            let frames = left.min(next_event).min(next_cue).min(next_phrase);
            let frames = frames.min(preview_end).min(edge);
            rest.done += frames;
            if let Some(preview) = &mut self.preview {
                preview.samples_left = preview.samples_left.saturating_sub(frames);
            }
            if let (Some(clock), Some(_)) = (&mut self.clock, &self.pattern) {
                clock.course.advance(frames);
            }
            if let Some(cue) = &mut self.cue {
                cue.advance(frames);
            }
            if let Some(phrase) = &mut self.phrase {
                phrase.advance(frames);
            }
            if frames == edge {
                // The song starts, jumps back or stops here, so the rest needs another call.
                self.render(rest.done, &mut rest);
                at_edge = true;
            }
        }
        // Without any samples, there can still be events.
        if rest.done > 0 || !self.events.events().is_empty() {
            self.render(rest.done, &mut rest);
        }
        self.swell.apply(&self.song_time.swell, output);
        self.publish_position();
    }

    /// Ends all that plays, and says so to whoever records. A note of the song starts again when
    /// that is played again, and a live note when its key is pressed again.
    fn silence(&mut self) {
        // First, so that the wheels then go back to rest at once, and not with a slide.
        self.device.reset();
        let (left, right) = (&mut [][..], &mut [][..]);
        let output = StereoMut { left, right };
        let mut rest = Rest { output, done: 0 };
        // Relaxed: this value stands alone.
        let now = self.block_nanos.load(Ordering::Relaxed);
        self.end_live(0..=u64::MAX, now, true, &mut rest);
        self.stop(&mut rest);
        self.end_preview(&mut rest);
        self.end_cue(&mut rest);
        self.end_phrase(&mut rest);
        // The device no longer knows any note that ended, so only the wheels count.
        self.render(0, &mut rest);
        self.publish_position();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::{LiveKeeper, LiveSender, live_queue};
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use crate::device::{
        Curve, DeviceKind, EventBufferFull, ParameterDescriptor, ParameterKind, Tail,
    };
    use crate::engine::tests::heap_calls;
    use crate::nodes::Synth;
    use crate::note_stage::own_key;

    const RATE: f64 = 48_000.0;
    /// Makes one sample 100 ticks, so tests can count in samples.
    const SAMPLES_PER_TICK: f64 = 0.01;
    const TICKS: i64 = 100;
    /// The longest block in any test.
    const MAX_FRAMES: usize = 5_000;
    /// Makes 60 quarter notes per minute.
    const TICKS_PER_QUARTER: i64 = 48_000 * TICKS;

    /// A note measured in samples.
    fn note(pitch: u8, start: i64, length: i64) -> PatternNote {
        PatternNote {
            pitch,
            velocity: 100,
            start: start * TICKS,
            length: length * TICKS,
        }
    }

    /// A loop measured in samples.
    fn pattern(notes: &[PatternNote], length: i64) -> Pattern {
        timed_pattern(notes, length * TICKS, SAMPLES_PER_TICK)
    }

    fn timed_pattern(notes: &[PatternNote], length: i64, samples_per_tick: f64) -> Pattern {
        Pattern::new(
            notes,
            length,
            Some(0..length),
            samples_per_tick,
            TICKS_PER_QUARTER,
        )
        .unwrap()
    }

    fn playing(pattern: Pattern) -> (Player, PlayerControls) {
        playing_on(Box::new(Synth::new(RATE).0), pattern)
    }

    /// A player with the test synth.
    fn synth_player() -> (Player, PlayerControls) {
        Player::new(RATE, MAX_FRAMES, Box::new(Synth::new(RATE).0))
    }

    fn playing_on(device: Box<dyn Device>, pattern: Pattern) -> (Player, PlayerControls) {
        let (player, mut controls) = Player::new(RATE, MAX_FRAMES, device);
        controls.set_pattern(pattern).unwrap();
        controls.play_from(0, Sounding::default()).unwrap();
        (player, controls)
    }

    /// Renders in blocks, and checks that the heap is never used.
    fn run(player: &mut Player, frames: usize, block: usize) -> Vec<f32> {
        // Old samples, to show that all of them are replaced.
        let mut out = vec![9.0; frames];
        let mut right = out.clone();
        let calls = heap_calls(|| {
            for (left, right) in out.chunks_mut(block).zip(right.chunks_mut(block)) {
                player.process(&[], StereoMut { left, right });
            }
        });
        assert_eq!(calls, 0);
        assert!(out == right, "the sides differ");
        out
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    /// What the synth sounds like when notes start (`true`) and end at these
    /// exact samples.
    fn expected(changes: &[(usize, u8, bool)], frames: usize) -> Vec<f32> {
        let (mut synth, _) = Synth::new(RATE);
        let mut out = vec![0.0; frames];
        for (i, sample) in out.chunks_mut(1).enumerate() {
            for (_, pitch, on) in changes.iter().filter(|(at, ..)| *at == i) {
                match on {
                    true => synth.start(*pitch, 100),
                    false => synth.stop(*pitch),
                }
            }
            synth.render(sample);
        }
        out
    }

    #[test]
    fn the_synth_sounds_the_same_as_a_device() {
        let changes = [
            (0, 60, true),
            (0, 64, true),
            (100, 60, false),
            (100, 67, true),
            (300, 64, false),
            (301, 60, true),
            (640, 67, false),
            (700, 72, true),
        ];
        for block in [1, 7, 64, 1_000] {
            let (mut synth, _) = Synth::new(RATE);
            let mut events = EventBuffer::new(8);
            let mut sent = EventBuffer::new(0);
            let mut sound = Vec::new();
            for start in (0..1_000).step_by(block) {
                let frames = block.min(1_000 - start);
                events.clear();
                let due = changes
                    .iter()
                    .filter(|(at, ..)| (start..start + frames).contains(at));
                for &(at, pitch, on) in due {
                    let key = NoteKey(pitch.into());
                    let velocity = 100;
                    let event = match on {
                        true => DeviceEvent::NoteOn {
                            key,
                            pitch,
                            velocity,
                        },
                        false => DeviceEvent::NoteOff { key },
                    };
                    let frame = at - start;
                    events.push(TimedEvent { frame, event }).unwrap();
                }
                let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
                Device::process(
                    &mut synth,
                    ProcessContext {
                        inputs: &[],
                        output: StereoMut {
                            left: &mut left,
                            right: &mut right,
                        },
                        events: events.events(),
                        sent: &mut sent,
                        transport: Transport {
                            playing: false,
                            bpm: 120.0,
                            position: 0.0,
                        },
                    },
                );
                assert_eq!(left, right);
                sound.extend(left);
            }
            assert!(sound == expected(&changes, 1_000), "blocks of {block}");
        }
    }

    #[test]
    fn notes_start_and_end_on_the_exact_sample() {
        let notes = [note(60, 0, 100), note(64, 101, 333), note(67, 900, 100)];
        let (mut player, _controls) = playing(pattern(&notes, 1_000));
        let changes = [
            (0, 60, true),
            (100, 60, false),
            (101, 64, true),
            (434, 64, false),
            (900, 67, true),
            (1_000, 67, false),
            (1_000, 60, true),
            (1_100, 60, false),
            (1_101, 64, true),
            (1_434, 64, false),
        ];
        assert!(run(&mut player, 1_500, 64) == expected(&changes, 1_500));
    }

    #[test]
    fn the_block_size_does_not_change_the_sound() {
        let notes = [note(60, 0, 1_000), note(64, 3, 200), note(64, 203, 400)];
        let render = |block| {
            let (mut player, _controls) = playing(pattern(&notes, 1_000));
            run(&mut player, 5_000, block)
        };
        let whole = render(5_000);
        assert!(peak(&whole) > 0.05);
        for block in [1, 7, 64, 1_000] {
            assert!(render(block) == whole, "blocks of {block}");
        }
    }

    #[test]
    fn the_loop_does_not_drift() {
        // The loop lasts 1,000.4 samples, so rounding each pass would drift.
        let notes = [note(60, 0, 500)];
        let (mut player, _controls) = playing(timed_pattern(&notes, 100_040, SAMPLES_PER_TICK));
        let changes: Vec<_> = (0..50)
            .map(|pass| (f64::from(pass) * 1_000.4).round() as usize)
            .flat_map(|start| [(start, 60, true), (start + 500, 60, false)])
            .collect();
        assert!(run(&mut player, 50_000, 256) == expected(&changes, 50_000));
    }

    #[test]
    fn a_note_as_long_as_the_loop_plays_again_each_time() {
        let (mut player, _controls) = playing(pattern(&[note(60, 0, 1_000)], 1_000));
        let changes = [
            (0, 60, true),
            (1_000, 60, false),
            (1_000, 60, true),
            (2_000, 60, false),
            (2_000, 60, true),
        ];
        assert!(run(&mut player, 2_500, 64) == expected(&changes, 2_500));
    }

    #[test]
    fn it_is_silent_until_told_to_play() {
        let (mut player, mut controls) = synth_player();
        controls
            .set_pattern(pattern(&[note(60, 0, 100)], 1_000))
            .unwrap();
        assert_eq!(peak(&run(&mut player, 2_000, 64)), 0.0);
        assert_eq!(controls.position(), None);
        controls.play_from(0, Sounding::default()).unwrap();
        assert!(peak(&run(&mut player, 100, 64)) > 0.0);
        assert_eq!(controls.position(), Some(100 * TICKS));
    }

    #[test]
    fn playing_without_a_pattern_waits_for_one() {
        let (mut player, mut controls) = synth_player();
        controls.play_from(0, Sounding::default()).unwrap();
        assert_eq!(peak(&run(&mut player, 100, 64)), 0.0);
        assert_eq!(controls.position(), Some(0));
        controls
            .set_pattern(pattern(&[note(60, 0, 100)], 1_000))
            .unwrap();
        assert!(run(&mut player, 90, 64) == expected(&[(0, 60, true)], 90));
    }

    #[test]
    fn stopping_releases_notes_and_playing_starts_again() {
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 900)], 1_000));
        run(&mut player, 500, 64);
        controls.stop().unwrap();
        run(&mut player, 6_000, 64);
        assert_eq!(controls.position(), None);
        assert_eq!(peak(&run(&mut player, 2_000, 64)), 0.0);
        controls.play_from(0, Sounding::default()).unwrap();
        run(&mut player, 10, 64);
        assert_eq!(controls.position(), Some(10 * TICKS));
    }

    #[test]
    fn an_edit_releases_only_the_notes_it_removes() {
        let (low, high) = (note(60, 0, 900), note(72, 0, 900));
        for (edited, changes) in [
            // Removed
            (vec![low], vec![(500, 72, false), (900, 60, false)]),
            // Moved so that it has not started yet
            (
                vec![low, note(72, 600, 100)],
                vec![
                    (500, 72, false),
                    (600, 72, true),
                    (700, 72, false),
                    (900, 60, false),
                ],
            ),
            // Shortened, but not over yet
            (
                vec![low, note(72, 0, 700)],
                vec![(700, 72, false), (900, 60, false)],
            ),
            // A note that should already be playing waits for the next time round
            (
                vec![low, high, note(76, 400, 200)],
                vec![(900, 60, false), (900, 72, false)],
            ),
        ] {
            let (mut player, mut controls) = playing(pattern(&[low, high], 1_000));
            let mut out = run(&mut player, 500, 100);
            controls.set_pattern(pattern(&edited, 1_000)).unwrap();
            out.extend(run(&mut player, 450, 100));
            let mut all = vec![(0, 60, true), (0, 72, true)];
            all.extend(changes);
            assert!(out == expected(&all, 950), "{edited:?}");
        }
    }

    #[test]
    fn a_new_tempo_keeps_the_position() {
        let notes = [note(60, 0, 400), note(64, 500, 100)];
        let (mut player, mut controls) = playing(pattern(&notes, 1_000));
        let mut out = run(&mut player, 300, 100);
        // Half as fast: the last 100 samples of the note now take 200.
        let slower = timed_pattern(&notes, 100_000, SAMPLES_PER_TICK * 2.0);
        controls.set_pattern(slower).unwrap();
        out.extend(run(&mut player, 100, 100));
        assert_eq!(controls.position(), Some(350 * TICKS));
        out.extend(run(&mut player, 400, 100));
        let changes = [(0, 60, true), (500, 60, false), (700, 64, true)];
        assert!(out == expected(&changes, 800));
    }

    #[test]
    fn repeated_edits_never_skip_or_repeat_a_note() {
        // Positions fall between ticks and samples, and edits land everywhere.
        let notes = [note(60, 0, 50), note(64, 77, 50), note(67, 150, 50)];
        let make = || timed_pattern(&notes, 20_000, 0.010_37);
        let (mut player, _controls) = playing(make());
        let steady = run(&mut player, 20_000, 1);
        let (mut player, mut controls) = playing(make());
        let mut edited = Vec::new();
        for _ in 0..20_000 {
            controls.set_pattern(make()).unwrap();
            edited.extend(run(&mut player, 1, 1));
        }
        assert!(steady == edited);
    }

    #[test]
    fn an_edit_on_the_block_where_a_note_is_due_does_not_skip_it() {
        // At 44.1 kHz and 120 beats per minute, the 16th step falls exactly
        // between two samples, and is played on the first sample of a block.
        let sixteenth = 20_160;
        let notes = [PatternNote {
            pitch: 60,
            velocity: 100,
            start: 15 * sixteenth,
            length: sixteenth,
        }];
        let make = |bpm: f64| {
            let samples_per_tick = 44_100.0 * 60.0 / (bpm * 80_640.0);
            timed_pattern(&notes, 32 * sixteenth, samples_per_tick)
        };
        for (start, edits) in [
            (82_688, vec![119.0]),
            (82_688, vec![119.0, 118.0, 60.0]),
            (82_688, vec![120.0, 120.0]),
            (2_905_088, vec![120.0]),
            (2_905_088, vec![121.0, 119.0]),
        ] {
            assert_eq!(start % 256, 0);
            let (mut player, mut controls) = playing(make(120.0));
            run(&mut player, start, 256);
            assert_eq!(player.held, 0);
            for bpm in &edits {
                controls.set_pattern(make(*bpm)).unwrap();
            }
            run(&mut player, 256, 256);
            assert_eq!(player.held, bit(60), "{start} {edits:?}");
        }
    }

    #[test]
    fn a_shorter_song_stops_or_keeps_playing() {
        let (mut player, mut controls) = playing(pattern(&[], 1_000));
        run(&mut player, 1_700, 100);
        // The place is 700, which is after this loop but not after the song.
        let notes = [note(60, 750, 100)];
        let new = |end| {
            let repeat = Some(0..500 * TICKS);
            Pattern::new(
                &notes,
                end * TICKS,
                repeat,
                SAMPLES_PER_TICK,
                TICKS_PER_QUARTER,
            )
        };
        controls.set_pattern(new(900).unwrap()).unwrap();
        assert!(run(&mut player, 90, 100) == expected(&[(50, 60, true)], 90));
        assert_eq!(controls.position(), Some(790 * TICKS));
        // Now it is after the song too.
        controls.set_pattern(pattern(&[], 500)).unwrap();
        run(&mut player, 1, 1);
        assert_eq!(controls.position(), None);
        assert_eq!(player.held, 0);
    }

    #[test]
    fn a_preview_ends_by_itself() {
        let (mut player, mut controls) = synth_player();
        controls.preview(60, 100).unwrap();
        assert!(
            run(&mut player, 13_000, 64) == expected(&[(0, 60, true), (12_000, 60, false)], 13_000)
        );
        assert_eq!(controls.position(), None);
        run(&mut player, 6_000, 64);
        assert_eq!(peak(&run(&mut player, 1_000, 64)), 0.0);
    }

    #[test]
    fn a_new_preview_replaces_the_last() {
        let (mut player, mut controls) = synth_player();
        controls.preview(60, 100).unwrap();
        let mut out = run(&mut player, 1_000, 100);
        controls.preview(64, 100).unwrap();
        out.extend(run(&mut player, 12_500, 100));
        let changes = [
            (0, 60, true),
            (1_000, 60, false),
            (1_000, 64, true),
            (13_000, 64, false),
        ];
        assert!(out == expected(&changes, 13_500));
    }

    #[test]
    fn a_preview_and_the_pattern_do_not_cut_each_other_short() {
        // The preview ends at 12,000 while the pattern still holds the note.
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 20_000)], 30_000));
        controls.preview(60, 100).unwrap();
        run(&mut player, 15_000, 64);
        assert!(peak(&run(&mut player, 4_800, 64)) > 0.05);
        // The pattern's note ends at 100 while the preview goes on.
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 100)], 30_000));
        controls.preview(60, 100).unwrap();
        run(&mut player, 6_000, 64);
        assert!(peak(&run(&mut player, 4_800, 64)) > 0.05);
        // Either way, the note does end.
        run(&mut player, 7_000, 64);
        assert_eq!(peak(&run(&mut player, 1_000, 64)), 0.0);
    }

    #[test]
    fn random_use_leaves_no_note_stuck_and_never_clicks() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let (mut player, mut controls) = synth_player();
        let mut out = Vec::new();
        for _ in 0..2_000 {
            match below(8) {
                0 => controls.play_from(0, Sounding::default()).unwrap(),
                1 => controls.stop().unwrap(),
                2 => controls.preview(30 + below(4) as u8, 100).unwrap(),
                _ => {
                    // Three notes that cannot overlap.
                    let notes: Vec<_> = (0..3)
                        .map(|i| note(30 + below(4) as u8, i * 1_000, 1 + below(1_000) as i64))
                        .collect();
                    let speed = SAMPLES_PER_TICK * (1.0 + below(3) as f64);
                    controls
                        .set_pattern(timed_pattern(&notes, 300_000, speed))
                        .unwrap();
                }
            }
            out.extend(run(&mut player, 1 + below(700) as usize, 128));
        }
        assert!(peak(&out) > 0.05);
        let step = out
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(step < 0.02, "a jump of {step}");
        controls.stop().unwrap();
        run(&mut player, 20_000, 128);
        assert_eq!(peak(&run(&mut player, 5_000, 128)), 0.0);
    }

    #[test]
    fn old_patterns_wait_when_nobody_collects_them() {
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 900)], 1_000));
        for _ in 0..MESSAGE_QUEUE * 3 {
            // Unlike `set_pattern`, this leaves the old ones where they are.
            let next = Box::new(pattern(&[note(60, 0, 900)], 1_000));
            let _ = controls.send(Message::Pattern(next));
            run(&mut player, 10, 10);
        }
        assert_eq!(controls.play_from(0, Sounding::default()), Err(PlayerBusy));
        controls.collect_garbage();
        run(&mut player, 10, 10);
        assert_eq!(controls.play_from(0, Sounding::default()), Ok(()));
    }

    fn refused(notes: &[PatternNote], length: i64) -> Option<PatternError> {
        Pattern::new(notes, length, None, SAMPLES_PER_TICK, TICKS_PER_QUARTER).err()
    }

    #[test]
    fn a_song_needs_real_times() {
        for (length, samples_per_tick, ticks_per_quarter) in [
            // Less than one sample.
            (1, SAMPLES_PER_TICK, TICKS_PER_QUARTER),
            (99, SAMPLES_PER_TICK, TICKS_PER_QUARTER),
            (0, 1.0, TICKS_PER_QUARTER),
            (-100, 1.0, TICKS_PER_QUARTER),
            (-100, -1.0, TICKS_PER_QUARTER),
            (100, 0.0, TICKS_PER_QUARTER),
            (100, -1.0, TICKS_PER_QUARTER),
            (100, f64::NAN, TICKS_PER_QUARTER),
            (100, f64::INFINITY, TICKS_PER_QUARTER),
            (100, f64::MAX, TICKS_PER_QUARTER),
            (100, 1.0, 0),
            (100, 1.0, -1),
        ] {
            let result = Pattern::new(&[], length, None, samples_per_tick, ticks_per_quarter);
            let error = result.err();
            assert_eq!(
                error,
                Some(PatternError::BadTiming),
                "{length} {samples_per_tick}"
            );
        }
        assert_eq!(refused(&[], 100), None);
    }

    #[test]
    fn a_note_outside_the_song_is_refused() {
        for (start, length) in [
            (900, 101),
            (-1, 5),
            (0, 0),
            (5, -1),
            (0, 1_001),
            (i64::MAX, 1),
            (1, i64::MAX),
            (i64::MIN, i64::MIN),
        ] {
            let note = PatternNote {
                pitch: 60,
                velocity: 100,
                start,
                length,
            };
            let error = refused(&[note], 1_000);
            assert_eq!(error, Some(PatternError::OutsideSong), "{note:?}");
        }
        assert_eq!(refused(&[note(60, 0, 10)], 1_000), None);
    }

    #[test]
    fn a_note_outside_midi_is_refused() {
        for (pitch, velocity) in [(128, 100), (255, 100), (60, 0), (60, 128)] {
            let note = PatternNote {
                pitch,
                velocity,
                ..note(60, 0, 1)
            };
            assert_eq!(refused(&[note], 1_000), Some(PatternError::OutsideMidi));
        }
    }

    #[test]
    fn overlapping_notes_of_one_pitch_are_refused() {
        let long = note(60, 2, 5);
        for other in [note(60, 0, 3), note(60, 6, 2), note(60, 3, 1), long] {
            for notes in [[long, other], [other, long]] {
                assert_eq!(refused(&notes, 1_000), Some(PatternError::Overlap));
            }
        }
        // Touching is fine, and so is another pitch.
        let fine = [long, note(60, 0, 2), note(60, 7, 3), note(61, 2, 5)];
        assert_eq!(refused(&fine, 1_000), None);
    }

    #[test]
    fn a_pattern_knows_which_notes_end_before_they_start_again() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let mut found = 0;
        let (patterns, enough) = if cfg!(miri) { (20, 40) } else { (500, 1_000) };
        for _ in 0..patterns {
            let length = 1 + below(12) as i64;
            let mut notes = Vec::new();
            for pitch in [0, 60, 61, 127] {
                let mut start = below(6) as i64;
                while start < length {
                    let long = (1 + below(6) as i64).min(length - start);
                    notes.push(note(pitch, start, long));
                    start += long + below(3) as i64;
                }
            }
            let pattern = pattern(&notes, length);
            for next in 0..=pattern.events.len() {
                let coming = &pattern.events[next..];
                let (mut seen, mut ending) = (0, 0);
                for event in coming {
                    let (pitch, ends) = match event.what {
                        What::End { pitch } => (pitch, true),
                        What::Start { pitch, .. } => (pitch, false),
                        What::Move(_) | What::Slide(_) => panic!("there are none"),
                    };
                    if seen & bit(pitch) == 0 && ends {
                        ending |= bit(pitch);
                    }
                    seen |= bit(pitch);
                }
                assert_eq!(pattern.ending(next), ending);
                found += ending.count_ones();
            }
        }
        assert!(found > enough);
        assert_eq!(pattern(&[], 1).ending(0), 0);
    }

    #[test]
    fn an_edit_after_the_last_event_keeps_a_note_that_ends_with_the_loop() {
        let notes = [note(60, 0, 100), note(64, 500, 500)];
        let (mut player, mut controls) = playing(pattern(&notes, 1_000));
        let mut out = run(&mut player, 700, 100);
        controls.set_pattern(pattern(&notes, 1_000)).unwrap();
        out.extend(run(&mut player, 400, 100));
        let changes = [
            (0, 60, true),
            (100, 60, false),
            (500, 64, true),
            (1_000, 64, false),
            (1_000, 60, true),
        ];
        assert!(out == expected(&changes, 1_100));
    }

    /// One call to a [`Recorder`].
    #[derive(Clone, Debug)]
    struct Call {
        /// The sample at which the call starts.
        start: usize,
        frames: usize,
        events: Vec<TimedEvent>,
        transport: Transport,
    }

    /// A silent device that writes down its calls. It uses the heap to do so.
    struct Recorder {
        calls: Arc<Mutex<Vec<Call>>>,
        parameters: Vec<ParameterDescriptor>,
        config: Option<ProcessConfig>,
    }

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Instrument,
                parameters: self.parameters.clone(),
            })
        }

        fn prepare(&mut self, config: &ProcessConfig) {
            self.config = Some(*config);
        }

        fn process(&mut self, context: ProcessContext<'_>) {
            let config = self.config.expect("it is prepared first");
            let frames = context.output.len();
            assert_eq!(config.sample_rate, RATE);
            assert!(frames <= config.max_frames);
            assert!(context.inputs.is_empty());
            assert!(context.events.is_sorted_by_key(|event| event.frame));
            assert!(context.events.iter().all(|event| event.frame <= frames));
            // It sends as much as it can, every time.
            assert_eq!(context.sent.events(), []);
            let event = DeviceEvent::NoteOff { key: NoteKey(0) };
            for _ in 0..EVENTS {
                let result = context.sent.push(TimedEvent { frame: 0, event });
                assert_eq!(result, Ok(()));
            }
            let one_more = context.sent.push(TimedEvent { frame: 0, event });
            assert_eq!(one_more, Err(EventBufferFull));
            context.output.both(|output| output.fill(0.0));
            let mut calls = self.calls.lock().unwrap();
            let start = calls.last().map_or(0, |call| call.start + call.frames);
            calls.push(Call {
                start,
                frames,
                events: context.events.to_vec(),
                transport: context.transport,
            });
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    /// A note's pitch, and the samples where it starts and ends.
    type Heard = (u8, usize, Option<usize>);

    /// Plays on a [`Recorder`].
    struct Recording {
        player: Player,
        controls: PlayerControls,
        calls: Arc<Mutex<Vec<Call>>>,
    }

    impl Recording {
        fn new(parameters: Vec<ParameterDescriptor>) -> Self {
            let calls = Arc::<Mutex<Vec<Call>>>::default();
            let recorder = Recorder {
                calls: calls.clone(),
                parameters,
                config: None,
            };
            let (player, controls) = Player::new(RATE, MAX_FRAMES, Box::new(recorder));
            Self {
                player,
                controls,
                calls,
            }
        }

        fn playing(pattern: Pattern) -> Self {
            let mut recording = Self::new(Vec::new());
            recording.controls.set_pattern(pattern).unwrap();
            recording
                .controls
                .play_from(0, Sounding::default())
                .unwrap();
            recording
        }

        /// Plays one block, and returns the calls that it took.
        fn block(&mut self, frames: usize) -> Vec<Call> {
            let before = self.calls.lock().unwrap().len();
            let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            self.player.process(&[], output);
            assert!(left.iter().chain(&right).all(|sample| *sample == 0.0));
            let calls = self.calls.lock().unwrap()[before..].to_vec();
            assert_eq!(calls.iter().map(|call| call.frames).sum::<usize>(), frames);
            calls
        }

        /// Every event so far, with its sample since the start.
        fn events(&self) -> Vec<(usize, DeviceEvent)> {
            let calls = self.calls.lock().unwrap();
            let events = calls.iter().flat_map(|call| {
                let events = call.events.iter();
                events.map(|event| (call.start + event.frame, event.event))
            });
            events.collect()
        }

        /// Every note so far: its pitch, and the samples where it starts and ends.
        /// This checks that each note ends at most once, with its own key.
        fn notes(&self) -> Vec<Heard> {
            let mut notes: Vec<(NoteKey, Heard)> = Vec::new();
            for (at, event) in self.events() {
                match event {
                    DeviceEvent::NoteOn { key, pitch, .. } => {
                        assert!(notes.iter().all(|(other, _)| *other != key));
                        notes.push((key, (pitch, at, None)));
                    }
                    DeviceEvent::NoteOff { key } => {
                        let note = notes.iter_mut().find(|(other, _)| *other == key);
                        let (_, (_, _, end)) = note.expect("a note starts before it ends");
                        assert_eq!(end.replace(at), None, "{key:?} ended twice");
                    }
                    DeviceEvent::SetParameter { .. } | DeviceEvent::Cut => {
                        panic!("nobody sent one")
                    }
                    DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::MoveNote { .. } => {}
                }
            }
            notes.into_iter().map(|(_, note)| note).collect()
        }

        /// The pitches of the notes that have ended, in that order.
        fn ended(&self) -> Vec<u8> {
            let mut pitches = Vec::new();
            let mut ended = Vec::new();
            for (_, event) in self.events() {
                match event {
                    DeviceEvent::NoteOn { key, pitch, .. } => pitches.push((key, pitch)),
                    DeviceEvent::NoteOff { key } => {
                        ended.extend(pitches.iter().filter(|(k, _)| *k == key).map(|(_, p)| *p));
                    }
                    _ => {}
                }
            }
            ended
        }

        /// Everything that was sent about the two wheels.
        fn wheels(&self) -> Vec<DeviceEvent> {
            let events = self.events().into_iter().map(|(_, event)| event);
            events
                .filter(|event| {
                    matches!(event, DeviceEvent::Bend { .. } | DeviceEvent::Wheel { .. })
                })
                .collect()
        }

        /// Plays each of these in a block of its own.
        fn act(&mut self, actions: &[(u64, LiveAction)]) {
            for (key, action) in actions {
                self.controls.play_live(live(*key, 0, *action)).unwrap();
                self.block(64);
            }
        }
    }

    #[test]
    fn a_key_that_rubs_out_is_silent_and_still_reported() {
        let mut recording = Recording::playing(pattern(&[], 1_000));
        recording.controls.set_rubbing(true).unwrap();
        recording.act(&[(1, start(60)), (1, LiveAction::End)]);
        assert_eq!(recording.notes(), []);
        let played = everything_played(&mut recording.controls);
        let actions: Vec<_> = played
            .iter()
            .map(|played| match played {
                Played::Note { note, place } => (note.action, place.is_some()),
                Played::Stopped { .. } => panic!("nothing stopped"),
            })
            .collect();
        assert_eq!(actions, [(start(60), true), (LiveAction::End, true)]);
    }

    #[test]
    fn the_songs_notes_of_a_held_pitch_are_silent_while_it_rubs_out() {
        let notes = [
            note(38, 100, 10),
            note(36, 100, 10),
            note(38, 300, 10),
            note(38, 500, 10),
        ];
        let mut recording = Recording::playing(pattern(&notes, 1_000));
        recording.controls.set_rubbing(true).unwrap();
        recording.act(&[(1, start(38))]);
        recording.block(256);
        recording.act(&[(1, LiveAction::End)]);
        recording.block(256);
        // The key came up at sample 320, so the note at 300 never sounded.
        assert_eq!(
            recording.notes(),
            [(36, 100, Some(110)), (38, 500, Some(510))]
        );
    }

    #[test]
    fn pressing_a_key_that_rubs_out_presses_no_other_note() {
        let mut recording = Recording::playing(pattern(&[], 1_000));
        recording.controls.set_rubbing(true).unwrap();
        recording.act(&[(1, start(38))]);
        recording.controls.set_rubbing(false).unwrap();
        recording.act(&[(2, start(60)), (1, LiveAction::Press(90))]);
        let pressed = recording.events();
        let pressed = pressed
            .iter()
            .filter(|(_, event)| matches!(event, DeviceEvent::MoveNote { .. }));
        assert_eq!(pressed.count(), 0);
    }

    #[test]
    fn the_pedal_does_not_keep_rubbing_out() {
        let mut recording = Recording::playing(pattern(&[note(38, 300, 10)], 1_000));
        recording.controls.set_rubbing(true).unwrap();
        let pedal = LiveAction::Move(Movement::Pedal(true));
        recording.act(&[(9, pedal), (1, start(38)), (1, LiveAction::End)]);
        recording.block(256);
        assert_eq!(recording.notes(), [(38, 300, Some(310))]);
    }

    #[test]
    fn the_song_is_heard_again_once_rubbing_out_is_off() {
        let mut recording = Recording::playing(pattern(&[note(38, 300, 10)], 1_000));
        recording.controls.set_rubbing(true).unwrap();
        recording.act(&[(1, start(38))]);
        recording.controls.set_rubbing(false).unwrap();
        recording.block(320);
        // The key is still down, and it made no sound of its own.
        recording.act(&[(1, LiveAction::End)]);
        assert_eq!(recording.notes(), [(38, 300, Some(310))]);
    }

    #[test]
    fn events_arrive_on_their_exact_samples() {
        let notes = [note(60, 0, 100), note(64, 100, 50), note(67, 101, 500)];
        let mut recording = Recording::playing(pattern(&notes, 1_000));
        let calls = recording.block(256);
        assert_eq!(calls.len(), 1);
        let event = |frame, event| TimedEvent { frame, event };
        let on = |key, pitch| DeviceEvent::NoteOn {
            key: NoteKey(key),
            pitch,
            velocity: 100,
        };
        let off = |key| DeviceEvent::NoteOff { key: NoteKey(key) };
        let events = [
            event(0, on(0, 60)),
            event(100, off(0)),
            event(100, on(1, 64)),
            event(101, on(2, 67)),
            event(150, off(1)),
        ];
        assert_eq!(calls[0].events, events);
    }

    #[test]
    fn a_full_event_list_loses_nothing() {
        // One event of each kind on nearly every sample.
        let notes: Vec<_> = (0..300).map(|i| note((i % 128) as u8, i, 1)).collect();
        let mut recording = Recording::playing(pattern(&notes, 1_000));
        let calls = recording.block(400);
        assert_eq!(recording.events().len(), 600);
        let notes: Vec<_> = notes
            .iter()
            .zip(0..)
            .map(|(note, start)| (note.pitch, start, Some(start + 1)))
            .collect();
        assert_eq!(recording.notes(), notes);
        // Each call goes up to its last event.
        let ends: Vec<_> = calls.iter().map(|c| (c.frames, c.events.len())).collect();
        assert_eq!(ends[0], (128, 256));
        assert_eq!(calls[0].events.last().unwrap().frame, 128);
        assert_eq!(ends.iter().map(|(_, events)| events).sum::<usize>(), 600);
        // The time goes on through all of them.
        for call in &calls {
            let position = call.start as f64 / RATE;
            assert!((call.transport.position - position).abs() < 1e-9);
        }

        // 300 notes, each a tick long, that all round to the first sample.
        let short = |i: i64| PatternNote {
            pitch: (i % 128) as u8,
            velocity: 100,
            start: i / 128 * 2,
            length: 1,
        };
        let notes: Vec<_> = (0..300).map(short).collect();
        let mut recording = Recording::playing(pattern(&notes, 1_000));
        let calls = recording.block(400);
        let sizes: Vec<_> = calls.iter().map(|c| (c.frames, c.events.len())).collect();
        assert_eq!(sizes, [(0, 256), (0, 256), (400, 88)]);
        assert!(recording.events().iter().all(|(at, _)| *at == 0));
        assert!(recording.notes().iter().all(|note| note.2 == Some(0)));
    }

    #[test]
    fn a_full_list_sounds_the_same_on_the_synth() {
        let notes: Vec<_> = (0..300).map(|i| note((i % 128) as u8, i, 1)).collect();
        let (mut player, _controls) = playing(pattern(&notes, 1_000));
        let changes: Vec<_> = (0..300)
            .flat_map(|i| {
                let pitch = (i % 128) as u8;
                [(i, pitch, true), (i + 1, pitch, false)]
            })
            .collect();
        // A note ends before another starts on the same sample, as in a pattern.
        let mut in_order = changes;
        in_order.sort_by_key(|(at, _, on)| (*at, *on));
        assert!(run(&mut player, 900, 900) == expected(&in_order, 900));
    }

    fn parameter(id: u32, kind: ParameterKind) -> ParameterDescriptor {
        ParameterDescriptor {
            id: ParameterId(id),
            name: "Test".into(),
            group: "".into(),
            main: true,
            help: None,
            kind,
        }
    }

    fn number(id: u32, min: f32, max: f32) -> ParameterDescriptor {
        let kind = ParameterKind::Number {
            unit: "".into(),
            min,
            max,
            default: min,
            curve: Curve::Linear,
            smoothing_ms: 0.0,
        };
        parameter(id, kind)
    }

    #[test]
    fn parameter_changes_are_limited_and_unknown_ones_ignored() {
        let names = Vec::new();
        let empty = parameter(3, ParameterKind::Choice { names, default: 0 });
        let parameters = vec![number(1, 0.0, 10.0), number(2, 5.0, -5.0), empty];
        let mut recording = Recording::new(parameters.clone());
        let controls = &mut recording.controls;
        assert_eq!(controls.descriptor().parameters, parameters);
        for (id, value) in [
            (1, 3.5),
            (1, 99.0),
            (1, f32::NAN),
            (1, f32::INFINITY),
            (2, 0.0),
            (3, 0.0),
            (4, 1.0),
        ] {
            assert_eq!(controls.set_parameter(ParameterId(id), value), Ok(()));
        }
        let set = |id, value| {
            let id = ParameterId(id);
            (0, DeviceEvent::SetParameter { id, value })
        };
        // The one with its limits the wrong way round takes the highest.
        let expected = [set(1, 3.5), set(1, 10.0), set(2, -5.0)];
        recording.block(64);
        assert_eq!(recording.events(), expected);
        // Even without any samples, a change arrives.
        recording
            .controls
            .set_parameter(ParameterId(1), 1.0)
            .unwrap();
        recording.block(0);
        assert_eq!(recording.events().last(), Some(&(64, set(1, 1.0).1)));
        let id = ParameterId(1);
        let results: Vec<_> = (0..=MESSAGE_QUEUE)
            .map(|_| recording.controls.set_parameter(id, 1.0))
            .collect();
        assert_eq!(results.last(), Some(&Err(PlayerBusy)));
    }

    #[test]
    fn every_note_ends_once_with_its_own_key() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let mut recording = Recording::new(Vec::new());
        let (blocks, enough) = if cfg!(miri) { (40, 20) } else { (1_000, 500) };
        for _ in 0..blocks {
            for _ in 0..below(3) {
                let controls = &mut recording.controls;
                match below(11) {
                    8 | 9 => {
                        let note = live(below(40), 0, start(30 + below(4) as u8));
                        controls.play_live(note).unwrap();
                    }
                    10 => {
                        let end = live(below(40), 0, LiveAction::End);
                        controls.play_live(end).unwrap();
                    }
                    0 | 1 => controls.play_from(0, Sounding::default()).unwrap(),
                    2 => controls.stop().unwrap(),
                    3 | 4 => controls.preview(30 + below(4) as u8, 100).unwrap(),
                    _ => {
                        let notes: Vec<_> = (0..6)
                            .map(|i| {
                                let (pitch, length) = (30 + below(4) as u8, 1 + below(500));
                                note(pitch, i * 500, length as i64)
                            })
                            .collect();
                        let speed = SAMPLES_PER_TICK * (1.0 + below(3) as f64);
                        let pattern = timed_pattern(&notes, 300_000, speed);
                        controls.set_pattern(pattern).unwrap();
                    }
                }
            }
            recording.block(below(900) as usize);
        }
        recording.controls.stop().unwrap();
        for key in 0..40 {
            let end = live(key, 0, LiveAction::End);
            recording.controls.play_live(end).unwrap();
        }
        for _ in 0..3 {
            recording.block(MAX_FRAMES);
        }
        assert!(recording.player.live.iter().all(Option::is_none));
        let notes = recording.notes();
        assert!(notes.len() > enough, "{}", notes.len());
        for (pitch, start, end) in notes {
            assert!(end.is_some_and(|end| end >= start), "{pitch} at {start}");
        }
    }

    #[test]
    fn a_preview_and_the_melody_end_separately() {
        for length in [20_000, 100] {
            let notes = [note(60, 0, length)];
            let mut recording = Recording::playing(pattern(&notes, 30_000));
            recording.controls.preview(60, 90).unwrap();
            for _ in 0..5 {
                recording.block(MAX_FRAMES);
            }
            let notes = recording.notes();
            assert_eq!(
                notes,
                [(60, 0, Some(12_000)), (60, 0, Some(length as usize))]
            );
        }
    }

    /// Checks the time that each call is given, for a loop that started on sample 0
    /// of the first call.
    fn check_time(calls: &[Call], length: f64, samples_per_quarter: f64) {
        for call in calls {
            let Transport {
                playing,
                bpm,
                position,
            } = call.transport;
            assert!(playing);
            assert!((bpm - 60.0 * RATE / samples_per_quarter).abs() < 1e-9);
            let at = call.start - calls[0].start;
            // The loop starts on the nearest sample to its exact time.
            let started = |loops: usize| (loops as f64 * length).round() as usize;
            let loops = (0..)
                .take_while(|loops| started(*loops) <= at)
                .last()
                .unwrap();
            let expected = (at as f64 - loops as f64 * length).max(0.0);
            let position = position * samples_per_quarter;
            assert!((position - expected).abs() < 1e-6, "{position} at {at}");
            // It does not go past the start of the next loop.
            assert!(at + call.frames <= started(loops + 1), "{call:?}");
        }
    }

    #[test]
    fn devices_are_told_the_time() {
        // Before there is a pattern.
        let mut recording = Recording::new(Vec::new());
        let time = |playing, bpm, position| Transport {
            playing,
            bpm,
            position,
        };
        let told = |calls: Vec<Call>| calls.iter().map(|call| call.transport).collect::<Vec<_>>();
        assert_eq!(told(recording.block(64)), [time(false, 120.0, 0.0)]);
        recording
            .controls
            .play_from(0, Sounding::default())
            .unwrap();
        assert_eq!(told(recording.block(64)), [time(true, 120.0, 0.0)]);
        assert_eq!(told(recording.block(64)), [time(true, 120.0, 0.0)]);
        // One quarter note lasts a second here, which is 60 a minute.
        recording
            .controls
            .set_pattern(pattern(&[], 96_000))
            .unwrap();
        recording.block(4_800);
        assert_eq!(told(recording.block(64)), [time(true, 60.0, 0.1)]);
        recording.controls.stop().unwrap();
        assert_eq!(told(recording.block(64)), [time(false, 60.0, 0.0)]);

        // Across the loop point, with and without notes.
        for notes in [vec![], vec![note(60, 0, 300), note(64, 700, 300)]] {
            let mut recording = Recording::playing(pattern(&notes, 1_000));
            let calls: Vec<_> = (0..4).flat_map(|_| recording.block(1_300)).collect();
            check_time(&calls, 1_000.0, RATE);
            let starts: Vec<_> = calls.iter().map(|call| call.start).collect();
            assert_eq!(
                starts,
                [0, 1_000, 1_300, 2_000, 2_600, 3_000, 3_900, 4_000, 5_000]
            );

            // The loop starts a little before its exact time, or a little after.
            let mut recording =
                Recording::playing(timed_pattern(&notes, 100_040, SAMPLES_PER_TICK));
            let calls: Vec<_> = (0..40).flat_map(|_| recording.block(256)).collect();
            check_time(&calls, 1_000.4, RATE);
            let starts: Vec<_> = calls.iter().map(|call| call.start).collect();
            for start in [1_000, 2_001, 3_001, 4_002, 5_002, 6_002, 7_003] {
                assert!(starts.contains(&start), "no call at {start}");
            }
        }

        // A loop of one sample.
        let mut recording = Recording::playing(pattern(&[note(60, 0, 1)], 1));
        let calls = recording.block(50);
        assert_eq!(calls.len(), 50);
        check_time(&calls, 1.0, RATE);
    }

    #[test]
    fn a_new_tempo_near_the_loop_point_keeps_the_time() {
        // After 1,000 samples, the loop has started again, 0.4 samples early.
        for (played, before, after) in [
            // 1.4 samples are left, which take 4.2 at the new speed.
            (999, 999.0, 4),
            (1_000, 1_000.0, 1),
            (1_001, 0.6, 2_999),
        ] {
            let new = |speed| timed_pattern(&[], 100_040, SAMPLES_PER_TICK * speed);
            let mut recording = Recording::playing(new(1.0));
            recording.block(played);
            recording.controls.set_pattern(new(3.0)).unwrap();
            let calls = recording.block(4_000);
            let quarters: Vec<_> = calls.iter().map(|c| c.transport.position * RATE).collect();
            assert!((quarters[0] - before).abs() < 1e-6, "{quarters:?}");
            assert_eq!(calls[0].frames, after, "{calls:?}");
            // Then it starts again, at most half a sample from the exact time.
            assert!(quarters[1] * 3.0 <= 0.5, "{quarters:?}");
            assert!(calls.iter().all(|call| call.transport.bpm == 20.0));
        }
    }

    #[test]
    fn sent_notes_never_pile_up() {
        // The recorder checks that the list is empty, then fills it, in every call.
        let mut recording = Recording::playing(pattern(&[note(60, 0, 5)], 10));
        let calls: Vec<_> = (0..100).flat_map(|_| recording.block(64)).collect();
        assert!(calls.len() > 640);
        assert_eq!(recording.player.sent.events().len(), EVENTS);
    }

    fn live(key: u64, time_nanos: u64, action: LiveAction) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos,
            action,
        }
    }

    fn start(pitch: u8) -> LiveAction {
        LiveAction::Start {
            pitch,
            velocity: 100,
        }
    }

    fn everything_played(controls: &mut PlayerControls) -> Vec<Played> {
        std::iter::from_fn(|| controls.next_played()).collect()
    }

    #[test]
    fn a_live_note_starts_with_the_next_block() {
        for playing in [false, true] {
            let mut recording = Recording::new(Vec::new());
            if playing {
                let empty = pattern(&[], 1_000);
                recording.controls.set_pattern(empty).unwrap();
                recording
                    .controls
                    .play_from(0, Sounding::default())
                    .unwrap();
            }
            recording.block(64);
            let controls = &mut recording.controls;
            controls.play_live(live(1, 0, start(60))).unwrap();
            recording.block(64);
            recording.block(64);
            assert_eq!(recording.notes(), [(60, 64, None)]);
            let controls = &mut recording.controls;
            controls.play_live(live(1, 0, LiveAction::End)).unwrap();
            recording.block(64);
            assert_eq!(recording.notes(), [(60, 64, Some(192))]);
            let played = everything_played(&mut recording.controls);
            let actions: Vec<_> = played
                .iter()
                .map(|played| match played {
                    Played::Note { note, place } => (note.action, place.is_some()),
                    Played::Stopped { .. } => panic!("nothing stopped"),
                })
                .collect();
            assert_eq!(actions, [(start(60), playing), (LiveAction::End, playing)]);
        }
    }

    /// A note device that plays every note an octave higher.
    #[derive(Default)]
    struct Higher {
        /// How often it was told to let go of the notes it keeps.
        gone: Arc<std::sync::atomic::AtomicUsize>,
        /// Each key that is down, and the number of its note.
        down: Vec<(NoteKey, u32)>,
        next: u32,
    }

    impl Device for Higher {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "higher".into(),
                name: "Higher".into(),
                kind: DeviceKind::Notes,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {
            self.down.reserve(1_000);
        }

        fn process(&mut self, context: ProcessContext<'_>) {
            for TimedEvent { frame, event } in context.events {
                let mut send = |event| {
                    let frame = *frame;
                    context.sent.push(TimedEvent { frame, event }).unwrap();
                };
                match *event {
                    DeviceEvent::NoteOn {
                        key,
                        pitch,
                        velocity,
                    } => {
                        self.down.push((key, self.next));
                        send(DeviceEvent::NoteOn {
                            key: own_key(self.next),
                            pitch: pitch + 12,
                            velocity,
                        });
                        self.next += 1;
                    }
                    DeviceEvent::NoteOff { key } => {
                        if let Some(at) = self.down.iter().position(|(other, _)| *other == key) {
                            let key = own_key(self.down.remove(at).1);
                            send(DeviceEvent::NoteOff { key });
                        }
                    }
                    DeviceEvent::Cut => {
                        for (_, number) in self.down.drain(..) {
                            let key = own_key(number);
                            send(DeviceEvent::NoteOff { key });
                        }
                    }
                    DeviceEvent::Join { .. } => {}
                    DeviceEvent::LetGoKept => {
                        self.gone.fetch_add(1, Ordering::Relaxed);
                    }
                    other => panic!("{other:?} is not for notes"),
                }
            }
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    /// Plays this pattern with a [`Higher`] before the recorder, if there is one.
    fn with_higher(pattern: Option<Pattern>, on: bool) -> Recording {
        let calls = Arc::<Mutex<Vec<Call>>>::default();
        let recorder = Recorder {
            calls: calls.clone(),
            parameters: Vec::new(),
            config: None,
        };
        let higher: Box<dyn Device> = Box::new(Higher::default());
        let (player, mut controls) =
            Player::create(RATE, MAX_FRAMES, Box::new(recorder), Some(higher), None);
        assert_eq!(controls.note_descriptor().unwrap().id, "higher");
        controls.switch_notes(on).unwrap();
        if let Some(pattern) = pattern {
            controls.set_pattern(pattern).unwrap();
            controls.play_from(0, Sounding::default()).unwrap();
        }
        Recording {
            player,
            controls,
            calls,
        }
    }

    #[test]
    fn a_note_device_changes_the_notes_on_their_exact_samples() {
        let notes = [note(60, 5, 100), note(64, 105, 300), note(60, 105, 20)];
        for block in [1, 7, 64, 500] {
            let play = |on| {
                let mut recording = with_higher(Some(pattern(&notes, 450)), on);
                (0..1_000_usize.div_ceil(block)).for_each(|_| drop(recording.block(block)));
                recording.notes()
            };
            let (plain, mut higher) = (play(false), play(true));
            assert_eq!(plain[0], (60, 5, Some(105)));
            assert!(plain.len() > 3);
            for (pitch, ..) in &mut higher {
                *pitch -= 12;
            }
            assert_eq!(higher, plain);
        }
    }

    #[test]
    fn previews_go_past_the_note_device() {
        let mut recording = with_higher(None, true);
        recording.controls.preview(60, 100).unwrap();
        let moved = LiveAction::Move(Movement::Wheel(5));
        recording.controls.play_live(live(2, 0, moved)).unwrap();
        recording.controls.play_live(live(1, 0, start(60))).unwrap();
        recording.block(64);
        let notes = recording.notes();
        assert_eq!(notes, [(60, 0, None), (72, 0, None)]);
        let wheel = |(_, event): &(_, _)| matches!(event, DeviceEvent::Wheel { .. });
        assert!(recording.events().iter().any(wheel));
    }

    #[test]
    fn switching_the_note_device_moves_the_keys_that_are_down() {
        let mut recording = with_higher(Some(pattern(&[note(60, 0, 900)], 1_000)), false);
        recording.controls.play_live(live(1, 0, start(70))).unwrap();
        recording.block(100);
        recording.controls.switch_notes(true).unwrap();
        recording.block(100);
        // Once more changes nothing.
        recording.controls.switch_notes(true).unwrap();
        recording.block(100);
        recording.controls.switch_notes(false).unwrap();
        recording.block(100);
        let mut heard = vec![
            (70, 0, Some(100)),
            (60, 0, Some(100)),
            (82, 100, Some(300)),
            (72, 100, Some(300)),
        ];
        assert_eq!(recording.notes(), heard);
        // On again, it has the same keys, and then they come up.
        recording.controls.switch_notes(true).unwrap();
        recording.block(100);
        let up = live(1, 0, LiveAction::End);
        recording.controls.play_live(up).unwrap();
        recording.block(450);
        heard.extend([(82, 400, Some(500)), (72, 400, Some(900))]);
        assert_eq!(recording.notes(), heard);
    }

    #[test]
    fn stopping_ends_every_note_of_the_note_device() {
        for play_again in [false, true] {
            let mut recording = with_higher(Some(pattern(&[note(60, 0, 900)], 1_000)), true);
            recording.controls.play_live(live(1, 0, start(70))).unwrap();
            recording.block(100);
            if play_again {
                let controls = &mut recording.controls;
                controls.play_from(95_000, Sounding::default()).unwrap();
            } else {
                recording.controls.stop().unwrap();
            }
            recording.block(40);
            let up = live(1, 0, LiveAction::End);
            recording.controls.play_live(up).unwrap();
            recording.controls.switch_notes(false).unwrap();
            recording.block(10);
            let ended = [(82, 0, Some(100)), (72, 0, Some(100))];
            assert_eq!(recording.notes(), ended);
        }
    }

    #[test]
    fn any_number_of_notes_goes_through_the_note_device_without_the_heap() {
        // 1,280 events on two samples, which is more than any list holds.
        let notes: Vec<_> = (0..115)
            .flat_map(|pitch| (0..6).map(move |i| note(pitch, 10 + i, 1)))
            .collect();
        let mut recording = with_higher(Some(pattern(&notes, 100)), true);
        recording.block(100);
        let heard = recording.notes();
        assert_eq!(heard.len(), notes.len());
        let whole = |(_, start, end): &Heard| *end == Some(start + 1);
        assert!(heard.iter().all(whole));

        let synth = Box::new(Synth::new(RATE).0);
        let higher: Box<dyn Device> = Box::new(Higher::default());
        let (mut player, mut controls) =
            Player::create(RATE, MAX_FRAMES, synth, Some(higher), None);
        controls.set_pattern(pattern(&notes, 100)).unwrap();
        controls.switch_notes(true).unwrap();
        controls.play_from(0, Sounding::default()).unwrap();
        // This checks the heap.
        assert!(peak(&run(&mut player, 1_000, 64)) > 0.0);
    }

    #[test]
    fn only_a_keyboard_that_is_gone_takes_the_kept_notes_of_the_note_device() {
        let gone = Arc::<std::sync::atomic::AtomicUsize>::default();
        let higher = Higher {
            gone: gone.clone(),
            ..Higher::default()
        };
        let synth = Box::new(Synth::new(RATE).0);
        let (mut player, mut controls) =
            Player::create(RATE, MAX_FRAMES, synth, Some(Box::new(higher)), None);
        controls.switch_notes(true).unwrap();
        controls.play_live(live(1, 0, pedal(true))).unwrap();
        controls.play_live(live(1, 0, start(60))).unwrap();
        // These check the heap.
        run(&mut player, 128, 64);
        // A key that the note device never had takes nothing.
        controls.end_live(5..=9, 0).unwrap();
        run(&mut player, 128, 64);
        assert_eq!(gone.load(Ordering::Relaxed), 0);
        controls.end_live(0..=4, 0).unwrap();
        run(&mut player, 128, 64);
        assert_eq!(gone.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_keyboard_unplugged_takes_the_notes_kept_of_keys_held_before_the_device_was_on() {
        let gone = Arc::<std::sync::atomic::AtomicUsize>::default();
        let higher = Higher {
            gone: gone.clone(),
            ..Higher::default()
        };
        let synth = Box::new(Synth::new(RATE).0);
        let (mut player, mut controls) =
            Player::create(RATE, MAX_FRAMES, synth, Some(Box::new(higher)), None);
        controls.play_live(live(1, 0, start(60))).unwrap();
        run(&mut player, 128, 64);
        controls.switch_notes(true).unwrap();
        run(&mut player, 128, 64);
        controls.end_live(0..=4, 0).unwrap();
        run(&mut player, 128, 64);
        assert_eq!(gone.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn live_notes_are_limited_to_what_midi_allows() {
        let mut recording = Recording::new(Vec::new());
        for (key, pitch, velocity) in [(1, 200, 0), (2, 5, 255)] {
            let action = LiveAction::Start { pitch, velocity };
            recording.controls.play_live(live(key, 0, action)).unwrap();
        }
        recording.block(64);
        let started: Vec<_> = recording
            .events()
            .into_iter()
            .map(|(_, event)| match event {
                DeviceEvent::NoteOn {
                    pitch, velocity, ..
                } => (pitch, velocity),
                _ => panic!("{event:?}"),
            })
            .collect();
        assert_eq!(started, [(127, 1), (5, 127)]);
        let Some(Played::Note { note, .. }) = recording.controls.next_played() else {
            panic!("it was played");
        };
        let limited = LiveAction::Start {
            pitch: 127,
            velocity: 1,
        };
        assert_eq!(note.action, limited);
    }

    #[test]
    fn a_live_note_and_the_loop_end_separately() {
        for live_end in [300, 700] {
            let mut recording = Recording::playing(pattern(&[note(60, 0, 500)], 10_000));
            let controls = &mut recording.controls;
            controls.play_live(live(1, 0, start(60))).unwrap();
            recording.block(live_end);
            let controls = &mut recording.controls;
            controls.play_live(live(1, 0, LiveAction::End)).unwrap();
            recording.block(1_000);
            let mut ends: Vec<_> = recording.notes().iter().map(|note| note.2).collect();
            ends.sort();
            let mut expected = [Some(live_end), Some(500)];
            expected.sort();
            assert_eq!(ends, expected);
        }
    }

    #[test]
    fn a_second_start_with_the_same_key_ends_the_first() {
        let mut recording = Recording::new(Vec::new());
        for pitch in [60, 64] {
            let note = live(1, 0, start(pitch));
            recording.controls.play_live(note).unwrap();
            recording.block(64);
        }
        let end = live(1, 0, LiveAction::End);
        recording.controls.play_live(end).unwrap();
        // This one has nothing to end.
        recording.controls.play_live(end).unwrap();
        recording.block(64);
        assert_eq!(recording.notes(), [(60, 0, Some(64)), (64, 64, Some(128))]);
        assert_eq!(everything_played(&mut recording.controls).len(), 3);
    }

    #[test]
    fn live_notes_know_their_place() {
        // Long after the clock began, as on a real computer.
        const BEGAN: u64 = 5_000_000_000_000_000;
        let blocks: &[usize] = if cfg!(miri) {
            &[256]
        } else {
            &[1, 64, 256, 1_000]
        };
        // The same as in a song, at an awkward tempo. The loop is two quarter notes.
        const QUARTER: i64 = 80_640;
        let length = 2 * QUARTER;
        let speed = |rate: f64| rate * 60.0 / (133.7 * QUARTER as f64);
        // How long after the start of its block each note is played, in samples.
        let offsets = |block: f64| [0.0, block / 2.0, -0.3, -2.0 * block, -700.0];
        for rate in [44_100.0, 48_000.0] {
            let samples_per_tick = speed(rate);
            let loop_samples = length as f64 * samples_per_tick;
            let nanos = |samples: f64| (BEGAN as i64 + (samples * 1e9 / rate) as i64) as u64;
            for &block in blocks {
                for offset in offsets(block as f64) {
                    let device = Box::new(Synth::new(rate).0);
                    let (mut player, mut controls) = Player::new(rate, MAX_FRAMES, device);
                    let clock = player.block_clock();
                    let pattern =
                        Pattern::new(&[], length, Some(0..length), samples_per_tick, QUARTER)
                            .unwrap();
                    controls.set_pattern(pattern).unwrap();
                    controls.play_from(0, Sounding::default()).unwrap();
                    let mut wrapped = 0;
                    let count = (loop_samples * 2.2) as usize / block;
                    for i in 0..count {
                        let at = (i * block) as f64;
                        clock.set(nanos(at));
                        // Near the loop point, and now and then elsewhere.
                        let here = at % loop_samples;
                        let tried = here < 1_000.0 || i % 97 == 0;
                        if tried {
                            let note = live(1, nanos(at + offset), start(60));
                            controls.play_live(note).unwrap();
                        }
                        let (mut left, mut right) = (vec![0.0; block], vec![0.0; block]);
                        let output = StereoMut {
                            left: &mut left,
                            right: &mut right,
                        };
                        player.process(&[], output);
                        if !tried {
                            continue;
                        }
                        let played = controls.next_played();
                        let Some(Played::Note { place, .. }) = played else {
                            panic!("{played:?}");
                        };
                        let place = place.expect("the loop is playing");
                        let exact = ((at + offset) / samples_per_tick).max(0.0);
                        // Half a sample, so that a length is within one.
                        let near = 0.5 / samples_per_tick;
                        assert!(
                            (place.total as f64 - exact).abs() <= near,
                            "{place:?} {exact}"
                        );
                        assert!((0..length).contains(&place.tick), "{place:?}");
                        let apart = (place.tick as f64 - exact).rem_euclid(length as f64);
                        let apart = apart.min(length as f64 - apart);
                        assert!(apart <= near, "{place:?} {exact}");
                        wrapped += usize::from(at > loop_samples && here + offset < 0.0);
                    }
                    // The other offsets only cross it by chance.
                    assert!(wrapped > 0 || -offset < block as f64, "{offset} in {block}");
                }
            }
        }
    }

    /// Plays one block at this time, with one live note, and returns its place.
    fn place_at(recording: &mut Recording, block: u64, note: u64) -> Option<Place> {
        recording.player.block_clock().set(block);
        let note = live(1, note, start(60));
        recording.controls.play_live(note).unwrap();
        recording.block(48);
        match everything_played(&mut recording.controls).last() {
            Some(Played::Note { place, .. }) => *place,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unusual_times_still_give_a_sensible_place() {
        // One millisecond is 48 samples, so each block lasts one.
        const MS: u64 = 1_000_000;
        let place = |samples: i64| {
            Some(Place {
                tick: samples % 1_000 * TICKS,
                total: samples * TICKS,
                pass: samples / 1_000,
            })
        };
        let new = || Recording::playing(pattern(&[], 1_000));
        // From before Play, however long before.
        let mut recording = new();
        assert_eq!(place_at(&mut recording, 50_000 * MS, 1), place(0));
        // Without a time for the block, it is where the block is.
        assert_eq!(place_at(&mut recording, 0, 77), place(48));
        // Half a second and more ahead makes no sense beyond a point.
        let far = place_at(&mut recording, MS, u64::MAX).unwrap();
        assert!(far.total <= (96 + 48_000) * TICKS, "{far:?}");
        // Across the loop point: 20 blocks are 960 samples.
        let mut recording = new();
        for _ in 0..21 {
            recording.block(48);
        }
        assert_eq!(place_at(&mut recording, 100 * MS, 99 * MS), place(960));
        // Playing, but with nothing to play yet.
        let mut recording = Recording::new(Vec::new());
        recording
            .controls
            .play_from(0, Sounding::default())
            .unwrap();
        assert_eq!(place_at(&mut recording, 100 * MS, 100 * MS), place(0));
        assert_eq!(place_at(&mut recording, 100 * MS, 101 * MS), place(0));
    }

    #[test]
    fn total_never_goes_back() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let mut recording = Recording::playing(pattern(&[], 1_000));
        let clock = recording.player.block_clock();
        let mut time = 1_000_000_000;
        let (mut last, mut last_time) = (0, 0);
        let mut exact = 0.0;
        let blocks = if cfg!(miri) { 60 } else { 3_000 };
        for i in 0..blocks {
            clock.set(time);
            let mut speed = 0.0;
            for _ in 0..below(4) {
                if below(3) == 0 {
                    speed = SAMPLES_PER_TICK * (0.5 + below(300) as f64 / 100.0);
                    let new = timed_pattern(&[], 100_000, speed);
                    recording.controls.set_pattern(new).unwrap();
                }
                // Played up to 20 ms ago, but in order.
                last_time = last_time.max(time - below(20_000_000));
                let note = live(i, last_time, start(60));
                recording.controls.play_live(note).unwrap();
                let end = live(i, last_time, LiveAction::End);
                recording.controls.play_live(end).unwrap();
            }
            let frames = 1 + below(900) as usize;
            recording.block(frames);
            time += (frames as f64 * 1e9 / RATE) as u64;
            let course = &recording.player.clock.as_ref().unwrap().course;
            if speed != 0.0 {
                assert_eq!(course.samples_per_tick(), speed);
            }
            exact += frames as f64 / course.samples_per_tick();
            for played in everything_played(&mut recording.controls) {
                let Played::Note {
                    place: Some(place), ..
                } = played
                else {
                    panic!("{played:?}");
                };
                assert!(place.total >= last, "{} after {last}", place.total);
                last = place.total;
            }
        }
        // And it did not jump either.
        let total = recording.player.clock.as_ref().unwrap().course.total();
        assert!((total - exact).abs() < 1e-3, "{total} {exact}");
        assert!(last as f64 <= exact);
        recording
            .controls
            .play_from(0, Sounding::default())
            .unwrap();
        clock.set(time);
        let note = live(0, time, start(60));
        recording.controls.play_live(note).unwrap();
        recording.block(10);
        let place = Some(Place {
            tick: 0,
            total: 0,
            pass: 0,
        });
        let played = everything_played(&mut recording.controls);
        assert_eq!(played.last(), Some(&Played::Note { note, place }));
    }

    #[test]
    fn a_33rd_live_note_is_ignored_with_its_end() {
        let mut recording = Recording::new(Vec::new());
        let most = LIVE_NOTES as u64;
        for key in 0..=most {
            let note = live(key, 0, start(30 + key as u8));
            recording.controls.play_live(note).unwrap();
        }
        let end = |key| live(key, 0, LiveAction::End);
        recording.controls.play_live(end(most)).unwrap();
        recording.block(64);
        assert_eq!(recording.notes().len(), LIVE_NOTES);
        assert!(recording.notes().iter().all(|note| note.2.is_none()));
        assert_eq!(everything_played(&mut recording.controls).len(), LIVE_NOTES);
        // One that ends makes room for another.
        recording.controls.play_live(end(5)).unwrap();
        let again = live(most, 0, start(90));
        recording.controls.play_live(again).unwrap();
        recording.block(64);
        assert_eq!(recording.notes().last(), Some(&(90, 64, None)));
        for key in 0..=most {
            recording.controls.play_live(end(key)).unwrap();
        }
        recording.block(64);
        assert!(recording.notes().iter().all(|note| note.2.is_some()));
    }

    const UP: LiveAction = LiveAction::End;

    fn pedal(down: bool) -> LiveAction {
        LiveAction::Move(Movement::Pedal(down))
    }

    fn bend(place: i16) -> LiveAction {
        LiveAction::Move(Movement::Bend(place))
    }

    fn wheel(place: u8) -> LiveAction {
        LiveAction::Move(Movement::Wheel(place))
    }

    #[test]
    fn the_pedal_holds_a_live_note() {
        let mut recording = Recording::new(Vec::new());
        recording.act(&[(1, start(60)), (9, pedal(true)), (1, UP)]);
        assert_eq!(recording.notes(), [(60, 0, None)]);
        // The end was heard when the key came up. Nor does a second one end anything.
        let heard = |recording: &mut Recording| -> Vec<_> {
            let news = places(&mut recording.controls).into_iter();
            news.map(|(note, _)| note.action).collect()
        };
        assert_eq!(heard(&mut recording), [start(60), pedal(true), UP]);
        recording.act(&[(1, UP)]);
        assert_eq!(recording.notes(), [(60, 0, None)]);
        recording.act(&[(9, pedal(false))]);
        assert_eq!(recording.notes(), [(60, 0, Some(256))]);
        assert_eq!(heard(&mut recording), [pedal(false)]);
        // A key that is still down is not the pedal's to end, and later notes are as before.
        recording.act(&[(1, start(62)), (9, pedal(true)), (9, pedal(false))]);
        assert_eq!(recording.notes().last(), Some(&(62, 320, None)));
        recording.act(&[(1, UP)]);
        assert_eq!(recording.notes().last(), Some(&(62, 320, Some(512))));
    }

    #[test]
    fn the_pedal_ends_the_oldest_note_first() {
        let mut recording = Recording::new(Vec::new());
        recording.act(&[
            (9, pedal(true)),
            (1, start(60)),
            (2, start(61)),
            (3, start(62)),
        ]);
        // The place that this leaves is taken by the newest note.
        recording.act(&[(1, UP), (1, start(63)), (3, UP), (1, UP), (2, UP)]);
        assert_eq!(recording.ended(), [60]);
        recording.act(&[(9, pedal(false))]);
        assert_eq!(recording.ended(), [60, 61, 62, 63]);
        // The keys of notes start again from 0 at some time.
        let mut recording = Recording::new(Vec::new());
        recording.player.next_key = u32::MAX;
        recording.act(&[
            (9, pedal(true)),
            (1, start(60)),
            (2, start(61)),
            (3, start(62)),
        ]);
        recording.act(&[(3, UP), (2, UP), (1, UP), (9, pedal(false))]);
        assert_eq!(recording.ended(), [60, 61, 62]);
    }

    #[test]
    fn playing_a_sustained_key_again_ends_its_old_note() {
        let mut recording = Recording::new(Vec::new());
        recording.act(&[(9, pedal(true)), (1, start(60)), (1, UP), (1, start(60))]);
        assert_eq!(recording.notes(), [(60, 64, Some(192)), (60, 192, None)]);
        recording.act(&[(1, UP)]);
        assert_eq!(recording.notes()[1], (60, 192, None));
        recording.act(&[(9, pedal(false))]);
        assert_eq!(recording.notes()[1], (60, 192, Some(320)));
    }

    #[test]
    fn a_new_note_takes_the_place_of_the_oldest_sustained_one() {
        let mut recording = Recording::new(Vec::new());
        let most = LIVE_NOTES as u64;
        recording.act(&[(99, pedal(true))]);
        for key in 0..most {
            recording.act(&[(key, start(30 + key as u8))]);
        }
        recording.act(&[(7, UP), (4, UP)]);
        for (key, ended) in [
            (most, &[34][..]),
            (most + 1, &[34, 37]),
            (most + 2, &[34, 37]),
        ] {
            recording.act(&[(key, start(100 + key as u8))]);
            assert_eq!(recording.ended(), ended);
        }
        // All 32 keys were really down for the last one.
        assert_eq!(recording.notes().len(), LIVE_NOTES + 2);
    }

    #[test]
    fn the_pedal_does_not_hold_the_song() {
        let mut recording = Recording::playing(pattern(&[note(60, 100, 50)], 1_000));
        recording.act(&[(9, pedal(true)), (1, start(72)), (1, UP)]);
        assert_eq!(recording.notes(), [(72, 64, None), (60, 100, Some(150))]);
    }

    #[test]
    fn both_ends_of_a_wheel_reach_the_full_range() {
        let mut recording = Recording::new(Vec::new());
        for (action, expected) in [
            (bend(-8_192), DeviceEvent::Bend { amount: -1.0 }),
            (bend(8_191), DeviceEvent::Bend { amount: 1.0 }),
            (bend(-4_096), DeviceEvent::Bend { amount: -0.5 }),
            (bend(0), DeviceEvent::Bend { amount: 0.0 }),
            (bend(i16::MIN), DeviceEvent::Bend { amount: -1.0 }),
            (bend(i16::MAX), DeviceEvent::Bend { amount: 1.0 }),
            (wheel(0), DeviceEvent::Wheel { amount: 0.0 }),
            (wheel(127), DeviceEvent::Wheel { amount: 1.0 }),
            (wheel(255), DeviceEvent::Wheel { amount: 1.0 }),
        ] {
            recording.act(&[(1, action)]);
            assert_eq!(recording.wheels().last(), Some(&expected), "{action:?}");
        }
    }

    #[test]
    fn ending_a_range_puts_back_what_it_moved() {
        // Keys 1 to 9 belong to one keyboard, and 11 to 19 to another.
        let begin = |mover: u64| {
            let mut recording = Recording::new(Vec::new());
            recording.act(&[
                (1, start(60)),
                (12, start(61)),
                (2, start(62)),
                (13, start(63)),
                // The last one to move it wins.
                (20 - mover, pedal(true)),
                (mover, pedal(true)),
                (mover, bend(100)),
                (mover, wheel(5)),
                (2, UP),
                (12, UP),
            ]);
            places(&mut recording.controls);
            recording
        };
        let rest = [
            DeviceEvent::Bend { amount: 0.0 },
            DeviceEvent::Wheel { amount: 0.0 },
        ];
        let mut own = begin(9);
        own.controls.end_live(1..=9, 77).unwrap();
        own.block(64);
        // Both of its notes, and what its pedal held for the other keyboard.
        assert_eq!(own.ended(), [60, 61, 62]);
        assert_eq!(own.wheels()[2..], rest);
        let news = [(1, UP), (9, pedal(false)), (9, bend(0)), (9, wheel(0))];
        let news = news.map(|(key, action)| (live(key, 77, action), None));
        assert_eq!(places(&mut own.controls), news);
        // The control follows again with its next message.
        own.act(&[(9, pedal(true)), (13, UP)]);
        assert_eq!(own.ended(), [60, 61, 62]);
        own.act(&[(9, pedal(false))]);
        assert_eq!(own.ended(), [60, 61, 62, 63]);

        let mut other = begin(11);
        other.controls.end_live(1..=9, 77).unwrap();
        other.block(64);
        // Its sustained note ends as well, although someone else holds the pedal.
        assert_eq!(other.ended(), [60, 62]);
        assert_eq!(other.wheels().len(), 2);
        assert_eq!(places(&mut other.controls), [(live(1, 77, UP), None)]);
        other.act(&[(13, UP)]);
        assert_eq!(other.ended(), [60, 62]);
        other.act(&[(11, pedal(false))]);
        assert_eq!(other.ended(), [60, 62, 61, 63]);
    }

    #[test]
    fn a_moving_wheel_never_pushes_out_the_end_of_a_note() {
        let mut recording = Recording::new(Vec::new());
        recording.act(&[(1, start(60))]);
        for i in 0..PLAYED_QUEUE {
            recording.act(&[(1, bend(1 + (i % 100) as i16))]);
        }
        recording.act(&[(1, UP)]);
        // Every one of them was heard.
        assert_eq!(recording.wheels().len(), PLAYED_QUEUE);
        let news = places(&mut recording.controls);
        assert_eq!(news.len(), PLAYED_QUEUE - ROOM_FOR_NOTES + 2);
        assert_eq!(news.last(), Some(&(live(1, 0, UP), None)));
    }

    #[test]
    fn no_note_is_left_when_every_key_and_the_pedal_are_up() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let mut recording = Recording::new(Vec::new());
        let (mut most_live, mut ended) = (0, 0);
        let count = if cfg!(miri) { 300 } else { 10_000 };
        for i in 1..=count {
            let key = below(45);
            let action = match below(40) {
                0..27 => Some(start(30 + below(60) as u8)),
                27..33 => Some(UP),
                33 => Some(pedal(true)),
                34 => Some(pedal(false)),
                35 | 36 => Some(bend(below(16_384) as i16 - 8_192)),
                37 => Some(wheel(below(128) as u8)),
                _ => None,
            };
            let controls = &mut recording.controls;
            match action {
                Some(action) => controls.play_live(live(key, 0, action)).unwrap(),
                None if below(3) == 0 => {
                    let notes = [note(30 + below(60) as u8, 0, 1 + below(900) as i64)];
                    controls.set_pattern(pattern(&notes, 1_000)).unwrap();
                    match below(3) {
                        0 => controls.stop().unwrap(),
                        _ => controls.play_from(0, Sounding::default()).unwrap(),
                    }
                }
                None => controls.end_live(key..=key + below(6), 0).unwrap(),
            }
            if below(3) == 0 || i % 50 == 0 {
                recording.block(below(300) as usize);
                everything_played(&mut recording.controls);
                recording.controls.collect_garbage();
            }
            most_live = most_live.max(recording.player.live.iter().flatten().count());
            if i % 500 == 0 || i == count {
                recording.controls.stop().unwrap();
                recording.act(&[(0, pedal(false))]);
                for key in 0..45 {
                    recording.act(&[(key, UP)]);
                }
                let notes = recording.notes();
                assert!(notes.iter().all(|note| note.2.is_some()), "after {i}");
                ended += notes.len();
                // Checking them again would only take longer.
                recording.calls.lock().unwrap().clear();
                assert!(recording.player.live.iter().all(Option::is_none));
            }
        }
        let enough = most_live == LIVE_NOTES && ended > 2_000;
        assert!(cfg!(miri) || enough, "{most_live} {ended}");
    }

    #[test]
    fn the_pedal_and_the_wheels_never_use_the_heap() {
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 500)], 1_000));
        let (mut queue, mut keeper) = live_queue();
        controls.listen(keeper.lend().unwrap()).unwrap();
        for i in 0..200_u64 {
            for key in 0..i % 80 {
                let action = [start(64), UP, pedal(i % 3 != 0), bend(i as i16), wheel(9)];
                let calls = heap_calls(|| {
                    queue.send(live(key % 50, 0, action[(key + i) as usize % 5]));
                });
                assert_eq!(calls, 0);
            }
            if i % 10 == 0 {
                controls.end_live(0..=i % 60, 0).unwrap();
            }
            // Some of the time the keys rub out, and are silent.
            controls.set_rubbing(i % 7 < 3).unwrap();
            // This checks that the heap is not used.
            run(&mut player, 240, 240);
        }
    }

    fn press(place: u8) -> LiveAction {
        LiveAction::Move(Movement::Pressure(place))
    }

    /// Everything about pressure: how hard, and the key of the note if it is only for one.
    fn pressures(recording: &Recording) -> Vec<(f32, Option<u32>)> {
        let events = recording.events().into_iter();
        let events = events.filter_map(|(_, event)| match event {
            DeviceEvent::Pressure { amount } => Some((amount, None)),
            DeviceEvent::MoveNote {
                key,
                control: NoteControl::Pressure,
                from,
                to,
                samples,
            } => {
                assert_eq!((from, samples), (to, 0.0));
                Some((to, Some(key.0)))
            }
            _ => None,
        });
        events.collect()
    }

    fn actions(controls: &mut PlayerControls) -> Vec<LiveAction> {
        let news = places(controls).into_iter();
        news.map(|(note, _)| note.action).collect()
    }

    #[test]
    fn pressure_goes_back_to_none_with_the_last_key() {
        let mut recording = Recording::new(Vec::new());
        // Without a key, nothing is pressed.
        recording.act(&[(1, press(50)), (1, press(0))]);
        assert_eq!(pressures(&recording), [(0.0, None)]);
        recording.act(&[(1, start(60)), (2, start(62)), (1, press(127)), (1, UP)]);
        assert_eq!(pressures(&recording)[1..], [(1.0, None)]);
        recording.act(&[(2, UP)]);
        assert_eq!(pressures(&recording)[2..], [(0.0, None)]);
        // The recorder hears of it too.
        let heard = actions(&mut recording.controls);
        assert_eq!(heard[3..], [press(127), UP, UP, press(0)]);
        // A note that only the sustain pedal holds is not pressed.
        recording.act(&[(1, start(60)), (9, pedal(true)), (1, press(127)), (1, UP)]);
        assert_eq!(pressures(&recording)[3..], [(1.0, None), (0.0, None)]);
        recording.act(&[(1, press(90))]);
        assert_eq!(pressures(&recording).len(), 5);
    }

    #[test]
    fn a_keyboard_that_is_unplugged_presses_nothing() {
        let mut recording = Recording::new(Vec::new());
        recording.act(&[(1, start(60)), (12, start(61)), (1, press(100))]);
        recording.controls.end_live(1..=9, 0).unwrap();
        recording.block(64);
        let all = [(100.0 / 127.0, None), (0.0, None)];
        assert_eq!(pressures(&recording), all);
    }

    #[test]
    fn a_pressed_key_changes_only_its_own_note() {
        let mut recording = Recording::new(Vec::new());
        let own = |place| LiveAction::Press(place);
        recording.act(&[(1, start(60)), (2, start(62)), (2, own(127)), (3, own(9))]);
        recording.act(&[(2, own(200)), (1, own(0)), (2, UP), (2, own(50))]);
        let expected = [(1.0, Some(1)), (1.0, Some(1)), (0.0, Some(0))];
        assert_eq!(pressures(&recording), expected);
        // The sustain pedal goes on with the note, but not with the pressure.
        recording.act(&[(9, pedal(true)), (1, own(127)), (1, UP)]);
        assert_eq!(pressures(&recording)[3..], [(1.0, Some(0)), (0.0, Some(0))]);
        assert_eq!(recording.ended(), [62]);
    }

    #[test]
    fn the_pressure_of_a_song_is_back_after_that_of_the_keyboard() {
        let moves = [
            moved(100, Movement::Pressure(50)),
            moved(900, Movement::Pressure(0)),
        ];
        let song = pattern(&[], 2_000).with_moves(&moves).unwrap();
        let mut recording = Recording::playing(song);
        recording.block(200);
        recording.act(&[(1, start(60)), (1, press(127)), (1, UP)]);
        recording.controls.stop().unwrap();
        recording.block(64);
        let at = |place: u8| (f32::from(place) / 127.0, None);
        assert_eq!(pressures(&recording), [at(50), at(127), at(50), at(0)]);
    }

    /// Plays a steady sound of 1, whatever it is told.
    struct Steady;

    impl Device for Steady {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "steady".into(),
                name: "Steady".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(1.0);
            context.output.right.fill(1.0);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    /// 20 ms.
    const GLIDE: usize = 960;
    const HALF: u16 = FULL_SWELL / 2;

    fn volume(place: u8) -> LiveAction {
        LiveAction::Move(Movement::Volume(place))
    }

    fn expression(place: u8) -> LiveAction {
        LiveAction::Move(Movement::Expression(place))
    }

    /// Plays this, and checks that the level goes from one place to another from `at` on.
    fn hear(player: &mut Player, at: usize, from: u16, to: u16) {
        let heard = run(player, 2_000, 250);
        let (from, to) = (swell_gain(from), swell_gain(to));
        let expected = |i: usize| {
            let done = ((i + 1).saturating_sub(at) as f32 / GLIDE as f32).min(1.0);
            from + (to - from) * done
        };
        for (i, heard) in heard.into_iter().enumerate() {
            let expected = expected(i);
            assert!((heard - expected).abs() < 1e-4, "{i}: {heard} {expected}");
        }
    }

    #[test]
    fn the_pedals_glide_to_their_level_and_stay_there() {
        let (mut player, mut controls) = Player::new(RATE, MAX_FRAMES, Box::new(Steady));
        let pedals = Arc::new(Pedals::default());
        player.follow_pedals(Arc::clone(&pedals));
        assert!(run(&mut player, 2_000, 250).iter().all(|s| *s == 1.0));
        let mut act = |player: &mut Player, action, from, to| {
            controls.play_live(live(1, 0, action)).unwrap();
            hear(player, 0, from, to);
            hear(player, 0, to, to);
            actions(&mut controls)
        };
        let swell = |place| [LiveAction::Move(Movement::Swell(place))];
        let half = 64 * 127;
        assert_eq!(act(&mut player, volume(64), FULL_SWELL, half), swell(half));
        let both = 64 * 30;
        let heard = act(&mut player, expression(30), half, both);
        assert_eq!(heard, swell(both));
        assert_eq!(act(&mut player, volume(0), both, 0), swell(0));
        // A keyboard that is unplugged leaves them where they are.
        controls.end_live(0..=9, 0).unwrap();
        hear(&mut player, 0, 0, 0);
        // Another instrument on the track starts there, without a glide.
        pedals.set_volume(64);
        let (mut player, _controls) = Player::new(RATE, MAX_FRAMES, Box::new(Steady));
        player.follow_pedals(pedals);
        hear(&mut player, 0, both, both);
    }

    fn swelling() -> Pattern {
        let moves = [
            moved(0, Movement::Swell(0)),
            moved(4_000, Movement::Swell(HALF)),
            moved(9_000, Movement::Swell(FULL_SWELL)),
        ];
        pattern(&[], 10_000).with_moves(&moves).unwrap()
    }

    #[test]
    fn the_swells_of_a_song_play_wherever_it_starts() {
        let (mut player, mut controls) = playing_on(Box::new(Steady), swelling());
        hear(&mut player, 0, 0, 0);
        hear(&mut player, 0, 0, 0);
        hear(&mut player, 0, 0, HALF);
        // Stopped, it stays there, because what was played may still ring.
        controls.stop().unwrap();
        hear(&mut player, 0, HALF, HALF);
        // The next note is heard at the level of the pedals.
        controls.play_live(live(1, 0, start(60))).unwrap();
        hear(&mut player, 0, HALF, FULL_SWELL);
        let mut play = |from: i64| {
            let sounding = swelling().sounding_at(from * TICKS);
            controls.play_from(from * TICKS, sounding).unwrap();
        };
        play(5_000);
        hear(&mut player, 0, FULL_SWELL, HALF);
        play(1);
        hear(&mut player, 0, HALF, 0);
        play(9_000);
        // The song goes around its end, and starts from its beginning again.
        let heard = run(&mut player, 1_960, 250);
        assert_eq!((heard[959], heard[1_959]), (1.0, 0.0));
    }

    #[test]
    fn a_pedal_wins_over_the_swells_of_a_song_until_it_starts_again() {
        let (mut player, mut controls) = playing_on(Box::new(Steady), swelling());
        hear(&mut player, 0, 0, 0);
        controls.play_live(live(1, 0, volume(64))).unwrap();
        hear(&mut player, 0, 0, 64 * 127);
        hear(&mut player, 0, 64 * 127, 64 * 127);
        controls.play_from(0, swelling().sounding_at(0)).unwrap();
        hear(&mut player, 0, 64 * 127, 0);
        // Stopped, the next note is heard where the pedal was left.
        controls.stop().unwrap();
        hear(&mut player, 0, 0, 0);
        controls.play_live(live(1, 0, start(60))).unwrap();
        hear(&mut player, 0, 0, 64 * 127);
        controls.play_from(0, swelling().sounding_at(0)).unwrap();
        hear(&mut player, 0, 64 * 127, 0);
        // A song without any leaves the sound where the pedal is.
        controls.set_pattern(pattern(&[], 10_000)).unwrap();
        controls.play_from(0, Sounding::default()).unwrap();
        hear(&mut player, 0, 0, 64 * 127);
        // A song that gets its first one while it plays follows it from there.
        controls.set_pattern(swelling()).unwrap();
        hear(&mut player, 0, 64 * 127, 0);
    }

    #[test]
    fn a_count_is_heard_at_the_level_of_the_pedals() {
        let (mut player, mut controls) = Player::new(RATE, MAX_FRAMES, Box::new(Steady));
        controls.set_pattern(swelling()).unwrap();
        let sounding = swelling().sounding_at(0);
        controls.count_in(0, sounding, 2_500 * TICKS, None).unwrap();
        hear(&mut player, 0, FULL_SWELL, FULL_SWELL);
        hear(&mut player, 500, FULL_SWELL, 0);
    }

    #[test]
    fn swells_have_to_fit() {
        for (movement, fits) in [
            (Movement::Swell(FULL_SWELL), true),
            (Movement::Swell(FULL_SWELL + 1), false),
            (Movement::Pressure(127), true),
            (Movement::Pressure(128), false),
            (Movement::Volume(5), false),
            (Movement::Expression(5), false),
        ] {
            let song = pattern(&[], 100).with_moves(&[moved(1, movement)]);
            assert_eq!(song.is_ok(), fits, "{movement:?}");
        }
    }

    #[test]
    fn pressure_and_swells_never_use_the_heap() {
        let song = pattern(&[note(60, 0, 500)], 1_000).with_moves(&[
            moved(5, Movement::Swell(9)),
            moved(400, Movement::Pressure(9)),
            moved(500, Movement::Swell(FULL_SWELL)),
        ]);
        let (mut player, mut controls) = playing(song.unwrap());
        let (mut queue, mut keeper) = live_queue();
        controls.listen(keeper.lend().unwrap()).unwrap();
        for i in 0..200_u64 {
            for key in 0..i % 80 {
                let place = (key % 128) as u8;
                let own = LiveAction::Press(place);
                let all = [
                    start(64),
                    UP,
                    press(place),
                    own,
                    volume(place),
                    expression(place),
                ];
                queue.send(live(key % 50, 0, all[(key + i) as usize % 6]));
            }
            // This checks that the heap is not used.
            run(&mut player, 240, 240);
        }
    }

    /// A player that listens to a queue.
    fn listening(mut recording: Recording) -> (Recording, LiveSender, LiveKeeper) {
        let (sender, mut keeper) = live_queue();
        recording.controls.listen(keeper.lend().unwrap()).unwrap();
        (recording, sender, keeper)
    }

    fn places(controls: &mut PlayerControls) -> Vec<(LiveNote, Option<Place>)> {
        let played = everything_played(controls).into_iter();
        let notes = played.filter_map(|played| match played {
            Played::Note { note, place } => Some((note, place)),
            Played::Stopped { .. } => None,
        });
        notes.collect()
    }

    #[test]
    fn a_note_from_the_queue_starts_with_the_next_block() {
        for playing in [false, true] {
            let mut recording = Recording::new(Vec::new());
            if playing {
                recording = Recording::playing(pattern(&[], 1_000));
            }
            let (mut recording, mut queue, _keeper) = listening(recording);
            recording.block(64);
            let (down, up) = (live(1, 0, start(60)), live(1, 0, LiveAction::End));
            queue.send(down);
            recording.block(64);
            queue.send(up);
            recording.block(64);
            assert_eq!(recording.notes(), [(60, 64, Some(128))]);
            let place = |samples| {
                let ticks = samples * TICKS;
                playing.then_some(Place {
                    tick: ticks,
                    total: ticks,
                    pass: 0,
                })
            };
            let expected = [(down, place(64)), (up, place(128))];
            assert_eq!(places(&mut recording.controls), expected);
        }
    }

    #[test]
    fn a_note_sent_just_after_play_has_a_place() {
        let (mut recording, mut queue, _keeper) = listening(Recording::new(Vec::new()));
        recording.block(64);
        let controls = &mut recording.controls;
        controls.set_pattern(pattern(&[], 1_000)).unwrap();
        controls.play_from(0, Sounding::default()).unwrap();
        queue.send(live(1, 0, start(60)));
        recording.block(64);
        let place = Some(Place {
            tick: 0,
            total: 0,
            pass: 0,
        });
        assert_eq!(
            places(&mut recording.controls),
            [(live(1, 0, start(60)), place)]
        );
    }

    #[test]
    fn ending_a_range_leaves_other_live_notes() {
        let (mut recording, mut queue, _keeper) = listening(Recording::new(Vec::new()));
        for key in [9, 10, 20, 21, u64::MAX] {
            queue.send(live(key, 0, start(key.min(100) as u8)));
        }
        // It does not matter how a note got here.
        let letter = live(15, 0, start(15));
        recording.controls.play_live(letter).unwrap();
        recording.block(64);
        everything_played(&mut recording.controls);
        recording.controls.end_live(10..=20, 77).unwrap();
        recording.block(64);
        let mut ended: Vec<_> = places(&mut recording.controls);
        ended.sort_by_key(|(note, _)| note.key.0);
        let end = |key| (live(key, 77, LiveAction::End), None);
        assert_eq!(ended, [end(10), end(15), end(20)]);
        let sounding = |recording: &Recording| {
            let notes = recording.notes().into_iter();
            let mut left: Vec<_> = notes.filter(|note| note.2.is_none()).map(|n| n.0).collect();
            left.sort();
            left
        };
        assert_eq!(sounding(&recording), [9, 21, 100]);
        recording.controls.end_live(0..=u64::MAX, 78).unwrap();
        recording.block(64);
        assert_eq!(sounding(&recording), []);
    }

    #[test]
    fn ending_a_range_catches_notes_still_in_the_queue() {
        let (mut recording, mut queue, _keeper) = listening(Recording::new(Vec::new()));
        queue.send(live(1, 0, start(60)));
        recording.controls.end_live(0..=9, 5).unwrap();
        recording.block(64);
        assert_eq!(recording.notes(), [(60, 0, Some(0))]);
        let played = places(&mut recording.controls);
        let actions: Vec<_> = played.iter().map(|(note, _)| note.action).collect();
        assert_eq!(actions, [start(60), LiveAction::End]);
    }

    #[test]
    fn a_flood_neither_holds_up_a_block_nor_hides_a_note() {
        let (mut recording, mut queue, _keeper) = listening(Recording::new(Vec::new()));
        let heard = |recording: &mut Recording| places(&mut recording.controls).len();
        for key in 0..LIVE_QUEUE as u64 {
            // Each ends the last, so that all of them sound.
            queue.send(live(0, key, start(60)));
        }
        // Both messages arrive in one block, and only one block's worth is read.
        let everything = 0..=u64::MAX;
        recording.controls.end_live(everything.clone(), 1).unwrap();
        recording.controls.end_live(everything, 2).unwrap();
        recording.block(64);
        // The last note ended too.
        assert_eq!(heard(&mut recording), LIVE_QUEUE + 1);
        assert!(recording.notes().iter().all(|note| note.2.is_some()));
        // The second message waited, because it could not know that the queue was empty.
        // What came since then does not outlive it.
        for key in 0..LIVE_QUEUE as u64 {
            queue.send(live(0, key, start(60)));
        }
        recording.block(64);
        assert_eq!(heard(&mut recording), LIVE_QUEUE + 1);
        assert!(recording.notes().iter().all(|note| note.2.is_some()));
    }

    #[test]
    fn the_same_key_twice_ends_the_first_note() {
        let (mut recording, mut queue, _keeper) = listening(Recording::new(Vec::new()));
        queue.send(live(1, 0, start(60)));
        recording.block(64);
        queue.send(live(1, 0, start(60)));
        recording.block(64);
        assert_eq!(recording.notes(), [(60, 0, Some(64)), (60, 64, None)]);
        queue.send(live(1, 0, LiveAction::End));
        recording.block(64);
        let ended = [(60, 0, Some(64)), (60, 64, Some(128))];
        assert_eq!(recording.notes(), ended);
    }

    #[test]
    fn a_new_player_ignores_the_end_of_an_old_note() {
        let (mut old, mut queue, mut keeper) = listening(Recording::new(Vec::new()));
        queue.send(live(1, 0, start(60)));
        old.block(64);
        drop(old);
        let mut new = Recording::new(Vec::new());
        let receiver = keeper.lend().expect("it came back");
        new.controls.listen(receiver).unwrap();
        queue.send(live(1, 0, LiveAction::End));
        new.block(64);
        assert_eq!(new.events(), []);
        assert_eq!(everything_played(&mut new.controls), []);
        queue.send(live(1, 0, start(62)));
        new.block(64);
        assert_eq!(new.notes(), [(62, 64, None)]);
    }

    #[test]
    fn a_queue_moves_to_another_player_once_its_notes_have_ended() {
        let (mut old, mut queue, mut keeper) = listening(Recording::new(Vec::new()));
        queue.send(live(10, 0, start(60)));
        let letter = live(1, 0, start(48));
        old.controls.play_live(letter).unwrap();
        old.block(64);
        // The old player has not read this one yet.
        queue.send(live(11, 0, start(62)));
        old.controls.stop_listening(10..=20, 5).unwrap();
        old.controls.collect_garbage();
        assert!(keeper.lend().is_none(), "it still plays them");
        old.block(64);
        let mut notes = old.notes();
        notes.sort();
        let ended = [(48, 0, None), (60, 0, Some(64)), (62, 64, Some(64))];
        assert_eq!(notes, ended);
        assert!(keeper.lend().is_none(), "nobody has collected it");
        old.controls.collect_garbage();

        let mut new = Recording::new(Vec::new());
        let receiver = keeper.lend().expect("it is back");
        new.controls.listen(receiver).unwrap();
        // This one belongs to the old player.
        queue.send(live(10, 0, LiveAction::End));
        queue.send(live(12, 0, start(64)));
        old.block(64);
        new.block(64);
        assert_eq!(new.notes(), [(64, 0, None)]);
        assert_eq!(old.notes().len(), 3);
        // Nothing is left to give back.
        old.controls.stop_listening(0..=99, 6).unwrap();
        old.block(64);
        old.controls.collect_garbage();
        assert!(keeper.lend().is_none(), "the new player has it");
    }

    #[test]
    fn a_queue_that_cannot_be_lent_goes_back() {
        let (_queue, mut keeper) = live_queue();
        let mut recording = Recording::new(Vec::new());
        while recording.controls.play_from(0, Sounding::default()).is_ok() {}
        let receiver = keeper.lend().unwrap();
        assert_eq!(recording.controls.listen(receiver), Err(PlayerBusy));
        // Nor is it lost if nobody ever reads the message.
        recording = Recording::new(Vec::new());
        for _ in 0..2 {
            let receiver = keeper.lend().expect("it is back");
            recording.controls.listen(receiver).unwrap();
            recording = Recording::new(Vec::new());
        }
        assert!(keeper.lend().is_some());
        drop(recording);
    }

    #[test]
    fn notes_from_the_queue_never_use_the_heap() {
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 500)], 1_000));
        let (mut queue, mut keeper) = live_queue();
        controls.listen(keeper.lend().unwrap()).unwrap();
        for i in 0..100 {
            for key in 0..=i * 3 {
                queue.send(live(key % 50, 0, start(64)));
            }
            controls.end_live(0..=i % 60, 0).unwrap();
            // This checks that the heap is not used.
            run(&mut player, 240, 240);
            controls.end_live(0..=u64::MAX, 0).unwrap();
            run(&mut player, 240, 240);
            controls.stop_listening(0..=u64::MAX, 0).unwrap();
            run(&mut player, 240, 240);
            controls.collect_garbage();
            controls.listen(keeper.lend().unwrap()).unwrap();
        }
    }

    #[test]
    fn stop_and_restart_are_reported_and_leave_live_notes_sounding() {
        let mut recording = Recording::playing(pattern(&[note(60, 0, 900)], 1_000));
        let controls = &mut recording.controls;
        controls.play_live(live(1, 0, start(72))).unwrap();
        recording.block(300);
        recording.block(900);
        // The restart comes before the note that was sent after it.
        recording
            .controls
            .play_from(0, Sounding::default())
            .unwrap();
        let second = live(2, 0, start(74));
        recording.controls.play_live(second).unwrap();
        recording.block(100);
        recording.controls.stop().unwrap();
        // It is already stopped.
        recording.controls.stop().unwrap();
        recording.controls.play_live(live(3, 0, start(76))).unwrap();
        recording.block(100);
        let place = |tick, total| Place {
            tick: tick * TICKS,
            total: total * TICKS,
            pass: total / 1_000,
        };
        let played = everything_played(&mut recording.controls);
        let expected = [
            Played::Note {
                note: live(1, 0, start(72)),
                place: Some(place(0, 0)),
            },
            Played::Stopped {
                place: place(200, 1_200),
            },
            Played::Note {
                note: second,
                place: Some(place(0, 0)),
            },
            Played::Stopped {
                place: place(100, 100),
            },
            Played::Note {
                note: live(3, 0, start(76)),
                place: None,
            },
        ];
        assert_eq!(played, expected);
        let sounding: Vec<_> = recording
            .notes()
            .into_iter()
            .filter(|note| note.2.is_none())
            .map(|note| note.0)
            .collect();
        assert_eq!(sounding, [72, 74, 76]);
    }

    #[test]
    fn news_that_nobody_reads_is_dropped() {
        let (mut player, mut controls) = synth_player();
        for _ in 0..PLAYED_QUEUE {
            controls.play_live(live(1, 0, start(60))).unwrap();
            controls.play_live(live(1, 0, LiveAction::End)).unwrap();
            // This checks that the heap is not used.
            run(&mut player, 1, 1);
        }
        assert_eq!(everything_played(&mut controls).len(), PLAYED_QUEUE);
        controls.play_live(live(1, 0, start(60))).unwrap();
        run(&mut player, 1, 1);
        assert_eq!(everything_played(&mut controls).len(), 1);
    }

    #[test]
    fn live_notes_in_a_loop_never_use_the_heap() {
        let (mut player, mut controls) = playing(pattern(&[note(60, 0, 500)], 1_000));
        let clock = player.block_clock();
        for i in 0..100 {
            // Some are heard before their block, and some after a new loop began.
            clock.set(1_000_000_000 + i * 5_000_000);
            let time = 1_000_000_000 + i * 4_000_000;
            // Keys can be any number.
            let key = u64::MAX - i % 3;
            controls.play_live(live(key, time, start(64))).unwrap();
            // The first of these ends the same key, and the other has nothing to end.
            for key in [key, i] {
                let end = live(key, time, LiveAction::End);
                controls.play_live(end).unwrap();
            }
            if i % 10 == 9 {
                controls.play_from(0, Sounding::default()).unwrap();
            }
            // This checks that the heap is not used.
            run(&mut player, 240, 240);
        }
        let played = everything_played(&mut controls);
        // Two for each live note, and one for each time that the loop began again.
        assert_eq!(played.len(), 210);
        let placed = |played: &Played| !matches!(played, Played::Note { place: None, .. });
        assert!(played.iter().all(placed));
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }

        fn up_to(&mut self, limit: i64) -> i64 {
            self.below(limit as u64) as i64
        }

        /// Notes from 0 to `end` that do not overlap, and may be as long as that.
        fn notes(&mut self, end: i64) -> Vec<PatternNote> {
            let mut notes = Vec::new();
            for pitch in 40..46 {
                let mut start = self.up_to(end);
                while start < end {
                    let most = if self.below(2) == 0 { 300 } else { end };
                    let length = (1 + self.up_to(most)).min(end - start);
                    notes.push(PatternNote {
                        pitch,
                        velocity: 1 + self.below(127) as u8,
                        start,
                        length,
                    });
                    start += length + self.up_to(400);
                }
            }
            notes
        }

        fn repeat(&mut self, end: i64) -> Option<Range<i64>> {
            let start = self.up_to(end - 50);
            let length = 50 + self.up_to(end - start - 49);
            (self.below(4) > 0).then_some(start..start + length)
        }
    }

    /// The shortest part of a note that is heard after an edge.
    const SIXTEENTH: i64 = 240;
    const QUARTER: i64 = 4 * SIXTEENTH;

    /// What should be heard, worked out slowly: the pitch of each note, and when it starts
    /// and ends in samples, for this many samples.
    fn slowly(
        notes: &[PatternNote],
        end: i64,
        repeat: Option<Range<i64>>,
        from: i64,
        samples_per_tick: f64,
        samples: f64,
    ) -> Vec<(u8, f64, f64)> {
        let mut heard = Vec::new();
        let (mut place, mut ticks) = (from, 0);
        while ticks as f64 * samples_per_tick < samples {
            let repeat = repeat.clone().filter(|repeat| place < repeat.end);
            let edge = repeat.as_ref().map_or(end, |repeat| repeat.end);
            for note in notes {
                let (start, end) = (note.start.max(place), (note.start + note.length).min(edge));
                let shortest = if note.start < place { SIXTEENTH } else { 1 };
                if end - start >= shortest {
                    let time = |tick: i64| (ticks + tick - place) as f64 * samples_per_tick;
                    heard.push((note.pitch, time(start), time(end)));
                }
            }
            ticks += edge - place;
            match repeat {
                Some(repeat) => place = repeat.start,
                None => break,
            }
        }
        heard.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
        heard
    }

    #[test]
    fn it_starts_and_loops_anywhere() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let (mut under_way, mut loops, mut ends) = (0, 0, 0);
        for round in 0..if cfg!(miri) { 5 } else { 1_000 } {
            let end = 100 + random.up_to(4_000);
            let (notes, repeat) = (random.notes(end), random.repeat(end));
            let from = random.up_to(end);
            // From 300 beats per minute at 44.1 kHz to 20 at 48 kHz.
            let speed = 9.2 + random.below(1_408_000) as f64 / 10_000.0;
            let block = [1, 64, 256, 1_000, 4_096][random.below(5) as usize];
            let blocks = (60_000 / block).min(2_000);

            let pattern = Pattern::new(&notes, end, repeat.clone(), speed, QUARTER).unwrap();
            let mut recording = Recording::new(Vec::new());
            let sounding = pattern.sounding_at(from);
            recording.controls.set_pattern(pattern).unwrap();
            recording.controls.play_from(from, sounding).unwrap();
            for _ in 0..blocks {
                recording.block(block);
            }
            let samples = blocks * block;
            let mut heard = recording.notes();
            heard.sort_unstable();
            let expected = slowly(&notes, end, repeat.clone(), from, speed, samples as f64);
            // Whether the very last ones are heard depends on how they are rounded.
            let sure = samples as f64 - 1.0;
            let sure_of = |pitch| {
                let of_pitch = expected.iter().filter(move |note| note.0 == pitch);
                of_pitch.filter(|note| note.1 < sure)
            };
            for pitch in 40..46 {
                let heard = heard.iter().filter(|note| note.0 == pitch);
                assert!(
                    heard.clone().count() >= sure_of(pitch).count(),
                    "round {round}"
                );
                assert!(
                    heard.clone().count() <= expected.iter().filter(|n| n.0 == pitch).count(),
                    "round {round}"
                );
                for (heard, note) in heard.zip(sure_of(pitch)) {
                    let near = |at: usize, time: f64| (at as f64 - time).abs() <= 1.0;
                    assert!(near(heard.1, note.1), "round {round}: {heard:?} {note:?}");
                    match heard.2 {
                        Some(end) => {
                            assert!(near(end, note.2), "round {round}: {heard:?} {note:?}")
                        }
                        None => assert!(note.2 >= sure, "round {round}: {heard:?} {note:?}"),
                    }
                }
            }
            under_way += expected.iter().filter(|note| note.1 == 0.0).count();
            loops += usize::from(repeat.is_some_and(|repeat| from < repeat.end));
            ends += usize::from(recording.controls.position().is_none());
        }
        let enough = under_way > 500 && loops > 300 && ends > 100;
        assert!(cfg!(miri) || enough, "{under_way} {loops} {ends}");
    }

    #[test]
    fn ten_thousand_loops_do_not_drift() {
        // It begins before the loop, which lasts 100.37 samples.
        let speed = 0.037;
        let repeat = 1_000..1_000 + 100_370 / 37;
        let length = (repeat.end - repeat.start) as f64 * speed;
        let notes = [PatternNote {
            pitch: 60,
            velocity: 100,
            start: 1_500,
            length: 10,
        }];
        let pattern = Pattern::new(&notes, 5_000, Some(repeat), speed, QUARTER).unwrap();
        let mut recording = Recording::playing(pattern);
        let loops = if cfg!(miri) { 50 } else { 10_000 };
        let blocks = (loops as f64 * length) as usize / 1_000 + 1;
        for _ in 0..blocks {
            recording.block(1_000);
        }
        let mut passes = 0;
        for (at, event) in recording.events() {
            if let DeviceEvent::NoteOn { .. } = event {
                let exact = 1_500.0 * speed + f64::from(passes) * length;
                // Exact halves may go either way.
                assert!((at as f64 - exact).abs() < 0.5 + 1e-6, "pass {passes}");
                passes += 1;
            }
        }
        assert!(passes >= loops, "{passes}");
    }

    /// Everything changes at random, and messages often wait until the queue is full.
    #[test]
    fn no_note_sticks_when_the_loop_and_the_notes_change() {
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let mut recording = Recording::new(Vec::new());
        let end = 3_000;
        let blocks = if cfg!(miri) { 30 } else { 1_500 };
        let (mut full, mut seen, mut down) = (0, 0, 0_u32);
        for _ in 0..blocks {
            let messages = if random.below(20) == 0 {
                70
            } else {
                random.below(3)
            };
            for _ in 0..messages {
                let notes = random.notes(end);
                let speed = 10.0 + random.below(3) as f64 * 7.3;
                let repeat = random.repeat(end);
                let pattern = Pattern::new(&notes, end, repeat, speed, QUARTER).unwrap();
                let controls = &mut recording.controls;
                let sent = match random.below(6) {
                    0 => {
                        let from = random.up_to(end);
                        let sounding = pattern.sounding_at(from);
                        controls.play_from(from, sounding)
                    }
                    1 => controls.join(),
                    2 if random.below(4) == 0 => controls.stop(),
                    _ => controls.set_pattern(pattern),
                };
                full += usize::from(sent.is_err());
            }
            recording.block(random.below(4_000) as usize);
            // The pattern never holds more than it knows of.
            for (_, event) in recording.events().drain(..).skip(seen) {
                match event {
                    DeviceEvent::NoteOn { .. } => down += 1,
                    DeviceEvent::NoteOff { .. } => down -= 1,
                    _ => panic!("nobody sent one"),
                }
                seen += 1;
            }
            assert_eq!(down, recording.player.held.count_ones());
        }
        recording.controls.stop().unwrap();
        recording.block(10);
        let notes = recording.notes();
        assert!(notes.iter().all(|note| note.2.is_some()));
        assert!(
            cfg!(miri) || notes.len() > 2_000 && full > 100,
            "{} {full}",
            notes.len()
        );
    }

    /// A movement measured in samples.
    fn moved(at: i64, movement: Movement) -> PatternMove {
        PatternMove {
            tick: at * TICKS,
            movement,
        }
    }

    /// Everything that was sent about the two wheels, with its sample, as the player sees it.
    fn wheels_at(recording: &Recording) -> Vec<(usize, Movement)> {
        let events = recording.events().into_iter();
        let events = events.filter_map(|(at, event)| match event {
            DeviceEvent::Bend { amount } if amount < 0.0 => {
                Some((at, Movement::Bend((amount * 8192.0).round() as i16)))
            }
            DeviceEvent::Bend { amount } => {
                Some((at, Movement::Bend((amount * 8191.0).round() as i16)))
            }
            DeviceEvent::Wheel { amount } => {
                Some((at, Movement::Wheel((amount * 127.0).round() as u8)))
            }
            _ => None,
        });
        events.collect()
    }

    #[test]
    fn movements_of_the_song_arrive_on_their_exact_samples() {
        let notes = [note(60, 0, 300), note(60, 300, 400)];
        let moves = [
            moved(5, Movement::Bend(8191)),
            moved(300, Movement::Bend(-4096)),
            moved(300, Movement::Wheel(127)),
            // It is there already.
            moved(400, Movement::Wheel(127)),
            moved(641, Movement::Wheel(1)),
            moved(999, Movement::Bend(0)),
        ];
        for block in [1, 64, 256, 1_000] {
            let pattern = pattern(&notes, 1_000).with_moves(&moves).unwrap();
            let mut recording = Recording::playing(pattern);
            for start in (0..1_000).step_by(block) {
                recording.block(block.min(1_000 - start));
            }
            assert_eq!(
                wheels_at(&recording),
                [
                    (5, Movement::Bend(8191)),
                    (300, Movement::Bend(-4096)),
                    (300, Movement::Wheel(127)),
                    (641, Movement::Wheel(1)),
                    (999, Movement::Bend(0)),
                ],
                "blocks of {block}"
            );
            // The old note ends before the wheels move, and the new one starts after.
            let events = recording.events().into_iter();
            let together: Vec<_> = events.filter(|(at, _)| *at == 300).collect();
            assert!(
                matches!(
                    together[..],
                    [
                        (_, DeviceEvent::NoteOff { .. }),
                        (_, DeviceEvent::Bend { .. }),
                        (_, DeviceEvent::Wheel { .. }),
                        (_, DeviceEvent::NoteOn { .. }),
                    ]
                ),
                "{together:?}"
            );
        }
    }

    #[test]
    fn a_movement_that_does_not_fit_is_refused() {
        let with = |tick, movement| {
            let new = PatternMove { tick, movement };
            pattern(&[], 10).with_moves(&[new]).err()
        };
        assert_eq!(with(0, Movement::Bend(-8192)), None);
        assert_eq!(with(10 * TICKS, Movement::Wheel(127)), None);
        for (tick, movement) in [
            (-1, Movement::Bend(1)),
            (10 * TICKS + 1, Movement::Bend(1)),
            (0, Movement::Bend(8192)),
            (0, Movement::Bend(-8193)),
            (0, Movement::Wheel(128)),
            (0, Movement::Pedal(true)),
            (0, Movement::Pedal(false)),
        ] {
            let error = Some(PatternError::BadMove);
            assert_eq!(with(tick, movement), error, "{tick} {movement:?}");
        }
    }

    #[test]
    fn play_starts_with_the_wheels_in_place_and_stop_puts_them_back() {
        let make = || {
            let moves = [
                moved(100, Movement::Bend(50)),
                moved(200, Movement::Bend(70)),
                moved(200, Movement::Wheel(9)),
            ];
            pattern(&[note(60, 200, 700)], 1_000)
                .with_moves(&moves)
                .unwrap()
        };
        let mut recording = Recording::new(Vec::new());
        recording.controls.set_pattern(make()).unwrap();
        recording.block(64);
        assert_eq!(wheels_at(&recording), []);
        // One moves just here, and that counts.
        let from = 200 * TICKS;
        let sounding = make().sounding_at(from);
        recording.controls.play_from(from, sounding).unwrap();
        recording.block(64);
        let started = [(64, Movement::Bend(70)), (64, Movement::Wheel(9))];
        assert_eq!(wheels_at(&recording), started);
        // The note starts after them.
        let last = recording.events().pop().unwrap();
        assert!(matches!(last, (64, DeviceEvent::NoteOn { .. })), "{last:?}");
        // From before every movement.
        recording
            .controls
            .play_from(0, make().sounding_at(0))
            .unwrap();
        recording.block(64);
        let rest = [(128, Movement::Bend(0)), (128, Movement::Wheel(0))];
        assert_eq!(wheels_at(&recording)[2..], rest);
        recording.block(64);
        // It bent on the way. Now another place in the middle, and then Stop.
        recording.controls.play_from(from, sounding).unwrap();
        recording.block(64);
        recording.controls.stop().unwrap();
        recording.block(64);
        let rest = [(320, Movement::Bend(0)), (320, Movement::Wheel(0))];
        assert_eq!(wheels_at(&recording)[7..], rest);
        recording.block(5_000);
        assert_eq!(wheels_at(&recording).len(), 9);
    }

    /// What is under way where the song starts waits for the count, and so do the wheels.
    #[test]
    fn a_count_holds_back_what_is_under_way() {
        let notes = |second| [note(60, 0, 13_000), note(second, 0, 13_000)];
        let bend = moved(1, Movement::Bend(4_000));
        let first = pattern(&notes(64), 20_000).with_moves(&[bend]).unwrap();
        let sounding = first.sounding_at(100 * TICKS);
        let mut recording = Recording::new(Vec::new());
        recording.controls.set_pattern(first).unwrap();
        let count = 500 * TICKS;
        let sent = recording
            .controls
            .count_in(100 * TICKS, sounding, count, None);
        sent.unwrap();
        recording.block(300);
        assert_eq!(recording.events(), []);
        assert_eq!(recording.controls.position(), Some(100 * TICKS));
        // A note that is taken away during the count is not heard.
        let second = pattern(&notes(67)[..1], 20_000).with_moves(&[bend]);
        recording.controls.set_pattern(second.unwrap()).unwrap();
        for _ in 0..3 {
            recording.block(5_000);
        }
        let events = recording.events();
        assert!(
            matches!(
                events[..],
                [
                    (500, DeviceEvent::Bend { .. }),
                    (500, DeviceEvent::NoteOn { pitch: 60, .. }),
                    (13_400, DeviceEvent::NoteOff { .. }),
                ]
            ),
            "{events:?}"
        );
    }

    #[test]
    fn a_note_under_way_after_a_count_starts_where_the_wheels_are_by_then() {
        let start = 100 * TICKS;
        // The movement is on the tick where the song starts.
        let bent = pattern(&[note(60, 0, 13_000)], 20_000)
            .with_moves(&[moved(100, Movement::Bend(4_000))])
            .unwrap();
        let sounding = bent.sounding_at(start);
        let mut recording = Recording::new(Vec::new());
        recording.controls.set_pattern(bent).unwrap();
        let sent = recording
            .controls
            .count_in(start, sounding, 500 * TICKS, None);
        sent.unwrap();
        recording.block(1_000);
        let events = recording.events();
        assert!(
            matches!(
                events[..2],
                [
                    (500, DeviceEvent::Bend { .. }),
                    (500, DeviceEvent::NoteOn { .. })
                ]
            ),
            "{events:?}"
        );
    }

    #[test]
    fn a_bend_that_changes_during_a_count_is_the_new_one_when_the_song_starts() {
        for at_start in [false, true] {
            let bend = |amount| {
                let bent = pattern(&[], 20_000).with_moves(&[moved(1, Movement::Bend(amount))]);
                bent.unwrap()
            };
            let first = bend(4_000);
            // A player that joins during the count was told of nothing.
            let sounding = if at_start {
                first.sounding_at(100 * TICKS)
            } else {
                Sounding::default()
            };
            let mut recording = Recording::new(Vec::new());
            recording.controls.set_pattern(first).unwrap();
            let sent = recording
                .controls
                .count_in(100 * TICKS, sounding, 500 * TICKS, None);
            sent.unwrap();
            recording.block(300);
            recording.controls.set_pattern(bend(-2_000)).unwrap();
            recording.block(1_000);
            let expected = [(500, Movement::Bend(-2_000))];
            assert_eq!(wheels_at(&recording), expected, "{at_start}");
        }
    }

    #[test]
    fn a_note_under_way_starts_after_the_wheels_have_moved() {
        let notes = [PatternNote {
            pitch: 60,
            velocity: 100,
            start: 0,
            length: 3_000,
        }];
        let new = PatternMove {
            tick: 500,
            movement: Movement::Bend(50),
        };
        let pattern = Pattern::new(&notes, 3_000, Some(1_000..3_000), 1.0, QUARTER).unwrap();
        let pattern = pattern.with_moves(&[new]).unwrap();
        let sounding = pattern.sounding_at(1_000);
        let mut recording = Recording::new(Vec::new());
        recording.controls.set_pattern(pattern).unwrap();
        recording.controls.play_from(1_000, sounding).unwrap();
        recording.block(100);
        let events = recording.events();
        assert!(
            matches!(
                events[..],
                [
                    (0, DeviceEvent::Bend { .. }),
                    (0, DeviceEvent::NoteOn { .. })
                ]
            ),
            "{events:?}"
        );
    }

    #[test]
    fn the_wheels_go_back_to_rest_at_the_end_of_the_song() {
        let moves = [
            moved(100, Movement::Bend(50)),
            moved(100, Movement::Wheel(9)),
        ];
        let end = 500 * TICKS;
        let pattern = Pattern::new(&[], end, None, SAMPLES_PER_TICK, TICKS_PER_QUARTER).unwrap();
        let mut recording = Recording::playing(pattern.with_moves(&moves).unwrap());
        recording.block(1_000);
        let rest = [(500, Movement::Bend(0)), (500, Movement::Wheel(0))];
        assert_eq!(wheels_at(&recording)[2..], rest);
    }

    #[test]
    fn a_live_wheel_wins_until_it_is_back_at_rest() {
        let moves = [
            moved(100, Movement::Bend(50)),
            moved(300, Movement::Bend(60)),
            moved(300, Movement::Wheel(9)),
            moved(500, Movement::Bend(70)),
        ];
        let pattern = pattern(&[], 1_000).with_moves(&moves).unwrap();
        let mut recording = Recording::playing(pattern);
        recording.block(200);
        recording
            .controls
            .play_live(live(1, 0, bend(-100)))
            .unwrap();
        // The other wheel still follows the song.
        recording.block(200);
        recording.controls.play_live(live(1, 0, bend(0))).unwrap();
        recording.block(200);
        assert_eq!(
            wheels_at(&recording),
            [
                (100, Movement::Bend(50)),
                (200, Movement::Bend(-100)),
                (300, Movement::Wheel(9)),
                (400, Movement::Bend(60)),
                (500, Movement::Bend(70)),
            ]
        );
    }

    #[test]
    fn an_edit_moves_a_wheel_only_if_it_changes() {
        let make = |value| {
            let moves = [
                moved(100, Movement::Bend(value)),
                moved(900, Movement::Bend(1)),
            ];
            pattern(&[], 1_000).with_moves(&moves).unwrap()
        };
        let mut recording = Recording::playing(make(50));
        recording.block(200);
        recording.controls.set_pattern(make(50)).unwrap();
        recording.block(200);
        assert_eq!(wheels_at(&recording), [(100, Movement::Bend(50))]);
        recording.controls.set_pattern(make(60)).unwrap();
        recording.block(200);
        recording.controls.set_pattern(pattern(&[], 1_000)).unwrap();
        recording.block(200);
        assert_eq!(
            wheels_at(&recording)[1..],
            [(400, Movement::Bend(60)), (600, Movement::Bend(0))]
        );
    }

    #[test]
    fn ten_thousand_loops_keep_every_movement_in_place() {
        // As above, it begins before the loop, which lasts 100.37 samples.
        let speed = 0.037;
        let repeat = 1_000..1_000 + 100_370 / 37;
        let length = (repeat.end - repeat.start) as f64 * speed;
        let moves = [
            (500, Movement::Bend(100)),
            (1_200, Movement::Bend(-8192)),
            (1_500, Movement::Wheel(64)),
            (3_000, Movement::Bend(0)),
            (3_000, Movement::Wheel(0)),
        ];
        let new = moves.map(|(tick, movement)| PatternMove { tick, movement });
        let pattern = Pattern::new(&[], 5_000, Some(repeat.clone()), speed, QUARTER).unwrap();
        let mut recording = Recording::playing(pattern.with_moves(&new).unwrap());
        let loops = if cfg!(miri) { 20 } else { 10_000 };
        for _ in 0..(loops as f64 * length) as usize / 1_000 + 1 {
            recording.block(1_000);
        }
        let heard = wheels_at(&recording);
        for (i, (at, movement)) in heard.iter().enumerate() {
            let (pass, place) = (i / moves.len(), i % moves.len());
            let (tick, expected) = moves[place];
            assert_eq!(*movement, expected, "pass {pass}");
            // Later on, the first one is what the wheel does where the loop starts.
            let tick = if pass > 0 {
                tick.max(repeat.start)
            } else {
                tick
            };
            let exact = tick as f64 * speed + pass as f64 * length;
            assert!((*at as f64 - exact).abs() < 0.5 + 1e-6, "pass {pass}");
        }
        assert!(heard.len() >= loops * moves.len(), "{}", heard.len());
    }

    /// Everything changes at random. After each block, the device must have what the last live
    /// movement says, or else what the song says.
    #[test]
    fn random_edits_and_live_movements_leave_the_wheels_right() {
        let mut random = Random(0xD1B5_4A32_D192_ED03);
        let mut recording = Recording::new(Vec::new());
        let end = 3_000;
        let (mut device, mut hand) = (Wheels::default(), Wheels::default());
        let (mut seen, mut songs, mut hands) = (0, 0, 0);
        let mut current = (Vec::new(), None::<Range<i64>>);
        for block in 0..if cfg!(miri) { 60 } else { 6_000 } {
            for _ in 0..random.below(3) {
                let make = |(moves, repeat): &(Vec<PatternMove>, Option<Range<i64>>), speed| {
                    let pattern = Pattern::new(&[], end, repeat.clone(), speed, QUARTER);
                    pattern.unwrap().with_moves(moves).unwrap()
                };
                let speed = 10.0 + random.below(3) as f64 * 7.3;
                let controls = &mut recording.controls;
                match random.below(6) {
                    0 => {
                        // As the band does, with what the player has.
                        let from = random.up_to(end);
                        let sounding = make(&current, speed).sounding_at(from);
                        controls.play_from(from, sounding).unwrap();
                    }
                    1 if random.below(3) == 0 => controls.stop().unwrap(),
                    2 | 3 => {
                        let place = [0, 0, 5, -9][random.below(4) as usize];
                        let movement = if random.below(2) == 0 {
                            Movement::Bend(place)
                        } else {
                            Movement::Wheel(place.unsigned_abs() as u8)
                        };
                        hand.set(movement);
                        let action = LiveAction::Move(movement);
                        let key = random.below(3);
                        controls.play_live(live(key, 0, action)).unwrap();
                    }
                    _ => {
                        let mut moves: Vec<_> = (0..random.below(12))
                            .map(|_| {
                                let value = 1 + random.below(4) as i16;
                                PatternMove {
                                    tick: random.up_to(end + 1),
                                    movement: if random.below(2) == 0 {
                                        Movement::Bend(value * 100)
                                    } else {
                                        Movement::Wheel(value as u8 * 20)
                                    },
                                }
                            })
                            .collect();
                        moves.sort_by_key(|new| new.tick);
                        current = (moves, random.repeat(end));
                        controls.set_pattern(make(&current, speed)).unwrap();
                    }
                }
            }
            recording.block(1 + random.below(4_000) as usize);
            recording.controls.collect_garbage();
            while recording.controls.next_played().is_some() {}
            let events = wheels_at(&recording);
            events[seen..].iter().for_each(|(_, new)| device.set(*new));
            seen = events.len();

            // An event is due on the nearest sample, which may be just before or after its
            // place. On the last sample of a loop, it still has what came before the jump.
            let mut allowed = vec![Wheels::default()];
            if let Some(position) = recording.controls.position() {
                let (moves, repeat) = &current;
                let mut ticks = vec![position - 1, position, position + 1];
                ticks.extend(
                    repeat
                        .iter()
                        .filter(|r| r.start == position)
                        .map(|r| r.end - 1),
                );
                allowed = ticks
                    .into_iter()
                    .map(|tick| {
                        let mut wheels = Wheels::default();
                        let past = moves.iter().filter(|new| new.tick <= tick);
                        past.for_each(|new| wheels.set(new.movement));
                        wheels
                    })
                    .collect();
            }
            let bend_fits = allowed.iter().any(|song| song.bend == device.bend);
            let wheel_fits = allowed.iter().any(|song| song.wheel == device.wheel);
            match hand.bend {
                0 => assert!(bend_fits, "block {block}: {device:?} {allowed:?}"),
                held => assert_eq!(device.bend, held, "block {block}"),
            }
            match hand.wheel {
                0 => assert!(wheel_fits, "block {block}: {device:?} {allowed:?}"),
                held => assert_eq!(device.wheel, held, "block {block}"),
            }
            songs += usize::from(allowed.iter().all(|song| *song != Wheels::default()));
            hands += usize::from(hand != Wheels::default());
        }
        assert!(
            cfg!(miri) || songs > 1_000 && hands > 1_000,
            "{songs} {hands}"
        );
    }

    #[test]
    fn notes_that_the_pedal_held_end_in_the_order_they_started() {
        let notes = [
            note(67, 0, 500),
            note(60, 10, 490),
            note(64, 20, 480),
            note(50, 30, 970),
            note(62, 40, 960),
            note(41, 50, 950),
        ];
        let make = || pattern(&notes, 1_000);
        // Ends on one tick, the end of the loop, and Stop.
        let mut recording = Recording::playing(make().ending_oldest_first());
        recording.block(1_100);
        recording.controls.stop().unwrap();
        recording.block(64);
        assert_eq!(
            recording.ended(),
            [67, 60, 64, 50, 62, 41, 67, 60, 64, 50, 62, 41]
        );
        // And an edit that removes them all.
        let mut recording = Recording::playing(make().ending_oldest_first());
        recording.block(100);
        recording.controls.set_pattern(pattern(&[], 1_000)).unwrap();
        recording.block(100);
        assert_eq!(recording.ended(), [67, 60, 64, 50, 62, 41]);
        // Without the pedal, everything stays as it was in older versions.
        let mut recording = Recording::playing(make());
        recording.block(1_100);
        assert_eq!(recording.ended(), [67, 60, 64, 41, 50, 62]);
    }

    /// The most changes at once, with [`run`] checking the heap.
    #[test]
    fn movements_of_the_song_never_use_the_heap() {
        let notes: Vec<_> = (0..128).map(|pitch| note(pitch, 0, 500)).collect();
        let moves: Vec<_> = (0..1_000)
            .map(|at| moved(at, Movement::Bend(at as i16)))
            .collect();
        let make = || {
            let pattern = pattern(&notes, 1_000).with_moves(&moves).unwrap();
            pattern.ending_oldest_first()
        };
        let (mut player, mut controls) = playing(make());
        run(&mut player, 1_500, 64);
        controls.set_pattern(make()).unwrap();
        controls.play_from(100, make().sounding_at(100)).unwrap();
        run(&mut player, 2_000, 1_000);
        controls.stop().unwrap();
        run(&mut player, 100, 100);
    }

    #[test]
    fn moving_the_loop_never_moves_the_playhead() {
        let new = |repeat: Option<Range<i64>>| {
            let repeat = repeat.map(|r| r.start * TICKS..r.end * TICKS);
            Pattern::new(
                &[],
                9_000 * TICKS,
                repeat,
                SAMPLES_PER_TICK,
                TICKS_PER_QUARTER,
            )
            .unwrap()
        };
        let mut recording = Recording::playing(new(Some(0..1_000)));
        let mut place = |repeat, frames, tick: i64, pass| {
            recording.controls.set_pattern(new(repeat)).unwrap();
            recording.block(frames);
            let clock = recording.player.clock.as_mut().unwrap();
            let place = clock.place(recording.player.pattern.as_deref(), 0.0);
            assert_eq!((place.tick, place.pass), (tick * TICKS, pass));
        };
        place(Some(0..1_000), 1_700, 700, 1);
        // It is after the end of this one, so it plays on.
        place(Some(100..500), 300, 1_000, 1);
        // It reaches the end of this one.
        place(Some(200..1_100), 100, 200, 2);
        // On that very sample, the same loop jumps back...
        place(Some(200..1_100), 10, 210, 2);
        // ...and one that is moved or turned off does not.
        place(Some(200..1_100), 890, 200, 3);
        place(None, 10, 1_110, 2);
        place(Some(1_000..2_000), 890, 1_000, 3);
        place(Some(0..3_000), 10, 2_010, 2);
        // A new tempo changes nothing about that.
        place(Some(0..3_000), 990, 0, 3);
        let half = Pattern::new(
            &[],
            9_000 * TICKS,
            Some(0..3_000 * TICKS),
            SAMPLES_PER_TICK * 2.0,
            TICKS_PER_QUARTER,
        );
        recording.controls.set_pattern(half.unwrap()).unwrap();
        recording.block(100);
        assert_eq!(recording.controls.position(), Some(50 * TICKS));
    }

    /// Someone who starts exactly at the end of the loop has not reached it.
    #[test]
    fn a_start_at_the_end_of_the_loop_plays_on() {
        let new = || {
            let notes = [note(60, 0, 50), note(62, 500, 50)];
            let repeat = Some(0..500 * TICKS);
            Pattern::new(
                &notes,
                1_000 * TICKS,
                repeat,
                SAMPLES_PER_TICK,
                TICKS_PER_QUARTER,
            )
            .unwrap()
        };
        let mut recording = Recording::new(Vec::new());
        let controls = &mut recording.controls;
        controls.set_pattern(new()).unwrap();
        controls
            .play_from(500 * TICKS, Sounding::default())
            .unwrap();
        // An edit in the same block changes nothing about that.
        controls.set_pattern(new()).unwrap();
        recording.block(100);
        assert_eq!(recording.notes(), [(62, 0, Some(50))]);
        assert_eq!(recording.controls.position(), Some(600 * TICKS));
    }

    #[test]
    fn the_song_ends_on_its_sample_and_says_so() {
        let notes = [note(60, 100, 400), note(62, 250, 100)];
        let new = || {
            let end = 500 * TICKS;
            Pattern::new(&notes, end, None, SAMPLES_PER_TICK, TICKS_PER_QUARTER).unwrap()
        };
        let mut recording = Recording::playing(new());
        let calls = recording.block(800);
        assert_eq!(
            recording.notes(),
            [(60, 100, Some(500)), (62, 250, Some(350))]
        );
        let told: Vec<_> = calls
            .iter()
            .map(|call| (call.start, call.transport.playing))
            .collect();
        assert_eq!(told, [(0, true), (500, false)]);
        assert_eq!(recording.controls.position(), None);
        let place = Place {
            tick: 500 * TICKS,
            total: 500 * TICKS,
            pass: 0,
        };
        let played = everything_played(&mut recording.controls);
        assert_eq!(played, [Played::Stopped { place }]);
        // An edit does not start it again, and Play does.
        recording.controls.set_pattern(new()).unwrap();
        recording.block(100);
        assert_eq!(recording.controls.position(), None);
        recording
            .controls
            .play_from(0, Sounding::default())
            .unwrap();
        recording.block(100);
        assert_eq!(recording.controls.position(), Some(100 * TICKS));
    }

    #[test]
    #[expect(clippy::reversed_empty_ranges, reason = "it must be refused")]
    fn a_loop_must_be_inside_the_song() {
        for repeat in [-1..5, 5..5, 6..5, 0..101, i64::MIN..i64::MAX] {
            let pattern = Pattern::new(&[], 100, Some(repeat.clone()), 1.0, 4);
            assert_eq!(pattern.err(), Some(PatternError::BadTiming), "{repeat:?}");
        }
        // Less than one sample.
        let short = Pattern::new(&[], 100, Some(5..6), 0.5, 4);
        assert_eq!(short.err(), Some(PatternError::BadTiming));
        assert!(Pattern::new(&[], 100, Some(5..100), 1.0, 4).is_ok());
    }

    /// `cargo test --release -p fq-engine waiting_patterns -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement, not a check"]
    fn time_a_block_with_64_waiting_patterns_of_10_000_notes() {
        let notes: Vec<_> = (0..10_000)
            .map(|i| note((i % 128) as u8, i * 10, 10))
            .collect();
        let mut times: Vec<_> = (0..50)
            .map(|_| {
                let (mut player, mut controls) = playing(pattern(&notes, 100_000));
                run(&mut player, 5_000, 256);
                for _ in 0..MESSAGE_QUEUE {
                    controls.set_pattern(pattern(&notes, 100_000)).unwrap();
                }
                let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
                let out = StereoMut {
                    left: &mut left,
                    right: &mut right,
                };
                let start = std::time::Instant::now();
                player.process(&[], out);
                start.elapsed()
            })
            .collect();
        times.sort();
        println!("median {:?}, worst {:?}", times[25], times[49]);
    }

    /// Where an event says that a control is, this many samples later.
    fn on_line(event: DeviceEvent, later: usize) -> f64 {
        let DeviceEvent::MoveNote {
            from, to, samples, ..
        } = event
        else {
            panic!("{event:?} moves no note");
        };
        if later as f32 >= samples {
            return to.into();
        }
        let done = later as f64 / f64::from(samples);
        f64::from(from) + f64::from(to - from) * done
    }

    /// Notes that each bend twice, with a rest between: up from 1 to 3, and then down to -2.
    fn bending(notes: &[PatternNote]) -> Vec<PatternSlide> {
        let slides = notes.iter().flat_map(|note| {
            let slide = |tick: i64, until: i64, from, to| PatternSlide {
                pitch: note.pitch,
                control: NoteControl::Pitch,
                tick: note.start + note.length * tick / 10,
                until: note.start + note.length * until / 10,
                from,
                to,
                note_end: note.start + note.length,
            };
            [
                slide(0, 0, 1.0, 1.0),
                slide(1, 4, 1.0, 3.0),
                slide(6, 9, 3.0, -2.0),
            ]
        });
        slides.collect()
    }

    /// The same as `bending` at a place in the song, or `None` where no note sounds.
    fn bent(notes: &[PatternNote], pitch: u8, tick: f64) -> Option<f64> {
        let mut notes = notes.iter().filter(|note| note.pitch == pitch);
        let note = notes.find(|note| {
            let tick = tick.round() as i64;
            (note.start..note.start + note.length).contains(&tick)
        })?;
        let part = (tick - note.start as f64) / note.length as f64 * 10.0;
        let line = |from, to, begin, end| from + (to - from) * (part - begin) / (end - begin);
        Some(match part {
            _ if part < 1.0 => 1.0,
            _ if part < 4.0 => line(1.0, 3.0, 1.0, 4.0),
            _ if part < 6.0 => 3.0,
            _ if part < 9.0 => line(3.0, -2.0, 6.0, 9.0),
            _ => -2.0,
        })
    }

    #[test]
    fn a_note_follows_its_line_from_wherever_it_starts() {
        // One sample is a third of a tick, so few ticks are on a sample.
        let speed = 3.3;
        let notes = [(60, 0, 400), (62, 100, 700), (60, 500, 450)];
        let notes = notes.map(|(pitch, start, length)| PatternNote {
            pitch,
            velocity: 100,
            start,
            length,
        });
        let new = |notes: &[PatternNote], slides: &[PatternSlide]| {
            let pattern = Pattern::new(notes, 1_000, Some(200..900), speed, 40);
            pattern.unwrap().with_slides(slides).unwrap()
        };
        for from in [0, 130, 333, 650] {
            for block in [64, 480] {
                let mut recording = Recording::new(vec![]);
                let pattern = new(&notes, &bending(&notes));
                let sounding = pattern.sounding_at(from);
                let controls = &mut recording.controls;
                controls.set_pattern(pattern).unwrap();
                controls.play_from(from, sounding).unwrap();
                for i in 0..9_000 / block {
                    if i == 20 {
                        // Another edit changes nothing here.
                        let same = new(&notes, &bending(&notes));
                        recording.controls.set_pattern(same).unwrap();
                    }
                    recording.block(block);
                }
                // The last movement of each note that is down.
                let mut lines = BTreeMap::new();
                let events = recording.events();
                let mut events = events.iter().peekable();
                let mut checked = 0;
                for sample in 0..8_500 {
                    while let Some((_, event)) = events.next_if(|(at, _)| *at == sample) {
                        match *event {
                            DeviceEvent::NoteOn { key, pitch, .. } => {
                                lines.insert(key.0, (pitch, None));
                            }
                            DeviceEvent::NoteOff { key } => {
                                lines.remove(&key.0);
                            }
                            DeviceEvent::MoveNote { key, control, .. } => {
                                assert_eq!(control, NoteControl::Pitch);
                                let line = lines.get_mut(&key.0).expect("the note is down");
                                line.1 = Some((sample, *event));
                            }
                            _ => panic!("{event:?}"),
                        }
                    }
                    let mut tick = from as f64 + sample as f64 / speed;
                    // It jumps back on the nearest sample.
                    let half = 0.5 / speed;
                    if tick + half >= 900.0 {
                        tick = 200.0 - half + (tick + half - 200.0) % 700.0;
                    }
                    for (pitch, line) in lines.values() {
                        let (since, event) = line.expect("it moves from its first sample on");
                        // At the very edge, the rounding to a sample decides.
                        if let Some(expected) = bent(&notes, *pitch, tick) {
                            let heard = on_line(event, sample - since);
                            // The steepest line goes up by 0.011 with each sample.
                            assert!(
                                (heard - expected).abs() < 0.01,
                                "{pitch} at {tick} from {from}: {heard} and not {expected}"
                            );
                            checked += 1;
                        }
                    }
                }
                assert!(checked > 8_000, "{checked}");
            }
        }
    }

    #[test]
    fn an_edit_that_takes_movements_away_puts_the_note_back() {
        let notes = [note(60, 0, 900)];
        let pattern = |slides: &[PatternSlide]| {
            let pattern = pattern(&notes, 1_000);
            pattern.with_slides(slides).unwrap()
        };
        let mut recording = Recording::playing(pattern(&bending(&notes)));
        recording.block(200);
        recording.controls.set_pattern(pattern(&[])).unwrap();
        let last = recording.block(200);
        let events: Vec<_> = last.iter().flat_map(|call| &call.events).collect();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!((events[0].frame, on_line(events[0].event, 0)), (0, 0.0));
        // From here on, nothing needs to be said about it.
        recording.controls.set_pattern(pattern(&[])).unwrap();
        recording.block(100);
        let edited = [PatternSlide {
            to: 2.0,
            ..bending(&notes)[1]
        }];
        recording.controls.set_pattern(pattern(&edited)).unwrap();
        recording.block(100);
        let events = recording.events();
        let (at, event) = events.last().unwrap();
        assert_eq!((*at, on_line(*event, 0)), (500, 2.0));
    }

    #[test]
    fn a_slide_that_does_not_fit_is_refused() {
        let good = bending(&[note(60, 0, 900)])[1];
        let error = |slide| {
            pattern(&[note(60, 0, 900)], 1_000)
                .with_slides(&[slide])
                .err()
        };
        assert_eq!(error(good), None);
        for bad in [
            PatternSlide { pitch: 128, ..good },
            PatternSlide { tick: -1, ..good },
            PatternSlide {
                tick: good.until + 1,
                ..good
            },
            PatternSlide {
                until: 90_001,
                ..good
            },
            PatternSlide {
                note_end: 100_001,
                ..good
            },
            PatternSlide { from: 48.1, ..good },
            PatternSlide {
                to: f32::NAN,
                ..good
            },
            PatternSlide {
                control: NoteControl::Loudness,
                ..good
            },
        ] {
            assert_eq!(error(bad), Some(PatternError::BadSlide), "{bad:?}");
        }
    }

    #[test]
    fn notes_that_move_never_use_the_heap() {
        let notes: Vec<_> = (20..110).map(|pitch| note(pitch, 0, 900)).collect();
        let moving = || {
            let pattern = pattern(&notes, 1_000);
            Box::new(pattern.with_slides(&bending(&notes)).unwrap())
        };
        let (mut player, mut controls) = playing(*moving());
        let mut out = [[0.0; 500]; 2];
        for _ in 0..4 {
            controls.set_pattern(*moving()).unwrap();
            let [left, right] = &mut out;
            let calls = heap_calls(|| player.process(&[], StereoMut { left, right }));
            assert_eq!(calls, 0);
        }
    }
}
