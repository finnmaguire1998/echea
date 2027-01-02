//! Solo and mute: a press, a press with Option held, and clearing them all.

use fq_model::{PadId, TrackId};

use super::*;

/// What was on before a press with Option, so that the same press again brings it back.
/// It is forgotten at any other solo or mute.
pub(super) enum Before {
    Solo(TrackId, BTreeSet<TrackId>),
    Mute(TrackId, Vec<(TrackId, bool)>),
    PadSolo(PadId, BTreeSet<PadId>),
    PadMute(PadId, Vec<(PadId, bool)>),
}

impl<O: Output> Studio<O> {
    /// A press on a track's Solo. With Option, only that track is heard.
    pub(super) fn press_solo(&mut self, place: usize, option: bool) {
        if !option {
            return self.toggle_solo(place);
        }
        let Some(id) = self.track_at(place) else {
            return;
        };
        let only = BTreeSet::from([id]);
        match self.before.take() {
            Some(Before::Solo(pressed, before)) if pressed == id && self.solo == only => {
                self.solo = before;
            }
            _ => {
                let before = std::mem::replace(&mut self.solo, only);
                self.before = Some(Before::Solo(id, before));
            }
        }
        self.show_song();
    }

    /// A press on a track's Mute. With Option, every other track is muted.
    pub(super) fn press_mute(&mut self, place: usize, option: bool) {
        let before = self.before.take();
        if !option {
            return self.change_info(place, |info| info.muted = !info.muted);
        }
        let Some(id) = self.track_at(place) else {
            return;
        };
        let others: Vec<_> = (self.song().tracks())
            .filter(|(other, _)| *other != id)
            .map(|(other, track)| (other, track.info().muted))
            .collect();
        let wanted: Vec<_> = match before {
            // Only if they are all still muted, so that an undo in between starts afresh.
            Some(Before::Mute(pressed, before))
                if pressed == id && others.iter().all(|(_, muted)| *muted) =>
            {
                before
            }
            _ => {
                let wanted = others.iter().map(|(other, _)| (*other, true)).collect();
                self.before = Some(Before::Mute(id, others));
                wanted
            }
        };
        let commands = self.mute_commands(wanted.into_iter());
        self.one_step(commands);
    }

    fn mute_commands(&self, wanted: impl Iterator<Item = (TrackId, bool)>) -> Vec<Command> {
        wanted
            .filter_map(|(id, muted)| {
                let mut info = self.song().track(id)?.info().clone();
                let changes = info.muted != muted;
                info.muted = muted;
                changes.then_some(Command::ChangeTrack(id, info))
            })
            .collect()
    }

    fn pad_mute_commands(&self, wanted: impl Iterator<Item = (PadId, bool)>) -> Vec<Command> {
        wanted
            .filter_map(|(id, muted)| {
                let mut info = self.song().pad(id)?.info().clone();
                let changes = info.muted != muted;
                info.muted = muted;
                changes.then_some(Command::ChangePad(id, info))
            })
            .collect()
    }

    /// The same as [`press_solo`](Self::press_solo), for a pad.
    pub(super) fn press_pad_solo(&mut self, pad: PadId, option: bool) {
        if !option {
            return self.toggle_pad_solo(pad);
        }
        let only = BTreeSet::from([pad]);
        match self.before.take() {
            Some(Before::PadSolo(pressed, before))
                if pressed == pad && self.sound_panel.solo == only =>
            {
                self.sound_panel.solo = before;
            }
            _ => {
                let before = std::mem::replace(&mut self.sound_panel.solo, only);
                self.before = Some(Before::PadSolo(pad, before));
            }
        }
        self.sound.set_solo_pads(&self.sound_panel.solo);
        self.show_sound();
    }

    /// The same as [`press_mute`](Self::press_mute), for a pad of the chosen track.
    pub(super) fn press_pad_mute(&mut self, pad: PadId, option: bool) {
        let before = self.before.take();
        let Some(track) = self.song().track(self.tracks.chosen) else {
            return;
        };
        let pads = track.pads().map(|(id, pad)| (id, pad.info().muted));
        let (own, others): (Vec<_>, Vec<_>) = pads.partition(|(id, _)| *id == pad);
        let wanted: Vec<_> = if !option {
            own.into_iter().map(|(id, muted)| (id, !muted)).collect()
        } else {
            match before {
                Some(Before::PadMute(pressed, before))
                    if pressed == pad && others.iter().all(|(_, muted)| *muted) =>
                {
                    before
                }
                _ => {
                    let wanted = others.iter().map(|(id, _)| (*id, true)).collect();
                    self.before = Some(Before::PadMute(pad, others));
                    wanted
                }
            }
        };
        let commands = self.pad_mute_commands(wanted.into_iter());
        self.one_step(commands);
    }

    /// Stops every solo, of tracks and of pads. It is not an edit.
    pub(super) fn clear_solo(&mut self) {
        self.before = None;
        self.solo.clear();
        self.sound_panel.solo.clear();
        self.sound.set_solo_pads(&self.sound_panel.solo);
        self.show_song();
    }

    /// Unmutes every track and pad, as one step to undo.
    pub(super) fn clear_mutes(&mut self) {
        self.before = None;
        let song = self.song();
        let tracks: Vec<_> = song.tracks().map(|(id, _)| (id, false)).collect();
        let pads: Vec<_> = (song.tracks())
            .flat_map(|(_, track)| track.pads().map(|(id, _)| (id, false)))
            .collect();
        let mut commands = self.mute_commands(tracks.into_iter());
        commands.extend(self.pad_mute_commands(pads.into_iter()));
        self.one_step(commands);
    }

    /// Whether there is any solo, and any mute.
    pub(super) fn solos_and_mutes(&self) -> [bool; 2] {
        let solo = !self.solo.is_empty() || !self.sound_panel.solo.is_empty();
        let muted = self
            .song()
            .tracks()
            .any(|(_, track)| track.info().muted || track.pads().any(|(_, pad)| pad.info().muted));
        [solo, muted]
    }

    /// Lights the buttons that clear them.
    pub(super) fn show_clears(&mut self) {
        let lit = self.solos_and_mutes();
        self.mixer.show_clears(&mut self.tree, lit);
        self.tracks.list.show_clears(&mut self.tree, lit);
    }
}
