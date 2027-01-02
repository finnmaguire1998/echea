//! Remembers what was played while nothing recorded it, so that it can be kept afterwards.
//! It knows nothing about the screen or the sound device.

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Range,
};

use fq_engine::player::{LiveAction, LiveKey, LiveNote, Movement, Place, Played};
use fq_model::{MoveKind, TrackId};
use fq_time::bar_start;

use crate::recorder::{Recorded, Recorder, kind_and_value};

/// The most pedal and wheel moves that one stretch keeps, and the most changes of how hard one
/// key was pressed.
const MOST_MOVES: usize = 16_384;

/// When and where something was played. `place` is `None` while the song is stopped.
#[derive(Clone, Copy)]
struct Stamp {
    nanos: u64,
    place: Option<Place>,
}

#[derive(Clone)]
struct Note {
    /// The order in which the news came.
    order: u64,
    key: LiveKey,
    pitch: u8,
    velocity: u8,
    start: Stamp,
    end: Option<(u64, Stamp)>,
    /// How hard the key was pressed, each with its order as above.
    presses: Vec<(u64, u8, Stamp)>,
}

#[derive(Clone)]
struct Move {
    order: u64,
    movement: Movement,
    stamp: Stamp,
}

/// Playing on one track with no start, stop or jump of the song in it, and one loop.
#[derive(Clone)]
struct Stretch {
    track: TrackId,
    repeat: Option<Range<i64>>,
    /// Whether the song played.
    playing: bool,
    /// Whether more can join it.
    open: bool,
    /// Ticks since Play of the latest news.
    total: i64,
    /// The controls that were away from rest before the first of `moves`.
    before: BTreeMap<MoveKind, Movement>,
    notes: Vec<Note>,
    moves: VecDeque<Move>,
}

/// What was played while nothing recorded it. Only for the main thread.
#[derive(Clone, Default)]
pub struct Memory {
    /// The latest is last.
    stretches: Vec<Stretch>,
    /// The controls that are away from rest now.
    controls: BTreeMap<(TrackId, MoveKind), Movement>,
    order: u64,
}

/// The notes of one Keep, and what the pedal and the wheels did with them.
pub struct Kept {
    pub track: TrackId,
    /// In the order they finished, as from [`Recorder::next_recorded`].
    pub recorded: Vec<Recorded>,
}

/// Which control moved, and whether it is at rest now.
fn kind(movement: Movement) -> Option<(MoveKind, bool)> {
    let (kind, value) = kind_and_value(movement)?;
    Some((kind, value == 0))
}

/// The place this many ticks after another, going round the loop.
fn after(place: Place, ticks: i64, repeat: Option<&Range<i64>>) -> Place {
    let mut new = Place {
        tick: place.tick + ticks,
        total: place.total + ticks,
        pass: place.pass,
    };
    if let Some(repeat) = repeat
        && !repeat.is_empty()
        && place.tick < repeat.end
        && new.tick >= repeat.end
    {
        let turns = (new.tick - repeat.start) / (repeat.end - repeat.start);
        new.tick -= turns * (repeat.end - repeat.start);
        new.pass += turns;
    }
    new
}

fn ticks(from_nanos: u64, to_nanos: u64, nanos_per_tick: f64) -> i64 {
    (to_nanos.saturating_sub(from_nanos) as f64 / nanos_per_tick).round() as i64
}

impl Stretch {
    fn held(&mut self, key: LiveKey) -> Option<&mut Note> {
        let mut notes = self.notes.iter_mut();
        notes.find(|note| note.key == key && note.end.is_none())
    }

    /// Where the song is now, if it played on from where this was.
    fn now(&self, then: Stamp, now_nanos: u64, nanos_per_tick: f64) -> Stamp {
        let passed = ticks(then.nanos, now_nanos, nanos_per_tick);
        Stamp {
            nanos: now_nanos.max(then.nanos),
            place: then
                .place
                .map(|place| after(place, passed, self.repeat.as_ref())),
        }
    }

    /// Where each note is along the playing, in ticks.
    fn position(&self, stamp: Stamp, nanos_per_tick: f64) -> i64 {
        match stamp.place {
            Some(place) => place.total,
            None => {
                let first = self.notes.first().map_or(0, |note| note.start.nanos);
                ticks(first, stamp.nanos, nanos_per_tick)
            }
        }
    }

    /// The index of the first of the notes to keep. Those before it stay. `from` is where Play
    /// would start.
    fn first_to_keep(&self, from: i64, now_nanos: u64, nanos_per_tick: f64) -> usize {
        let at = |stamp| self.position(stamp, nanos_per_tick);
        let last = self.notes.last().expect("a stretch is never left empty");
        let inside = |tick: i64| self.repeat.as_ref().is_some_and(|r| r.contains(&tick));
        let looped = self.repeat.as_ref().map(|repeat| repeat.end - repeat.start);
        // While the song played inside the loop, it is the last time round and nothing else.
        if let Some(place) = last.start.place
            && let Some(length) = looped
            && inside(place.tick)
        {
            let limit = place.total - length;
            return self.notes.partition_point(|note| at(note.start) <= limit);
        }
        // Everything since the last whole bar of silence.
        let silence = bar_start(1);
        let mut first = 0;
        let mut sounding_until = i64::MIN;
        for (index, note) in self.notes.iter().enumerate() {
            let start = at(note.start);
            if index > 0 && start - sounding_until >= silence {
                first = index;
            }
            let end = note.end.map(|(_, end)| end);
            let end = end.unwrap_or_else(|| self.now(note.start, now_nanos, nanos_per_tick));
            sounding_until = sounding_until.max(at(end));
        }
        // While it was stopped, the loop's limit counts where Play would start inside it.
        if !self.playing
            && let Some(length) = looped
            && inside(from)
        {
            let limit = at(last.start) - length;
            first = first.max(self.notes.partition_point(|note| at(note.start) <= limit));
        }
        first
    }
}

impl Memory {
    /// The oldest notes are forgotten first.
    pub const MOST_NOTES: usize = 4_096;

    /// Takes in what was played on a track, except for starts that the recorder took.
    /// `repeat` is the part of the song that repeats, as for [`Recorder::played`].
    pub fn played(&mut self, track: TrackId, played: Played, repeat: Option<Range<i64>>) {
        let (note, place) = match played {
            Played::Note { note, place } => (note, place),
            Played::Stopped { place } => return self.stopped(place),
        };
        self.order += 1;
        let stamp = Stamp {
            nanos: note.time_nanos,
            place,
        };
        match note.action {
            LiveAction::Start { pitch, velocity } => {
                self.end(track, note, stamp);
                let order = self.order;
                let stretch = self.stretch_for(track, repeat, place);
                stretch.notes.push(Note {
                    order,
                    key: note.key,
                    pitch,
                    velocity,
                    start: stamp,
                    end: None,
                    presses: Vec::new(),
                });
                self.forget_oldest();
            }
            LiveAction::End => self.end(track, note, stamp),
            LiveAction::Press(pressure) => {
                let order = self.order;
                let held = self.stretches.iter_mut().rev();
                let held = held.filter(|stretch| stretch.track == track);
                let held = held.filter_map(|stretch| stretch.held(note.key)).next();
                if let Some(held) = held.filter(|held| held.presses.len() < MOST_MOVES) {
                    held.presses.push((order, pressure, stamp));
                }
            }
            LiveAction::Move(movement) => self.moved(track, movement, stamp),
        }
    }

    /// Something cuts what comes next off from what came before: the song starts, stops or
    /// jumps, or another track is chosen. Held notes can still end.
    pub fn interrupt(&mut self) {
        for stretch in &mut self.stretches {
            stretch.open = false;
        }
    }

    /// The engine was replaced, so every held note ended at this time.
    pub fn restarted(&mut self, now_nanos: u64, nanos_per_tick: f64) {
        for stretch in &mut self.stretches {
            for index in 0..stretch.notes.len() {
                if stretch.notes[index].end.is_none() {
                    let start = stretch.notes[index].start;
                    let end = stretch.now(start, now_nanos, nanos_per_tick);
                    self.order += 1;
                    stretch.notes[index].end = Some((self.order, end));
                }
            }
        }
        // The swell stays where it was left.
        self.controls
            .retain(|(_, kind), _| *kind == MoveKind::Swell);
        self.interrupt();
    }

    pub fn is_empty(&self) -> bool {
        self.stretches.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Takes out the latest playing. What was played while the song was stopped goes to `from`,
    /// as if the song had played from there with this `repeat`.
    pub fn take(
        &mut self,
        now_nanos: u64,
        from: i64,
        repeat: Option<Range<i64>>,
        nanos_per_tick: f64,
    ) -> Option<Kept> {
        let mut stretch = self.stretches.pop()?;
        if !stretch.playing {
            stretch.repeat = repeat;
        }
        let first = stretch.first_to_keep(from, now_nanos, nanos_per_tick);
        let taken = stretch.notes.split_off(first);
        let kept = replay(&stretch, &taken, from, now_nanos, nanos_per_tick);
        if !stretch.notes.is_empty() {
            stretch.open = false;
            self.stretches.push(stretch);
        }
        Some(kept)
    }

    fn stopped(&mut self, place: Place) {
        for stretch in self.stretches.iter_mut().filter(|stretch| stretch.playing) {
            for note in stretch.notes.iter_mut().filter(|note| note.end.is_none()) {
                self.order += 1;
                let stamp = Stamp {
                    nanos: note.start.nanos,
                    place: Some(place),
                };
                note.end = Some((self.order, stamp));
            }
        }
        self.interrupt();
    }

    fn end(&mut self, track: TrackId, live: LiveNote, stamp: Stamp) {
        let order = self.order;
        let held = self.stretches.iter_mut().rev();
        let held = held.filter(|stretch| stretch.track == track);
        if let Some(note) = held.filter_map(|stretch| stretch.held(live.key)).next() {
            note.end = Some((order, stamp));
        }
    }

    fn moved(&mut self, track: TrackId, movement: Movement, stamp: Stamp) {
        let order = self.order;
        let Some((kind, at_rest)) = kind(movement) else {
            return;
        };
        let mut latest = self.stretches.iter_mut().rev();
        if let Some(stretch) = latest.find(|stretch| stretch.track == track)
            && stretch.open
            && stretch.playing == stamp.place.is_some()
        {
            if stretch.moves.len() >= MOST_MOVES
                && let Some(old) = stretch.moves.pop_front()
                && let Some((kind, _)) = self::kind(old.movement)
            {
                stretch.before.insert(kind, old.movement);
            }
            stretch.moves.push_back(Move {
                order,
                movement,
                stamp,
            });
        }
        if at_rest {
            self.controls.remove(&(track, kind));
        } else {
            self.controls.insert((track, kind), movement);
        }
    }

    /// The stretch that a note which starts now belongs to.
    fn stretch_for(
        &mut self,
        track: TrackId,
        repeat: Option<Range<i64>>,
        place: Option<Place>,
    ) -> &mut Stretch {
        let total = place.map_or(0, |place| place.total);
        // Another track may have been played since, at the same time.
        let latest = self.stretches.iter().rposition(|last| last.track == track);
        let joins = latest.filter(|place_of| {
            let last = &self.stretches[*place_of];
            last.open
                && last.repeat == repeat
                && last.playing == place.is_some()
                && total >= last.total
        });
        if let Some(latest) = joins {
            // Keep takes what was played last.
            let stretch = self.stretches.remove(latest);
            self.stretches.push(stretch);
        } else {
            let controls = self.controls.iter();
            let before = controls
                .filter(|((other, _), _)| *other == track)
                .map(|((_, kind), movement)| (*kind, *movement))
                .collect();
            self.stretches.push(Stretch {
                track,
                repeat,
                playing: place.is_some(),
                open: true,
                total,
                before,
                notes: Vec::new(),
                moves: VecDeque::new(),
            });
        }
        let last = self.stretches.last_mut().expect("there is one now");
        last.total = total;
        last
    }

    fn forget_oldest(&mut self) {
        let mut count: usize = self.stretches.iter().map(|s| s.notes.len()).sum();
        while count > Self::MOST_NOTES {
            self.stretches[0].notes.remove(0);
            count -= 1;
            if self.stretches[0].notes.is_empty() {
                self.stretches.remove(0);
            }
        }
    }
}

/// Gives these notes of a stretch to a recorder that is recording, as they were played.
fn replay(
    stretch: &Stretch,
    notes: &[Note],
    from: i64,
    now_nanos: u64,
    nanos_per_tick: f64,
) -> Kept {
    let track = stretch.track;
    let repeat = stretch.repeat.clone();
    let start = notes.first().map_or(0, |note| note.start.nanos);
    // While the song was stopped, places are made up: the first note is at `from`.
    let place = |stamp: Stamp| {
        stamp.place.unwrap_or_else(|| {
            let first = Place {
                tick: from,
                total: 0,
                pass: 0,
            };
            after(
                first,
                ticks(start, stamp.nanos, nanos_per_tick),
                repeat.as_ref(),
            )
        })
    };

    // Each start, end and move, in the order that the news of them came.
    let mut news = Vec::new();
    let mut last_order = 0;
    for note in notes {
        let action = LiveAction::Start {
            pitch: note.pitch,
            velocity: note.velocity,
        };
        news.push((note.order, note.key, action, note.start));
        let presses = note.presses.iter();
        news.extend(presses.map(|(order, pressure, stamp)| {
            (*order, note.key, LiveAction::Press(*pressure), *stamp)
        }));
        let (order, end) = note.end.unwrap_or_else(|| {
            // It is still held, so it ends here.
            (u64::MAX, stretch.now(note.start, now_nanos, nanos_per_tick))
        });
        last_order = last_order.max(order);
        news.push((order, note.key, LiveAction::End, end));
    }
    // Where each control was when the first of the notes began.
    let mut before = stretch.before.clone();
    let key = LiveKey(0);
    for moved in &stretch.moves {
        if moved.stamp.nanos < start {
            before.extend(kind(moved.movement).map(|(kind, _)| (kind, moved.movement)));
        } else if moved.order <= last_order {
            news.push((
                moved.order,
                key,
                LiveAction::Move(moved.movement),
                moved.stamp,
            ));
        }
    }
    news.sort_by_key(|(order, _, _, stamp)| (*order, stamp.nanos));

    let mut recorder = Recorder::new();
    recorder.set_speed(nanos_per_tick, 0);
    for movement in before.into_values() {
        let note = LiveNote {
            key,
            time_nanos: 0,
            action: LiveAction::Move(movement),
        };
        recorder.played(track, Played::Note { note, place: None }, repeat.clone(), 0);
    }
    recorder.start(start);
    let mut end = start;
    for (_, key, action, stamp) in news {
        let note = LiveNote {
            key,
            time_nanos: stamp.nanos,
            action,
        };
        let played = Played::Note {
            note,
            place: Some(place(stamp)),
        };
        recorder.played(track, played, repeat.clone(), stamp.nanos);
        end = end.max(stamp.nanos);
    }
    recorder.stop(end.saturating_add(1));
    recorder.finish_held();
    let recorded = std::iter::from_fn(|| recorder.next_recorded()).collect();
    Kept { track, recorded }
}

#[cfg(test)]
mod tests;
