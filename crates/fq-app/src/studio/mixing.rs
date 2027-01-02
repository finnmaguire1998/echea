//! What the Mixer tab does to the song, and what it hears.

use fq_engine::meter::Peak;
use fq_model::TrackInfo;

use super::*;
use crate::{
    control,
    mixer::Request,
    track_list::{Request as Asked, short_name},
};

impl<O: Output> Studio<O> {
    pub(super) fn follow_mixer(&mut self, asked: Request, event: &Event, text: &mut TextSystem) {
        match asked {
            Request::Choose(place) => {
                self.choose_place(place, text);
                self.tracks.to_focus = Some(self.mixer.name(self.chosen_place()));
            }
            Request::Step(by) => {
                let last = self.song().tracks().count() - 1;
                let place = self.chosen_place().saturating_add_signed(by).min(last);
                self.choose_place(place, text);
                self.tracks.to_focus = Some(self.mixer.name(place));
            }
            Request::Mute(place) => self.change_tracks(Asked::Mute(place), Some(event), text),
            Request::Solo(place) => {
                self.press_solo(place, self.option_held);
                self.free_space(event, text);
            }
            Request::ClearSolo => {
                self.clear_solo();
                self.free_space(event, text);
            }
            Request::ClearMutes => {
                self.clear_mutes();
                self.free_space(event, text);
            }
            Request::AllEffects => {
                let open = !self.mixer.shows_effects();
                self.show_all_effects(open);
                if open && matches!(event, Event::KeyDown { .. }) {
                    self.tracks.to_focus = Some(self.mixer.page().list);
                } else {
                    self.free_space(event, text);
                }
            }
            Request::GroupByKind => {
                self.mixer.toggle_by_kind(&mut self.tree);
                self.show_effects_list();
                self.free_space(event, text);
            }
            Request::Search => self.show_effects_list(),
            Request::List => {
                if let Some(asked) = self.mixer.take_asked(&mut self.tree) {
                    self.follow_effects_list(asked, event, text);
                }
            }
            Request::Volume(place, volume_db) => {
                self.change_tracks(Asked::Volume(place, volume_db), Some(event), text);
            }
            Request::Pan(place, pan) => self.set_pan(place, pan),
            Request::MainVolume(volume_db) => self.set_main_volume(volume_db),
            Request::ClearPeak => {
                self.mixer.clear_peak(&mut self.tree);
                self.free_space(event, text);
            }
            Request::ClearMark(place) => self.mixer.clear_mark(&mut self.tree, place),
            Request::ClearMainMark => self.mixer.clear_main_mark(&mut self.tree),
            Request::Effect(place, asked) => {
                self.follow_mixer_effect(place, asked, event, text);
            }
        }
    }

    pub(super) fn set_main_volume(&mut self, volume_db: f32) {
        self.apply(Command::SetMainVolume(volume_db));
        // A double click joins the step of the click before it.
        self.tracks.volume_changed();
        let shown = control::shown(volume_db.into(), "dB", true);
        self.note_message = Some(format!("Main: {shown}"));
    }

    pub(super) fn set_pan(&mut self, place: usize, pan: f32) {
        self.change_info(place, |info| info.pan = pan);
        self.tracks.volume_changed();
        let track = self.song().tracks().nth(place);
        self.note_message = track.map(|(_, track)| pan_text(track.info()));
    }

    pub(super) fn toggle_solo(&mut self, place: usize) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        self.before = None;
        if !self.solo.remove(&id) {
            self.solo.insert(id);
        }
        self.show_song();
    }

    /// Forgets the solo of tracks that are gone, and tells the sound and the list of tracks
    /// about the rest. A track that comes back is not soloed.
    pub(super) fn show_solo(&mut self, song: &Song) {
        self.solo.retain(|id| song.track(*id).is_some());
        self.sound.set_solo(&self.solo, song);
        self.tracks.list.set_solo(&self.solo);
    }

    /// Makes the Mixer agree with the song.
    pub(super) fn show_strips(&mut self, song: &Song) {
        let chosen = self.tracks.chosen;
        let can_paste = self.sound_panel.can_paste;
        self.mixer
            .show(&mut self.tree, song, chosen, &self.solo, can_paste);
        self.mixer.show_effects(&mut self.tree, song);
        self.show_mixer_parts();
    }

    /// Makes the shell know what of the Mixer gets the keyboard.
    pub(super) fn show_mixer_parts(&mut self) {
        let panel = self.mixer.panel();
        if panel.focus != self.ids.mixer.focus {
            self.ids.mixer = panel;
            let parts = self.ids.parts();
            self.shell().set_parts(parts);
        }
    }

    /// Shows the Mixer's tab, or brings its own window to the front.
    pub(super) fn show_mixer(&mut self) {
        self.mixer.reveal(&mut self.tree);
        self.reveal_panel(MIXER, false);
    }

    /// Whether the Mixer tab is the one shown in the main window.
    pub(super) fn shows_mixer(&mut self) -> bool {
        !self.windows.is_out(MIXER) && self.shell().shown_panel() == MIXER
    }

    /// Whether the Mixer shows at all, in its tab or in its own window.
    pub(super) fn shows_mixer_panel(&self) -> bool {
        self.shows(MIXER)
    }

    /// Takes the levels, whichever tab shows, so that the peak is right when the Mixer
    /// opens. Returns whether what shows changed.
    pub(super) fn follow_mixer_levels(&mut self, now: Instant) -> bool {
        let sides = |peak: Peak| [peak.left, peak.right];
        let main = sides(self.sound.take_main_peak());
        self.note_level(main);
        // Taking a level starts it again from 0, so it is read once, for all who show it.
        let tracks: Vec<TrackId> = self.song().tracks().map(|(id, _)| id).collect();
        let levels: Vec<_> = tracks
            .into_iter()
            .map(|id| (id, sides(self.sound.take_track_peak(id))))
            .collect();
        let take = |track| {
            let level = levels.iter().find(|(id, _)| *id == track);
            level.map_or([0.0; 2], |(_, level)| *level)
        };
        let mixed = self.mixer.hear(&mut self.tree, now, take, main);
        let louder: Vec<_> = levels
            .iter()
            .map(|(id, [left, right])| (*id, left.max(*right)))
            .collect();
        let heard: BTreeSet<TrackId> = louder
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| self.is_heard(*id))
            .collect();
        let position = self.playing_at();
        let moved = self.tracks.list.timeline().follow_loudness(
            self.history.song(),
            &louder,
            |id| heard.contains(&id),
            position,
            now,
        );
        (mixed && self.shows_mixer_panel()) | moved
    }

    /// Whether this track is heard. A solo wins over mute.
    pub(super) fn is_heard(&self, id: TrackId) -> bool {
        if self.solo.is_empty() {
            let track = self.song().track(id);
            track.is_some_and(|track| !track.info().muted)
        } else {
            self.solo.contains(&id)
        }
    }

    /// What to say while solo is on.
    pub(super) fn solo_text(&self) -> Option<String> {
        match self.solo.len() {
            0 => None,
            1 => {
                let track = self.solo.first().and_then(|id| self.song().track(*id))?;
                let name = short_name(track.info());
                Some(format!("Only {name} is heard, because solo is on."))
            }
            count => Some(format!(
                "Only {count} tracks are heard, because solo is on."
            )),
        }
    }
}

/// A pan for the status line, such as "Bass: 30 left".
fn pan_text(info: &TrackInfo) -> String {
    let name = short_name(info);
    let along = (info.pan * 100.0).round();
    let place = if along < 0.0 {
        format!("{} left", -along)
    } else if along > 0.0 {
        format!("{along} right")
    } else {
        "Middle".into()
    };
    format!("{name}: {place}")
}
