//! What can be done with several clips at once. Each is one undo step.

use fq_model::{
    Clip, ClipId, ClipTimes, Command, Placed, PlacedSound, SoundClip, SoundTimes, TrackId, What,
    WhatSound,
};

use std::{path::Path, sync::Arc};

use super::dropping::TOO_MUCH_ON_TIMELINE;
use super::{
    tracks::{place_of_clip, places},
    *,
};
use crate::timeline::Origin;

/// A clip that was cut or copied.
#[derive(Clone)]
pub struct Copied {
    /// How many tracks below the top one of those copied.
    down: usize,
    /// Where it was.
    times: ClipTimes,
    content: Content,
    /// The file of a clip of sound, in case it is pasted into a song that does not have it.
    file: Option<Arc<Vec<u8>>>,
}

/// What a copied clip holds.
#[derive(Clone)]
enum Content {
    Notes(Box<Clip>),
    Sound(SoundClip),
}

const NO_ROOM_BELOW: &str = "There are not enough tracks below this one.";
const NOT_INSIDE: &str = "Put the cursor inside a clip to split it.";
const WRONG_KIND: &str = "Notes and sound cannot be on the same track.";
const NO_ROOM_AFTER: &str = "There is no room after these to copy them to.";

impl<O: Output> Studio<O> {
    /// Whether this is about the chosen clips and not notes, because the keyboard is on the
    /// timeline or the chosen track holds sound. While the box that finds actions is open, what counts is where the keyboard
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
        // A track of sound has no notes, so there is nothing else that these could mean.
        is_for_clips
            && (self.holds_sound() || focused.is_some_and(|id| self.tracks.list.is_timeline(id)))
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
                let all = all_clips(self.song());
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
        let clips = all_clips(song).into_iter();
        let was_there = |id| before.track_of(id).is_some();
        let mut all: Vec<_> = clips.filter(|id| !was_there(*id)).collect();
        if all.is_empty() {
            if chosen.len() < 2 {
                return;
            }
            all = chosen;
            all.retain(|id| song.track_of(*id).is_some());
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
                let content = if let Some(clip) = song.clip(id) {
                    Content::Notes(Box::new(clip.clone()))
                } else {
                    Content::Sound(song.sound_clip(id)?.clone())
                };
                Some((track, times, content, (!copy).then_some(id)))
            })
            .collect();
        // The one that showed, or its copy, goes on showing.
        let shown = moves
            .iter()
            .position(|(id, ..)| Some(*id) == self.tracks.clip);
        self.place_contents(items, shown.unwrap_or(0), Vec::new());
    }

    /// Puts these on their tracks, each moved or new, and cuts what is beneath, as one undo
    /// step. Then chooses them all, and shows the one at `shown`.
    fn place_contents(
        &mut self,
        items: Vec<(TrackId, ClipTimes, Content, Option<ClipId>)>,
        shown: usize,
        from: Vec<Origin>,
    ) {
        let places: Vec<_> = items
            .iter()
            .map(|(track, times, ..)| (*track, times.start))
            .collect();
        let (mut notes, mut sounds) = (Vec::new(), Vec::new());
        for (track, times, content, id) in items {
            match content {
                Content::Notes(clip) => {
                    let what = id.map_or(What::Copy(clip), What::Move);
                    notes.push(Placed { track, times, what });
                }
                Content::Sound(clip) => {
                    let what = id.map_or(WhatSound::Add(clip.sound), WhatSound::Move);
                    let times = SoundTimes {
                        start: times.start,
                        ..clip.times
                    };
                    sounds.push(PlacedSound { track, times, what });
                }
            }
        }
        let on = |track: TrackId| self.song().track(track).is_some_and(Track::is_sound);
        if notes.iter().any(|note| on(note.track)) || sounds.iter().any(|sound| !on(sound.track)) {
            self.note_message = Some(WRONG_KIND.into());
            return;
        }
        // Only a paste brings files that the song does not have.
        let new = sounds.iter().filter_map(|sound| match &sound.what {
            WhatSound::Add(file) => Some(file),
            _ => None,
        });
        if self.check_timeline(new, None).is_err() {
            self.note_message = Some(TOO_MUCH_ON_TIMELINE.into());
            return;
        }
        let commands = self.song().place_all(&notes, &sounds);
        if self.arrange(commands) {
            let song = self.song();
            let mut new: Vec<_> = places
                .iter()
                .filter_map(|(track, start)| {
                    let mut all = self::places(song, *track).into_iter();
                    all.find(|(_, times)| times.start == *start)
                        .map(|(id, _)| id)
                })
                .collect();
            // Copies come out from their originals when the song is next shown.
            let coming = new.iter().copied().zip(from).collect();
            self.tracks.list.timeline().expect_copies(coming);
            if shown < new.len() {
                new.swap(0, shown);
            }
            self.choose_new(new);
        }
    }

    /// Each chosen clip as it could be put somewhere else, with the track that it is on.
    fn chosen_content(&self, ids: &[ClipId]) -> Vec<(usize, ClipTimes, Content)> {
        let song = self.song();
        let tracks = song.tracks().enumerate();
        tracks
            .flat_map(|(place, (track_id, _))| {
                let chosen = places(song, track_id).into_iter();
                let chosen = chosen.filter(|(id, _)| ids.contains(id));
                chosen.filter_map(move |(id, times)| {
                    let content = match song.clip(id) {
                        Some(clip) => Content::Notes(Box::new(clip.clone())),
                        None => Content::Sound(song.sound_clip(id)?.clone()),
                    };
                    Some((place, times, content))
                })
            })
            .collect()
    }

    fn copy_clips(&mut self, ids: &[ClipId]) {
        let content = self.chosen_content(ids);
        let Some(top) = content.iter().map(|(place, ..)| *place).min() else {
            return;
        };
        let media = self.files.media();
        let copied = content.into_iter();
        self.copied = copied
            .map(|(place, times, content)| {
                let file = match &content {
                    Content::Sound(clip) => {
                        let read = media.as_ref().map(|media| media.read(&clip.sound.file));
                        read.and_then(Result::ok).map(Arc::new)
                    }
                    Content::Notes(_) => None,
                };
                Copied {
                    down: place - top,
                    times,
                    content,
                    file,
                }
            })
            .collect();
    }

    /// Puts copies here, each as far below the top track and after the first start as given.
    fn put(&mut self, copies: Vec<(usize, ClipTimes, Content)>, from: Vec<Origin>) {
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
        let items = copies
            .into_iter()
            .map(|(place, times, content)| (tracks[place], times, content, None))
            .collect();
        self.place_contents(items, 0, from);
    }

    /// Puts the first copied clip at the cursor, and the top one on the chosen track.
    fn paste_clips(&mut self) {
        let cursor = self.tracks.list.timeline().cursor();
        self.paste_clips_at(cursor, self.chosen_place());
    }

    /// The same, at this tick and on the track at this place.
    pub(super) fn paste_clips_at(&mut self, cursor: i64, top: usize) {
        self.keep_copied_files();
        let starts = self.copied.iter().map(|copied| copied.times.start);
        let Some(first) = starts.min() else {
            return;
        };
        let copies = self.copied.iter().map(|copied| {
            let start = cursor + (copied.times.start - first);
            let times = ClipTimes {
                start,
                ..copied.times
            };
            (top + copied.down, times, copied.content.clone())
        });
        let copies = copies.collect();
        // Where each one is that was copied, if it is still as it was.
        let song = self.song();
        let from = self.copied.iter().map(|copied| {
            let mut tracks = song.tracks().enumerate();
            tracks.find_map(|(place, (_, track))| {
                let found = match &copied.content {
                    Content::Notes(original) => track.clips().any(|(_, clip)| *clip == **original),
                    Content::Sound(original) => {
                        track.sound_clips().any(|(_, clip)| clip == original)
                    }
                };
                found.then_some((place, copied.times.start))
            })
        });
        let from = from.collect();
        self.put(copies, from);
    }

    /// Gives the song each file that the copied clips need and it does not have, as when
    /// they were copied from another song.
    fn keep_copied_files(&mut self) {
        let Some(media) = self.files.media() else {
            return;
        };
        for copied in &self.copied {
            if let (Content::Sound(clip), Some(bytes)) = (&copied.content, &copied.file)
                && !media.has(&clip.sound.file)
            {
                let ending = Path::new(&clip.sound.file).extension();
                let ending = ending.and_then(|ending| ending.to_str()).unwrap_or("wav");
                if let Err(error) = media.add(bytes, ending) {
                    let name = &clip.sound.name;
                    self.note_message = Some(format!("“{name}” could not be kept: {error}."));
                }
            }
        }
    }

    /// Copies the chosen clips to straight after themselves.
    fn duplicate_clips(&mut self, ids: &[ClipId]) {
        let content = self.chosen_content(ids);
        let first = content.iter().map(|(_, times, _)| times.start).min();
        let last = content.iter().map(|(_, times, _)| times.end()).max();
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        // A clip of sound ends where its sound does, which can be between two lines.
        let line = self.tracks.list.timeline().grid().ticks();
        let by = (last - first + line - 1) / line * line;
        if last + by > Song::LONGEST {
            self.note_message = Some(NO_ROOM_AFTER.into());
            return;
        }
        let copies = content.into_iter().map(|(place, times, content)| {
            let start = times.start + by;
            (place, ClipTimes { start, ..times }, content)
        });
        let copies: Vec<(usize, ClipTimes, Content)> = copies.collect();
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
        // What each second half has, and how much of it shows.
        let mut hidden = Vec::new();
        let sounds: Vec<_> = ids
            .iter()
            .filter_map(|id| {
                let clip = song.sound_clip(*id)?;
                let place = place_of_clip(song, *id)?;
                let per_tick = song.tempo().samples_per_tick(clip.sound.sample_rate.into());
                let passed = ((cursor - place.start) as f64 * per_tick).round() as i64;
                let shortest = SoundTimes::SHORTEST as i64;
                let inside = shortest..=clip.times.length as i64 - shortest;
                if cursor >= place.end() || !inside.contains(&passed) {
                    return None;
                }
                let full = SoundTimes {
                    start: cursor,
                    from: clip.times.after(passed, clip.sound.frames),
                    length: clip.times.length - passed as u64,
                    ..clip.times
                };
                // Only the part that shows may trim what comes after.
                let times = shown(full, place.end(), per_tick, clip.sound.frames);
                hidden.push((times, full));
                // Putting the second half on top of the clip trims it to the first.
                Some(PlacedSound {
                    track: song.track_of(*id)?,
                    times,
                    what: WhatSound::Add(clip.sound.clone()),
                })
            })
            .collect();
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
        if items.is_empty() && sounds.is_empty() {
            self.note_message = Some(NOT_INSIDE.into());
            return;
        }
        let mut commands = song.place_all(&items, &sounds);
        for command in commands.iter_mut().flatten() {
            if let Command::AddSoundClip(_, _, clip) = command
                && let Some(&(_, full)) = hidden.iter().find(|(shown, _)| *shown == clip.times)
            {
                clip.times = full;
            }
        }
        if self.arrange(commands) {
            self.show_song();
        }
    }
}

/// These times, cut off at `until`, which is where the clip is hidden by the next one.
pub(super) fn shown(times: SoundTimes, until: i64, per_tick: f64, frames: u64) -> SoundTimes {
    let samples = ((until - times.start) as f64 * per_tick) as u64;
    SoundTimes {
        length: times
            .length
            .min(samples.max(SoundTimes::SHORTEST.min(frames))),
        ..times
    }
}

/// Every clip of the song, track by track.
fn all_clips(song: &Song) -> Vec<ClipId> {
    let tracks = song.tracks();
    let clips = tracks.flat_map(|(id, _)| places(song, id));
    clips.map(|(id, _)| id).collect()
}
