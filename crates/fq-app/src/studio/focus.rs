//! Showing only some tracks. It is how the song is viewed, so it is neither saved nor
//! undone, and what is left out is heard as before.

use std::collections::BTreeSet;

use fq_model::TrackId;

use super::*;
use crate::track_list::place_of;

#[derive(Default)]
pub struct Focus {
    /// The tracks that are left out of the list and the timeline.
    hidden: BTreeSet<TrackId>,
    /// Tracks that are picked together, with the chosen one among them. Empty without that.
    picked: BTreeSet<TrackId>,
    /// Where Shift and the arrows have got to.
    end: Option<TrackId>,
    /// The chosen track at the last look, so that another one is brought back into view.
    seen: Option<TrackId>,
    /// A name is being typed. It is true once the field has had the keyboard.
    searching: Option<bool>,
}

impl Focus {
    /// Brings itself up to date with the song and the chosen track. Returns another track
    /// to choose if the chosen one was only chosen because one that showed has gone.
    fn follow(&mut self, song: &Song, chosen: TrackId) -> Option<TrackId> {
        let exists = |id: &TrackId| song.track(*id).is_some();
        self.hidden.retain(exists);
        self.picked.retain(exists);
        let old = self.seen.replace(chosen);
        if old != Some(chosen) {
            let gone = old.is_some_and(|old| song.track(old).is_none());
            if gone && self.hidden.contains(&chosen) {
                let shown = song.tracks().map(|(id, _)| id);
                let other = shown.into_iter().find(|id| !self.hidden.contains(id));
                if other.is_some() {
                    self.seen = other;
                    return other;
                }
            }
            self.hidden.remove(&chosen);
        }
        if !self.picked.contains(&chosen) {
            self.let_go();
        }
        None
    }

    pub(super) fn let_go(&mut self) {
        self.picked.clear();
        self.end = None;
    }

    /// The field for part of a name has had its chance to take the keyboard.
    pub(super) fn settle_search(&mut self) {
        if let Some(focused) = &mut self.searching {
            *focused = true;
        }
    }

    #[cfg(test)]
    pub fn is_searching(&self) -> bool {
        self.searching.is_some()
    }

    pub fn is_hiding(&self) -> bool {
        !self.hidden.is_empty()
    }

    pub fn is_picked(&self, id: TrackId) -> bool {
        self.picked.contains(&id)
    }

    #[cfg(test)]
    pub fn hidden(&self) -> &BTreeSet<TrackId> {
        &self.hidden
    }

    /// Another song is open, so every track of it shows.
    pub fn restart(&mut self) {
        *self = Self::default();
    }
}

fn counted(count: usize) -> String {
    if count == 1 {
        "1 track".to_owned()
    } else {
        format!("{count} tracks")
    }
}

impl<O: Output> Studio<O> {
    /// Tells the list and the timeline which tracks to leave out. Call it before they show
    /// the song.
    pub(super) fn follow_focus(&mut self) {
        let song = self.history.song();
        if let Some(other) = self.tracks.focus.follow(song, self.tracks.chosen) {
            self.set_chosen(other);
        }
        let focus = &self.tracks.focus;
        self.tracks.list.set_focus(&focus.hidden, &focus.picked);
    }

    /// Picks the track at this place together with the chosen one, or stops.
    pub(super) fn pick_track(&mut self, place: usize, text: &mut TextSystem) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        let chosen = self.tracks.chosen;
        let focus = &mut self.tracks.focus;
        if focus.picked.is_empty() {
            focus.picked.insert(chosen);
        }
        if focus.picked.insert(id) {
            self.choose_picked(id, text);
        } else {
            focus.picked.remove(&id);
            if id == chosen
                && let Some(other) = focus.picked.first().copied()
            {
                self.choose_picked(other, text);
            } else {
                self.show_song();
            }
        }
    }

    /// Chooses one of the picked tracks, and keeps the others picked.
    fn choose_picked(&mut self, id: TrackId, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.set_chosen(id);
        self.show_song();
    }

    /// Picks every track that shows from the chosen one to this place.
    pub(super) fn pick_to(&mut self, place: usize) {
        let chosen = self.chosen_place();
        let (from, to) = (chosen.min(place), chosen.max(place));
        let end = self.track_at(place);
        let tracks = self.history.song().tracks().enumerate();
        let focus = &mut self.tracks.focus;
        let between = tracks.filter(|(at, _)| (from..=to).contains(at));
        let between = between.map(|(_, (id, _))| id);
        focus.picked = between.filter(|id| !focus.hidden.contains(id)).collect();
        focus.end = end;
        self.show_song();
    }

    /// Picks one more track up or down, or one fewer on the way back.
    pub(super) fn pick_step(&mut self, by: isize) {
        let end = self.tracks.focus.end;
        let from = end
            .and_then(|id| place_of(self.song(), id))
            .unwrap_or_else(|| self.chosen_place());
        if let Some(place) = self.shown_from(from, by) {
            self.pick_to(place);
        }
    }

    /// The place of the track that shows this many below another, or above it.
    pub(super) fn shown_from(&self, from: usize, by: isize) -> Option<usize> {
        let hidden = &self.tracks.focus.hidden;
        let tracks = self.song().tracks().enumerate();
        let shown: Vec<_> = tracks
            .filter(|(at, (id, _))| *at == from || !hidden.contains(id))
            .map(|(at, _)| at)
            .collect();
        let at = shown.iter().position(|place| *place == from)?;
        shown.get(at.saturating_add_signed(by)).copied()
    }

    /// Escape in the list.
    pub(super) fn back_from_focus(&mut self) {
        if self.tracks.focus.hidden.is_empty() {
            self.tracks.focus.let_go();
            self.show_song();
        } else {
            self.show_all_tracks();
        }
    }

    pub(super) fn show_all_tracks(&mut self) {
        self.end_search();
        self.tracks.focus.let_go();
        self.tracks.focus.hidden.clear();
        self.tracks.reveal = true;
        self.show_song();
    }

    /// Leaves out every track but these.
    fn show_only(&mut self, shown: &BTreeSet<TrackId>, text: &mut TextSystem) {
        self.cancel_drag(text);
        let tracks = self.history.song().tracks().map(|(id, _)| id);
        let all: Vec<_> = tracks.collect();
        let first = all.iter().copied().find(|id| shown.contains(id));
        if !shown.contains(&self.tracks.chosen)
            && let Some(first) = first
        {
            self.set_chosen(first);
        }
        let focus = &mut self.tracks.focus;
        focus.let_go();
        focus.hidden = all.into_iter().filter(|id| !shown.contains(id)).collect();
        // It stays left out if nothing shows.
        focus.seen = Some(self.tracks.chosen);
        self.tracks.reveal = true;
        self.show_song();
    }

    /// The picked tracks, or the chosen one.
    pub(super) fn show_only_chosen(&mut self, text: &mut TextSystem) {
        self.show_only_of(self.tracks.chosen, text);
    }

    /// This track, or every picked one if it is among them.
    pub(super) fn show_only_of(&mut self, id: TrackId, text: &mut TextSystem) {
        self.end_search();
        let mut shown = self.tracks.focus.picked.clone();
        if !shown.contains(&id) {
            shown = BTreeSet::from([id]);
        }
        self.show_only(&shown, text);
        self.note_message = Some(format!("Showing {}.", counted(shown.len())));
    }

    /// The tracks with a clip where the song is now playing, or else at the cursor.
    pub(super) fn show_only_playing(&mut self, text: &mut TextSystem) {
        self.end_search();
        let cursor = self.tracks.list.timeline().cursor();
        let at = self.playing_at().unwrap_or(cursor);
        let song = self.song();
        let playing = song
            .tracks()
            .map(|(id, _)| id)
            .filter(|id| super::tracks::clip_at(song, *id, at).is_some());
        let shown: BTreeSet<_> = playing.collect();
        if shown.is_empty() {
            self.note_message = Some("No track has a part here.".to_owned());
            return;
        }
        self.show_only(&shown, text);
        self.note_message = Some(format!("Showing {}.", counted(shown.len())));
    }

    /// Opens the field for part of a name.
    pub(super) fn search_tracks(&mut self, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let list = &self.tracks.list;
        list.open_search(&mut self.tree, &mut services);
        self.tracks.to_focus = Some(list.search_field());
        self.tracks.focus.searching = Some(false);
        self.show_all_but_search();
    }

    /// Nothing typed shows every track.
    fn show_all_but_search(&mut self) {
        self.tracks.focus.let_go();
        self.tracks.focus.hidden.clear();
        self.show_song();
    }

    /// Shows the tracks whose names have what is typed, whatever its case.
    pub(super) fn filter_tracks(&mut self, text: &mut TextSystem) {
        let typed = self.tracks.list.searched(&self.tree).trim().to_lowercase();
        let tracks = self.song().tracks();
        let shown: BTreeSet<_> = tracks
            .filter(|(_, track)| track.info().name.to_lowercase().contains(&typed))
            .map(|(id, _)| id)
            .collect();
        self.show_only(&shown, text);
    }

    /// Puts the field away. What was typed still counts, unless nothing had that name.
    pub(super) fn end_search(&mut self) {
        if self.tracks.focus.searching.take().is_none() {
            return;
        }
        self.tracks.list.set_searching(&mut self.tree, false);
        let all = self.history.song().tracks().count();
        if self.tracks.focus.hidden.len() == all {
            self.tracks.focus.hidden.clear();
        }
        self.show_song();
    }

    /// Enter or Tab keeps what is shown, and Escape shows every track.
    pub(super) fn searched_tracks(&mut self, keep: bool) {
        if keep {
            self.end_search();
        } else {
            self.show_all_tracks();
        }
        let [name, ..] = self.tracks.list.controls(self.chosen_place());
        self.tracks.to_focus = Some(name);
    }

    /// The field is put away once something else is used.
    pub(super) fn follow_search(&mut self, event: &Event) {
        let Some(focused) = self.tracks.focus.searching else {
            return;
        };
        let field = Some(self.tracks.list.search_field());
        let left = focused && self.tree.focused() != field;
        let elsewhere = match event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                self.tree.hit_test(*point) != field
            }
            _ => false,
        };
        if left || elsewhere {
            self.end_search();
        }
    }
}
