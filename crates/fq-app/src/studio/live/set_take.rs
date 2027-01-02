//! A recording of a set number of bars. It starts on a bar line, ends by itself, and leaves the
//! loop going round the bars that it recorded.
//!
//! Where a note goes comes from where the engine says the song was, counted from the first of
//! those bars. So the loop going round never moves a note.

use fq_engine::player::{LiveAction, LiveKey, LiveNote, Place};
use fq_model::{Command, LoopRange, MoveKind, TrackId};
use fq_platform::clock::now_nanos;
use fq_time::{TICKS_PER_SIXTEENTH, bar_at, bar_start};

use super::*;
use crate::recorder::add_pressure;

/// A key that is down and whose note is being recorded.
struct Key {
    key: LiveKey,
    track: TrackId,
    pitch: u8,
    velocity: u8,
    /// Where it went down, in ticks from the start of the take. Below 0 if it was early.
    from: i64,
    /// Where it went down, in ticks since Play. How long it is held is counted from here, so
    /// that the loop going round under it changes nothing.
    down: i64,
    /// How hard it has been pressed, as a [`RecordedNote`] has it.
    pressure: Vec<(i64, i16)>,
    /// When its pressure last changed, in nanoseconds.
    pressed: u64,
}

pub(super) struct SetTake {
    /// The first tick of the bars, and how many ticks they are.
    start: i64,
    length: i64,
    /// The loop as it was before.
    before: LoopRange,
    /// Its undo step.
    pass: Pass,
    /// Where the song was at the last look.
    last: Option<i64>,
    /// How far the song has got into the bars, once it has reached them.
    done: Option<i64>,
    /// The bars are reached by the old loop going round.
    wraps: bool,
    held: Vec<Key>,
    /// A note or a movement has been recorded.
    any: bool,
}

impl SetTake {
    /// Where this place is, in ticks from the start of the take. `None` if what is played
    /// there is not recorded.
    fn offset(&self, place: Place) -> Option<i64> {
        let early = -TICKS_PER_SIXTEENTH..0;
        if place.total < 0 {
            // During the count-in.
            return early.contains(&place.total).then_some(place.total);
        }
        let at = place.tick - self.start;
        if early.contains(&at) {
            return Some(at);
        }
        let Some(done) = self.done else {
            // Only the song going round, or the news coming first, brings a note this close.
            let end = self.before.start + self.before.length;
            if self.wraps && early.contains(&(place.tick - end)) {
                return Some(place.tick - end);
            }
            return (0..TICKS_PER_SIXTEENTH).contains(&at).then_some(at);
        };
        // One far behind where the song has got to was played after it went round.
        let is_after = done - at > self.length / 2;
        ((0..self.length).contains(&at) && !is_after).then_some(at)
    }

    /// The note of a key that came up, or was still down, at this place.
    fn note(&self, key: &Key, up: i64) -> RecordedNote {
        let start = key.from.max(0);
        // An early one lasts as long as it was held, up to a sixteenth.
        let whole = (up - key.from).min(TICKS_PER_SIXTEENTH);
        let whole = if key.from < 0 { whole } else { 1 };
        let length = (up - start).max(whole).clamp(1, self.length - start);
        RecordedNote {
            track: key.track,
            pass: 0,
            pitch: key.pitch,
            velocity: key.velocity,
            start: self.start + start,
            length,
            pressure: key.pressure.clone(),
        }
    }

    /// The bars that are left, once it has begun.
    fn bars_left(&self) -> Option<i64> {
        let left = self.length - self.done?;
        Some((left.max(1) + bar_start(1) - 1) / bar_start(1))
    }
}

impl Live {
    /// Whether a note that starts here is recorded by a take of set length.
    pub(super) fn set_takes(&self, place: Option<Place>) -> bool {
        let take = self.set.as_ref();
        take.zip(place)
            .is_some_and(|(take, place)| take.offset(place).is_some())
    }

    /// What the position says during a take of set length.
    pub fn bars_left(&self) -> Option<String> {
        match self.set.as_ref()?.bars_left()? {
            1 => Some("1 bar".into()),
            bars => Some(format!("{bars} bars")),
        }
    }
}

impl<O: Output> Studio<O> {
    /// Gets ready to record this many bars. Call this before the song is started, if it is
    /// stopped. Returns where a stopped song is to start.
    pub(super) fn start_set_take(&mut self, bars: u8) -> i64 {
        let before = self.song().loop_range();
        let end = before.start + before.length;
        let playing = self.sound.is_playing().then(|| self.sound.position());
        let playing = playing.flatten();
        let (start, wraps) = match playing {
            Some(now) => {
                let next = bar_start(bar_at(now) + 1);
                if before.on && now < end && next >= end {
                    (before.start, true)
                } else {
                    (next, false)
                }
            }
            None => (
                bar_start(bar_at(self.tracks.list.timeline().cursor())),
                false,
            ),
        };
        let pass = Pass {
            run: self.live.run,
            pass: 0,
        };
        self.live.set = Some(SetTake {
            start,
            length: bar_start(bars.into()),
            before,
            pass,
            last: playing,
            done: None,
            wraps,
            held: Vec::new(),
            any: false,
        });
        if playing.is_none() {
            // So that the count leads into the loop.
            self.loop_the_take();
        }
        start
    }

    fn loop_the_take(&mut self) {
        let Some(take) = &self.live.set else { return };
        let range = LoopRange {
            start: take.start,
            length: take.length,
            on: true,
        };
        let pass = take.pass;
        // One that is not allowed leaves the loop as it is, and the take ends just the same.
        if self
            .apply_recorded(pass, &[Command::SetLoop(range)])
            .is_ok()
        {
            self.show_song();
        }
    }

    /// Follows how far the song has got.
    pub(super) fn follow_set_take(&mut self) {
        if self.sound.count_left().is_some() {
            return;
        }
        let Some(now) = self.sound.position() else {
            return;
        };
        let repeat = self.song().loop_range();
        let nanos_per_tick = self.heard_nanos_per_tick();
        let Some(take) = &mut self.live.set else {
            return;
        };
        let last = take.last.replace(now);
        match take.done {
            None => {
                let reached = match last {
                    // It was started at the bars.
                    None => now >= take.start,
                    Some(last) if take.wraps => now < last && now >= take.start,
                    Some(last) => last < take.start && now >= take.start,
                };
                if !reached {
                    return;
                }
                take.done = Some(now - take.start);
                let behind = nanos_per_tick * (now - take.start) as f64;
                self.live
                    .recorder
                    .start(now_nanos().saturating_sub(behind as u64));
                // One that was stopped had its loop before the count.
                if last.is_some() {
                    self.loop_the_take();
                }
            }
            Some(done) => {
                let Some(last) = last else { return };
                let passed = if now >= last {
                    now - last
                } else {
                    // It went round.
                    (repeat.start + repeat.length - last) + (now - repeat.start)
                };
                take.done = Some(done + passed.max(0));
            }
        }
    }

    /// Ends a take that has had its bars. Take in what was played first, so that a note from
    /// just before the end is not lost.
    pub(super) fn end_full_set_take(&mut self) {
        let take = self.live.set.as_ref();
        if take.is_some_and(|take| take.done >= Some(take.length)) {
            self.end_set_take(true);
        }
    }

    /// Takes in what was played, for a take of set length.
    pub(super) fn play_into_set_take(
        &mut self,
        track: TrackId,
        note: LiveNote,
        place: Option<Place>,
    ) {
        let window = self.live.recorder.pressure_window(note.time_nanos);
        let Some(take) = &mut self.live.set else {
            return;
        };
        match note.action {
            LiveAction::Start { pitch, velocity } => {
                let from = place.and_then(|place| Some((place.total, take.offset(place)?)));
                if let Some((down, from)) = from {
                    take.held.push(Key {
                        key: note.key,
                        track,
                        pitch,
                        velocity,
                        from,
                        down,
                        pressure: Vec::new(),
                        pressed: note.time_nanos,
                    });
                }
            }
            LiveAction::End => {
                // Two tracks may play one keyboard, and each has its own note.
                let mut held = take.held.iter();
                let held = held.position(|held| held.key == note.key && held.track == track);
                let Some(held) = held.map(|at| take.held.remove(at)) else {
                    return;
                };
                let up = place.map_or_else(
                    || take.done.unwrap_or(0),
                    |place| held.from + (place.total - held.down),
                );
                let recorded = take.note(&held, up);
                let pass = take.pass;
                take.any = true;
                self.live
                    .finished
                    .push_back((pass, Recorded::Note(recorded)));
            }
            LiveAction::Press(pressure) => {
                let mut held = take.held.iter_mut();
                let held = held.find(|held| held.key == note.key && held.track == track);
                if let (Some(held), Some(place)) = (held, place) {
                    // From the start of its note, which an early one has on the first beat.
                    let tick = (place.total - held.down + held.from.min(0)).max(0);
                    add_pressure(
                        &mut held.pressure,
                        &mut held.pressed,
                        pressure,
                        tick,
                        window,
                        note.time_nanos,
                    );
                }
            }
            LiveAction::Move(_) => {}
        }
    }

    /// Ends the take: by itself after its bars, or `whole` is false and it was stopped.
    pub(super) fn end_set_take(&mut self, whole: bool) {
        let Some(mut take) = self.live.set.take() else {
            return;
        };
        let up = if whole {
            take.length
        } else {
            take.done.unwrap_or(0)
        };
        for held in std::mem::take(&mut take.held) {
            let recorded = take.note(&held, up);
            take.any = true;
            self.live
                .finished
                .push_back((take.pass, Recorded::Note(recorded)));
        }
        self.live.recorder.end_take(now_nanos());
        let window = take.start..take.start + take.length;
        while let Some(recorded) = self.live.recorder.next_recorded() {
            if let Recorded::Moves(moves) = recorded
                && let Some(moves) = moves.part(&window)
            {
                // The pedal or a wheel alone is a performance to keep, too.
                take.any = true;
                self.live
                    .finished
                    .push_back((take.pass, Recorded::Moves(moves)));
            }
        }
        self.live.recorder.clear();
        self.live.ending = Some(take);
        self.add_finished();
        let Some(take) = self.live.ending.take() else {
            return;
        };
        if !whole {
            self.put_loop_back(&take);
        }
        // Notes do not change under a held pointer, so what is left is added when it lets go,
        // and still needs to know what take it was.
        if !self.live.finished.is_empty() {
            self.live.ending = Some(take);
        }
    }

    /// Gives a take of set length its part, which is as long as the take, before the first
    /// note that has nowhere to go.
    pub(super) fn add_take_clip(&mut self, pass: Pass, note: &RecordedNote) {
        let takes = [self.live.set.as_ref(), self.live.ending.as_ref()];
        let Some(take) = takes.into_iter().flatten().find(|take| take.pass == pass) else {
            return;
        };
        let window = take.start..take.start + take.length;
        // An empty part that is shorter than the take, such as the one a new track starts
        // with, makes way for one of the take's own length.
        let clips = self.history.song().track(note.track);
        let empty: Vec<_> = clips
            .into_iter()
            .flat_map(|track| track.clips())
            .filter(|(_, clip)| {
                let times = clip.times();
                !clip.is_locked()
                    && times.start >= window.start
                    && times.end() <= window.end
                    && times.length < window.end - window.start
                    && clip.notes().next().is_none()
                    && MoveKind::ALL
                        .iter()
                        .all(|kind| clip.moves(*kind).next().is_none())
            })
            .map(|(id, _)| Command::RemoveClip(id))
            .collect();
        if !empty.is_empty() && self.apply_recorded(pass, &empty).is_err() {
            return;
        }
        let song = self.history.song();
        let Some((clip, commands)) = recorder::take_clip(song, note, window) else {
            return;
        };
        if self.apply_recorded(pass, &commands).is_ok() {
            self.follow_added_clip(note.track, clip);
        }
    }

    /// A take that was stopped leaves the loop as it found it.
    fn put_loop_back(&mut self, take: &SetTake) {
        if self.song().loop_range() == take.before {
            return;
        }
        if take.any {
            let _ = self.apply_recorded(take.pass, &[Command::SetLoop(take.before)]);
        } else {
            // There is nothing to undo, so no step is left.
            let step = self.live.step.filter(|(pass, _)| *pass == take.pass);
            let _ = self.history.replace_step(step.map(|(_, id)| id), &[]);
        }
        self.show_song();
    }
}
