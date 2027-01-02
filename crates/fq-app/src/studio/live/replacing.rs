//! Recording over old notes: from the first new note on, the old notes of the track go as the
//! playhead passes them. The engine leaves them out of the sound meanwhile.

use std::{collections::HashSet, ops::Range};

use fq_engine::player::{LiveAction, LiveNote, Place};
use fq_model::{Command, Note, NoteId, Song, TrackId};
use fq_time::TICKS_PER_SIXTEENTH;

use super::*;
use crate::studio::rubbing::{forward, passed, removals};

/// Notes closer together than this were meant to be at the same time.
const SAME_TIME: i64 = TICKS_PER_SIXTEENTH / 2;

/// A track on which a new note has been played.
struct Passing {
    track: TrackId,
    /// The old notes before this place in the song are gone.
    tick: i64,
    /// The same place in ticks since Play.
    total: i64,
    /// Where the playhead was at the last look, in the song and in ticks since Play. Notes
    /// can wait to be removed, so this goes on ahead of the two above.
    seen: (i64, i64),
    /// Where the first new note was.
    from: i64,
    /// The undo step that takes what goes here.
    pass: Pass,
    /// The take has a set length, so it ends here, in ticks since Play.
    end: Option<i64>,
    /// What started before the first new note is still to be cut short.
    fresh: bool,
}

#[derive(Default)]
pub(super) struct Replacing {
    /// The notes that were in the song when Record was pressed, while it is replacing them.
    old: Option<HashSet<NoteId>>,
    tracks: Vec<Passing>,
    /// Recording has stopped, and some notes wait for a key to come up before they go.
    ending: bool,
}

impl Replacing {
    pub(super) fn is_on(&self) -> bool {
        self.old.is_some() && !self.ending
    }

    pub(super) fn forget(&mut self) {
        *self = Self::default();
    }

    /// The song stopped or jumped, so the next note starts again. A recording that has
    /// stopped already keeps what it still has to remove.
    pub(super) fn interrupt(&mut self) {
        if !self.ending {
            self.tracks.clear();
        }
    }

    fn is_old(&self, id: NoteId) -> bool {
        self.old.as_ref().is_some_and(|old| old.contains(&id))
    }
}

/// The commands that end the old notes which start before `tick` and sound past it.
fn cut_short(song: &Song, track: TrackId, tick: i64, old: &Replacing) -> Vec<Command> {
    let mut commands = Vec::new();
    let clips = song.track(track).into_iter().flat_map(|t| t.clips());
    for (_, clip) in clips {
        let times = clip.times();
        for (id, heard) in clip.heard_notes() {
            if !old.is_old(id)
                || !times.passes().any(|pass| {
                    let at = pass.at + (heard.start - pass.content.start);
                    pass.content.contains(&heard.start)
                        && at < tick - SAME_TIME
                        && at + heard.length > tick
                })
            {
                continue;
            }
            let Some((_, note)) = clip.notes().find(|(other, _)| *other == id) else {
                continue;
            };
            let at = times.passes().find_map(|pass| {
                let at = pass.at + (heard.start - pass.content.start);
                (pass.content.contains(&heard.start) && at < tick && at + heard.length > tick)
                    .then_some(at)
            });
            if let Some(at) = at {
                let length = tick - at;
                commands.push(Command::ChangeNote(id, Note { length, ..note }));
            }
        }
    }
    commands
}

impl<O: Output> Studio<O> {
    /// Record was pressed with "replace" chosen.
    pub(super) fn start_replacing(&mut self) {
        let old = self.history.song().notes().map(|(id, _)| id).collect();
        self.live.replacing = Replacing {
            old: Some(old),
            tracks: Vec::new(),
            ending: false,
        };
    }

    /// Takes in a note that was played. The first one that is recorded on a track is where
    /// its old notes start to go.
    pub(super) fn replace_from(&mut self, track: TrackId, note: LiveNote, place: Option<Place>) {
        let (LiveAction::Start { .. }, Some(place)) = (note.action, place) else {
            return;
        };
        let replacing = &self.live.replacing;
        if !replacing.is_on() || replacing.tracks.iter().any(|t| t.track == track) {
            return;
        }
        let total = place.total.max(0);
        let (tick, pass, end) = match self.live.set_window(place) {
            Some((pass, window)) => {
                let tick = place.tick.max(window.start);
                (tick, pass, Some(total + (window.end - tick).max(0)))
            }
            None if self.live.is_set_take() => return,
            None if self.live.recorder.takes(note.time_nanos, Some(place)) => {
                let pass = Pass {
                    run: self.live.run,
                    pass: place.pass,
                };
                (place.tick, pass, None)
            }
            None => return,
        };
        self.live.replacing.tracks.push(Passing {
            track,
            tick,
            total,
            seen: (tick, total),
            from: total,
            pass,
            end,
            fresh: true,
        });
    }

    /// The song stopped at this place since Play. Nothing changes for a recording that stopped
    /// before it did.
    pub(super) fn replacing_stopped_at(&mut self, total: i64) {
        if !self.live.replacing.ending {
            self.replace_passed(Some(total), true);
            self.live.replacing.interrupt();
        }
    }

    /// Takes out the old notes that the playhead has passed, up to `total` ticks since Play,
    /// or else to where it is. `last` means that there is no later time, so nothing waits.
    /// Returns whether the song changed.
    pub(super) fn replace_passed(&mut self, total: Option<i64>, last: bool) -> bool {
        if self.live.replacing.tracks.is_empty() {
            return false;
        }
        // A note must not go from under a drag. A click on the button that stops recording
        // still counts as pressed, so at the last time this asks what drags.
        let dragging = match last {
            true => self.roll().is_dragging() || self.tracks.list.timeline().is_dragging(),
            false => self.is_dragging(),
        };
        if dragging {
            return false;
        }
        let place = self.sound.position();
        let repeat = self.history.song().loop_range();
        let mut changed = false;
        let mut tracks = std::mem::take(&mut self.live.replacing.tracks);
        for passing in &mut tracks {
            if std::mem::take(&mut passing.fresh) {
                let song = self.history.song();
                let old = &self.live.replacing;
                let mut commands = cut_short(song, passing.track, passing.tick, old);
                // One that was meant to be where the new one is goes too.
                let just = passing.tick - SAME_TIME..passing.tick;
                commands.extend(self.old_removals(passing.track, std::slice::from_ref(&just)));
                changed |= self.replace_with(passing.pass, &commands);
            }
            if let Some(place) = place.filter(|_| !self.live.replacing.ending) {
                let ahead = forward(passing.seen.0, place, repeat);
                // Far ahead means that the playhead is in fact a little behind.
                if ahead > 0 && !(repeat.on && ahead > repeat.length / 2) {
                    passing.seen = (place, passing.seen.1 + ahead);
                }
            }
            let end = total.unwrap_or(passing.seen.1);
            // Once round the loop, only new notes are left.
            let once = repeat.on.then(|| passing.from + repeat.length);
            let end = end.min(passing.end.or(once).unwrap_or(i64::MAX));
            // The next time round is a new undo step, so it waits until every note of the one
            // before is in the song.
            while end > passing.total && (last || !self.waits_for_notes(passing.pass)) {
                // One time round at a go.
                let loop_end = repeat.start + repeat.length;
                let mut ticks = end - passing.total;
                if repeat.on && passing.tick < loop_end {
                    ticks = ticks.min(loop_end - passing.tick);
                }
                let (places, tick) = passed(passing.tick, ticks, repeat);
                let round = repeat.on && passing.tick + ticks == loop_end;
                let commands = self.old_removals(passing.track, &places);
                changed |= self.replace_with(passing.pass, &commands);
                if round && passing.end.is_none() {
                    passing.pass.pass += 1;
                }
                (passing.tick, passing.total) = (tick, passing.total + ticks);
            }
        }
        self.live.replacing.tracks = tracks;
        if changed {
            self.show_notes();
        }
        changed
    }

    /// Whether a note from before this time round is still to be added.
    fn waits_for_notes(&self, pass: Pass) -> bool {
        let finished = self.live.finished.iter();
        let earlier = |other: Pass| other.run == pass.run && other.pass < pass.pass;
        finished.map(|(other, _)| *other).any(earlier) || self.live.recorder.holds_before(pass.pass)
    }

    fn old_removals(&self, track: TrackId, places: &[Range<i64>]) -> Vec<Command> {
        let old = &self.live.replacing;
        removals(self.history.song(), track, |id, _| old.is_old(id), places)
    }

    fn replace_with(&mut self, pass: Pass, commands: &[Command]) -> bool {
        !commands.is_empty() && self.apply_recorded(pass, commands).is_ok()
    }

    /// Takes out an old note that a new one is about to be added on top of. Otherwise the new
    /// one would be taken for the old one played again, and left out.
    pub(super) fn replace_same(&mut self, pass: Pass, note: &RecordedNote) {
        let near = note.start - SAME_TIME + 1..note.start + SAME_TIME;
        let old = &self.live.replacing;
        if old.old.is_none() {
            return;
        }
        let commands = removals(
            self.history.song(),
            note.track,
            |id, pitch| pitch == note.pitch && old.is_old(id),
            std::slice::from_ref(&near),
        );
        self.replace_with(pass, &commands);
    }

    /// Recording is over. What is left of the time round of a key that is still down goes at
    /// once. Later times round go when its note is in, so that each stays one undo step.
    pub(super) fn stop_replacing(&mut self) {
        self.replace_passed(None, false);
        self.sound.set_replacing(false);
        let tracks = &self.live.replacing.tracks;
        if tracks.iter().any(|t| self.waits_for_notes(t.pass)) {
            self.live.replacing.ending = true;
        } else {
            self.replace_passed(None, true);
            self.live.replacing.forget();
        }
    }

    /// Finishes a recording that has stopped, once nothing is waited for. `at_once` does not
    /// wait. Returns whether the song changed.
    pub(super) fn end_replacing(&mut self, at_once: bool) -> bool {
        if !self.live.replacing.ending {
            return false;
        }
        let tracks = &self.live.replacing.tracks;
        if !at_once && tracks.iter().any(|t| self.waits_for_notes(t.pass)) {
            return false;
        }
        let changed = self.replace_passed(None, true);
        self.live.replacing.forget();
        changed
    }
}
