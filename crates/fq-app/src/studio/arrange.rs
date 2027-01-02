//! What can be done with several clips at once. Each is one undo step.

use fq_model::{Clip, ClipId, ClipTimes, Command, Placed, TrackId, What};

use super::*;
use crate::timeline::Origin;

/// A clip that was cut or copied.
#[derive(Clone)]
pub struct Copied {
    /// How many tracks below the top one of those copied.
    down: usize,
    clip: Clip,
}

const NO_ROOM_BELOW: &str = "There are not enough tracks below this one.";
const NOT_INSIDE: &str = "Put the cursor inside a clip to split it.";
const NO_ROOM_AFTER: &str = "There is no room after these to copy them to.";

impl<O: Output> Studio<O> {
    /// Whether this is about the chosen clips and not notes, because the keyboard is on the
    /// timeline. While the box that finds actions is open, what counts is where the keyboard
    /// was.
    pub(super) fn acts_on_clips(&mut self, action: ActionId) -> bool {
        let focused = if self.shell().is_finder_open() {
            self.finding.back
        } else {
            self.tree.focused()
        };
        let is_for_clips = matches!(
            action,
            ActionId::Note(
                NoteAction::ChooseAll
                    | NoteAction::Cut
                    | NoteAction::Copy
                    | NoteAction::Paste
                    | NoteAction::Duplicate
                    | NoteAction::Delete
            )
        );
        is_for_clips && focused.is_some_and(|id| self.tracks.list.is_timeline(id))
    }

    /// Whether it can be done now, and if not, why.
    pub(super) fn can_arrange(&mut self, action: NoteAction) -> (bool, &'static str) {
        match action {
            NoteAction::ChooseAll => (true, ""),
            NoteAction::Paste => (!self.copied.is_empty(), "Copy a clip first."),
            _ => {
                let chosen = self.tracks.list.timeline().selection();
                (!chosen.is_empty(), "Choose a clip first.")
            }
        }
    }

    pub(super) fn clip_action(&mut self, action: NoteAction, text: &mut TextSystem) {
        self.cancel_drag(text);
        let chosen = self.tracks.list.timeline().selection();
        match action {
            NoteAction::ChooseAll => {
                let tracks = self.song().tracks();
                let all = tracks.flat_map(|(_, track)| track.clips().map(|(id, _)| id));
                let all: Vec<_> = all.collect();
                let primary = self.tracks.clip.or_else(|| all.first().copied());
                self.select_clips(primary, all, text);
            }
            NoteAction::Copy => self.copy_clips(&chosen),
            NoteAction::Cut => {
                self.copy_clips(&chosen);
                self.remove_clips(&chosen);
            }
            NoteAction::Paste => self.paste_clips(),
            NoteAction::Duplicate => self.duplicate_clips(&chosen),
            _ => self.remove_clips(&chosen),
        }
    }

    /// Chooses these clips, and shows the notes of `primary`.
    pub(super) fn select_clips(
        &mut self,
        primary: Option<ClipId>,
        others: Vec<ClipId>,
        text: &mut TextSystem,
    ) {
        let track = primary.and_then(|id| self.song().track_of(id));
        let track = track.unwrap_or(self.tracks.chosen);
        self.choose_clip(track, primary, text);
        self.tracks.reveal = false;
        self.tracks.list.timeline().set_others(others);
    }

    /// After undo or redo: the clips that came back are chosen. Otherwise those that were
    /// stay so.
    pub(super) fn choose_again(&mut self, before: &Song, chosen: Vec<ClipId>) {
        let song = self.history.song();
        let tracks = song.tracks();
        let clips = tracks.flat_map(|(_, track)| track.clips().map(|(id, _)| id));
        let mut all: Vec<_> = clips.filter(|id| before.clip(*id).is_none()).collect();
        if all.is_empty() {
            if chosen.len() < 2 {
                return;
            }
            all = chosen;
            all.retain(|id| song.clip(*id).is_some());
        }
        let primary = self.tracks.clip.filter(|id| all.contains(id));
        let Some(primary) = primary.or_else(|| all.first().copied()) else {
            return;
        };
        if let Some(track) = song.track_of(primary) {
            self.tracks.chosen = track;
            self.tracks.clip = Some(primary);
            self.show_song();
            self.tracks.list.timeline().set_others(all);
        }
    }

    /// Applies these as one undo step. A held key carries on with the same step. Says why if a
    /// limit refuses them.
    fn arrange(&mut self, commands: Result<Vec<Command>, EditError>) -> bool {
        let done = commands.and_then(|commands| {
            if commands.is_empty() {
                return Ok(false);
            }
            let step = self.history.apply_to(self.clip_step, &commands)?;
            self.clip_step = Some(step);
            Ok(true)
        });
        match done {
            Ok(done) => done,
            Err(error) => {
                self.note_message = Some(format!("That was not done, because {error}."));
                false
            }
        }
    }

    /// Chooses what was just put in the song, and shows the notes of the first.
    fn choose_new(&mut self, ids: Vec<ClipId>) {
        let Some(&primary) = ids.first() else { return };
        if let Some(track) = self.song().track_of(primary) {
            self.tracks.chosen = track;
            self.tracks.clip = Some(primary);
            self.show_song();
            self.tracks.list.timeline().set_others(ids);
        }
    }

    /// The ids that [`Song::place`] gives to what it adds, in order.
    fn new_ids(&self, count: usize) -> Vec<ClipId> {
        let first = self.song().new_clip_id().number();
        (first..).take(count).map(ClipId::new).collect()
    }

    pub(super) fn remove_clips(&mut self, ids: &[ClipId]) {
        let remove = ids.iter().map(|id| Command::RemoveClip(*id)).collect();
        let before = self.song().clone();
        if self.arrange(Ok(remove)) {
            self.choose_after(&before);
            self.show_song();
        }
    }

    pub(super) fn move_clips(&mut self, moves: &[(ClipId, TrackId, ClipTimes)], copy: bool) {
        let song = self.history.song();
        let items: Vec<_> = moves
            .iter()
            .filter_map(|&(id, track, times)| {
                let what = if copy {
                    What::Copy(Box::new(song.clip(id)?.clone()))
                } else {
                    What::Move(id)
                };
                Some(Placed { track, times, what })
            })
            .collect();
        let new = if copy {
            self.new_ids(items.len())
        } else {
            moves.iter().map(|(id, ..)| *id).collect()
        };
        // The one that showed, or its copy, goes on showing.
        let shown = moves
            .iter()
            .position(|(id, ..)| Some(*id) == self.tracks.clip);
        let commands = self.song().place(&items);
        if self.arrange(commands) {
            let mut new = new;
            if let Some(at) = shown {
                new.swap(0, at);
            }
            self.choose_new(new);
        }
    }

    /// Each chosen clip as it could be put somewhere else, with the track that it is on.
    fn chosen_content(&self, ids: &[ClipId]) -> Vec<(usize, ClipTimes, Clip)> {
        let song = self.song();
        let tracks = song.tracks().enumerate();
        tracks
            .flat_map(|(place, (_, track))| {
                let chosen = track.clips().filter(|(id, _)| ids.contains(id));
                chosen.map(move |(_, clip)| (place, clip.times(), clip.clone()))
            })
            .collect()
    }

    fn copy_clips(&mut self, ids: &[ClipId]) {
        let content = self.chosen_content(ids);
        let Some(top) = content.iter().map(|(place, ..)| *place).min() else {
            return;
        };
        let copied = content.into_iter();
        self.copied = copied
            .map(|(place, _, clip)| Copied {
                down: place - top,
                clip,
            })
            .collect();
    }

    /// Puts copies here, each as far below the top track and after the first start as given.
    fn put(&mut self, copies: Vec<(usize, ClipTimes, Clip)>, from: Vec<Origin>) {
        let tracks: Vec<TrackId> = self.song().tracks().map(|(id, _)| id).collect();
        if copies.iter().any(|(place, ..)| *place >= tracks.len()) {
            self.note_message = Some(NO_ROOM_BELOW.into());
            return;
        }
        // A copy comes from another row only if that is on screen. Otherwise it fades in.
        let list = &self.tracks.list;
        let from = copies.iter().zip(from).map(|((to, ..), from)| {
            from.filter(|(place, _)| place == to || list.shows_row(&self.tree, *place))
        });
        let from: Vec<Origin> = from.collect();
        let items: Vec<_> = copies
            .into_iter()
            .map(|(place, times, clip)| Placed {
                track: tracks[place],
                times,
                what: What::Copy(Box::new(clip)),
            })
            .collect();
        let new = self.new_ids(items.len());
        let commands = self.song().place(&items);
        if self.arrange(commands) {
            let coming = new.iter().copied().zip(from).collect();
            self.tracks.list.timeline().expect_copies(coming);
            self.choose_new(new);
        }
    }

    /// Puts the first copied clip at the cursor, and the top one on the chosen track.
    fn paste_clips(&mut self) {
        let cursor = self.tracks.list.timeline().cursor();
        self.paste_clips_at(cursor, self.chosen_place());
    }

    /// The same, at this tick and on the track at this place.
    pub(super) fn paste_clips_at(&mut self, cursor: i64, top: usize) {
        let starts = self.copied.iter().map(|copied| copied.clip.times().start);
        let Some(first) = starts.min() else {
            return;
        };
        let copies = self.copied.iter().map(|copied| {
            let times = copied.clip.times();
            let start = cursor + (times.start - first);
            let times = ClipTimes { start, ..times };
            (top + copied.down, times, copied.clip.clone())
        });
        let copies = copies.collect();
        // Where each one is that was copied, if it is still as it was.
        let song = self.song();
        let from = self.copied.iter().map(|copied| {
            let mut tracks = song.tracks().enumerate();
            tracks.find_map(|(place, (_, track))| {
                let mut clips = track.clips();
                let found = clips.any(|(_, clip)| *clip == copied.clip);
                found.then(|| (place, copied.clip.times().start))
            })
        });
        let from = from.collect();
        self.put(copies, from);
    }

    /// Copies the chosen clips to straight after themselves.
    fn duplicate_clips(&mut self, ids: &[ClipId]) {
        let content = self.chosen_content(ids);
        let first = content.iter().map(|(_, times, _)| times.start).min();
        let last = content.iter().map(|(_, times, _)| times.end()).max();
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        let line = self.tracks.list.timeline().grid().ticks();
        let by = (last - first + line - 1) / line * line;
        if last + by > Song::LONGEST {
            self.note_message = Some(NO_ROOM_AFTER.into());
            return;
        }
        let copies = content.into_iter().map(|(place, times, clip)| {
            let start = times.start + by;
            (place, ClipTimes { start, ..times }, clip)
        });
        let copies: Vec<(usize, ClipTimes, Clip)> = copies.collect();
        let from = copies
            .iter()
            .map(|(place, times, _)| Some((*place, times.start - by)));
        let from = from.collect();
        self.put(copies, from);
    }

    /// Cuts each of these in two at the cursor. Both halves keep all of the notes and movements.
    pub(super) fn split_clips(&mut self, ids: &[ClipId]) {
        let cursor = self.tracks.list.timeline().cursor();
        self.split_clips_at(ids, cursor);
    }

    /// The same, at this tick.
    pub(super) fn split_clips_at(&mut self, ids: &[ClipId], cursor: i64) {
        let song = self.history.song();
        let items: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                let clip = song.clip(*id)?;
                let times = clip.times();
                let inside = times.start + ClipTimes::SHORTEST..=times.end() - ClipTimes::SHORTEST;
                if !inside.contains(&cursor) {
                    return None;
                }
                // Putting the second half on top of the clip trims it to the first.
                Some(Placed {
                    track: song.track_of(*id)?,
                    times: times.with_edges(cursor, times.end())?,
                    what: What::Copy(Box::new(clip.clone())),
                })
            })
            .collect();
        if items.is_empty() {
            self.note_message = Some(NOT_INSIDE.into());
            return;
        }
        let commands = song.place(&items);
        if self.arrange(commands) {
            self.show_song();
        }
    }
}
