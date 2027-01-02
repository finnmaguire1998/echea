//! Rubbing out: while a song plays, the notes of a held key or pad go as the playhead passes
//! them. The engine leaves them out of the sound meanwhile, and this takes them out of the song.

use std::ops::Range;

use fq_engine::player::{LiveAction, LiveKey, LiveNote, Place};
use fq_model::{Command, LoopRange, Song, StepId, TrackId};
use fq_time::TICKS_PER_SIXTEENTH;

use super::*;

/// How far behind the playhead notes are taken out while a key is still down. The playhead
/// that is shown can be a little ahead of what is heard.
const BEHIND: i64 = TICKS_PER_SIXTEENTH;

/// A key or pad that is rubbing out.
struct RubKey {
    key: LiveKey,
    track: TrackId,
    pitch: u8,
    /// The notes before this place in the song are gone. This is in ticks from its start.
    tick: i64,
    /// The same place in ticks since Play.
    total: i64,
    /// Where it was when the key came up, in ticks since Play, until the notes up to there
    /// are gone.
    up: Option<i64>,
    /// Its undo step, once it has removed a note.
    step: Option<StepId>,
}

#[derive(Default)]
pub struct Rub {
    /// When it was turned on, in nanoseconds, while it is on.
    since: Option<u64>,
    keys: Vec<RubKey>,
}

impl Rub {
    pub fn is_on(&self) -> bool {
        self.since.is_some()
    }

    /// Whether a key is held, or its notes are still to go.
    pub fn is_busy(&self) -> bool {
        !self.keys.is_empty()
    }

    /// Takes in what was played on a track. Returns whether it rubs out, and so is not music
    /// that anyone played.
    pub fn played(&mut self, track: TrackId, note: LiveNote, place: Option<Place>) -> bool {
        match note.action {
            LiveAction::Start { pitch, .. } => {
                if self.since.is_none_or(|since| note.time_nanos < since) {
                    return false;
                }
                // During a count-in, nothing has been passed.
                if let Some(place) = place.filter(|place| place.total >= 0) {
                    self.keys.push(RubKey {
                        key: note.key,
                        track,
                        pitch,
                        tick: place.tick,
                        total: place.total,
                        up: None,
                        step: None,
                    });
                }
                true
            }
            LiveAction::End => {
                let mut keys = self.keys.iter_mut();
                let key =
                    keys.find(|key| key.key == note.key && key.track == track && key.up.is_none());
                let Some(key) = key else { return false };
                key.up = Some(place.map_or(key.total, |place| place.total));
                true
            }
            // The pressure of a key that rubs out is not music either.
            LiveAction::Press(_) => {
                let mut keys = self.keys.iter();
                keys.any(|key| key.key == note.key && key.track == track)
            }
            LiveAction::Move(_) => false,
        }
    }

    /// Every key counts as up, at this place since Play if it is known.
    pub fn release(&mut self, total: Option<i64>) {
        for key in &mut self.keys {
            key.up.get_or_insert(total.unwrap_or(key.total));
        }
    }

    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// How far it is from one place in the song to another, going forwards. Negative if the second
/// is behind the first.
fn forward(from: i64, to: i64, repeat: LoopRange) -> i64 {
    let end = repeat.start + repeat.length;
    if to >= from {
        to - from
    } else if repeat.on && from < end && to >= repeat.start {
        (end - from) + (to - repeat.start)
    } else {
        to - from
    }
}

/// The places in the song that the playhead passes in this many ticks, and where it gets to.
fn passed(mut from: i64, mut ticks: i64, repeat: LoopRange) -> (Vec<Range<i64>>, i64) {
    let end = repeat.start + repeat.length;
    let mut ranges = Vec::new();
    if repeat.on && from < end {
        // Once round is all of it.
        ticks = ticks.min(end - from + repeat.length);
        while ticks > 0 {
            let chunk = ticks.min(end - from);
            ranges.push(from..from + chunk);
            from += chunk;
            ticks -= chunk;
            if from == end {
                from = repeat.start;
            }
        }
    } else if ticks > 0 {
        ranges.push(from..from + ticks);
        from += ticks;
    }
    (ranges, from)
}

/// The commands that remove the notes of this pitch on a track that are heard to start in one
/// of these places.
fn removals(song: &Song, track: TrackId, pitch: u8, places: &[Range<i64>]) -> Vec<Command> {
    let clips = song
        .track(track)
        .into_iter()
        .flat_map(|track| track.clips());
    let mut commands = Vec::new();
    for (_, clip) in clips {
        let times = clip.times();
        for (id, note) in clip.heard_notes() {
            if note.pitch != pitch {
                continue;
            }
            // A clip that repeats plays a note more than once.
            let is_passed = times.passes().any(|pass| {
                // The playhead's places are those of what is heard.
                let at = song
                    .swing()
                    .heard(pass.at + (note.start - pass.content.start));
                pass.content.contains(&note.start) && places.iter().any(|range| range.contains(&at))
            });
            if is_passed {
                commands.push(Command::RemoveNote(id));
            }
        }
    }
    commands
}

impl<O: Output> Studio<O> {
    pub(super) fn toggle_rubbing(&mut self) {
        if self.live.rub.is_on() {
            return self.stop_rubbing();
        }
        let not_begun = self.sound.count_left().is_some() || self.sound.is_waiting();
        if !self.sound.is_playing() || not_begun {
            return;
        }
        if self.live.is_recording() {
            self.stop_recording();
        }
        // Keys that are already down keep their sound, and rub nothing out.
        self.live.rub.since = Some(self.live.input_time);
        self.live.interrupt_memory();
        self.sound.set_rubbing(true);
    }

    /// Turns rubbing out off. What a held key has passed is gone.
    pub(super) fn stop_rubbing(&mut self) {
        if !self.live.rub.is_on() {
            return;
        }
        self.live.rub.since = None;
        self.sound.set_rubbing(false);
        self.let_go_of_rubbing();
    }

    /// Takes what the held keys have passed, and lets go of them. For when the playhead
    /// is about to stop or jump: what it jumps over is not rubbed out.
    pub(super) fn let_go_of_rubbing(&mut self) {
        let place = self.sound.position();
        let repeat = self.song().loop_range();
        for key in self.live.rub.keys.iter_mut().filter(|key| key.up.is_none()) {
            let ahead = place.map_or(0, |place| forward(key.tick, place, repeat));
            let ahead = if ahead > 0 && ahead <= repeat.length {
                ahead
            } else {
                0
            };
            key.up = Some(key.total + ahead);
        }
        self.rub_out();
    }

    /// Takes out of the song the notes that held keys have passed. Returns whether it changed.
    pub(super) fn rub_out(&mut self) -> bool {
        // A note must not go from under a drag.
        if !self.live.rub.is_busy() || self.is_dragging() {
            return false;
        }
        let place = self.sound.position();
        let repeat = self.history.song().loop_range();
        let mut changed = false;
        let mut keys = std::mem::take(&mut self.live.rub.keys);
        keys.retain_mut(|key| {
            let ticks = match key.up {
                Some(up) => up - key.total,
                None => {
                    let ahead = place.map_or(0, |place| forward(key.tick, place, repeat));
                    // Far ahead means that the playhead is in fact a little behind.
                    let is_behind = repeat.on && ahead > repeat.length / 2;
                    if is_behind { 0 } else { ahead - BEHIND }
                }
            };
            if ticks > 0 {
                let (places, tick) = passed(key.tick, ticks, repeat);
                (key.tick, key.total) = (tick, key.total + ticks);
                let song = self.history.song();
                // A locked clip is left alone, and does not stop the others from losing theirs.
                let (locked, commands): (Vec<_>, Vec<_>) =
                    removals(song, key.track, key.pitch, &places)
                        .into_iter()
                        .partition(|command| song.lock_on(command).is_some());
                let refused = locked.first().and_then(|command| song.lock_on(command));
                if let Some(refused) = refused {
                    self.note_message = self.locked_message(refused);
                }
                if !commands.is_empty()
                    && let Ok(step) = self.history.remove_in(key.step, &commands)
                {
                    key.step = Some(step);
                    changed = true;
                }
            }
            key.up.is_none()
        });
        self.live.rub.keys = keys;
        if changed {
            self.show_notes();
        }
        changed
    }

    /// The song stopped at this place since Play.
    pub(super) fn rubbing_stopped_at(&mut self, total: i64) {
        self.live.rub.release(Some(total));
    }

    /// When the engine starts again, nothing is held and it is not rubbing out.
    pub(super) fn forget_rubbing(&mut self) {
        if self.live.rub.is_on() {
            self.sound.set_rubbing(false);
        }
        self.live.rub.forget();
    }

    #[cfg(test)]
    pub(super) fn is_rubbing(&self) -> bool {
        self.live.rub.is_on()
    }
}
