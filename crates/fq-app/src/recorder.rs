//! Turns what was played into notes and movements for the song. It knows nothing about the screen or
//! the sound device.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;

use fq_devices::drum_kit;
use fq_engine::player::{LiveAction, LiveKey, LiveNote, Movement, Place, Played};
use fq_model::{
    Clip, ClipId, ClipTimes, Command, LoopRange, MoveKind, Note, NoteMoveKind, NoteMoves, Song,
    Swing, Track, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH, bar_at, bar_start};

use crate::piano_roll::HIT;

/// Notes closer together than this were meant to be at the same time.
const THIRTY_SECOND: i64 = TICKS_PER_SIXTEENTH / 2;
/// How many times recording may be turned off and on before news of the first is read.
const MOST_TAKES: usize = 8;
/// A wheel gets at most one point in each of these, after the first. In nanoseconds.
const WINDOW: u64 = 5_000_000;
/// News of what was played while recording has arrived this long after recording was turned
/// off. In nanoseconds.
const NEWS_IS_IN: u64 = 500_000_000;
/// How many changes of tempo to remember when nothing is played in between.
const MOST_SPEEDS: usize = 1_000;

/// A finished note, in ticks from the start of the song.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedNote {
    /// Where it was played.
    pub track: TrackId,
    /// How many times the loop had started again when the note began. This counts from
    /// 0 at each Play.
    pub pass: i64,
    pub pitch: u8,
    pub velocity: u8,
    pub start: i64,
    pub length: i64,
    /// How hard its own key was pressed, as [`NoteMoveKind::Pressure`] has it. Empty if it was
    /// not, or if the keyboard does not say.
    pub pressure: Vec<(i64, i16)>,
}

/// What one control did, from leaving rest until it came back, within one pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedMoves {
    /// Where it was played.
    pub track: TrackId,
    /// As in [`RecordedNote`].
    pub pass: i64,
    pub kind: MoveKind,
    /// From the start of the song, like the start of a [`RecordedNote`].
    pub range: Range<i64>,
    /// Where it went to each value. The first is at the start of `range`.
    pub points: Vec<(i64, i16)>,
    /// Nobody moved it, and it only stayed where it was left. So it was not heard if the song
    /// has movements of its own.
    pub stayed: bool,
}

impl RecordedMoves {
    /// The part of it in this range, or `None` if there is none.
    pub fn part(&self, range: &Range<i64>) -> Option<Self> {
        let range = self.range.start.max(range.start)..self.range.end.min(range.end);
        if range.is_empty() {
            return None;
        }
        let from = self.points.partition_point(|(at, _)| *at <= range.start);
        let before = from.checked_sub(1).map(|last| self.points[last].1);
        let inside = self.points[from..].iter().copied();
        let mut points: Vec<_> = before
            .map(|value| (range.start, value))
            .into_iter()
            .collect();
        points.extend(inside.take_while(|(at, _)| *at < range.end));
        Some(Self {
            range,
            points,
            ..self.clone()
        })
    }
}

/// What the recorder has finished, in order. Times are where it was heard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    Note(RecordedNote),
    Moves(RecordedMoves),
}

impl Recorded {
    pub fn pass(&self) -> i64 {
        match self {
            Self::Note(note) => note.pass,
            Self::Moves(moves) => moves.pass,
        }
    }

    /// The same, with its times as they go into a song with this swing, so that it is heard
    /// where it was played.
    pub fn written(self, swing: Swing) -> Self {
        // Rounding must not take it back to before a loop that it began with.
        let place = |tick| {
            let first = swing.written(tick);
            let mut near = first..;
            near.find(|at| swing.heard(*at) >= tick).unwrap_or(first)
        };
        match self {
            Self::Note(note) => {
                let start = place(note.start);
                let end = place(note.start.saturating_add(note.length));
                // These are counted from the start of the note.
                let mut pressure: Vec<(i64, i16)> = Vec::with_capacity(note.pressure.len());
                for (tick, value) in &note.pressure {
                    let tick = place(note.start.saturating_add(*tick)) - start;
                    // Two can land on one tick. Only the later counts.
                    pressure.pop_if(|last| last.0 == tick);
                    pressure.push((tick, *value));
                }
                Self::Note(RecordedNote {
                    start,
                    length: (end - start).max(1),
                    pressure,
                    ..note
                })
            }
            Self::Moves(moves) => {
                let mut points: Vec<(i64, i16)> = Vec::with_capacity(moves.points.len());
                for (tick, value) in &moves.points {
                    let tick = place(*tick);
                    // Two can land on one tick. Only the later counts.
                    points.pop_if(|last| last.0 == tick);
                    points.push((tick, *value));
                }
                let start = place(moves.range.start);
                let last = points.last().map_or(start, |last| last.0);
                let end = place(moves.range.end).max(last + 1);
                Self::Moves(RecordedMoves {
                    range: start..end,
                    points,
                    ..moves
                })
            }
        }
    }
}

/// A note whose key is still down.
struct Held {
    key: LiveKey,
    /// Its length is not known yet.
    note: RecordedNote,
    /// When it started, in ticks since Play.
    total: i64,
    /// How many ticks before the first beat of the song it was played. 0 for most.
    early: i64,
    /// When its pressure last changed, in nanoseconds.
    pressed: u64,
}

/// Adds to the pressure of one note, at `tick` from its start. `pressed` is when its last
/// point was added, and `window` is [`Recorder::pressure_window`].
pub fn add_pressure(
    points: &mut Vec<(i64, i16)>,
    pressed: &mut u64,
    pressure: u8,
    tick: i64,
    window: i64,
    nanos: u64,
) {
    let (last, before) = points.last().copied().unwrap_or((0, 0));
    if before == i16::from(pressure) {
        return;
    }
    if points.is_empty() {
        points.push((0, 0));
    }
    // The song goes in a straight line from point to point, and this stayed where it was
    // until just now.
    if tick - last > window && points.len() < NoteMoves::MOST {
        points.push((tick - window, before));
    }
    // At most one point in each window, apart from the first, and no more than fit.
    let is_soon = nanos.saturating_sub(*pressed) < WINDOW && points.len() > 1;
    let is_soon = is_soon || points.len() >= NoteMoves::MOST;
    match points.last_mut() {
        Some(last) if is_soon || last.0 >= tick => last.1 = pressure.into(),
        _ => {
            points.push((tick, pressure.into()));
            *pressed = nanos;
        }
    }
}

impl Held {
    /// A keyboard that two tracks chose gives both the same key.
    fn is(&self, track: TrackId, key: LiveKey) -> bool {
        self.key == key && self.note.track == track
    }
}

/// A note that ended before the first beat of the song.
struct Early {
    note: RecordedNote,
    /// When the song has begun, unless it was stopped before that. In nanoseconds.
    begins: u64,
}

/// A movement that is being recorded.
struct Moving {
    moves: RecordedMoves,
    /// When it started, in ticks since Play.
    total: i64,
    /// The same in nanoseconds.
    nanos: u64,
    /// Which [`WINDOW`] the last point is in. The first point has the first to itself.
    window: u64,
    /// A note was recorded on its track meanwhile.
    played: bool,
}

impl Moving {
    fn window(&self, nanos: u64) -> u64 {
        nanos.saturating_sub(self.nanos).div_ceil(WINDOW)
    }

    /// The control went to a new value here.
    fn add(&mut self, tick: i64, value: i16, nanos: u64) {
        let window = self.window(nanos);
        let points = &mut self.moves.points;
        let is_first = points.len() == 1;
        let last = points.last_mut().expect("there is always a first point");
        let tick = tick.max(last.0);
        let replaces = self.moves.kind != MoveKind::Pedal && !is_first && window <= self.window;
        if replaces || tick == last.0 {
            *last = (tick, value);
        } else {
            points.push((tick, value));
        }
        self.window = window;
    }

    /// It ends here, because the control is back at rest or for another reason.
    fn finish(mut self, tick: i64) -> RecordedMoves {
        let last = self.moves.points.last().map_or(tick, |last| last.0);
        self.moves.range.end = tick.max(last + 1);
        for (_, value) in &mut self.moves.points {
            *value += self.moves.kind.rest();
        }
        self.moves
    }

    /// Whether the song needs it. What a pedal was left at only matters for notes.
    fn counts(&self) -> bool {
        self.played || !self.moves.stayed
    }
}

#[derive(Default)]
struct Control {
    /// Where it is now, counted from where it rests.
    value: i16,
    /// It moved since the song last started. Only for the swell, which does not go back to rest
    /// by itself: until then, the song has its own.
    moved: bool,
    moving: Option<Moving>,
}

/// Which control moved, and where to, counted from where it rests.
pub fn kind_and_value(movement: Movement) -> Option<(MoveKind, i16)> {
    Some(match movement {
        Movement::Pedal(down) => (MoveKind::Pedal, down.into()),
        Movement::Bend(place) => (MoveKind::Bend, place),
        Movement::Wheel(place) => (MoveKind::Wheel, place.into()),
        Movement::Pressure(place) => (MoveKind::Pressure, place.into()),
        Movement::Swell(place) => {
            let place = i16::try_from(place).unwrap_or(MoveKind::FULL_SWELL);
            (MoveKind::Swell, place - MoveKind::FULL_SWELL)
        }
        // News of these comes as the swell.
        Movement::Volume(_) | Movement::Expression(_) => return None,
    })
}

/// A time during which notes were recorded, in nanoseconds.
struct Take {
    start: u64,
    /// `None` while it goes on.
    stop: Option<u64>,
}

#[derive(Default)]
pub struct Recorder {
    /// The latest is last.
    takes: Vec<Take>,
    held: Vec<Held>,
    /// These wait for the song to begin. If it never does, they are forgotten.
    early: Vec<Early>,
    /// The pedal and the wheels of each track. They are followed at all times.
    controls: BTreeMap<(TrackId, MoveKind), Control>,
    finished: VecDeque<Recorded>,
    /// How many of those are in their final order.
    sorted: usize,
    /// The last place that was reported while the song played.
    last: Option<Place>,
    /// When that was, in nanoseconds. Later news can be a little older.
    last_nanos: u64,
    /// How many nanoseconds a tick lasts, and from when. The latest is last.
    speeds: Vec<(u64, f64)>,
    /// When someone last stopped the song or moved it, if there is no news of that yet.
    stops: Option<u64>,
    /// The part that repeats, or the last that did.
    repeat: Range<i64>,
    /// Whether it repeats now.
    repeats: bool,
    /// Where that was. Only one track's news is in order.
    last_track: Option<TrackId>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(&mut self, now_nanos: u64) {
        if self.is_recording() {
            return;
        }
        if self.takes.len() >= MOST_TAKES {
            self.takes.remove(0);
        }
        self.takes.push(Take {
            start: now_nanos,
            stop: None,
        });
    }

    /// Ends the take here, and every movement with it, the pedal's too. Notes that are still
    /// held are forgotten.
    pub fn end_take(&mut self, now_nanos: u64) {
        self.stop(now_nanos);
        if let Some(last) = self.last {
            let place = self.shifted(last, self.ticks_between(self.last_nanos, now_nanos));
            self.follow_controls(place, now_nanos);
            self.finish_moves(place, |_| true);
            self.sort();
        }
        self.held.clear();
    }

    /// Notes that began before this still finish.
    pub fn stop(&mut self, now_nanos: u64) {
        if let Some(take) = self.takes.last_mut() {
            take.stop.get_or_insert(now_nanos);
        }
    }

    pub fn is_recording(&self) -> bool {
        self.takes.last().is_some_and(|take| take.stop.is_none())
    }

    /// Whether a recorded note or movement has not finished yet.
    pub fn is_holding(&self) -> bool {
        !(self.held.is_empty() && self.early.is_empty())
            || self.controls.values().any(|c| c.moving.is_some())
    }

    /// How long a tick lasts, for finding where in the song something happened that the engine
    /// does not report. Call this when the tempo changes.
    pub fn set_speed(&mut self, nanos_per_tick: f64, now_nanos: u64) {
        let same = |(_, speed): &(u64, f64)| *speed == nanos_per_tick;
        if nanos_per_tick <= 0.0 || self.speeds.last().is_some_and(same) {
            return;
        }
        // Nobody asks about times before the last news.
        let old = match self.last {
            Some(_) => self
                .speeds
                .partition_point(|(at, _)| *at <= self.last_nanos),
            None => (self.speeds.len() + 1).saturating_sub(MOST_SPEEDS),
        };
        self.speeds.drain(..old.saturating_sub(1));
        self.speeds.push((now_nanos, nanos_per_tick));
    }

    /// Someone stopped the song, or moved it, while it played. News of that comes later.
    pub fn song_stops(&mut self, now_nanos: u64) {
        self.stops = Some(now_nanos);
    }

    /// Takes in what was played on a track. `repeat` is the part of the song that repeats. What
    /// has no time of its own was at `now_nanos`.
    pub fn played(
        &mut self,
        track: TrackId,
        played: Played,
        repeat: Option<Range<i64>>,
        now_nanos: u64,
    ) {
        let nanos = match &played {
            Played::Note { note, .. } => note.time_nanos,
            Played::Stopped { place } => self.stopped_at(*place, now_nanos),
        };
        self.take_in(track, played, repeat, nanos);
        if let Played::Note { note, place } = played
            && let LiveAction::Move(movement) = note.action
            && let Some((kind, value)) = kind_and_value(movement)
        {
            if kind == MoveKind::Swell && place.is_some() {
                self.controls.entry((track, kind)).or_default().moved = true;
            }
            // Nothing is recorded before the song has begun. What is still away from rest then
            // is recorded from there.
            let place = place.filter(|place| place.total >= 0);
            self.moved(track, kind, value, place, nanos);
        }
        self.sort();
    }

    /// When the song stopped at this place. That can be well before the news of it is read.
    fn stopped_at(&mut self, place: Place, now_nanos: u64) -> u64 {
        let asked = self.stops.take();
        let nanos = match self.last {
            Some(last) if last.total <= place.total => {
                self.after(self.last_nanos, place.total - last.total)
            }
            // An older one is not about this.
            _ => asked
                .filter(|at| now_nanos.saturating_sub(*at) < NEWS_IS_IN)
                .unwrap_or(now_nanos),
        };
        nanos.min(now_nanos)
    }

    fn take_in(&mut self, track: TrackId, played: Played, repeat: Option<Range<i64>>, nanos: u64) {
        self.repeats = repeat.is_some();
        self.repeat = repeat.unwrap_or(std::mem::take(&mut self.repeat));
        let (note, place) = match played {
            Played::Note { note, place } => (Some(note), place),
            Played::Stopped { place } => (None, Some(place)),
        };
        let other = self.last.is_some() && self.last_track != Some(track);
        let Some(place) = place else {
            if let (true, Some(note)) = (other, note) {
                // Its track is gone, but the song plays on.
                if !matches!(note.action, LiveAction::Move(_)) {
                    self.held.retain(|held| !held.is(track, note.key));
                }
                return;
            }
            // The song has stopped. This only matters if that news was lost.
            self.finish_held();
            self.last = None;
            return;
        };
        let earlier = self.last.is_some_and(|last| place.total < last.total);
        if earlier && !other {
            // It started again, and that news was lost.
            self.finish_held();
            self.last = None;
        }
        if place.total < 0 {
            return self.counted_in(track, note, place, nanos);
        }
        self.begin();
        self.follow_controls(place, nanos);
        if !(earlier && other) {
            self.last = Some(place);
            self.last_nanos = nanos.max(self.last_nanos);
            self.last_track = Some(track);
        }
        let Some(note) = note else {
            self.finish_held();
            self.last = None;
            return;
        };
        if let LiveAction::Press(pressure) = note.action {
            self.cut_earlier_passes(place, |_| false);
            return self.pressed(note.key, pressure, place, nanos);
        }
        // The key of a movement only says which keyboard it came from.
        let key = (!matches!(note.action, LiveAction::Move(_))).then_some(note.key);
        // A second start with the same key ends the first.
        let is_it = |held: &Held| key.is_some_and(|key| held.is(track, key));
        self.cut_earlier_passes(place, is_it);
        if matches!(note.action, LiveAction::End) && self.carry_on(track, note.key) {
            return;
        }
        self.finish(place, is_it);
        if let LiveAction::Start { pitch, velocity } = note.action
            && self.takes(note.time_nanos, Some(place))
        {
            self.note_on(track);
            self.held.push(Held {
                key: note.key,
                note: RecordedNote {
                    track,
                    pass: place.pass,
                    pitch,
                    velocity,
                    start: place.tick,
                    length: 0,
                    pressure: Vec::new(),
                },
                total: place.total,
                early: 0,
                pressed: nanos,
            });
        }
    }

    /// Takes in what was played during the count-in. A note just before the first beat of the
    /// song was meant to be on it.
    fn counted_in(&mut self, track: TrackId, note: Option<LiveNote>, place: Place, nanos: u64) {
        let Some(note) = note else {
            // It was stopped, so the song never began.
            self.held.clear();
            self.early.clear();
            self.follow_song();
            return;
        };
        match note.action {
            LiveAction::Move(_) => return,
            LiveAction::Press(pressure) => {
                return self.pressed(note.key, pressure, place, nanos);
            }
            LiveAction::Start { .. } | LiveAction::End => {}
        }
        let begins = self.after(nanos, -place.total);
        // A second start with the same key ends the first.
        if let Some(index) = self.held.iter().position(|held| held.is(track, note.key)) {
            let held = self.held.remove(index);
            let length = (place.total + held.early).max(1);
            let note = RecordedNote {
                length,
                ..held.note
            };
            self.early.push(Early { note, begins });
        }
        if let LiveAction::Start { pitch, velocity } = note.action
            && self.takes(note.time_nanos, Some(place))
        {
            self.held.push(Held {
                key: note.key,
                note: RecordedNote {
                    track,
                    pass: 0,
                    pitch,
                    velocity,
                    start: place.tick,
                    length: 0,
                    pressure: Vec::new(),
                },
                total: 0,
                early: -place.total,
                pressed: nanos,
            });
        }
    }

    /// The song has begun, so the notes that ended just before that count.
    fn begin(&mut self) {
        let early = self.early.drain(..);
        self.finished
            .extend(early.map(|early| Recorded::Note(early.note)));
    }

    /// Whether a note that starts at this time and place is recorded.
    pub fn takes(&self, nanos: u64, place: Option<Place>) -> bool {
        let is_near = place.is_none_or(|place| -place.total <= TICKS_PER_SIXTEENTH);
        is_near && self.was_recording(nanos)
    }

    /// The next that has finished. Everything of one pass comes before anything of the next.
    pub fn next_recorded(&mut self) -> Option<Recorded> {
        let next = self.finished.pop_front();
        self.sorted = self.finished.len();
        next
    }

    /// Finishes every held note and every movement at the last place that was reported.
    pub fn finish_held(&mut self) {
        if let Some(place) = self.last {
            self.cut_earlier_passes(place, |_| true);
            self.finish(place, |_| true);
            self.cut_moves(place, self.last_nanos);
            self.finish_moves(place, |_| true);
        }
        self.held.clear();
        self.early.clear();
        for control in self.controls.values_mut() {
            control.moving = None;
        }
        self.follow_song();
        self.sort();
    }

    /// The swells of the song count again, until a pedal moves.
    fn follow_song(&mut self) {
        for control in self.controls.values_mut() {
            control.moved = false;
        }
    }

    /// A note is recorded on this track.
    fn note_on(&mut self, track: TrackId) {
        let controls = self.controls.range_mut((track, MoveKind::Pedal)..);
        let of_track = controls.take_while(|((other, _), _)| *other == track);
        for moving in of_track.filter_map(|(_, control)| control.moving.as_mut()) {
            moving.played = true;
        }
    }

    /// The key of a note that is down is pressed this hard from here on.
    fn pressed(&mut self, key: LiveKey, pressure: u8, place: Place, nanos: u64) {
        let window = self.pressure_window(nanos);
        let Some(held) = self.held.iter_mut().find(|held| held.key == key) else {
            return;
        };
        let tick = (place.total - held.total).max(0);
        let points = &mut held.note.pressure;
        add_pressure(points, &mut held.pressed, pressure, tick, window, nanos);
    }

    /// How many ticks there are in one [`WINDOW`] before this time.
    pub fn pressure_window(&self, nanos: u64) -> i64 {
        self.ticks_between(nanos.saturating_sub(WINDOW), nanos)
            .max(1)
    }

    /// Finishes the notes that ended before the song began, once it must have begun. Also ends
    /// movements of the wheels that went on when recording was turned off, once there can
    /// be no more news from before that.
    pub fn catch_up(&mut self, now_nanos: u64) {
        let is_over = |early: &Early| now_nanos >= early.begins.saturating_add(NEWS_IS_IN);
        if self.early.first().is_some_and(is_over) {
            self.begin();
            self.sort();
        }
        let Some(stop) = self.takes.last().and_then(|take| take.stop) else {
            return;
        };
        let moves = |control: &Control| {
            let moving = control.moving.as_ref();
            moving.is_some_and(|moving| moving.moves.kind != MoveKind::Pedal)
        };
        if now_nanos < stop.saturating_add(NEWS_IS_IN)
            || self.last_nanos >= stop
            || !self.controls.values().any(moves)
        {
            return;
        }
        if let Some(last) = self.last {
            let place = self.shifted(last, self.ticks_between(self.last_nanos, stop));
            self.follow_controls(place, stop);
            self.cut_earlier_passes(place, |_| false);
            self.last_nanos = stop;
            self.sort();
        }
    }

    /// Stops recording, and forgets every note and movement, held or finished. It goes on
    /// following where the controls are.
    pub fn clear(&mut self) {
        let mut controls = std::mem::take(&mut self.controls);
        for control in controls.values_mut() {
            control.moving = None;
        }
        *self = Self {
            controls,
            speeds: std::mem::take(&mut self.speeds),
            ..Self::new()
        };
    }

    /// Every control is at rest now, though the engine may not say so. Only the swell stays where
    /// it was left.
    pub fn release_controls(&mut self) {
        self.controls
            .retain(|(_, kind), _| *kind == MoveKind::Swell);
    }

    /// There is another song, so the swell is at rest too.
    pub fn forget_controls(&mut self) {
        self.controls.clear();
    }

    /// Puts what has finished since the last time in the order of its passes.
    fn sort(&mut self) {
        let new = &mut self.finished.make_contiguous()[self.sorted..];
        new.sort_by_key(Recorded::pass);
        self.sorted = self.finished.len();
    }

    /// The times between which each speed held, with that speed. The latest is last.
    fn spans(&self) -> impl DoubleEndedIterator<Item = (Range<u64>, f64)> + '_ {
        (0..self.speeds.len()).map(|index| {
            // Whatever came before the first is forgotten.
            let start = if index == 0 { 0 } else { self.speeds[index].0 };
            let end = self.speeds.get(index + 1).map_or(u64::MAX, |next| next.0);
            (start..end, self.speeds[index].1)
        })
    }

    /// How far the song goes in this time, in ticks.
    fn ticks_between(&self, from: u64, to: u64) -> i64 {
        let ticks = self.spans().map(|(span, speed)| {
            let nanos = to.min(span.end).saturating_sub(from.max(span.start));
            nanos as f64 / speed
        });
        ticks.sum::<f64>().round() as i64
    }

    /// The time at which the song was this many ticks before where it was at `nanos`.
    fn before(&self, nanos: u64, ticks: i64) -> u64 {
        let mut left = ticks.max(0) as f64;
        for (span, speed) in self.spans().rev().filter(|(span, _)| span.start < nanos) {
            let end = span.end.min(nanos);
            let here = (end - span.start) as f64 / speed;
            if left <= here {
                return end - (left * speed) as u64;
            }
            left -= here;
        }
        0
    }

    /// The time at which the song is this many ticks after where it was at `nanos`.
    fn after(&self, nanos: u64, ticks: i64) -> u64 {
        let mut left = ticks.max(0) as f64;
        for (span, speed) in self.spans().filter(|(span, _)| span.end > nanos) {
            let start = span.start.max(nanos);
            let here = (span.end - start) as f64 / speed;
            if left <= here {
                return start.saturating_add((left * speed) as u64);
            }
            left -= here;
        }
        nanos
    }

    /// The place this many ticks after another, or before it if negative.
    fn shifted(&self, place: Place, ticks: i64) -> Place {
        let ticks = ticks.max(-place.total);
        let mut new = Place {
            tick: place.tick + ticks,
            total: place.total + ticks,
            pass: place.pass,
        };
        let length = self.repeat.end - self.repeat.start;
        // One past the end of the loop never went round it.
        if self.repeats && length > 0 && place.tick < self.repeat.end {
            let turns = (new.tick - self.repeat.start).div_euclid(length);
            let turns = turns.max(-place.pass);
            new.tick -= turns * length;
            new.pass += turns;
        }
        new.tick = new.tick.max(0);
        new
    }

    /// The place at a time that was at most this long ago.
    fn place_before(&self, place: Place, nanos: u64, then: u64) -> Place {
        self.shifted(place, -self.ticks_between(then, nanos))
    }

    /// Brings every movement up to this place: they start and end where recording was turned on
    /// and off, and are cut where the loop ends. What happens here comes after.
    fn follow_controls(&mut self, place: Place, nanos: u64) {
        if self.last.is_none() {
            // The song has just started.
            let start = self.shifted(place, -place.total);
            let then = self.before(nanos, place.total);
            self.last_nanos = then;
            if self.was_recording(then) {
                self.start_moves(start, then);
            }
        }
        let since = self.last_nanos;
        let mut edges: Vec<_> = self
            .takes
            .iter()
            .flat_map(|take| {
                [
                    Some((take.start, true)),
                    take.stop.map(|stop| (stop, false)),
                ]
            })
            .flatten()
            .filter(|(at, _)| (since + 1..=nanos).contains(at))
            .collect();
        edges.sort_by_key(|(at, _)| *at);
        for (at, starts) in edges {
            let there = self.place_before(place, nanos, at);
            self.cut_moves(there, at);
            if starts {
                self.start_moves(there, at);
            } else {
                self.finish_moves(there, |kind| kind != MoveKind::Pedal);
            }
        }
        self.cut_moves(place, nanos);
    }

    /// Records from here on every control that is away from rest, and each swell that moved.
    fn start_moves(&mut self, place: Place, nanos: u64) {
        for ((track, kind), control) in &mut self.controls {
            if (control.value != 0 || control.moved) && control.moving.is_none() {
                control.moving = Some(Moving {
                    moves: RecordedMoves {
                        track: *track,
                        pass: place.pass,
                        kind: *kind,
                        range: place.tick..place.tick,
                        points: vec![(place.tick, control.value)],
                        stayed: *kind == MoveKind::Swell && !control.moved,
                    },
                    total: place.total,
                    nanos,
                    window: 0,
                    // Those that are down started before this.
                    played: false,
                });
            }
        }
    }

    /// Ends the movements of these controls here. They must have started in this pass.
    fn finish_moves(&mut self, place: Place, which: impl Fn(MoveKind) -> bool) {
        for ((_, kind), control) in &mut self.controls {
            if which(*kind)
                && let Some(moving) = control.moving.take()
                // Times are not exact, and it must never end before it starts.
                && moving.total <= place.total
                && moving.counts()
            {
                let moves = moving.finish(place.tick);
                self.finished.push_back(Recorded::Moves(moves));
            }
        }
    }

    /// Cuts the movements of passes before this one where their loop ended. Each goes on from
    /// the start of the next pass if that was recorded too.
    fn cut_moves(&mut self, place: Place, nanos: u64) {
        let mut finished = Vec::new();
        let mut controls = std::mem::take(&mut self.controls);
        for control in controls.values_mut() {
            while let Some(moving) = control.moving.take_if(|m| m.moves.pass < place.pass) {
                let start = moving.moves.range.start;
                let lasted = (place.total - moving.total).max(1);
                // As for notes, it was never longer than this if the loop has moved since.
                let left = if start < self.repeat.end {
                    lasted.min(self.repeat.end - start)
                } else {
                    lasted
                };
                let total = moving.total + left;
                let then = self.before(nanos, place.total - total);
                let next = moving.moves.pass + 1;
                let (track, kind) = (moving.moves.track, moving.moves.kind);
                let stayed = moving.moves.stayed;
                if moving.counts() {
                    finished.push(Recorded::Moves(moving.finish(start + left)));
                }
                if self.was_recording(then) {
                    let tick = self.repeat.start;
                    control.moving = Some(Moving {
                        moves: RecordedMoves {
                            track,
                            pass: next,
                            kind,
                            range: tick..tick,
                            points: vec![(tick, control.value)],
                            stayed,
                        },
                        total,
                        nanos: then,
                        window: 0,
                        played: false,
                    });
                }
            }
        }
        self.controls = controls;
        self.finished.extend(finished);
    }

    /// A control moved here, or while the song was stopped.
    fn moved(
        &mut self,
        track: TrackId,
        kind: MoveKind,
        value: i16,
        place: Option<Place>,
        nanos: u64,
    ) {
        let recorded = self.was_recording(nanos);
        let control = self.controls.entry((track, kind)).or_default();
        if std::mem::replace(&mut control.value, value) == value {
            return;
        }
        let Some(place) = place else {
            control.moving = None;
            return;
        };
        // It only stayed until here.
        if let Some(stayed) = control.moving.take_if(|moving| moving.moves.stayed)
            && stayed.counts()
        {
            self.finished
                .push_back(Recorded::Moves(stayed.finish(place.tick)));
        }
        if value == 0 && kind != MoveKind::Swell {
            if let Some(mut moving) = control.moving.take() {
                // The last window is not over, so what it did there is left out.
                let window = moving.window(nanos);
                let points = &mut moving.moves.points;
                let is_wheel = kind != MoveKind::Pedal;
                if is_wheel && points.len() > 1 && window == moving.window {
                    points.pop();
                }
                let moves = moving.finish(place.tick);
                self.finished.push_back(Recorded::Moves(moves));
            }
        } else if let Some(moving) = &mut control.moving {
            moving.add(place.tick, value, nanos);
        } else if recorded {
            self.start_moves(place, nanos);
        }
    }

    /// Whether a note played at this time should be recorded.
    pub fn was_recording(&self, nanos: u64) -> bool {
        self.takes
            .iter()
            .any(|take| nanos >= take.start && take.stop.is_none_or(|stop| nanos < stop))
    }

    /// Ends the notes of passes before this one where their loop ended. `is_ending` says which
    /// keys are coming up now.
    fn cut_earlier_passes(&mut self, place: Place, is_ending: impl Fn(&Held) -> bool) {
        // One pass at a time, so that they finish in order.
        while let Some(earliest) = self.held.iter().map(|held| held.note.pass).min()
            && earliest < place.pass
        {
            for mut held in std::mem::take(&mut self.held) {
                if held.note.pass > earliest {
                    self.held.push(held);
                    continue;
                }
                let lasted = (place.total - held.total).max(1);
                // It was cut where the loop ends, even if it began before the loop. If the loop
                // has moved since, nobody knows where, but it was never longer than it was held.
                let in_loop = self.repeat.contains(&held.note.start);
                let left = if held.note.start < self.repeat.end {
                    lasted.min(self.repeat.end - held.note.start)
                } else {
                    lasted
                };
                let ends = is_ending(&held);
                let held_past = !ends || place.total > held.total + left;
                // A loop shorter than this has no such thing as just before its end.
                let may_be_early = in_loop && held.note.start > self.repeat.start;
                if may_be_early && left < THIRTY_SECOND && held_past {
                    // The player meant the next downbeat.
                    held.note.pass += 1;
                    held.note.start = self.repeat.start;
                    held.total += left;
                    self.held.push(held);
                } else {
                    self.finished.push_back(Recorded::Note(RecordedNote {
                        length: left,
                        ..held.note
                    }));
                }
            }
        }
    }

    /// A key comes up while an older one still holds its pitch, as happens with two chords
    /// that share a note. A clip cannot lay one note over another, so the older note ends
    /// where this one began, and this one carries on until the older key comes up. Returns
    /// whether that is so.
    fn carry_on(&mut self, track: TrackId, key: LiveKey) -> bool {
        let Some(new) = self.held.iter().position(|held| held.is(track, key)) else {
            return false;
        };
        let (note, total) = (&self.held[new].note, self.held[new].total);
        let start = note.start;
        let older = self.held.iter().position(|held| {
            let other = &held.note;
            (other.track, other.pitch, other.pass) == (note.track, note.pitch, note.pass)
                && held.early == 0
                && held.total < total
        });
        let Some(older) = older else {
            return false;
        };
        let (old_key, old_note, old_total) = {
            let old = &self.held[older];
            (old.key, old.note.clone(), old.total)
        };
        // Too close together to be two notes, and then the older is all of it.
        if total - old_total < THIRTY_SECOND {
            self.held.remove(new);
            return true;
        }
        self.held[new].key = old_key;
        let length = (start - old_note.start).max(1);
        let mut first = RecordedNote { length, ..old_note };
        first.pressure.retain(|point| point.0 < length);
        self.finished.push_back(Recorded::Note(first));
        self.held.remove(older);
        true
    }

    /// Finishes these notes here. They must have started in this pass.
    fn finish(&mut self, place: Place, which: impl Fn(&Held) -> bool) {
        let finished = &mut self.finished;
        self.held.retain(|held| {
            let ends = which(held);
            if ends {
                // An early one lasts as long as it was held, up to a sixteenth.
                let whole = (held.early + place.total).min(TICKS_PER_SIXTEENTH);
                let whole = if held.early > 0 { whole } else { 1 };
                let length = (place.tick - held.note.start).max(whole).max(1);
                finished.push_back(Recorded::Note(RecordedNote {
                    length,
                    ..held.note.clone()
                }));
            }
            !ends
        });
    }
}

/// The clip on the note's track in which it was played.
pub fn clip_at<'a>(song: &'a Song, note: &RecordedNote) -> Option<(ClipId, &'a Clip)> {
    let mut clips = song.track(note.track)?.clips();
    clips.find(|(_, clip)| clip.times().content_at(note.start).is_some())
}

/// The part for a note of a take over `window` that has no part yet: as much of the window as
/// is free around it. `None` if there is a part already.
pub fn take_clip(
    song: &Song,
    note: &RecordedNote,
    window: Range<i64>,
) -> Option<(ClipId, [Command; 1])> {
    if clip_at(song, note).is_some() {
        return None;
    }
    let clips = song.track(note.track)?.clips();
    let (mut start, mut end) = (window.start, window.end);
    for (_, clip) in clips {
        let times = clip.times();
        if times.end() <= note.start {
            start = start.max(times.end());
        } else if times.start > note.start {
            end = end.min(times.start);
        }
    }
    if end - start < ClipTimes::SHORTEST {
        return None;
    }
    let id = song.new_clip_id();
    let clip = Box::new(Clip::new(ClipTimes::new(start, end - start)));
    Some((id, [Command::AddClip(note.track, id, clip)]))
}

/// The commands that add this note to a track. They may add a clip, or make one longer. Empty
/// if the note should be left out.
///
/// `clip` is the one that this recording added on the track, if it has added one.
pub fn commands(
    song: &Song,
    track: TrackId,
    note: &RecordedNote,
    clip: Option<ClipId>,
) -> Vec<Command> {
    let Some(on) = song.track(track) else {
        return Vec::new();
    };
    // Drums take no notice of pressure.
    let without = is_drums(on).then(|| RecordedNote {
        pressure: Vec::new(),
        ..note.clone()
    });
    let note = without.as_ref().unwrap_or(note);
    // A drum plays to its end, however long the key is held.
    let pad = on.pads().find(|(_, pad)| pad.info().note == note.pitch);
    let one_drum = pad.is_some_and(|(_, pad)| crate::rack::drum_of(pad.kind()).is_some());
    let longest = if on.kind() == drum_kit::ID || one_drum {
        HIT
    } else {
        i64::MAX
    };
    let length = note.length.min(longest);
    // One that this recording added, and that nobody has made repeat since.
    let own = clip.and_then(|id| {
        let times = on.clips().find(|(other, _)| *other == id)?.1.times();
        (times == ClipTimes::new(times.start, times.length)).then_some((id, times))
    });
    let found = clip_at(song, note);
    let grown = own.and_then(|(id, times)| {
        let into = match found {
            // Held past the end of the clip, or played after it.
            Some((other, _)) => other == id && note.start + length > times.end(),
            None => times.end() <= note.start && follows(song, track, times, note.start),
        };
        if !into {
            return None;
        }
        let end = bar_end(
            note.start,
            length,
            limit(song, track, times.start, times.end()),
        );
        let longer = ClipTimes::new(times.start, end - times.start);
        (longer.length > times.length).then_some((id, longer))
    });
    if let Some((id, times)) = grown {
        let Some(mut commands) = into_clip(song, id, times, song.clip(id), note, length) else {
            return Vec::new();
        };
        commands.insert(0, Command::ChangeClip(id, track, times));
        return commands;
    }
    if let Some((id, clip)) = found {
        return into_clip(song, id, clip.times(), Some(clip), note, length).unwrap_or_default();
    }
    let Some(times) = new_clip(song, track, note.start, length) else {
        return Vec::new();
    };
    let id = song.new_clip_id();
    let Some(mut commands) = into_clip(song, id, times, None, note, length) else {
        return Vec::new();
    };
    commands.insert(0, Command::AddClip(track, id, Box::new(Clip::new(times))));
    commands
}

/// Whether the drums make up this track.
fn is_drums(track: &Track) -> bool {
    [drum_kit::ID, Track::RACK].contains(&track.kind())
}

/// Whether movements of this kind are recorded on this track. The drums only take notice of the
/// swell.
fn has_moves(track: &Track, kind: MoveKind) -> bool {
    kind == MoveKind::Swell || !is_drums(track)
}

/// The level that the song leaves a track at just before this, if it has any swells.
fn level_before(song: &Song, track: TrackId, at: i64) -> Option<i16> {
    let moves = fq_compiler::track_moves(song, track).into_iter();
    let mut swells = moves
        .filter_map(|new| match new.movement {
            Movement::Swell(place) => Some((new.tick, i16::try_from(place).ok()?)),
            _ => None,
        })
        .peekable();
    swells.peek()?;
    let before = swells.take_while(|(tick, _)| *tick < at).last();
    Some(before.map_or(MoveKind::FULL_SWELL, |(_, level)| level))
}

/// The commands that put these movements into the clips where they were played. A clip that
/// repeats gets those of the repeat that they began in.
///
/// A pedal that only stayed where it was left gives way to swells that the song has already,
/// because those were heard. `added` is the clip that this recording added on the track. It goes
/// on at the level that was heard there.
pub fn move_commands(song: &Song, moves: &RecordedMoves, added: Option<ClipId>) -> Vec<Command> {
    let track = song.track(moves.track);
    let track = track.filter(|track| has_moves(track, moves.kind));
    let clip = added.and_then(|id| song.clip(id));
    let clip = clip.filter(|clip| clip.moves(moves.kind).next().is_none());
    let start = clip.map_or(0, |clip| clip.times().start);
    let heard = (moves.stayed).then(|| level_before(song, moves.track, start));
    let heard = heard.flatten();
    if heard.is_some() && clip.is_none() {
        return Vec::new();
    }
    let clips = track.into_iter().flat_map(Track::clips);
    let in_clip = |(id, clip): (ClipId, &Clip)| {
        if heard.is_some() && added != Some(id) {
            return None;
        }
        clip.times().passes().find_map(|pass| {
            let length = pass.content.end - pass.content.start;
            let part = moves.part(&(pass.at..pass.at + length))?;
            let into = |tick: i64| pass.content.start + (tick - pass.at);
            let points = part
                .points
                .iter()
                .map(|(tick, value)| (into(*tick), heard.unwrap_or(*value)));
            let range = into(part.range.start)..into(part.range.end);
            Some(Command::SetMoves(id, part.kind, range, points.collect()))
        })
    };
    clips.filter_map(in_clip).collect()
}

/// The parts of these movements where their track has no clip.
pub fn without_clip(song: &Song, moves: &RecordedMoves) -> Vec<RecordedMoves> {
    let track = song.track(moves.track);
    let Some(track) = track.filter(|track| has_moves(track, moves.kind)) else {
        return Vec::new();
    };
    let mut clips: Vec<_> = track.clips().map(|(_, clip)| clip.times()).collect();
    clips.sort_by_key(|times| times.start);
    let mut from = moves.range.start;
    let mut parts = Vec::new();
    for times in clips {
        parts.extend(moves.part(&(from..times.start)));
        from = from.max(times.end());
    }
    parts.extend(moves.part(&(from..moves.range.end)));
    parts
}

/// Where a clip that starts at `start` and ends at `end` has to stop growing: at the next clip,
/// or at the end of the loop if it begins before that.
fn limit(song: &Song, track: TrackId, start: i64, end: i64) -> i64 {
    let clips = song
        .track(track)
        .into_iter()
        .flat_map(|track| track.clips());
    let next = clips
        .map(|(_, clip)| clip.times().start)
        .filter(|other| *other >= end && *other > start)
        .min()
        .unwrap_or(Song::LONGEST);
    let LoopRange {
        start: from,
        length,
        on,
    } = song.loop_range();
    if on && start < from + length {
        next.min(from + length)
    } else {
        next
    }
}

/// Whether a note here can make this clip longer, with no other clip or end of the loop between.
fn follows(song: &Song, track: TrackId, clip: ClipTimes, at: i64) -> bool {
    at < limit(song, track, clip.start, clip.end())
}

/// The end of the bar in which a note ends, or `limit` if that comes first.
fn bar_end(start: i64, length: i64, limit: i64) -> i64 {
    let last = start.saturating_add(length).min(limit).max(start + 1) - 1;
    bar_start(bar_at(last) + 1).min(limit)
}

/// A clip for a note that was played where there is none: from the start of its bar to the end
/// of the bar in which it ends. `None` if there is no room for one.
fn new_clip(song: &Song, track: TrackId, at: i64, length: i64) -> Option<ClipTimes> {
    let clips = song.track(track)?.clips();
    let before = clips
        .map(|(_, clip)| clip.times().end())
        .filter(|end| *end <= at)
        .max()
        .unwrap_or(0);
    let LoopRange {
        start: from,
        length: looped,
        on,
    } = song.loop_range();
    let before = if on && at >= from + looped {
        before.max(from + looped)
    } else {
        before
    };
    let end = bar_end(at, length, limit(song, track, at, at));
    let start = bar_start(bar_at(at)).max(before);
    let start = start.min(end - ClipTimes::SHORTEST);
    (start >= before && at < end).then(|| ClipTimes::new(start, end - start))
}

/// The commands that add a note to a clip with these times, without any overlap. `None` if it
/// should be left out.
fn into_clip(
    song: &Song,
    clip_id: ClipId,
    times: ClipTimes,
    clip: Option<&Clip>,
    note: &RecordedNote,
    length: i64,
) -> Option<Vec<Command>> {
    // It stays inside the repeat that it began in.
    let mut passes = times.passes().map(|pass| {
        let into_pass = note.start - pass.at;
        (pass.content.start + into_pass, pass.content.end)
    });
    let (start, pass_end) = passes.find(|(start, end)| start < end)?;
    // Swing brings notes closer together or further apart. What counts is how they were played.
    let played = |at: i64| song.swing().heard(note.start + at - start);
    let notes = || clip.into_iter().flat_map(Clip::notes);
    // A note past what the clip plays is not heard, so it is no reason to leave one out.
    let heard = times.passes().map(|pass| pass.content.end).max()?;
    let same_pitch =
        || notes().filter(|(_, other)| other.pitch == note.pitch && other.start < heard);
    if same_pitch().any(|(_, other)| (played(other.start) - played(start)).abs() < THIRTY_SECOND) {
        // It is the same note, played again.
        return None;
    }
    let next = same_pitch()
        .map(|(_, other)| other.start)
        .filter(|other| *other > start)
        .min();
    let end = next
        .unwrap_or(i64::MAX)
        .min(pass_end)
        .min(start.saturating_add(length));
    let new = Note {
        pitch: note.pitch,
        start,
        length: end - start,
        velocity: note.velocity,
    };
    let mut commands: Vec<_> = same_pitch()
        .filter(|(_, other)| other.start < new.start && other.end() > new.start)
        .map(|(id, other)| {
            let length = new.start - other.start;
            Command::ChangeNote(id, Note { length, ..other })
        })
        .collect();
    let id = song.new_note_id();
    commands.push(if note.pressure.is_empty() {
        Command::AddNote(clip_id, id, new)
    } else {
        let moves = NoteMoves::default().with(NoteMoveKind::Pressure, note.pressure.clone());
        Command::AddMovingNote(clip_id, id, new, Box::new(moves))
    });
    Some(commands)
}

#[cfg(test)]
mod tests {
    use fq_engine::player::LiveNote;
    use fq_model::{Clip, ClipTimes, History, Track};
    use fq_time::bar_start;

    use super::*;

    /// The loop's length.
    const LOOP: i64 = 1_000_000;

    /// The track that a new song has.
    fn first() -> TrackId {
        TrackId::new(0)
    }

    /// The place this many ticks after Play.
    fn place(total: i64) -> Place {
        Place {
            tick: total % LOOP,
            total,
            pass: total / LOOP,
        }
    }

    type Moved = (i64, MoveKind, Range<i64>, Vec<(i64, i16)>);

    fn next_notes(recorder: &mut Recorder) -> impl Iterator<Item = RecordedNote> + '_ {
        std::iter::from_fn(|| recorder.next_recorded()).filter_map(|recorded| match recorded {
            Recorded::Note(note) => Some(note),
            Recorded::Moves(_) => None,
        })
    }

    /// Plays on a recorder. Each note's time is its total, with this many nanoseconds to a tick.
    struct Playing(Recorder, u64);

    impl Playing {
        fn new() -> Self {
            let mut recorder = Recorder::new();
            // So a tick is a nanosecond.
            recorder.set_speed(1.0, 0);
            Self(recorder, 1)
        }

        fn recording() -> Self {
            let mut playing = Self::new();
            playing.0.start(0);
            playing
        }

        fn down(&mut self, key: u64, pitch: u8, total: i64) {
            let velocity = 100;
            self.act(key, LiveAction::Start { pitch, velocity }, total);
        }

        fn up(&mut self, key: u64, total: i64) {
            self.act(key, LiveAction::End, total);
        }

        fn act(&mut self, key: u64, action: LiveAction, total: i64) {
            let note = LiveNote {
                key: LiveKey(key),
                time_nanos: total as u64 * self.1,
                action,
            };
            let place = Some(place(total));
            self.0
                .played(first(), Played::Note { note, place }, Some(0..LOOP), 0);
        }

        fn moved(&mut self, movement: Movement, total: i64) {
            self.act(99, LiveAction::Move(movement), total);
        }

        /// Moves a control while the song is stopped.
        fn stand_still(&mut self, movement: Movement) {
            let note = LiveNote {
                key: LiveKey(99),
                time_nanos: 0,
                action: LiveAction::Move(movement),
            };
            let played = Played::Note { note, place: None };
            self.0.played(first(), played, Some(0..LOOP), 0);
        }

        fn stopped(&mut self, total: i64) {
            let place = place(total);
            self.0.played(
                first(),
                Played::Stopped { place },
                Some(0..LOOP),
                total as u64,
            );
        }

        /// The pass, pitch, start and length of each note that has finished.
        fn notes(&mut self) -> Vec<(i64, u8, i64, i64)> {
            next_notes(&mut self.0)
                .map(|note| (note.pass, note.pitch, note.start, note.length))
                .collect()
        }

        /// The pass, kind, range and points of each movement that has finished.
        fn moves(&mut self) -> Vec<Moved> {
            std::iter::from_fn(|| self.0.next_recorded())
                .filter_map(|recorded| match recorded {
                    Recorded::Note(_) => None,
                    Recorded::Moves(m) => Some((m.pass, m.kind, m.range, m.points)),
                })
                .collect()
        }
    }

    /// A keyboard that two tracks chose sends both the same key.
    #[test]
    fn two_tracks_can_hold_the_same_key() {
        let mut recorder = Recorder::new();
        recorder.set_speed(1.0, 0);
        recorder.start(0);
        let second = TrackId::new(1);
        let mut act = |track, action, total| {
            let note = LiveNote {
                key: LiveKey(5),
                time_nanos: total as u64,
                action,
            };
            let place = Some(place(total));
            recorder.played(track, Played::Note { note, place }, Some(0..LOOP), 0);
        };
        let start = LiveAction::Start {
            pitch: 60,
            velocity: 100,
        };
        act(first(), start, 10);
        act(second, start, 20);
        act(second, LiveAction::End, 50);
        act(first(), LiveAction::End, 90);
        let notes: Vec<_> = next_notes(&mut recorder)
            .map(|note| (note.track, note.start, note.length))
            .collect();
        assert_eq!(notes, [(second, 20, 30), (first(), 10, 80)]);
    }

    #[test]
    fn a_note_is_recorded_if_it_started_while_recording() {
        let mut playing = Playing::new();
        assert!(!playing.0.is_recording());
        playing.down(1, 60, 100);
        playing.0.start(200);
        assert!(playing.0.is_recording());
        // This was played before, but noticed after.
        playing.down(2, 61, 199);
        playing.down(3, 62, 200);
        playing.down(4, 63, 299);
        playing.0.stop(300);
        assert!(!playing.0.is_recording());
        // And the other way round.
        playing.down(5, 64, 299);
        playing.down(6, 65, 300);
        for key in 1..=6 {
            playing.up(key, 400);
        }
        let recorded = [(0, 62, 200, 200), (0, 63, 299, 101), (0, 64, 299, 101)];
        assert_eq!(playing.notes(), recorded);
        // Turned off and on again before the news arrived.
        playing.0.start(500);
        playing.0.stop(600);
        playing.0.start(700);
        for (key, at) in [(1, 550), (2, 650), (3, 750)] {
            playing.down(key, 60, at);
            playing.up(key, at + 1);
        }
        assert_eq!(playing.notes(), [(0, 60, 550, 1), (0, 60, 750, 1)]);
    }

    /// The place this many ticks before a song that starts at tick 5,000.
    const FROM: i64 = 5_000;

    impl Playing {
        /// Something happens at this many ticks after the song starts, or before it if that is
        /// negative. Its time is a second later.
        fn act_in_count(&mut self, key: u64, action: LiveAction, total: i64) {
            let note = LiveNote {
                key: LiveKey(key),
                time_nanos: (1_000_000_000 + total) as u64,
                action,
            };
            let place = Some(Self::counted(total));
            let played = Played::Note { note, place };
            self.0.played(first(), played, Some(0..LOOP), 0);
        }

        fn counted(total: i64) -> Place {
            Place {
                tick: FROM + total.max(0),
                total,
                pass: 0,
            }
        }

        fn count_down(&mut self, key: u64, total: i64) {
            let (pitch, velocity) = (60 + key as u8, 100);
            self.act_in_count(key, LiveAction::Start { pitch, velocity }, total);
        }

        fn count_up(&mut self, key: u64, total: i64) {
            self.act_in_count(key, LiveAction::End, total);
        }

        fn stop_in_count(&mut self, total: i64) {
            let place = Self::counted(total);
            self.0
                .played(first(), Played::Stopped { place }, Some(0..LOOP), 0);
        }
    }

    #[test]
    fn a_note_just_before_the_first_beat_is_on_it() {
        const NEAR: i64 = TICKS_PER_SIXTEENTH;
        let mut playing = Playing::recording();
        // Too early, even though one is held into the song.
        playing.count_down(1, -NEAR - 1);
        playing.count_down(2, -NEAR - 1);
        playing.count_up(2, -10);
        // Let go before the song, and after it for more or less than a sixteenth.
        playing.count_down(3, -NEAR);
        playing.count_up(3, -NEAR + 700);
        playing.count_down(4, -700);
        playing.count_down(5, -NEAR);
        playing.count_down(6, -700);
        // Hit twice.
        playing.count_down(7, -500);
        playing.count_down(7, -200);
        assert_eq!(playing.notes(), [], "it may still be stopped");
        playing.count_up(7, 0);
        playing.count_up(4, 300);
        playing.count_up(5, 300);
        playing.count_up(6, NEAR + 300);
        playing.count_up(1, NEAR + 300);
        let expected = [
            (0, 63, FROM, 700),
            (0, 67, FROM, 300),
            (0, 67, FROM, 200),
            (0, 64, FROM, 1_000),
            (0, 65, FROM, NEAR),
            (0, 66, FROM, NEAR + 300),
        ];
        assert_eq!(playing.notes(), expected);
        playing.0.stop(3_000_000_000);
        assert!(!playing.0.is_holding());
    }

    #[test]
    fn stopping_during_the_count_forgets_the_early_notes() {
        let mut playing = Playing::recording();
        playing.count_down(1, -700);
        playing.count_down(2, -600);
        playing.count_up(1, -500);
        assert!(playing.0.is_holding());
        playing.stop_in_count(-400);
        assert!(!playing.0.is_holding());
        playing.0.catch_up(u64::MAX);
        playing.0.finish_held();
        // The next one records as usual.
        playing.count_up(2, -800);
        playing.count_down(3, -700);
        playing.count_up(3, -650);
        playing.count_down(4, 10);
        playing.stop_in_count(20);
        assert_eq!(playing.notes(), [(0, 63, FROM, 50), (0, 64, FROM + 10, 10)]);
    }

    #[test]
    fn an_early_note_does_not_wait_for_another() {
        let mut playing = Playing::recording();
        playing.count_down(1, -700);
        playing.count_up(1, -500);
        let begins = 1_000_000_000;
        playing.0.catch_up(begins + NEWS_IS_IN - 1);
        assert_eq!(
            playing.notes(),
            [],
            "news that it was stopped may still come"
        );
        playing.0.catch_up(begins + NEWS_IS_IN);
        assert_eq!(playing.notes(), [(0, 61, FROM, 200)]);
    }

    #[test]
    fn what_the_pedal_does_in_the_count_is_recorded_from_the_first_beat() {
        let mut playing = Playing::recording();
        playing.act_in_count(9, LiveAction::Move(Movement::Pedal(true)), -5_000);
        playing.act_in_count(9, LiveAction::Move(Movement::Bend(300)), -4_000);
        playing.act_in_count(9, LiveAction::Move(Movement::Bend(0)), -3_000);
        playing.act_in_count(9, LiveAction::Move(Movement::Pedal(false)), 800);
        let expected = (0, MoveKind::Pedal, FROM..FROM + 800, vec![(FROM, 1)]);
        assert_eq!(playing.moves(), [expected]);
    }

    #[test]
    fn nothing_is_recorded_while_the_loop_is_stopped() {
        let mut playing = Playing::recording();
        for action in [
            LiveAction::Start {
                pitch: 60,
                velocity: 100,
            },
            LiveAction::End,
        ] {
            let note = LiveNote {
                key: LiveKey(1),
                time_nanos: 5,
                action,
            };
            let place = None;
            playing
                .0
                .played(first(), Played::Note { note, place }, Some(0..LOOP), 0);
        }
        assert_eq!(playing.notes(), []);
    }

    #[test]
    fn a_note_has_the_place_and_length_it_was_played_with() {
        let mut playing = Playing::recording();
        playing.down(1, 60, 2 * LOOP + 5_000);
        playing.up(1, 2 * LOOP + 5_777);
        playing.down(2, 61, 2 * LOOP + 6_000);
        // It lasts at least a tick.
        playing.up(2, 2 * LOOP + 6_000);
        assert_eq!(playing.notes(), [(2, 60, 5_000, 777), (2, 61, 6_000, 1)]);
    }

    #[test]
    fn a_held_note_ends_with_the_loop() {
        let mut playing = Playing::recording();
        playing.down(1, 60, 500_000);
        playing.down(2, 61, 600_000);
        playing.down(3, 62, LOOP + 100);
        // They finish before anything of the next pass does.
        let cut = [(0, 60, 500_000, 500_000), (0, 61, 600_000, 400_000)];
        assert_eq!(playing.notes(), cut);
        playing.up(3, LOOP + 200);
        playing.up(1, LOOP + 300);
        playing.up(2, 4 * LOOP);
        assert_eq!(playing.notes(), [(1, 62, 100, 100)]);
        // Its own end can be what brings the news.
        playing.down(1, 60, 5 * LOOP - 500_000);
        playing.up(1, 5 * LOOP);
        assert_eq!(playing.notes(), [(4, 60, 500_000, 500_000)]);
    }

    #[test]
    fn a_note_just_before_the_end_belongs_to_the_next_downbeat() {
        let early = LOOP - THIRTY_SECOND + 1;
        let mut playing = Playing::recording();
        playing.down(2, 61, early - 1);
        playing.down(1, 60, early);
        playing.down(3, 62, early);
        // Released in time, so it is a short note at the end.
        playing.up(3, LOOP);
        playing.up(1, LOOP + 700);
        let notes = [
            (0, 61, early - 1, THIRTY_SECOND),
            (0, 62, early, THIRTY_SECOND - 1),
            (1, 60, 0, 700),
        ];
        assert_eq!(playing.notes(), notes);
        // Held for longer than a whole loop after that.
        playing.down(1, 60, LOOP + early);
        playing.up(1, 5 * LOOP + 3);
        assert_eq!(playing.notes(), [(2, 60, 0, LOOP)]);
    }

    #[test]
    fn passes_never_mix() {
        let mut playing = Playing::recording();
        playing.down(1, 60, 100);
        playing.down(2, 61, LOOP - 10);
        playing.down(3, 62, LOOP + 50);
        playing.up(3, LOOP + 60);
        playing.up(2, LOOP + 70);
        playing.down(4, 63, 3 * LOOP + 50);
        playing.up(1, 3 * LOOP + 60);
        playing.up(4, 3 * LOOP + 70);
        let passes: Vec<_> = playing.notes().iter().map(|note| note.0).collect();
        assert_eq!(passes, [0, 1, 1, 3]);
    }

    #[test]
    fn stopping_finishes_every_held_note() {
        let mut playing = Playing::recording();
        playing.down(1, 60, 100);
        playing.down(2, 61, 200);
        playing.stopped(1_000);
        assert_eq!(playing.notes(), [(0, 60, 100, 900), (0, 61, 200, 800)]);
        // They are over, and the loop starts from the beginning.
        playing.up(1, 50);
        playing.down(3, 62, 60);
        playing.up(3, 70);
        assert_eq!(playing.notes(), [(0, 62, 60, 10)]);
        // It stopped after the loop had started again.
        playing.down(1, 60, 500);
        playing.down(2, 61, LOOP - 10);
        playing.stopped(LOOP + 10);
        assert_eq!(playing.notes(), [(0, 60, 500, LOOP - 500), (1, 61, 0, 10)]);
    }

    #[test]
    fn a_second_start_ends_the_first() {
        let mut playing = Playing::recording();
        playing.down(1, 60, 100);
        playing.down(1, 64, 300);
        playing.up(1, 350);
        assert_eq!(playing.notes(), [(0, 60, 100, 200), (0, 64, 300, 50)]);
    }

    #[test]
    fn lost_news_leaves_nothing_held() {
        // It stopped, and only a note played since then says so.
        let mut playing = Playing::recording();
        playing.down(1, 60, 100);
        playing.down(2, 61, 300);
        let note = LiveNote {
            key: LiveKey(3),
            time_nanos: 400,
            action: LiveAction::End,
        };
        playing.0.played(
            first(),
            Played::Note { note, place: None },
            Some(0..LOOP),
            0,
        );
        assert_eq!(playing.notes(), [(0, 60, 100, 200), (0, 61, 300, 1)]);
        // It started again.
        playing.down(1, 60, 500);
        playing.down(2, 61, 90);
        assert_eq!(playing.notes(), [(0, 60, 500, 1)]);
    }

    #[test]
    fn held_notes_can_be_finished_or_forgotten() {
        let mut playing = Playing::recording();
        playing.down(1, 60, 100);
        playing.down(2, 61, 300);
        playing.0.finish_held();
        playing.0.finish_held();
        assert_eq!(playing.notes(), [(0, 60, 100, 200), (0, 61, 300, 1)]);
        assert!(playing.0.is_recording());
        playing.down(1, 60, 400);
        playing.up(1, 500);
        playing.down(2, 61, 500);
        playing.0.clear();
        assert!(!playing.0.is_recording());
        playing.up(2, 600);
        playing.down(3, 62, 600);
        playing.up(3, 700);
        assert_eq!(playing.notes(), []);
    }

    /// A song with these notes of one pitch, each with its start and length.
    fn song(notes: &[(i64, i64)]) -> Song {
        let mut song = Song::default();
        for &(start, length) in notes {
            add(&mut song, start, length);
        }
        song
    }

    /// For a recording that has added no clip yet.
    fn commands(song: &Song, note: &RecordedNote) -> Vec<Command> {
        super::commands(song, note.track, note, None)
    }

    fn add(song: &mut Song, start: i64, length: i64) -> bool {
        let note = RecordedNote {
            track: first(),
            pass: 0,
            pitch: 60,
            velocity: 100,
            start,
            length,
            pressure: Vec::new(),
        };
        let commands = commands(song, &note);
        for command in &commands {
            song.apply(command.clone()).unwrap();
        }
        !commands.is_empty()
    }

    fn times(song: &Song) -> Vec<(i64, i64)> {
        song.notes().map(|(_, n)| (n.start, n.length)).collect()
    }

    #[test]
    fn notes_of_one_pitch_make_room_for_each_other() {
        const NEAR: i64 = THIRTY_SECOND - 1;
        let at = 200_000;
        // The same note, played again.
        for start in [at - NEAR, at, at + NEAR] {
            let mut song = song(&[(at, 50_000)]);
            assert!(!add(&mut song, start, 90_000));
            assert_eq!(times(&song), [(at, 50_000)]);
        }
        // Inside the other.
        let mut later = song(&[(at, 50_000)]);
        assert!(add(&mut later, at + 20_000, 5_000));
        assert_eq!(times(&later), [(at, 20_000), (at + 20_000, 5_000)]);
        // Before the others.
        let mut before = song(&[(at + 90_000, 1), (at, 50_000)]);
        assert!(add(&mut before, at - 20_000, 900_000));
        let expected = [(at + 90_000, 1), (at, 50_000), (at - 20_000, 20_000)];
        assert_eq!(times(&before), expected);
        // Apart from them, and touching.
        let mut apart = song(&[(at, 50_000)]);
        assert!(add(&mut apart, at + 50_000, 10));
        assert_eq!(times(&apart), [(at, 50_000), (at + 50_000, 10)]);
        // Never past the end of the loop.
        let mut end = song(&[]);
        let last = end.loop_length() - 10;
        assert!(add(&mut end, last, 50));
        assert_eq!(times(&end), [(last, 10)]);
        // Another pitch is not in the way.
        let mut other = song(&[(at, 50_000)]);
        let note = RecordedNote {
            track: first(),
            pass: 0,
            pitch: 61,
            velocity: 90,
            start: at,
            length: 70,
            pressure: Vec::new(),
        };
        let commands = commands(&other, &note);
        assert_eq!(commands.len(), 1);
        other.apply(commands[0].clone()).unwrap();
        let added = other.notes().last().unwrap().1;
        assert_eq!((added.pitch, added.velocity), (61, 90));
    }

    fn two_bars() -> Clip {
        Clip::new(ClipTimes::new(0, bar_start(2)))
    }

    #[test]
    fn notes_go_in_the_track_where_they_were_played() {
        let mut song = song(&[(0, 90_000)]);
        let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
        let (track, other) = (song.new_track_id(), song.new_clip_id());
        let new = Track::new(song.new_track_info(), song.new_device_id());
        let new = Box::new(new.with_clip(other, two_bars()));
        song.apply(Command::AddTrack(track, 0, new)).unwrap();
        let note = RecordedNote {
            track,
            pass: 0,
            pitch: 60,
            velocity: 90,
            start: 0,
            length: 300_000,
            pressure: Vec::new(),
        };
        let [add_first] = &commands(&song, &note)[..] else {
            panic!("nothing is in its way there")
        };
        song.apply(add_first.clone()).unwrap();
        // At the same time as the other track's note, and inside it.
        assert!(add(&mut song, 50_000, 10));
        let times = |id| -> Vec<_> {
            let notes = song.clip(id).unwrap().notes();
            notes.map(|(_, n)| (n.start, n.length)).collect()
        };
        assert_eq!(times(clip), [(0, 50_000), (50_000, 10)]);
        assert_eq!(times(other), [(0, 300_000)]);
        song.apply(Command::RemoveTrack(track)).unwrap();
        assert_eq!(commands(&song, &note), [], "its track is gone");
    }

    #[test]
    fn each_pass_of_random_playing_can_be_undone() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        for _ in 0..30 {
            let mut history = History::default();
            let length = history.song().loop_length();
            let mut recorder = Recorder::new();
            recorder.start(0);
            let mut total = 0;
            // The pass and its step, and the song before each pass.
            let mut step = None;
            let mut before = Vec::new();
            for i in 0..600 {
                total += below(length as u64 / 12) as i64;
                let (tick, pass) = (total % length, total / length);
                // This is rounded separately.
                let total = (total + below(3) as i64 - 1).max(0);
                let place = Place { tick, total, pass };
                let action = match below(2) {
                    0 => LiveAction::Start {
                        pitch: 60 + below(3) as u8,
                        velocity: 1 + below(127) as u8,
                    },
                    _ => LiveAction::End,
                };
                let note = LiveNote {
                    key: LiveKey(below(5)),
                    time_nanos: i,
                    action,
                };
                let place = Some(place);
                recorder.played(first(), Played::Note { note, place }, Some(0..length), 0);
                if i == 599 {
                    recorder.finish_held();
                }
                while let Some(Recorded::Note(note)) = recorder.next_recorded() {
                    let commands = commands(history.song(), &note);
                    if commands.is_empty() {
                        continue;
                    }
                    let known = step.filter(|(pass, _)| *pass == note.pass);
                    if let Some((pass, _)) = step {
                        assert!(note.pass >= pass, "{} after {pass}", note.pass);
                    }
                    if known.is_none() {
                        before.push(history.song().clone());
                    }
                    let known = known.map(|(_, id)| id);
                    let id = history.apply_to(known, &commands).unwrap();
                    assert!(known.is_none_or(|known| known == id));
                    step = Some((note.pass, id));
                }
            }
            assert!(recorder.held.is_empty());
            assert!(before.len() > 10, "{}", before.len());
            for song in before.into_iter().rev() {
                assert!(history.undo());
                assert_eq!(history.song(), &song);
            }
            assert!(!history.undo());
        }
    }

    #[test]
    fn a_loop_in_the_middle_of_the_song_cuts_notes_at_its_end() {
        const REPEAT: Range<i64> = 3 * LOOP..5 * LOOP;
        // Play began one loop before it.
        let place = |total: i64| {
            let into = total - LOOP;
            let pass = into.div_euclid(2 * LOOP).max(0);
            let tick = 3 * LOOP + into - pass * 2 * LOOP;
            Place { tick, total, pass }
        };
        let mut recorder = Recorder::new();
        recorder.start(0);
        let mut act = |key, action, total, repeat: Range<i64>| {
            let note = LiveNote {
                key: LiveKey(key),
                time_nanos: total as u64,
                action,
            };
            let place = Some(place(total));
            recorder.played(first(), Played::Note { note, place }, Some(repeat), 0);
            next_notes(&mut recorder)
                .map(|note| (note.pass, note.start, note.length))
                .collect::<Vec<_>>()
        };
        let start = LiveAction::Start {
            pitch: 60,
            velocity: 100,
        };
        let end = 3 * LOOP;
        // Before the loop, and into it.
        assert_eq!(act(1, start, LOOP - 10, REPEAT), []);
        let whole = [(0, 3 * LOOP - 10, 20)];
        assert_eq!(act(1, LiveAction::End, LOOP + 10, REPEAT), whole);
        // Held over its end, and played just before it.
        assert_eq!(act(1, start, end - 400_000, REPEAT), []);
        assert_eq!(act(2, start, end - 10, REPEAT), []);
        let cut = [(0, 5 * LOOP - 400_000, 400_000)];
        assert_eq!(act(1, LiveAction::End, end + 50, REPEAT), cut);
        let next = [(1, 3 * LOOP, 90)];
        assert_eq!(act(2, LiveAction::End, end + 90, REPEAT), next);
        // The loop moved away while a key was down. The note is no longer than that.
        assert_eq!(act(1, start, 2 * end - 2 * LOOP + 600_000, REPEAT), []);
        let last = act(1, LiveAction::End, 2 * end, 0..LOOP);
        assert_eq!(last, [(1, 4 * LOOP + 600_000, 1_400_000)]);
    }

    #[test]
    fn a_note_from_before_the_loop_ends_where_the_loop_does() {
        const REPEAT: Range<i64> = 3 * LOOP..5 * LOOP;
        // Play began one loop before it, and the key comes up in each of these passes.
        for pass in 1..4 {
            let mut recorder = Recorder::new();
            recorder.start(0);
            let mut act = |action, tick, total, pass| {
                let note = LiveNote {
                    key: LiveKey(1),
                    time_nanos: 0,
                    action,
                };
                let place = Some(Place { tick, total, pass });
                recorder.played(first(), Played::Note { note, place }, Some(REPEAT), 0);
            };
            let start = LiveAction::Start {
                pitch: 60,
                velocity: 100,
            };
            act(start, 3 * LOOP - 10, LOOP - 10, 0);
            let total = LOOP + pass * 2 * LOOP + 500;
            act(LiveAction::End, 3 * LOOP + 500, total, pass);
            let notes = next_notes(&mut recorder);
            let notes: Vec<_> = notes.map(|n| (n.pass, n.start, n.length)).collect();
            assert_eq!(notes, [(0, 3 * LOOP - 10, 2 * LOOP + 10)], "pass {pass}");
        }
    }

    #[test]
    fn a_loop_that_moved_never_makes_a_note_too_long() {
        let mut recorder = Recorder::new();
        recorder.start(0);
        let mut act = |action, tick, total, pass, repeat| {
            let note = LiveNote {
                key: LiveKey(1),
                time_nanos: 0,
                action,
            };
            let place = Some(Place { tick, total, pass });
            recorder.played(first(), Played::Note { note, place }, repeat, 0);
        };
        let start = LiveAction::Start {
            pitch: 60,
            velocity: 100,
        };
        act(start, 900, 900, 0, Some(0..LOOP));
        act(LiveAction::End, 20, 1_020, 1, Some(0..500));
        // Without a loop, the last one still counts.
        act(start, 100_000, 101_000, 1, Some(0..500_000));
        act(LiveAction::End, 700, 501_700, 2, None);
        // The loop ended at 500,000 while the key was down, and ends later now.
        act(start, 400_000, 901_000, 2, Some(0..500_000));
        act(LiveAction::End, 700, 1_001_700, 3, Some(0..LOOP));
        // The same, and the note now lies before the loop.
        act(start, 400_000, 1_401_000, 3, Some(0..500_000));
        act(LiveAction::End, 700, 1_501_700, 4, Some(2 * LOOP..3 * LOOP));
        let lengths = next_notes(&mut recorder).map(|note| note.length);
        let lengths: Vec<_> = lengths.collect();
        assert_eq!(lengths, [120, 400_000, 100_700, 100_700]);
    }

    #[test]
    fn notes_go_where_the_clip_plays_them() {
        // Bar 5 to 9 of the song. It starts in the middle of its content, and repeats two bars.
        let times = ClipTimes {
            start: bar_start(4),
            length: bar_start(4),
            offset: bar_start(1),
            loop_start: bar_start(1) / 2,
            loop_length: bar_start(2),
        };
        let mut song = Song::default();
        let old = song.first_clip(first()).unwrap().0;
        let add = Command::AddClip(first(), song.new_clip_id(), Box::new(Clip::new(times)));
        song.apply(Command::ChangeClip(
            old,
            first(),
            ClipTimes::new(0, bar_start(2)),
        ))
        .unwrap();
        song.apply(add).unwrap();
        let new = song.track(first()).unwrap().clips().last().unwrap().0;
        let half = bar_start(1) / 2;
        let note = |start| RecordedNote {
            track: first(),
            pass: 0,
            pitch: 60,
            velocity: 100,
            start,
            length: 10 * half,
            pressure: Vec::new(),
        };
        for (at, expected) in [
            (0, Some((old, 0, 4 * half))),
            (4 * half, None),
            (8 * half - 1, None),
            (8 * half, Some((new, 2 * half, 3 * half))),
            // The second time round.
            (11 * half, Some((new, half, 4 * half))),
            (15 * half - 7, Some((new, 5 * half - 7, 7))),
            // The clip ends in the middle of its content.
            (15 * half, Some((new, half, half))),
            (16 * half, None),
        ] {
            let note = note(at);
            assert_eq!(
                clip_at(&song, &note).map(|(id, _)| id),
                expected.map(|expected| expected.0)
            );
            let commands = commands(&song, &note);
            // Where there is no clip, one comes first.
            let adds_clip = matches!(commands.first(), Some(Command::AddClip(..)));
            assert_eq!(adds_clip, expected.is_none(), "at {at}");
            let added: Vec<_> = commands
                .into_iter()
                .filter(|_| !adds_clip)
                .map(|command| match command {
                    Command::AddNote(clip, _, note) => (clip, note.start, note.length),
                    other => panic!("{other:?}"),
                })
                .collect();
            assert_eq!(added, Vec::from_iter(expected), "at {at}");
        }
    }

    const STEP: i64 = TICKS_PER_SIXTEENTH;

    /// A song with these clips on its only track, in bars, and the loop off.
    fn clips(places: &[(i64, i64)]) -> Song {
        let mut song = Song::default();
        let old = song.tracks().next().unwrap().1.clips().next().unwrap().0;
        song.apply(Command::RemoveClip(old)).unwrap();
        let range = song.loop_range();
        let off = LoopRange { on: false, ..range };
        song.apply(Command::SetLoop(off)).unwrap();
        for (start, end) in places {
            let times = ClipTimes::new(bar_start(*start), bar_start(end - start));
            let add = Command::AddClip(first(), song.new_clip_id(), Box::new(Clip::new(times)));
            song.apply(add).unwrap();
        }
        song
    }

    /// Records notes one after another, as one recording does, and returns the clips in ticks.
    fn record(song: &mut Song, notes: &[(u8, i64, i64)]) -> Vec<(i64, i64)> {
        let mut own = None;
        for (pitch, start, length) in notes {
            let note = RecordedNote {
                track: first(),
                pass: 0,
                pitch: *pitch,
                velocity: 90,
                start: *start,
                length: *length,
                pressure: Vec::new(),
            };
            for command in super::commands(song, first(), &note, own) {
                if let Command::AddClip(_, id, _) = &command {
                    own = Some(*id);
                }
                song.apply(command).unwrap();
            }
        }
        let clips = song.track(first()).unwrap().clips();
        clips
            .map(|(_, clip)| (clip.times().start, clip.times().end()))
            .collect()
    }

    fn bars(start: i64, end: i64) -> (i64, i64) {
        (bar_start(start), bar_start(end))
    }

    #[test]
    fn a_note_in_an_empty_song_gets_a_clip_for_its_bar() {
        let mut song = clips(&[]);
        let at = bar_start(2) + STEP;
        assert_eq!(record(&mut song, &[(60, at, STEP)]), [bars(2, 3)]);
        assert_eq!(times(&song), [(STEP, STEP)]);
    }

    #[test]
    fn a_note_across_a_bar_line_gets_both_bars_and_later_notes_make_the_clip_longer() {
        let mut song = clips(&[]);
        let across = (60, bar_start(1) - STEP, 2 * STEP);
        assert_eq!(record(&mut song, &[across]), [bars(0, 2)]);
        let mut song = clips(&[]);
        let notes = [(60, STEP, STEP), (62, bar_start(5), STEP)];
        assert_eq!(record(&mut song, &notes), [bars(0, 6)]);
        let clip = song.track(first()).unwrap().clips().next().unwrap().1;
        assert_eq!(clip.times().loop_length, bar_start(6), "it does not repeat");
        // A note held past the end of the clip that was just added makes it longer too.
        let mut song = clips(&[]);
        let held = [(60, 0, STEP), (62, STEP, bar_start(2))];
        assert_eq!(record(&mut song, &held), [bars(0, 3)]);
    }

    #[test]
    fn a_new_clip_stops_at_the_next_one() {
        let mut song = clips(&[(2, 4)]);
        let notes = [(60, bar_start(1), bar_start(3))];
        assert_eq!(record(&mut song, &notes), [bars(1, 2), bars(2, 4)]);
        assert_eq!(times(&song), [(0, bar_start(1))], "the note is cut there");
        // Nor does one that grows.
        let mut song = clips(&[(2, 4)]);
        let notes = [(60, 0, STEP), (62, bar_start(1), bar_start(3))];
        assert_eq!(record(&mut song, &notes), [bars(0, 2), bars(2, 4)]);
        // Beyond it there is another clip.
        let mut song = clips(&[(2, 4)]);
        let notes = [(60, 0, STEP), (62, bar_start(6), STEP)];
        assert_eq!(
            record(&mut song, &notes),
            [bars(0, 1), bars(2, 4), bars(6, 7)]
        );
    }

    #[test]
    fn a_new_clip_stops_at_the_end_of_the_loop() {
        let mut song = clips(&[]);
        let range = LoopRange {
            start: bar_start(1),
            length: bar_start(1) + STEP,
            on: true,
        };
        song.apply(Command::SetLoop(range)).unwrap();
        let end = bar_start(2) + STEP;
        // Over the start of the loop, and then held past its end.
        let notes = [
            (60, bar_start(1) - STEP, 2 * STEP),
            (62, bar_start(2), bar_start(1)),
        ];
        assert_eq!(record(&mut song, &notes), [(0, end)]);
        assert_eq!(times(&song)[1], (bar_start(2), STEP));
    }

    #[test]
    fn a_repeating_clip_takes_the_note_into_its_content() {
        let mut song = clips(&[(0, 1)]);
        let id = song.tracks().next().unwrap().1.clips().next().unwrap().0;
        let times_of = ClipTimes::new(0, bar_start(1));
        let longer = times_of.with_edges(0, bar_start(3)).unwrap();
        song.apply(Command::ChangeClip(id, first(), longer))
            .unwrap();
        let notes = [(60, bar_start(2) + STEP, STEP)];
        assert_eq!(record(&mut song, &notes), [bars(0, 3)]);
        assert_eq!(times(&song), [(STEP, STEP)]);
    }

    #[test]
    fn a_thousand_random_performances_lose_nothing_and_undo() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = move |limit: i64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as i64
        };
        for round in 0..1_000 {
            let mut song = clips(&[(2, 3), (6, 8)]);
            if round % 2 == 0 {
                let range = LoopRange {
                    start: 0,
                    length: bar_start(1 + below(10)),
                    on: true,
                };
                song.apply(Command::SetLoop(range)).unwrap();
            }
            let looped = song.loop_range();
            let mut history = History::new(song);
            let mut before = Vec::new();
            let mut own = None;
            let mut played = Vec::new();
            // Three passes of a loop, or one pass along the song.
            let passes = if looped.on { 3 } else { 1 };
            let most = if looped.on {
                looped.length
            } else {
                bar_start(12)
            };
            for _ in 0..passes {
                let mut step = None;
                let mut at = below(bar_start(1));
                while at < most {
                    let note = RecordedNote {
                        track: first(),
                        pass: 0,
                        pitch: 40 + below(30) as u8,
                        velocity: 90,
                        start: at,
                        length: 1 + below(bar_start(2)),
                        pressure: Vec::new(),
                    };
                    let commands = super::commands(history.song(), first(), &note, own);
                    if !commands.is_empty() {
                        if step.is_none() {
                            before.push(history.song().clone());
                        }
                        for command in &commands {
                            if let Command::AddClip(_, id, _) = command {
                                own = Some(*id);
                            }
                        }
                        step = Some(history.apply_to(step, &commands).unwrap());
                        played.push((note.pitch, note.start));
                    }
                    at += 1 + below(bar_start(1));
                }
                history.end_step();
            }
            let song = history.song();
            // Every note is where it was played.
            for (pitch, start) in played {
                let note = RecordedNote {
                    track: first(),
                    pass: 0,
                    pitch,
                    velocity: 90,
                    start,
                    length: 1,
                    pressure: Vec::new(),
                };
                let (_, clip) = clip_at(song, &note).expect("it has a clip");
                let inside = clip.times().content_at(start).unwrap();
                assert!(
                    clip.notes()
                        .any(|(_, n)| n.pitch == pitch && (n.start - inside).abs() < THIRTY_SECOND),
                    "round {round}: {pitch} at {start}"
                );
            }
            for song in before.into_iter().rev() {
                assert!(history.undo(), "round {round}");
                assert_eq!(history.song(), &song, "round {round}");
            }
            assert!(!history.undo());
        }
    }

    #[test]
    fn a_note_past_the_end_of_a_clip_does_not_hide_one_that_is_played() {
        let mut song = Song::default();
        let (track, _) = song.tracks().next().unwrap();
        let (clip, _) = song.first_clip(track).unwrap();
        let end = bar_start(1);
        let hidden = Note {
            pitch: 60,
            velocity: 90,
            start: end + 10,
            length: 100,
        };
        song.apply(Command::AddNote(clip, song.new_note_id(), hidden))
            .unwrap();
        song.apply(Command::ChangeClip(clip, track, ClipTimes::new(0, end)))
            .unwrap();
        let played = RecordedNote {
            track,
            pass: 0,
            pitch: 60,
            velocity: 100,
            start: end - 10,
            length: 100,
            pressure: Vec::new(),
        };
        let added = commands(&song, &played);
        assert!(!added.is_empty());
        for command in added {
            song.apply(command).unwrap();
        }
    }

    const PEDAL: MoveKind = MoveKind::Pedal;
    const BEND: MoveKind = MoveKind::Bend;
    const WHEEL: MoveKind = MoveKind::Wheel;

    #[test]
    fn a_pedal_held_past_the_loop_is_two_movements() {
        let mut playing = Playing::recording();
        playing.moved(Movement::Pedal(true), LOOP - 100);
        playing.moved(Movement::Pedal(false), LOOP + 50);
        assert_eq!(
            playing.moves(),
            [
                (0, PEDAL, LOOP - 100..LOOP, vec![(LOOP - 100, 1)]),
                (1, PEDAL, 0..50, vec![(0, 1)]),
            ]
        );
        // For whole passes, and up just as one ends.
        playing.moved(Movement::Pedal(true), 3 * LOOP + 5);
        playing.moved(Movement::Pedal(false), 6 * LOOP);
        assert_eq!(
            playing.moves(),
            [
                (3, PEDAL, 5..LOOP, vec![(5, 1)]),
                (4, PEDAL, 0..LOOP, vec![(0, 1)]),
                (5, PEDAL, 0..LOOP, vec![(0, 1)]),
                (6, PEDAL, 0..1, vec![(0, 1)]),
            ]
        );
    }

    #[test]
    fn the_pedal_keeps_every_press() {
        let mut playing = Playing::recording();
        for at in [10, 20, 30] {
            playing.moved(Movement::Pedal(true), at);
            playing.moved(Movement::Pedal(true), at + 2);
            playing.moved(Movement::Pedal(false), at + 5);
            playing.moved(Movement::Pedal(false), at + 6);
        }
        let press = |at| (0, PEDAL, at..at + 5, vec![(at, 1)]);
        assert_eq!(playing.moves(), [press(10), press(20), press(30)]);
    }

    #[test]
    fn controls_that_are_away_when_recording_starts_are_recorded_from_there() {
        let mut playing = Playing::new();
        // Before Play, and between two recordings.
        playing.stand_still(Movement::Pedal(true));
        playing.0.start(200);
        playing.down(1, 60, 500);
        playing.up(1, 600);
        playing.moved(Movement::Pedal(false), 700);
        assert_eq!(playing.moves(), [(0, PEDAL, 200..700, vec![(200, 1)])]);
        playing.0.stop(800);
        playing.moved(Movement::Bend(-5), 900);
        // It goes on in the next pass, before there is any news.
        playing.0.start(LOOP as u64 - 100);
        playing.moved(Movement::Bend(0), LOOP + 60);
        assert_eq!(
            playing.moves(),
            [
                (0, BEND, LOOP - 100..LOOP, vec![(LOOP - 100, -5)]),
                (1, BEND, 0..60, vec![(0, -5)]),
            ]
        );
    }

    #[test]
    fn play_while_recording_begins_with_what_is_down() {
        let mut playing = Playing::recording();
        playing.stand_still(Movement::Pedal(true));
        playing.stand_still(Movement::Wheel(9));
        playing.stopped(400);
        assert_eq!(
            playing.moves(),
            [
                (0, PEDAL, 0..400, vec![(0, 1)]),
                (0, WHEEL, 0..400, vec![(0, 9)])
            ]
        );
        // They still are after Stop.
        playing.stopped(300);
        assert_eq!(playing.moves().len(), 2);
    }

    /// Reads the news of a stop at `total` this much later.
    fn stopped_late(playing: &mut Playing, total: i64, late: i64) {
        let played = Played::Stopped {
            place: place(total),
        };
        let now = (total + late) as u64;
        playing.0.played(first(), played, Some(0..LOOP), now);
    }

    #[test]
    fn a_wheel_held_until_stop_ends_there_however_late_the_news_is() {
        // With and without other news before, and just after the loop has started again.
        for (note, began, stop) in [(true, 100, 400), (false, 0, 400), (true, 100, LOOP + 5)] {
            let mut playing = Playing::recording();
            playing.stand_still(Movement::Bend(7));
            if note {
                playing.0.controls.clear();
                playing.moved(Movement::Bend(7), began);
            }
            playing.0.stop(stop as u64);
            playing.0.song_stops(stop as u64);
            stopped_late(&mut playing, stop, 90);
            let expected = if stop < LOOP {
                vec![(0, BEND, began..stop, vec![(began, 7)])]
            } else {
                vec![
                    (0, BEND, began..LOOP, vec![(began, 7)]),
                    (1, BEND, 0..stop - LOOP, vec![(0, 7)]),
                ]
            };
            assert_eq!(playing.moves(), expected);
        }
    }

    #[test]
    fn a_change_of_tempo_does_not_move_where_a_wheel_was() {
        // Held from the start of recording, at 100. The song goes at half the speed from 300,
        // so at time 500 it has reached 400.
        let mut playing = Playing::new();
        playing.stand_still(Movement::Bend(7));
        playing.0.start(100);
        playing.0.set_speed(2.0, 300);
        let act = |playing: &mut Playing, action, time_nanos, total| {
            let key = LiveKey(99);
            let note = LiveNote {
                key,
                time_nanos,
                action,
            };
            let place = Some(place(total));
            let played = Played::Note { note, place };
            playing.0.played(first(), played, Some(0..LOOP), time_nanos);
        };
        act(&mut playing, LiveAction::End, 500, 400);
        // Back to the first speed at 600, where the song has reached 450. It ends at 650.
        playing.0.set_speed(1.0, 600);
        playing.0.stop(650);
        playing.0.catch_up(650 + NEWS_IS_IN);
        assert_eq!(playing.moves(), [(0, BEND, 100..500, vec![(100, 7)])]);
    }

    #[test]
    fn turning_recording_off_ends_a_wheel_but_not_the_pedal() {
        let mut playing = Playing::recording();
        playing.moved(Movement::Pedal(true), 100);
        playing.moved(Movement::Bend(7), 200);
        playing.0.stop(300);
        // Noticed after, but played before.
        playing.moved(Movement::Wheel(3), 299);
        playing.moved(Movement::Bend(8), 400);
        playing.moved(Movement::Pedal(false), 500);
        assert_eq!(
            playing.moves(),
            [
                (0, BEND, 200..300, vec![(200, 7)]),
                (0, WHEEL, 299..300, vec![(299, 3)]),
                (0, PEDAL, 100..500, vec![(100, 1)]),
            ]
        );
        // Nothing starts now, and the pedal ends with its pass.
        playing.moved(Movement::Pedal(true), 600);
        assert!(!playing.0.is_holding());
        playing.0.start(700);
        playing.down(1, 60, 750);
        playing.0.stop(800);
        playing.moved(Movement::Pedal(false), LOOP + 10);
        assert_eq!(
            playing.moves(),
            [
                (0, BEND, 700..800, vec![(700, 8)]),
                (0, WHEEL, 700..800, vec![(700, 3)]),
                (0, PEDAL, 700..LOOP, vec![(700, 1)]),
            ]
        );
    }

    #[test]
    fn a_wheel_that_nobody_moves_again_ends_soon_after_recording() {
        let mut playing = Playing::recording();
        playing.moved(Movement::Bend(7), 200);
        playing.moved(Movement::Pedal(true), 250);
        playing.0.stop(LOOP as u64 + 300);
        playing.0.catch_up(LOOP as u64 + 300);
        assert_eq!(playing.moves(), [], "news may still come");
        playing.0.catch_up(LOOP as u64 + 300 + NEWS_IS_IN);
        assert_eq!(
            playing.moves(),
            [
                (0, PEDAL, 250..LOOP, vec![(250, 1)]),
                (0, BEND, 200..LOOP, vec![(200, 7)]),
                (1, BEND, 0..300, vec![(0, 7)]),
            ]
        );
        assert!(playing.0.is_holding(), "the pedal is still down");
        playing.0.catch_up(LOOP as u64 + 400 + NEWS_IS_IN);
        playing.moved(Movement::Pedal(false), LOOP + 900);
        assert_eq!(playing.moves(), [(1, PEDAL, 0..900, vec![(0, 1)])]);
    }

    #[test]
    fn notes_and_movements_of_one_pass_come_before_the_next() {
        let passes = |recorder: &mut Recorder| {
            let all = std::iter::from_fn(|| recorder.next_recorded());
            all.map(|recorded| (recorded.pass(), matches!(recorded, Recorded::Note(_))))
                .collect::<Vec<_>>()
        };
        let mut playing = Playing::recording();
        playing.down(1, 60, 100);
        playing.moved(Movement::Bend(5), 200);
        // Nothing is said for two passes.
        playing.moved(Movement::Bend(0), 2 * LOOP + 10);
        let expected = [(0, false), (0, true), (1, false), (2, false)];
        assert_eq!(passes(&mut playing.0), expected);
        playing.down(1, 60, 2 * LOOP + 100);
        playing.moved(Movement::Bend(5), 2 * LOOP + 200);
        let stop = 3 * LOOP as u64 + 50;
        playing.0.stop(stop);
        playing.0.catch_up(stop + NEWS_IS_IN);
        let expected = [(2, false), (2, true), (3, false)];
        assert_eq!(passes(&mut playing.0), expected);
    }

    /// Moves a wheel at every millisecond of a minute without a loop, and compares it with what
    /// was played.
    #[test]
    fn a_wheel_is_thinned_but_never_far_from_what_was_played() {
        const MILLI: i64 = 1_000;
        for kind in [WHEEL, BEND] {
            let mut recorder = Recorder::new();
            recorder.set_speed(1_000.0, 0);
            recorder.start(0);
            let value = |i: i64| 1 + (i * 7 % 100) as i16;
            for i in 0..=60_000 {
                let place = 10 * MILLI + i * MILLI;
                let value = if i < 60_000 { value(i) } else { 0 };
                let movement = match kind {
                    BEND => Movement::Bend(value),
                    _ => Movement::Wheel(value as u8),
                };
                let note = LiveNote {
                    key: LiveKey(0),
                    time_nanos: place as u64 * 1_000,
                    action: LiveAction::Move(movement),
                };
                let place = Some(Place {
                    tick: place,
                    total: place,
                    pass: 0,
                });
                recorder.played(first(), Played::Note { note, place }, None, 0);
            }
            let Some(Recorded::Moves(moves)) = recorder.next_recorded() else {
                panic!("it is back at rest");
            };
            assert_eq!(moves.range, 10 * MILLI..60_010 * MILLI);
            assert_eq!(moves.points[0], (10 * MILLI, value(0)));
            assert!(moves.points.len() <= 12_000, "{}", moves.points.len());
            assert!(moves.points.len() > 11_000, "{}", moves.points.len());
            // At every moment it has a value that was played at most 5 ms before.
            for i in 0..60_000 {
                let at = 10 * MILLI + i * MILLI;
                let last = moves.points.partition_point(|(tick, _)| *tick <= at) - 1;
                let (tick, recorded) = moves.points[last];
                assert_eq!(recorded, value(tick / MILLI - 10));
                assert!(at - tick <= 5 * MILLI, "{kind:?} at {i} ms");
            }
        }
    }

    #[test]
    fn a_wheel_keeps_the_last_place_where_it_stood() {
        let mut playing = Playing::recording();
        playing.1 = 1_000;
        playing.0.speeds.clear();
        playing.0.set_speed(1_000.0, 0);
        // All of it within a few milliseconds, and then it stands.
        for (at, value) in [(1_000, 5), (2_000, 6), (3_000, 7), (4_500, 8)] {
            playing.moved(Movement::Bend(value), at);
        }
        playing.moved(Movement::Bend(0), 500_000);
        let points = vec![(1_000, 5), (4_500, 8)];
        assert_eq!(playing.moves(), [(0, BEND, 1_000..500_000, points)]);
    }

    #[test]
    fn each_track_has_its_own_controls() {
        let mut playing = Playing::recording();
        let second = TrackId::new(1);
        let mut act = |track, movement, total: i64| {
            let note = LiveNote {
                key: LiveKey(0),
                time_nanos: total as u64,
                action: LiveAction::Move(movement),
            };
            let place = Some(place(total));
            let played = Played::Note { note, place };
            playing.0.played(track, played, Some(0..LOOP), 0);
        };
        act(first(), Movement::Pedal(true), 100);
        act(second, Movement::Pedal(true), 210);
        // The first track is told a little late.
        act(first(), Movement::Pedal(false), 200);
        act(second, Movement::Pedal(false), 300);
        let moves = std::iter::from_fn(|| playing.0.next_recorded());
        let moves: Vec<_> = moves
            .map(|recorded| match recorded {
                Recorded::Moves(moves) => (moves.track, moves.range),
                Recorded::Note(note) => panic!("{note:?}"),
            })
            .collect();
        assert_eq!(moves, [(first(), 100..200), (second, 210..300)]);
    }

    #[test]
    fn lost_news_leaves_no_movement_going() {
        // The way back was lost, and it stopped.
        let mut playing = Playing::recording();
        playing.moved(Movement::Pedal(true), 100);
        playing.stopped(LOOP + 40);
        let held = [
            (0, PEDAL, 100..LOOP, vec![(100, 1)]),
            (1, PEDAL, 0..40, vec![(0, 1)]),
        ];
        assert_eq!(playing.moves(), held);
        assert!(!playing.0.is_holding());
        // It started again, and that news was lost.
        playing.moved(Movement::Pedal(false), 50);
        playing.moves();
        playing.moved(Movement::Pedal(true), 500);
        playing.down(1, 60, 700);
        playing.down(2, 61, 90);
        assert_eq!(
            playing.moves(),
            [(0, PEDAL, 500..700, vec![(500, 1)])],
            "it goes on from the start"
        );
        playing.moved(Movement::Pedal(false), 100);
        assert_eq!(playing.moves(), [(0, PEDAL, 0..100, vec![(0, 1)])]);
        // The engine was made again, and knows nothing of the pedal.
        playing.moved(Movement::Pedal(true), 200);
        playing.0.finish_held();
        playing.0.release_controls();
        playing.moves();
        playing.stopped(300);
        assert_eq!(playing.moves(), []);
    }

    fn pressed(range: Range<i64>) -> RecordedMoves {
        RecordedMoves {
            track: first(),
            pass: 0,
            kind: PEDAL,
            points: vec![(range.start, 1)],
            range,
            stayed: false,
        }
    }

    #[test]
    fn movements_go_into_the_clips_under_them_and_never_add_one() {
        let bar = bar_start(1);
        let mut song = clips(&[(1, 2), (2, 4)]);
        let ids: Vec<_> = song.track(first()).unwrap().clips().map(|c| c.0).collect();
        let moves = RecordedMoves {
            kind: BEND,
            points: vec![(bar - 10, 5), (bar + 3, 6), (2 * bar + 1, 7)],
            ..pressed(bar - 10..9 * bar)
        };
        assert_eq!(
            move_commands(&song, &moves, None),
            [
                Command::SetMoves(ids[0], BEND, 0..bar, vec![(0, 5), (3, 6)]),
                Command::SetMoves(ids[1], BEND, 0..2 * bar, vec![(0, 6), (1, 7)]),
            ]
        );
        let outside: Vec<_> = without_clip(&song, &moves)
            .into_iter()
            .map(|part| (part.range, part.points))
            .collect();
        assert_eq!(
            outside,
            [
                (bar - 10..bar, vec![(bar - 10, 5)]),
                (4 * bar..9 * bar, vec![(4 * bar, 7)]),
            ]
        );
        for command in move_commands(&song, &moves, None) {
            song.apply(command).unwrap();
        }
        assert_eq!(move_commands(&song, &pressed(0..bar), None), []);
        assert_eq!(without_clip(&song, &pressed(bar..4 * bar)), []);
    }

    #[test]
    fn a_movement_in_a_repeating_clip_ends_with_its_repeat() {
        let mut song = clips(&[(0, 1)]);
        let bar = bar_start(1);
        let id = song.track(first()).unwrap().clips().next().unwrap().0;
        let longer = ClipTimes::new(0, bar).with_edges(0, 3 * bar).unwrap();
        song.apply(Command::ChangeClip(id, first(), longer))
            .unwrap();
        for (range, content) in [
            (bar + 5..bar + 9, 5..9),
            (bar + 5..3 * bar, 5..bar),
            (2 * bar..3 * bar + 7, 0..bar),
        ] {
            assert_eq!(
                move_commands(&song, &pressed(range), None),
                [Command::SetMoves(
                    id,
                    PEDAL,
                    content.clone(),
                    vec![(content.start, 1)]
                )]
            );
        }
    }

    #[test]
    fn drums_record_no_movements_but_swells() {
        for kind in [drum_kit::ID, Track::RACK] {
            let mut song = Song::default();
            let new = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
            let track = song.new_track_id();
            let new = new.with_clip(song.new_clip_id(), two_bars());
            song.apply(Command::AddTrack(track, 1, Box::new(new)))
                .unwrap();
            let moves = RecordedMoves {
                track,
                ..pressed(0..100)
            };
            assert_eq!(move_commands(&song, &moves, None), []);
            assert_eq!(without_clip(&song, &moves), []);
            let pressure = RecordedMoves {
                kind: MoveKind::Pressure,
                ..moves.clone()
            };
            assert_eq!(move_commands(&song, &pressure, None), []);
            // They do swell.
            let swell = RecordedMoves {
                kind: MoveKind::Swell,
                ..moves
            };
            assert_eq!(move_commands(&song, &swell, None).len(), 1);
        }
    }

    #[test]
    fn a_thousand_random_performances_with_the_pedal_and_the_wheels_undo() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = move |limit: i64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as i64
        };
        let (mut passes_with_moves, mut points) = (0, 0);
        for round in 0..1_000 {
            let mut history = History::default();
            let length = history.song().loop_length();
            let mut recorder = Recorder::new();
            recorder.set_speed(1_000.0, 0);
            recorder.start(0);
            let (mut step, mut before) = (None, Vec::new());
            let mut total = 0;
            let mut now = [0_i16; 5];
            for i in 0..60 {
                total += below(length / 12);
                let place = Place {
                    tick: total % length,
                    total,
                    pass: total / length,
                };
                let action = match below(8) {
                    0 => LiveAction::Start {
                        pitch: 60 + below(3) as u8,
                        velocity: 100,
                    },
                    1 => LiveAction::End,
                    7 => LiveAction::Press(below(128) as u8),
                    which => {
                        let value = (below(4) * 30) as i16;
                        let value = if which == 2 { value.min(1) } else { value };
                        now[which as usize - 2] = value;
                        LiveAction::Move(match which {
                            2 => Movement::Pedal(value > 0),
                            3 => Movement::Bend(value),
                            4 => Movement::Pressure(value as u8),
                            5 => Movement::Swell(value as u16),
                            _ => Movement::Wheel(value as u8),
                        })
                    }
                };
                let note = LiveNote {
                    key: LiveKey(below(5) as u64),
                    time_nanos: total as u64 * 1_000,
                    action,
                };
                let place = Some(place);
                recorder.played(first(), Played::Note { note, place }, Some(0..length), 0);
                if i == 59 {
                    recorder.finish_held();
                    assert!(!recorder.is_holding());
                }
                while let Some(recorded) = recorder.next_recorded() {
                    let commands = match &recorded {
                        Recorded::Note(note) => commands(history.song(), note),
                        Recorded::Moves(moves) => {
                            assert!(!moves.range.is_empty() && moves.range.end <= length);
                            assert_eq!(moves.points[0].0, moves.range.start);
                            assert!(moves.points.is_sorted_by(|a, b| a.0 < b.0));
                            points += moves.points.len();
                            move_commands(history.song(), moves, None)
                        }
                    };
                    let known = step.filter(|(pass, _)| *pass == recorded.pass());
                    if let Some((pass, _)) = step {
                        assert!(recorded.pass() >= pass, "round {round}");
                    }
                    let was = history.song().clone();
                    let id = history.apply_to(known.map(|(_, id)| id), &commands);
                    let id = id.unwrap();
                    if known.is_none_or(|(_, known)| known != id) && *history.song() != was {
                        before.push(was);
                        passes_with_moves += usize::from(matches!(recorded, Recorded::Moves(_)));
                    }
                    if *history.song() != before.last().cloned().unwrap_or_default() {
                        step = Some((recorded.pass(), id));
                    }
                }
            }
            for song in before.into_iter().rev() {
                assert!(history.undo(), "round {round}");
                assert_eq!(history.song(), &song, "round {round}");
            }
            assert!(!history.undo(), "round {round}");
        }
        assert!(
            passes_with_moves > 300 && points > 10_000,
            "{passes_with_moves} {points}"
        );
    }

    const PRESSURE: MoveKind = MoveKind::Pressure;
    const SWELL: MoveKind = MoveKind::Swell;
    const FULL: i16 = MoveKind::FULL_SWELL;

    /// The pressure of each note that has finished.
    fn pressures(playing: &mut Playing) -> Vec<(u8, Vec<(i64, i16)>)> {
        next_notes(&mut playing.0)
            .map(|note| (note.pitch, note.pressure))
            .collect()
    }

    #[test]
    fn a_pressed_key_gives_its_own_note_its_pressure() {
        let mut playing = Playing::recording();
        // A tick is a millisecond, so that each press has a window of its own.
        playing.1 = 1_000_000;
        playing.0.speeds.clear();
        playing.0.set_speed(1_000_000.0, 0);
        playing.down(1, 60, 90);
        playing.down(2, 64, 100);
        playing.act(2, LiveAction::Press(40), 300);
        playing.act(2, LiveAction::Press(90), 400);
        playing.act(2, LiveAction::Press(0), 600);
        playing.act(3, LiveAction::Press(50), 650);
        playing.up(1, 700);
        playing.up(2, 700);
        let [(60, other), (64, pressed)] = &pressures(&mut playing)[..] else {
            panic!("two notes");
        };
        assert!(other.is_empty(), "only the key that was pressed: {other:?}");
        // It stays where it was until each change, in ticks from the start of the note.
        let at = |tick| {
            let after = pressed.iter().position(|point| point.0 > tick);
            pressed[after.unwrap_or(pressed.len()) - 1].1
        };
        assert_eq!(pressed[0], (0, 0));
        assert_eq!(
            [at(150), at(200), at(290), at(300), at(499), at(500)],
            [0, 40, 40, 90, 90, 0]
        );
        assert!(pressed.is_sorted_by(|a, b| a.0 < b.0), "{pressed:?}");
    }

    #[test]
    fn a_long_press_never_has_more_points_than_a_note_can_hold() {
        let mut playing = Playing::recording();
        playing.1 = 1_000_000;
        playing.0.speeds.clear();
        playing.0.set_speed(1_000_000.0, 0);
        playing.down(1, 60, 0);
        for i in 1..3 * NoteMoves::MOST as i64 {
            playing.act(1, LiveAction::Press((i % 128) as u8), i * 20);
        }
        playing.up(1, 60 * NoteMoves::MOST as i64);
        let pressures = pressures(&mut playing);
        let most = pressures.iter().map(|(_, points)| points.len()).max();
        assert_eq!(most, Some(NoteMoves::MOST));
    }

    #[test]
    fn pressure_goes_into_the_song_with_its_note_but_not_on_drums() {
        for kind in [Track::SYNTH, drum_kit::ID] {
            let mut song = Song::default();
            let new = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
            let track = song.new_track_id();
            let clip = song.new_clip_id();
            let new = new.with_clip(clip, two_bars());
            song.apply(Command::AddTrack(track, 1, Box::new(new)))
                .unwrap();
            let pressure = vec![(0, 0), (50, 90)];
            let note = RecordedNote {
                track,
                pass: 0,
                pitch: 36,
                velocity: 100,
                start: 0,
                length: 500,
                pressure: pressure.clone(),
            };
            for command in super::commands(&song, track, &note, None) {
                song.apply(command).unwrap();
            }
            let clip = song.clip(clip).unwrap();
            let (id, _) = clip.notes().next().expect("the note is there");
            let moves = clip.note_moves(id);
            let found = moves.map_or(Vec::new(), |m| m.points(NoteMoveKind::Pressure).to_vec());
            let expected = if kind == Track::SYNTH {
                pressure
            } else {
                vec![]
            };
            assert_eq!(found, expected, "{kind}");
        }
    }

    #[test]
    fn the_pressure_of_the_whole_keyboard_is_a_movement() {
        let mut playing = Playing::recording();
        playing.moved(Movement::Pressure(70), 100);
        playing.moved(Movement::Pressure(0), 300);
        let expected = [(0, PRESSURE, 100..300, vec![(100, 70)])];
        assert_eq!(playing.moves(), expected);
    }

    #[test]
    fn a_pedal_that_moved_is_recorded_until_the_end_even_at_full() {
        let mut playing = Playing::recording();
        playing.moved(Movement::Swell(0), 100);
        playing.moved(Movement::Swell(FULL as u16), 300);
        assert_eq!(playing.moves(), [], "full is not the end of it");
        playing.stopped(400);
        // The last place where it stood is kept.
        let [(0, SWELL, range, points)] = &playing.moves()[..] else {
            panic!("one movement");
        };
        assert_eq!(*range, 100..400);
        assert_eq!((points[0], points.last().unwrap().1), ((100, 0), FULL));
    }

    #[test]
    fn a_pedal_that_was_left_low_is_recorded_only_with_notes() {
        for plays in [false, true] {
            let mut playing = Playing::recording();
            playing.stand_still(Movement::Swell(5_000));
            playing.act(99, LiveAction::Move(Movement::Wheel(1)), 10);
            playing.act(99, LiveAction::Move(Movement::Wheel(0)), 20);
            if plays {
                playing.down(1, 60, 30);
                playing.up(1, 60);
            }
            playing.stopped(200);
            let moves: Vec<_> = playing.moves();
            let swells = moves.into_iter().filter(|moved| moved.1 == SWELL);
            let swells: Vec<_> = swells.map(|moved| moved.3[0].1).collect();
            assert_eq!(swells, if plays { vec![5_000] } else { vec![] });
        }
    }

    #[test]
    fn releasing_the_controls_leaves_the_swell_and_another_song_does_not() {
        for forget in [false, true] {
            let mut playing = Playing::recording();
            playing.stand_still(Movement::Swell(5_000));
            playing.stand_still(Movement::Pressure(50));
            if forget {
                playing.0.forget_controls();
            } else {
                playing.0.release_controls();
            }
            playing.down(1, 60, 10);
            playing.down(2, 62, 20);
            playing.stopped(200);
            let kinds: Vec<_> = playing.moves().into_iter().map(|moved| moved.1).collect();
            assert_eq!(kinds, if forget { vec![] } else { vec![SWELL] });
        }
    }

    #[test]
    fn a_pedal_that_only_stayed_gives_way_to_the_swells_of_the_song() {
        let bar = bar_start(1);
        let mut song = clips(&[(0, 1), (2, 3)]);
        let ids: Vec<_> = song.track(first()).unwrap().clips().map(|c| c.0).collect();
        let swell = |stayed| RecordedMoves {
            kind: SWELL,
            points: vec![(0, 9_000)],
            stayed,
            ..pressed(0..3 * bar)
        };
        let set = |id, value| Command::SetMoves(id, SWELL, 0..bar, vec![(0, value)]);
        let both = [set(ids[0], 9_000), set(ids[1], 9_000)];
        // There are none yet, so it is what was heard.
        assert_eq!(move_commands(&song, &swell(true), None), both);
        song.apply(Command::SetMoves(ids[0], SWELL, 5..6, vec![(5, 400)]))
            .unwrap();
        assert_eq!(move_commands(&song, &swell(true), None), []);
        // One that moved was heard.
        assert_eq!(move_commands(&song, &swell(false), None), both);
        // The clip that this recording added goes on at the level that was heard in it.
        let heard = level_before(&song, first(), 2 * bar).unwrap();
        assert_eq!(
            move_commands(&song, &swell(true), Some(ids[1])),
            [set(ids[1], heard)]
        );
        // Unless that has some of its own by now.
        song.apply(Command::SetMoves(ids[1], SWELL, 5..6, vec![(5, 300)]))
            .unwrap();
        assert_eq!(move_commands(&song, &swell(true), Some(ids[1])), []);
    }

    #[test]
    fn what_is_played_is_heard_where_it_was_played_with_each_swing() {
        let mut seed = 40_u64;
        let mut below = |most: i64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((seed >> 33) % most as u64) as i64
        };
        for choice in crate::swing::Choice::all() {
            let swing = choice.swing();
            let mut straight = song(&[]);
            straight.apply(Command::SetSwing(swing)).unwrap();
            let near = |a: i64, b: i64| (a - b).abs() <= 2;
            for _ in 0..1_000 {
                let (start, length) = (below(500_000), 10 + below(100_000));
                let note = RecordedNote {
                    track: first(),
                    pass: 0,
                    pitch: 60,
                    velocity: 100,
                    start,
                    length,
                    pressure: Vec::new(),
                };
                let Recorded::Note(written) = Recorded::Note(note.clone()).written(swing) else {
                    panic!("a note stays a note");
                };
                let mut song = straight.clone();
                for command in commands(&song, &written) {
                    song.apply(command).unwrap();
                }
                let heard = fq_compiler::track_notes(&song, first());
                assert_eq!(heard.len(), 1, "{choice:?} {note:?}");
                let (from, to) = (heard[0].start, heard[0].start + heard[0].length);
                assert!(near(from, start), "{choice:?} {note:?} {from}");
                assert!(near(to, start + length), "{choice:?} {note:?} {to}");

                let moves = RecordedMoves {
                    track: first(),
                    pass: 0,
                    kind: MoveKind::Pedal,
                    range: start..start + length,
                    points: vec![(start, 1), (start + 1, 0), (start + length / 2, 1)],
                    stayed: false,
                };
                let Recorded::Moves(written) = Recorded::Moves(moves).written(swing) else {
                    panic!("a movement stays a movement");
                };
                assert!(written.points.is_sorted_by(|a, b| a.0 < b.0));
                assert_eq!(written.points[0].0, written.range.start);
                assert!(written.points.last().unwrap().0 < written.range.end);
                assert!(near(swing.heard(written.range.end), start + length));
                let last = written.points.last().unwrap();
                assert!(near(swing.heard(last.0), start + length / 2) && last.1 == 1);
            }
        }
    }

    #[test]
    fn a_fast_roll_keeps_every_hit_with_each_swing() {
        // A little more than the least that two notes of one pitch can be apart.
        let apart = THIRTY_SECOND + 10;
        for choice in crate::swing::Choice::all() {
            let swing = choice.swing();
            let mut song = song(&[]);
            song.apply(Command::SetSwing(swing)).unwrap();
            for hit in 0..40 {
                let note = RecordedNote {
                    track: first(),
                    pass: 0,
                    pitch: 60,
                    velocity: 100,
                    start: hit * apart,
                    length: apart / 2,
                    pressure: Vec::new(),
                };
                let Recorded::Note(written) = Recorded::Note(note).written(swing) else {
                    panic!("a note stays a note");
                };
                for command in commands(&song, &written) {
                    song.apply(command).unwrap();
                }
            }
            assert_eq!(song.notes().count(), 40, "{choice:?}");
        }
    }

    #[test]
    fn what_is_played_as_a_loop_starts_is_never_heard_before_it() {
        for choice in crate::swing::Choice::all() {
            let swing = choice.swing();
            for start in (0..4 * TICKS_PER_SIXTEENTH).step_by(7) {
                let note = RecordedNote {
                    track: first(),
                    pass: 0,
                    pitch: 60,
                    velocity: 100,
                    start,
                    length: 5_000,
                    pressure: Vec::new(),
                };
                let Recorded::Note(written) = Recorded::Note(note).written(swing) else {
                    panic!("a note stays a note");
                };
                let heard = swing.heard(written.start);
                assert!(
                    (start..=start + 2).contains(&heard),
                    "{choice:?} {start} {heard}"
                );
            }
        }
    }
}
