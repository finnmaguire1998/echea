//! What the Mixer tab does to the song, and what it hears.

use fq_engine::meter::Peak;
use fq_model::{PadId, PadInfo, TrackInfo};

use super::*;
use crate::{
    control, late_field,
    mixer::{PadAsked, Request},
    track_list::{Request as Asked, short_name},
};

impl<O: Output> Studio<O> {
    pub(super) fn follow_mixer(&mut self, asked: Request, event: &Event, text: &mut TextSystem) {
        match asked {
            Request::Choose(place) => {
                if let Some(how) = self.mixer.extend_held(&self.tree, place) {
                    self.choose_also(place, how, text);
                    return;
                }
                self.choose_place(place, text);
                self.tracks.to_focus = Some(self.mixer.name(self.chosen_place()));
            }
            Request::Step(by) if self.mixer.shift_stepped(&self.tree, self.chosen_place()) => {
                self.step_range(by, text);
            }
            Request::Step(by) if self.step_into_pads(by) => {}
            Request::Step(by) => {
                let last = self.song().tracks().count() - 1;
                let place = self.chosen_place().saturating_add_signed(by).min(last);
                self.choose_place(place, text);
                self.tracks.to_focus = Some(self.mixer.name(place));
            }
            Request::Mute(place) => self.change_tracks(Asked::Mute(place), Some(event), text),
            Request::Solo(place) => {
                self.toggle_solo(place);
                self.free_space(event, text);
            }
            Request::Volume(place, volume_db) => {
                self.change_tracks(Asked::Volume(place, volume_db), Some(event), text);
            }
            Request::Pan(place, pan) => self.set_pan(place, pan),
            Request::Late(place, late) => self.set_late(place, late),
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
            Request::Fold(place) => {
                if let Some(id) = self.track_at(place) {
                    self.mixer.toggle_pads(id);
                    self.show_pad_strips();
                }
                self.free_space(event, text);
            }
            Request::Pad(place, pad, asked) => {
                self.follow_pad_strip(place, pad, asked, event, text)
            }
        }
    }

    fn follow_pad_strip(
        &mut self,
        place: usize,
        pad: PadId,
        asked: PadAsked,
        event: &Event,
        text: &mut TextSystem,
    ) {
        let Some(info) = self.song().pad(pad).map(|found| found.info().clone()) else {
            return;
        };
        let change = |studio: &mut Self, info| {
            // The same edit as the dial or the button on the pad's card.
            studio.change_sound(vec![Command::ChangePad(pad, info)]);
        };
        match asked {
            PadAsked::Choose => {
                self.choose_pad_strip(place, pad, text);
            }
            PadAsked::Step(by) => self.step_from_pad(place, pad, by, text),
            PadAsked::Mute => {
                let muted = !info.muted;
                self.history.end_step();
                change(self, PadInfo { muted, ..info });
                self.history.end_step();
                self.free_space(event, text);
            }
            PadAsked::Solo => {
                self.toggle_pad_solo(pad);
                self.free_space(event, text);
            }
            PadAsked::Volume(volume_db) => {
                change(self, PadInfo { volume_db, ..info });
                self.tracks.volume_changed();
            }
            PadAsked::Pan(pan) => {
                change(self, PadInfo { pan, ..info });
                self.tracks.volume_changed();
            }
            PadAsked::ClearMark => self.mixer.clear_pad_mark(&mut self.tree, pad),
        }
    }

    /// Chooses the track and, on the Sound tab, the pad.
    fn choose_pad_strip(&mut self, place: usize, pad: PadId, text: &mut TextSystem) {
        self.choose_place(place, text);
        self.sound_panel.choose_pad(Some(pad));
        self.show_sound();
        self.tracks.to_focus = self.mixer.pad_name(pad);
    }

    /// Left or Right on the name of a pad: to the pad beside it, back to the track's own
    /// strip before the first, and on to the next track after the last.
    fn step_from_pad(&mut self, place: usize, pad: PadId, by: isize, text: &mut TextSystem) {
        let pads: Vec<_> = self.mixer.pads_at(place).collect();
        let Some(at) = pads.iter().position(|other| *other == pad) else {
            return;
        };
        match at.checked_add_signed(by) {
            Some(next) if next < pads.len() => self.focus_pad_strip(pads[next]),
            Some(_) => {
                let last = self.song().tracks().count() - 1;
                let next = (place + 1).min(last);
                if next != place {
                    self.choose_place(next, text);
                    self.tracks.to_focus = Some(self.mixer.name(next));
                }
            }
            None => self.tracks.to_focus = Some(self.mixer.name(place)),
        }
    }

    fn focus_pad_strip(&mut self, pad: PadId) {
        self.mixer.reveal_pad(&mut self.tree, pad);
        self.tracks.to_focus = self.mixer.pad_name(pad);
    }

    /// Right on the name of a track whose pads are open goes to the first of them. Returns
    /// whether it did.
    fn step_into_pads(&mut self, by: isize) -> bool {
        if by != 1 {
            return false;
        }
        let Some(pad) = self.mixer.pads_at(self.chosen_place()).next() else {
            return false;
        };
        self.focus_pad_strip(pad);
        true
    }

    /// Shows the strips again, after pads were opened, closed or soloed.
    pub(super) fn show_pad_strips(&mut self) {
        let song = self.song().clone();
        self.show_strips(&song);
    }

    pub(super) fn set_main_volume(&mut self, volume_db: f32) {
        self.apply(Command::SetMainVolume(volume_db));
        // A double click joins the step of the click before it.
        self.tracks.volume_changed();
        let shown = control::shown(volume_db.into(), "dB", true);
        self.note_message = Some(format!("Main: {shown}"));
    }

    pub(super) fn set_pan(&mut self, place: usize, pan: f32) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        self.shift_pan(id, pan);
        self.tracks.volume_changed();
        let track = self.song().track(id);
        let said = track.map(|track| pan_text(track.info()));
        self.note_message = said.map(|said| format!("{said}{}", self.and_more(id)));
    }

    /// Makes a track sound earlier or later, in tenths of a millisecond.
    pub(super) fn set_late(&mut self, place: usize, late: i16) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        self.shift_late(id, late);
        let track = self.song().track(id);
        let said = track.map(|track| {
            let info = track.info();
            format!("{}: {}", short_name(info), late_field::said(info.late))
        });
        self.note_message = said.map(|said| format!("{said}{}", self.and_more(id)));
    }

    pub(super) fn toggle_solo(&mut self, place: usize) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        let on = !self.solo.contains(&id);
        for id in self.reach(id) {
            if on {
                self.solo.insert(id);
            } else {
                self.solo.remove(&id);
            }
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
        let also = self.chosen_set();
        self.mixer.set_also(&mut self.tree, song, &also);
        let solo = (&self.solo, &self.sound_panel.solo);
        self.mixer
            .show(&mut self.tree, song, chosen, solo, can_paste);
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
        // Only the pads whose strips show are measured.
        let shown = self.shows_mixer_panel();
        let open = shown.then(|| self.mixer.open_pads().clone());
        self.sound.meter_pads(&open.unwrap_or_default());
        let mut pads = Vec::new();
        for (place, id) in self.song().tracks().map(|(id, _)| id).enumerate() {
            pads.extend(self.mixer.pads_at(place).map(|pad| (id, pad)));
        }
        let pads: Vec<_> = pads
            .into_iter()
            .map(|(id, pad)| (pad, sides(self.sound.take_pad_peak(id, pad))))
            .collect();
        let take_pad = |pad| {
            let level = pads.iter().find(|(id, _)| *id == pad);
            level.map_or([0.0; 2], |(_, level)| *level)
        };
        let mixed = self.mixer.hear(&mut self.tree, now, take, take_pad, main);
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
