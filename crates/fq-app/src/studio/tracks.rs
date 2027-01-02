//! Choosing, adding and changing tracks.

use crate::part_export::Held;
use fq_devices::drum_kit;
use fq_format::SongId;

use crate::muted_file;
use fq_model::{
    Clip, ClipId, ClipTimes, LoopRange, Placed, PlacedSound, SoundTimes, Track, TrackId, TrackInfo,
    What, WhatSound,
};
use fq_time::{bar_at, bar_start};

use super::*;
use crate::{
    rack,
    row_height::{self, Height},
    timeline,
    track_list::{Choice, Request as Asked, TrackList, place_of, typed_name, volume_text},
};

pub struct Tracks {
    pub list: TrackList,
    /// Which one the panel shows, and live notes and previews play on. It is not part of
    /// the song, so it is neither saved nor undone.
    pub chosen: TrackId,
    /// The clip on it whose notes show, if any. This is not part of the song either.
    pub clip: Option<ClipId>,
    renaming: Option<Renaming>,
    /// Scroll to the chosen one after the next layout.
    pub reveal: bool,
    /// Gets the keyboard after the next layout.
    pub to_focus: Option<WidgetId>,
    /// The chosen clips get the keyboard after the next layout, and nothing scrolls.
    pub(super) focus_timeline: bool,
    /// The volume was the last thing to change, so a double click joins its undo step.
    volume_changed: bool,
    /// The song whose row heights show, which Save As can change.
    pub(super) heights_song: SongId,
}

struct Renaming {
    track: TrackId,
    /// The field has had the keyboard, so it is over when that goes elsewhere.
    focused: bool,
}

impl Tracks {
    pub fn new(list: TrackList, song: &Song, first: TrackId, id: SongId) -> Self {
        Self {
            heights_song: id,
            list,
            chosen: first,
            clip: clip_at(song, first, 0),
            renaming: None,
            reveal: false,
            to_focus: None,
            focus_timeline: false,
            volume_changed: false,
        }
    }

    /// Whether this press is the second of a double click on a volume.
    pub fn joins_volume(&self, event: &Event) -> bool {
        matches!(event, Event::PointerDown { clicks: 2, .. }) && self.volume_changed
    }

    /// A click that a double click may follow changed a volume or a pan.
    pub fn volume_changed(&mut self) {
        self.volume_changed = true;
    }

    pub fn end_volume(&mut self) {
        self.volume_changed = false;
    }

    /// Whether the step for a volume stays open for a double click.
    pub fn keeps_step(&self) -> bool {
        self.volume_changed
    }
}

/// The name for a copy: with the first number from 2 that no track has, in place of any
/// number that it ended with.
fn copy_name(song: &Song, name: &str) -> String {
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = match stem.strip_suffix(' ') {
        Some(stem) if stem.len() + 1 < name.len() => stem,
        _ => name,
    };
    let numbered = (2..).map(|number| numbered(stem, number));
    let is_free = |name: &String| song.tracks().all(|(_, track)| track.info().name != *name);
    let mut free = numbered.filter(is_free);
    free.next().expect("there are always more numbers")
}

/// The name with a number after it, cut so that both fit.
pub(super) fn numbered(name: &str, number: u64) -> String {
    let number = format!(" {number}");
    let room = TrackInfo::MOST_NAME - number.len();
    let start: String = name.chars().take(room).collect();
    format!("{}{number}", start.trim_end())
}

/// This name, or with the first number from 2 that no track has.
pub(super) fn free_name(song: &Song, name: &str) -> String {
    let numbered = (2..).map(|number| numbered(name, number));
    let mut names = std::iter::once(name.to_owned()).chain(numbered);
    let is_free = |name: &String| song.tracks().all(|(_, track)| track.info().name != *name);
    names.find(is_free).expect("there are always more numbers")
}

/// The clip of a track that plays at this tick.
fn clip_at(song: &Song, track: TrackId, tick: i64) -> Option<ClipId> {
    let mut clips = places(song, track).into_iter();
    let plays = |times: ClipTimes| (times.start..times.end()).contains(&tick);
    clips.find(|(_, times)| plays(*times)).map(|(id, _)| id)
}

/// Each clip of a track, of notes or of sound, and where it is.
pub(super) fn places(song: &Song, track: TrackId) -> Vec<(ClipId, ClipTimes)> {
    let Some(track) = song.track(track) else {
        return Vec::new();
    };
    let notes = track.clips().map(|(id, clip)| (id, clip.times()));
    let sounds = track.sound_places(song.tempo());
    let sounds = sounds.map(|(id, _, place)| {
        let times = ClipTimes::new(place.start, place.end - place.start);
        (id, times)
    });
    notes.chain(sounds).collect()
}

/// Where a clip of either kind is.
pub(super) fn place_of_clip(song: &Song, id: ClipId) -> Option<ClipTimes> {
    let mut all = places(song, song.track_of(id)?).into_iter();
    all.find(|(other, _)| *other == id).map(|(_, times)| times)
}

/// Whether a clip is not what it was.
fn has_changed(before: &Song, song: &Song, id: ClipId) -> bool {
    before.clip(id) != song.clip(id) || before.sound_clip(id) != song.sound_clip(id)
}

/// The clip of a track that is nearest to these times.
fn nearest_clip(song: &Song, track: TrackId, times: ClipTimes) -> Option<ClipId> {
    let away = |other: ClipTimes| (other.start - times.end()).max(times.start - other.end());
    let clips = places(song, track).into_iter();
    let nearest =
        clips.min_by_key(|(_, other)| (away(*other).max(0), (other.start - times.start).abs()));
    nearest.map(|(id, _)| id)
}

fn first(song: &Song) -> TrackId {
    let first = song.tracks().next();
    first.expect("a song has at least one track").0
}

impl<O: Output> Studio<O> {
    /// Folds the row at this place or makes it tall, or every row with `all`. It is how
    /// the song is viewed, so it is not an edit.
    pub(super) fn set_height(
        &mut self,
        place: usize,
        height: Height,
        all: bool,
        text: &mut TextSystem,
    ) {
        self.cancel_drag(text);
        let mut heights = self.tracks.list.timeline().heights().clone();
        for (at, (id, _)) in self.history.song().tracks().enumerate() {
            if all || at == place {
                heights.insert(id, height);
            }
        }
        heights.retain(|_, height| *height != Height::Normal);
        self.tracks.list.set_heights(&mut self.tree, heights, place);
        self.save_heights();
    }

    /// Shows the rows as they were left for the song that is open now.
    pub(super) fn load_heights(&mut self) {
        let song = self.files.song_id();
        self.tracks.heights_song = song;
        let mut heights = row_height::load(self.folder.as_deref(), song);
        // A track that was never saved leaves its number to the next one.
        let tracks = self.history.song();
        let all = heights.len();
        heights.retain(|id, _| tracks.track(*id).is_some());
        if heights.len() < all {
            row_height::save(self.folder.as_deref(), song, &heights);
        }
        self.tracks.list.timeline().set_heights(heights);
    }

    fn save_heights(&mut self) {
        self.tracks.heights_song = self.files.song_id();
        let timeline = self.tracks.list.timeline();
        let (folder, song) = (self.folder.as_deref(), self.tracks.heights_song);
        row_height::save(folder, song, timeline.heights());
    }

    /// Save As makes another song of the same music, which is viewed the same way.
    pub(super) fn keep_heights(&mut self) {
        if self.tracks.heights_song != self.files.song_id() {
            let old = self.tracks.heights_song.to_string();
            if self.unmentioned.contains(&old) {
                let new = self.files.song_id().to_string();
                muted_file::set(&mut self.unmentioned, &new, true);
                muted_file::save(self.folder.as_deref(), &self.unmentioned);
            }
            self.save_heights();
        }
    }

    /// Does what the list of tracks asks for. Without an `event`, the box that finds actions
    /// asks, and the keyboard stays where it was unless there is something to type.
    pub(super) fn change_tracks(
        &mut self,
        asked: Asked,
        event: Option<&Event>,
        text: &mut TextSystem,
    ) {
        match asked {
            Asked::NextHeight(place) => {
                let points = self.tracks.list.timeline().span(place).1;
                let now = [Height::Folded, Height::Normal, Height::Tall]
                    .into_iter()
                    .find(|height| height.points() == points);
                let next = now.unwrap_or_default().next();
                let all = self.tracks.list.option_held(&self.tree, place);
                self.set_height(place, next, all, text);
            }
            Asked::DragOut(place) => {
                if let Some(id) = self.track_at(place) {
                    self.drag_out(Held::Track(id));
                }
            }
            Asked::Open(place) => {
                self.choose_place(place, text);
                self.tracks.reveal = false;
                let track = self.song().track(self.tracks.chosen);
                let has_notes = track.is_some_and(|track| {
                    let mut clips = track.clips();
                    clips.any(|(_, clip)| clip.notes().next().is_some())
                });
                if !self.shows_mixer() {
                    self.reveal_panel(if has_notes { SOUND } else { NOTES }, false);
                }
            }
            Asked::Choose(place) => self.choose_place(place, text),
            Asked::Step(by) => {
                let last = self.song().tracks().count() - 1;
                let place = self.chosen_place().saturating_add_signed(by).min(last);
                self.choose_place(place, text);
                let focused = self.tree.focused();
                let next = focused.and_then(|id| self.tracks.list.counterpart(id, place));
                self.tracks.to_focus = next;
            }
            Asked::Rename(place) => self.start_renaming(place, text),
            Asked::Renamed { keep } => {
                if !matches!(event, Some(Event::KeyDown { repeat: true, .. })) {
                    let other = self.is_renaming_another();
                    self.finish_renaming(keep);
                    self.leave_name(other);
                }
            }
            Asked::Mute(place) => {
                // Without an event it was a shortcut or Find, where Option means nothing.
                let option = event.is_some() && self.option_held;
                self.press_mute(place, option);
                if let Some(event) = event {
                    self.free_space(event, text);
                }
            }
            Asked::ClearSolo => {
                self.clear_solo();
                if let Some(event) = event {
                    self.free_space(event, text);
                }
            }
            Asked::ClearMutes => {
                self.clear_mutes();
                if let Some(event) = event {
                    self.free_space(event, text);
                }
            }
            Asked::Volume(place, volume_db) => self.set_volume(place, volume_db),
            Asked::ResetVolume(place) => self.set_volume(place, 0.0),
            Asked::Menu(place, choice) => self.do_choice(place, choice, event, text),
            Asked::Add(kind) => self.add_track(kind, text),
            Asked::AddSound | Asked::AddPlayed => {
                if matches!(asked, Asked::AddSound) {
                    self.put_chosen_files();
                } else {
                    self.files.ask_for_sounds(None, true);
                }
                if let Some(event) = event {
                    self.free_space(event, text);
                }
            }
        }
    }

    fn do_choice(
        &mut self,
        place: usize,
        choice: Choice,
        event: Option<&Event>,
        text: &mut TextSystem,
    ) {
        self.choose_place(place, text);
        if choice == Choice::Rename {
            return self.start_renaming(place, text);
        }
        if choice == Choice::PlayedBy {
            return self.open_played_by(self.tracks.chosen);
        }
        if !self.change_order(self.tracks.chosen, place, choice, text) {
            return;
        }
        self.tracks.reveal = true;
        let Some(event) = event else { return };
        let [name, _, _, menu, _] = self.tracks.list.controls(self.chosen_place());
        // The keyboard stays with the track that moved.
        let next = if choice == Choice::Delete { name } else { menu };
        self.tracks.to_focus = matches!(event, Event::KeyDown { .. }).then_some(next);
        self.free_space(event, text);
    }

    /// Moves or deletes a track, whichever is chosen. Returns whether it did.
    pub(super) fn change_order(
        &mut self,
        id: TrackId,
        place: usize,
        choice: Choice,
        text: &mut TextSystem,
    ) -> bool {
        let command = match choice {
            Choice::Rename | Choice::PlayedBy => return false,
            Choice::Duplicate => {
                let song = self.song();
                let Some(track) = song.track(id) else {
                    return false;
                };
                let name = copy_name(song, &track.info().name);
                let Ok(command) = song.copy_track(id, name) else {
                    return false;
                };
                command
            }
            Choice::DuplicateEmpty => {
                let song = self.song();
                let Some(track) = song.track(id) else {
                    return false;
                };
                let name = copy_name(song, &track.info().name);
                let times = self.new_clip_times(song);
                let Ok(command) = song.copy_track_without_clips(id, name, times) else {
                    return false;
                };
                command
            }
            Choice::Lock => {
                let locked = self.song().track(id).is_some_and(Track::is_locked);
                Command::LockTrack(id, !locked)
            }
            Choice::Up => Command::MoveTrack(id, place.saturating_sub(1)),
            Choice::Down => Command::MoveTrack(id, place + 1),
            Choice::Delete => Command::RemoveTrack(id),
        };
        // A row belongs to a place, so a drag in one would go on with another track.
        self.cancel_drag(text);
        let before = self.song().clone();
        self.history.end_step();
        if self.history.apply(command).is_err() {
            return false;
        }
        self.history.end_step();
        self.choose_after(&before);
        if choice == Choice::DuplicateEmpty
            && let Some(copy) = self.track_at(place + 1)
        {
            let song = self.history.song();
            let clip = song.track(copy).and_then(|track| track.clips().next());
            let clip = clip.map(|(clip, _)| clip);
            self.set_chosen(copy);
            self.tracks.clip = clip;
            self.tracks.reveal = true;
        }
        if choice == Choice::Duplicate
            && let Some(copy) = self.track_at(place + 1)
        {
            // With the part that plays where the original's chosen one is.
            let parts = |id| places(self.song(), id);
            let at = parts(id)
                .into_iter()
                .position(|(clip, _)| Some(clip) == self.tracks.clip);
            let clip = at.and_then(|at| parts(copy).get(at).map(|(clip, _)| *clip));
            self.set_chosen(copy);
            self.tracks.clip = clip.or(self.tracks.clip);
            self.tracks.reveal = true;
        }
        self.show_song();
        true
    }

    /// Adds a track with this type of instrument, chooses it and shows its notes.
    pub(super) fn add_track(&mut self, kind: &str, text: &mut TextSystem) {
        if kind == Track::SYNTH && self.add_chosen_sound(text) {
            return;
        }
        if self.new_track(kind, fq_model::Sound::default(), text) {
            self.reveal_panel(NOTES, true);
        }
    }

    /// Adds a track with this instrument and sound, and chooses it, as one step to undo.
    pub(super) fn new_track(
        &mut self,
        kind: &str,
        sound: fq_model::Sound,
        text: &mut TextSystem,
    ) -> bool {
        // A new drum track has pads. A kit says how their drums sound.
        self.add_built(kind, text, |song, track| {
            if kind == drum_kit::ID {
                let preset = sound.preset().map(|id| fq_devices::presets::PresetId(id.0));
                rack::new_rack(song, track, preset)
            } else {
                track.with_kind(kind).with_sound(sound)
            }
        })
    }

    /// The same, for a track that `build` gives its instrument.
    fn add_built(
        &mut self,
        kind: &str,
        text: &mut TextSystem,
        build: impl FnOnce(&Song, Track) -> Track,
    ) -> bool {
        self.cancel_drag(text);
        let name = (kind == drum_kit::ID).then_some("Drums");
        let (add, id, clip) = self.track_for(self.history.song(), name, build);
        self.history.end_step();
        if self.history.apply(add).is_err() {
            return false;
        }
        self.history.end_step();
        self.set_chosen(id);
        self.tracks.clip = Some(clip);
        self.show_song();
        true
    }

    /// The command that adds a track below the others, and what will be its track and its clip.
    /// `build` gives it its instrument. Without a name, it gets a number.
    pub(super) fn track_for(
        &self,
        song: &Song,
        name: Option<&str>,
        build: impl FnOnce(&Song, Track) -> Track,
    ) -> (Command, TrackId, ClipId) {
        let id = song.new_track_id();
        let mut info = song.new_track_info();
        if let Some(name) = name {
            info.name = free_name(song, name);
        }
        // Without a clip, there would be nowhere to write.
        let clip = Clip::new(self.new_clip_times(song));
        let clip_id = song.new_clip_id();
        let track = Track::new(info, song.new_device_id()).with_clip(clip_id, clip);
        let track = build(song, track);
        let add = Command::AddTrack(id, usize::MAX, Box::new(track));
        (add, id, clip_id)
    }

    /// Where the empty clip of a new track goes.
    fn new_clip_times(&self, song: &Song) -> ClipTimes {
        let range = song.loop_range();
        // In a longer loop, two bars would leave silence.
        let (start, length) = if range.on {
            (range.start, range.length)
        } else {
            let start = bar_start(bar_at(self.tracks.list.timeline().cursor()));
            (start, bar_start(2))
        };
        let start = start.min(Song::LONGEST - length);
        ClipTimes::new(start, length)
    }

    /// A drum kit on one track, as songs had them before there were pads.
    #[cfg(test)]
    pub(super) fn add_kit_track(&mut self, text: &mut TextSystem) {
        if self.add_built(drum_kit::ID, text, |_, track| track.with_kind(drum_kit::ID)) {
            self.reveal_panel(NOTES, true);
        }
    }

    pub(super) fn track_at(&self, place: usize) -> Option<TrackId> {
        self.song().tracks().nth(place).map(|(id, _)| id)
    }

    pub(super) fn chosen_place(&self) -> usize {
        place_of(self.song(), self.tracks.chosen).unwrap_or(0)
    }

    /// Chooses another track, and lets go of whatever is being dragged.
    pub(super) fn choose_place(&mut self, place: usize, text: &mut TextSystem) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        if id != self.tracks.chosen {
            self.cancel_drag(text);
            self.set_chosen(id);
            self.show_song();
        }
    }

    /// Show the song afterwards.
    pub(super) fn set_chosen(&mut self, id: TrackId) {
        if self.tracks.chosen == id {
            return;
        }
        // The keys may mean something else there. Notes on a track that was deleted have
        // nowhere to end.
        if self.song().track(self.tracks.chosen).is_some() {
            self.end_held_now();
        }
        self.live.interrupt_memory();
        self.tracks.chosen = id;
        let cursor = self.tracks.list.timeline().cursor();
        self.tracks.clip = clip_at(self.song(), id, cursor);
        self.tracks.reveal = true;
        // What is recorded on each track is undone by itself.
        self.new_run();
    }

    /// Chooses the first track of another song.
    pub(super) fn choose_first(&mut self) {
        let track = first(self.history.song());
        self.set_chosen(track);
        // It may have the same id as the one before.
        self.tracks.clip = clip_at(self.song(), track, 0);
        self.tracks.reveal = true;
    }

    /// Makes sure that a track of the song is chosen, after a change that may have removed
    /// it. If the change shows in another track instead, chooses that one. Show the song
    /// afterwards.
    pub(super) fn choose_after(&mut self, before: &Song) {
        let (song, chosen) = (self.history.song(), self.tracks.chosen);
        let changed = |id| {
            let clips = |song: &Song| {
                let track = song.track(id)?;
                let notes = track.clips().map(|(id, c)| (id, c.clone()));
                let sounds = track.sound_clips().map(|(id, c)| (id, c.clone()));
                Some((notes.collect::<Vec<_>>(), sounds.collect::<Vec<_>>()))
            };
            clips(before) != clips(song)
        };
        let next = if song.track(chosen).is_none() {
            // The one that took its place, or the last.
            let place = place_of(before, chosen).unwrap_or(0);
            song.tracks().take(place + 1).last().map(|(id, _)| id)
        } else if changed(chosen) {
            None
        } else {
            song.tracks().map(|(id, _)| id).find(|id| changed(*id))
        };
        // A clip that was chosen and is back on another track stays chosen there.
        let clip = self.tracks.clip.filter(|clip| {
            let now = song.track_of(*clip);
            now.is_some() && now != before.track_of(*clip)
        });
        if let Some((clip, track)) = clip.and_then(|id| Some((id, song.track_of(id)?))) {
            self.set_chosen(track);
            self.tracks.clip = Some(clip);
            return;
        }
        if let Some(id) = next {
            self.set_chosen(id);
        }
        self.choose_clip_after(before);
    }

    /// The same for a clip of the chosen track.
    fn choose_clip_after(&mut self, before: &Song) {
        let (song, track, chosen) = (self.history.song(), self.tracks.chosen, self.tracks.clip);
        let changed = |id| has_changed(before, song, id);
        let is_here = chosen.is_some_and(|id| song.track_of(id) == Some(track));
        if is_here && chosen.is_some_and(changed) {
            return;
        }
        let clips = places(song, track).into_iter();
        let next = clips.map(|(id, _)| id).find(|id| changed(*id));
        if next.is_some() {
            self.tracks.clip = next;
        } else if !is_here {
            let old = chosen.and_then(|id| before.clip(id));
            let old = old.map(Clip::times);
            let old = old.or_else(|| chosen.and_then(|id| place_of_clip(before, id)));
            self.tracks.clip = old.and_then(|times| nearest_clip(song, track, times));
        }
    }

    /// Does what people asked for on the timeline. Returns whether to draw again.
    pub(super) fn follow_timeline(&mut self, text: &mut TextSystem) -> bool {
        let asked = self.tracks.list.timeline().take_asked();
        let any = !asked.is_empty();
        for asked in asked {
            match asked {
                timeline::Asked::Cursor { at, choose } => {
                    self.move_cursor(at);
                    if choose {
                        let clip = clip_at(self.song(), self.tracks.chosen, at);
                        self.choose_clip(self.tracks.chosen, clip, text);
                    }
                }
                timeline::Asked::Clip { id, open } => {
                    if let Some(track) = self.song().track_of(id) {
                        self.choose_clip(track, Some(id), text);
                        self.tracks.reveal = false;
                        self.open_notes(open);
                    }
                }
                timeline::Asked::Open => {
                    if self.tracks.clip.is_some() {
                        self.open_notes(true);
                    }
                }
                timeline::Asked::Step(by) => self.change_tracks(Asked::Step(by), None, text),
                timeline::Asked::Loop(range) => self.set_loop(range),
                timeline::Asked::Place { id, track, times } => {
                    self.place_clip(id, track, times);
                }
                timeline::Asked::Remove(ids) => self.remove_clips(&ids),
                timeline::Asked::Select { primary, others } => {
                    self.select_clips(primary, others, text);
                }
                timeline::Asked::Group { moves, copy } => self.move_clips(&moves, copy),
                timeline::Asked::DragOut(clips) => self.drag_out(Held::Parts(clips)),
                timeline::Asked::Focus => self.tracks.focus_timeline = true,
                timeline::Asked::MenuOn { clip, track, at } => {
                    self.context.clicked = Some(match clip {
                        Some(under) => {
                            let mut ids = self.tracks.list.timeline().selection();
                            if !ids.contains(&under) {
                                ids = vec![under];
                            }
                            context::Subject::Clips { under, ids, at }
                        }
                        None => context::Subject::Space { track, at },
                    });
                }
            }
        }
        any
    }

    /// Moves the cursor, and the song with it while that plays. If nothing would play from
    /// there, the song carries on where it is. A count-in starts again, wherever that is,
    /// and so does a recording that waits for its first note.
    pub(super) fn move_cursor(&mut self, at: i64) {
        self.tracks.list.timeline().set_cursor(at);
        if self.holds_sound() {
            self.show_wave();
        }
        if self.sound.is_waiting() {
            self.toggle_playing();
            return self.toggle_recording();
        }
        let counts = self.sound.count_left().is_some();
        if self.is_playing() && (counts || self.plays_from(at)) {
            // A take of set length cannot count its bars over a jump.
            if self.live.is_set_take() {
                self.stop_recording();
            }
            self.let_go_of_rubbing();
            self.live.song_stops();
            let from = self.heard_from(at);
            self.sound.set_playing(Some(from), self.history.song());
        }
    }

    /// Where Play starts: at the cursor, or at bar 1 if nothing would play from there.
    pub(super) fn start_place(&self) -> i64 {
        let cursor = self.tracks.list.timeline().cursor();
        if self.plays_from(cursor) { cursor } else { 0 }
    }

    /// Where the song starts to play, so that what is written at this tick comes first. Swing
    /// never takes it out of the loop, or past the start of a clip of sound, which has no swing.
    pub(super) fn heard_from(&self, at: i64) -> i64 {
        let LoopRange { start, length, on } = self.song().loop_range();
        let repeats = |at: i64| on && (start..start + length).contains(&at);
        let heard = self.song().swing().heard(at);
        let sounds = self.song().tracks().flat_map(|(_, t)| t.sound_clips());
        let starts = sounds.map(|(_, clip)| clip.times.start);
        let first = starts.filter(|start| (at..heard).contains(start)).min();
        let heard = first.unwrap_or(heard);
        if repeats(at) == repeats(heard) {
            heard
        } else {
            at
        }
    }

    /// Where the song is, while it plays: the place in the timeline of what is heard now.
    pub(super) fn playing_at(&self) -> Option<i64> {
        let swing = self.song().swing();
        self.sound.position().map(|heard| swing.written(heard))
    }

    /// Whether this is before the end of the song, or inside the loop.
    pub(super) fn plays_from(&self, at: i64) -> bool {
        let LoopRange { start, length, on } = self.song().loop_range();
        let repeats = on && (start..start + length).contains(&at);
        repeats || at < self.song().end()
    }

    /// Shows the notes of the chosen clip. With `open`, they also get nearly all the height,
    /// and the keyboard.
    pub(super) fn open_notes(&mut self, open: bool) {
        self.reveal_panel(NOTES, open);
        if open && !self.windows.is_out(NOTES) && self.shell().can_expand() {
            self.set_expanded(true);
        }
    }

    pub(super) fn choose_clip(
        &mut self,
        track: TrackId,
        clip: Option<ClipId>,
        text: &mut TextSystem,
    ) {
        if (track, clip) == (self.tracks.chosen, self.tracks.clip) {
            return;
        }
        // A press that chooses a clip may also be the start of dragging it.
        if !self.tracks.list.timeline().is_dragging() {
            self.cancel_drag(text);
        }
        self.set_chosen(track);
        self.tracks.clip = clip;
        self.show_song();
    }

    /// Puts a clip in this place, or a new empty one, trimming what is beneath. It is one undo
    /// step.
    pub(super) fn place_clip(&mut self, id: Option<ClipId>, track: TrackId, times: ClipTimes) {
        let song = self.history.song();
        let new = id.unwrap_or_else(|| song.new_clip_id());
        let moved = id.and_then(|id| Some((id, song.sound_clip(id)?.times)));
        let commands = match moved {
            Some((id, old)) => song.place_all(
                &[],
                &[PlacedSound {
                    track,
                    times: SoundTimes {
                        start: times.start,
                        ..old
                    },
                    what: WhatSound::Move(id),
                }],
            ),
            None => {
                let what = id.map_or_else(|| What::Add(Vec::new()), What::Move);
                song.place(&[Placed { track, times, what }])
            }
        };
        let done = commands.and_then(|commands| {
            if commands.is_empty() {
                return Ok(false);
            }
            let step = self.history.apply_to(self.clip_step, &commands)?;
            self.clip_step = Some(step);
            Ok(true)
        });
        match done {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                self.note_message = Some(format!("The clip has not changed, because {error}."));
                return;
            }
        }
        self.set_chosen(track);
        self.tracks.clip = Some(new);
        self.tracks.reveal = false;
        self.show_song();
        if id.is_none() {
            // Ready to write in.
            self.reveal_panel(NOTES, false);
        }
    }

    /// Changes the loop as one undo step.
    fn set_loop(&mut self, range: LoopRange) {
        self.history.end_step();
        self.apply(Command::SetLoop(range));
        self.history.end_step();
    }

    pub(super) fn toggle_loop(&mut self) {
        let range = self.song().loop_range();
        self.set_loop(LoopRange {
            on: !range.on,
            ..range
        });
    }

    /// Puts the loop around the chosen clip, and turns it on.
    pub(super) fn loop_clip(&mut self) {
        if let Some(id) = self.tracks.clip {
            self.loop_around(id);
        }
    }

    pub(super) fn loop_around(&mut self, id: ClipId) {
        if let Some(ClipTimes { start, length, .. }) = place_of_clip(self.song(), id) {
            self.set_loop(LoopRange {
                start,
                length,
                on: true,
            });
        }
    }

    /// Whether this zooms the timeline, and not the notes, because the keyboard is there.
    /// While the box that finds actions is open, what counts is where the keyboard was.
    pub(super) fn zooms_song(&mut self, action: ActionId) -> bool {
        let focused = if self.shell().is_finder_open() {
            self.finding.back
        } else {
            self.tree.focused()
        };
        let zooms = matches!(
            action,
            ActionId::ZoomIn | ActionId::ZoomOut | ActionId::Note(NoteAction::Fit)
        );
        zooms && focused.is_some_and(|id| self.tracks.list.is_timeline(id))
    }

    pub(super) fn zoom_song(&mut self, action: ActionId) {
        let mut timeline = self.tracks.list.timeline();
        match action {
            ActionId::ZoomIn => timeline.zoom_step(true),
            ActionId::ZoomOut => timeline.zoom_step(false),
            _ => timeline.fit(),
        }
    }

    /// Changes something about a track.
    pub(super) fn change_info(&mut self, place: usize, change: impl FnOnce(&mut TrackInfo)) {
        let track = self.song().tracks().nth(place);
        let Some((id, mut info)) = track.map(|(id, track)| (id, track.info().clone())) else {
            return;
        };
        change(&mut info);
        self.apply(Command::ChangeTrack(id, info));
    }

    pub(super) fn set_volume(&mut self, place: usize, volume_db: f32) {
        self.change_info(place, |info| info.volume_db = volume_db);
        self.tracks.volume_changed = true;
        let track = self.song().tracks().nth(place);
        self.note_message = track.map(|(_, track)| volume_text(track.info()));
    }

    fn start_renaming(&mut self, place: usize, text: &mut TextSystem) {
        self.choose_place(place, text);
        self.rename_in_place(place, text);
    }

    /// Types a new name for a track, whichever is chosen.
    pub(super) fn rename_in_place(&mut self, place: usize, text: &mut TextSystem) {
        let Some(track) = self.track_at(place) else {
            return;
        };
        if self.say_if_locked(track) {
            return;
        }
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let list = &self.tracks.list;
        list.start_renaming(&mut self.tree, place, &mut services);
        self.tracks.to_focus = Some(list.field());
        self.tracks.renaming = Some(Renaming {
            track,
            focused: false,
        });
    }

    /// Puts the name back in place of its field, and keeps what was typed if `keep`.
    /// Returns whether a name was being typed.
    pub(super) fn finish_renaming(&mut self, keep: bool) -> bool {
        let Some(renaming) = self.tracks.renaming.take() else {
            return false;
        };
        let typed = self.tracks.list.stop_renaming(&mut self.tree);
        let place = place_of(self.song(), renaming.track);
        if let (true, Some(name), Some(place)) = (keep, typed_name(&typed), place) {
            self.history.end_step();
            self.change_info(place, |info| info.name = name);
            self.history.end_step();
        }
        true
    }

    /// Forgets a name that is being typed, for Undo. Returns whether there was one.
    pub(super) fn cancel_renaming(&mut self) -> bool {
        let other = self.is_renaming_another();
        let cancelled = self.finish_renaming(false);
        if cancelled {
            self.leave_name(other);
        }
        cancelled
    }

    /// Whether a name is being typed for a track that is not chosen, which only its menu
    /// can start.
    fn is_renaming_another(&self) -> bool {
        let renaming = self.tracks.renaming.as_ref();
        renaming.is_some_and(|renaming| renaming.track != self.tracks.chosen)
    }

    /// Gives the keyboard to the chosen track's name, or after naming another track back to
    /// the timeline, so that it is not on a different track's name.
    fn leave_name(&mut self, other: bool) {
        if other {
            self.tracks.focus_timeline = true;
        } else {
            let [name, ..] = self.tracks.list.controls(self.chosen_place());
            self.tracks.to_focus = Some(name);
        }
    }

    /// Keeps a typed name if this event was meant for something else.
    pub(super) fn follow_renaming(&mut self, event: &Event) {
        let Some(renaming) = &self.tracks.renaming else {
            return;
        };
        let field = Some(self.tracks.list.field());
        let left = renaming.focused && self.tree.focused() != field;
        let elsewhere = match event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                self.tree.hit_test(*point) != field
            }
            _ => false,
        };
        if left || elsewhere {
            self.finish_renaming(true);
        }
    }

    /// Lets Tab pass by the controls of tracks that are not chosen.
    pub(super) fn skip_other_tracks(
        &mut self,
        event: &Event,
        outcome: &mut Outcome,
        text: &mut TextSystem,
    ) {
        if !matches!(event, Event::KeyDown { key: Key::Tab, .. }) {
            return;
        }
        for _ in 0..5 * Song::MOST_TRACKS {
            let focused = self.tree.focused();
            let skipped = |id| self.tracks.list.is_skipped(id) || self.mixer.is_skipped(id);
            if !focused.is_some_and(skipped) {
                break;
            }
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            let next = self.tree.event(event, &mut services);
            outcome.actions.extend(next.actions);
        }
    }

    /// Moves the keyboard and scrolls, now that every track has its place. Returns whether
    /// to lay out again.
    pub(super) fn settle_tracks(&mut self, text: &mut TextSystem) -> bool {
        let to_focus = self.tracks.to_focus.take();
        // A strip has no list to scroll, so that waits.
        let reveal = self.tracks.reveal && self.tracks.list.is_shown(&self.tree);
        self.tracks.reveal &= !reveal;
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        if let Some(id) = to_focus {
            self.tree.focus(id, &mut services);
        }
        let to_timeline = std::mem::take(&mut self.tracks.focus_timeline);
        if to_timeline {
            // A click must not move what it was on.
            let id = self.tracks.list.chosen_clips(&self.tree);
            self.tracks.list.set_still(&mut self.tree, true);
            self.tree.focus(id, &mut services);
            self.tracks.list.set_still(&mut self.tree, false);
        }
        if let Some(renaming) = &mut self.tracks.renaming {
            renaming.focused = true;
        }
        if reveal {
            self.tracks.list.reveal(&mut self.tree, &mut services);
        }
        reveal || to_timeline || to_focus.is_some()
    }
}
