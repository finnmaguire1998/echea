//! What the screen shows about the clips of sound, and what can be done with their files.

use std::{collections::BTreeMap, sync::Arc};

use fq_model::{ClipId, Song};

use super::{tracks::place_of_clip, *};
use crate::{
    drop::Over,
    loader::Trouble,
    shell::NotesPanel,
    timeline::FileState,
    wave_view::{Shown, WaveView},
};

impl<O: Output> Studio<O> {
    /// What is known of a sound of the timeline.
    fn file_state(&self, file: &str) -> FileState {
        match (self.loader.overview(file), self.loader.trouble(file)) {
            (Some(overview), _) => FileState::Ready(Arc::clone(overview)),
            (None, Some(Trouble::Missing)) => FileState::Missing,
            (None, Some(Trouble::Damaged)) => FileState::Damaged,
            (None, None) => FileState::Reading,
        }
    }

    /// Tells the timeline about each file. Call it before the song is shown on it.
    pub(super) fn show_timeline_files(&mut self, song: &Song) {
        let files: BTreeMap<_, _> = song
            .timeline_files()
            .map(|sound| (sound.file.clone(), self.file_state(&sound.file)))
            .collect();
        self.tracks.list.timeline().set_files(files);
    }

    /// Draws the clips again, after more has been read.
    pub(super) fn show_clips(&mut self) {
        let song = self.history.song().clone();
        if song.timeline_files().next().is_none() {
            return;
        }
        self.show_timeline_files(&song);
        let (track, clip) = (self.tracks.chosen, self.tracks.clip);
        self.tracks.list.timeline().show(&song, track, clip);
        self.show_wave();
    }

    /// Whether the chosen track holds sound.
    pub(super) fn holds_sound(&self) -> bool {
        let track = self.song().track(self.tracks.chosen);
        track.is_some_and(Track::is_sound)
    }

    /// Makes the first tab fit the chosen track: its notes, or the sound of its clip.
    pub(super) fn show_wave(&mut self) {
        let holds_sound = self.holds_sound();
        if self.ids.holds_sound != holds_sound {
            let had_keys = self.tree.focused() == Some(self.ids.roll)
                || self.tree.focused() == Some(self.ids.wave);
            self.ids.holds_sound = holds_sound;
            if holds_sound {
                self.show_reshape_panel(false);
            }
            let panel = self.tree.get_mut::<NotesPanel>(self.ids.notes);
            panel.expect("this widget is the notes panel").show_wave = holds_sound;
            let names = tab_names(holds_sound, self.shell_ref().shown_panel());
            let tabs = self.tree.get_mut::<Tabs>(self.ids.tabs);
            tabs.expect("this widget is the tabs").set_names(names);
            let parts = self.ids.parts();
            self.shell().set_parts(parts);
            self.to_panel |= had_keys;
        }
        if !holds_sound {
            return;
        }
        let shown = self.shown_clip();
        let view = self.tree.get_mut::<WaveView>(self.ids.wave);
        view.expect("this widget is the wave").show(shown);
    }

    /// The chosen clip of sound, as the Wave tab shows it.
    fn shown_clip(&self) -> Option<Shown> {
        let song = self.song();
        let id = self.tracks.clip?;
        let clip = song.sound_clip(id)?;
        let track = song.track(self.tracks.chosen)?;
        let times = place_of_clip(song, id)?;
        let rate = clip.sample_rate();
        let (sound, from) = clip.drawn();
        let cursor = self.tracks.list.timeline().cursor();
        let per_tick = song.tempo().samples_per_tick(rate.into());
        let share = (cursor - times.start) as f64 * per_tick / clip.times.length as f64;
        Some(Shown {
            name: sound.name.clone(),
            seconds: clip.times.length as f64 / f64::from(rate.max(1)),
            rate,
            bar: fq_time::bar_at(times.start),
            state: self.file_state(&sound.file),
            from,
            length: clip.times.length,
            cursor: (0.0..=1.0).contains(&share).then_some(share as f32),
            color: track.info().color,
        })
    }

    /// Moves the cursor to this share of the clip that the Wave tab shows.
    pub(super) fn point_in_wave(&mut self, share: f64) {
        let song = self.song();
        let Some((id, clip)) = self
            .tracks
            .clip
            .and_then(|id| Some((id, song.sound_clip(id)?)))
        else {
            return;
        };
        let Some(times) = place_of_clip(song, id) else {
            return;
        };
        let per_tick = clip.samples_per_tick(song.tempo());
        let ticks = share * clip.times.length as f64 / per_tick;
        let at = times.start.saturating_add(ticks.round() as i64);
        self.move_cursor(at.min(Song::LONGEST));
    }

    /// Moves the cursor to the grid line before or after it, for an arrow in the Wave tab.
    pub(super) fn step_in_wave(&mut self, later: bool) {
        let cursor = self.tracks.list.timeline().cursor();
        let grid = self.tracks.list.timeline().grid();
        self.move_cursor(crate::clip_drag::next_line(cursor, later, grid));
    }

    /// Asks for the file that the chosen clip is to play from now on.
    pub(super) fn find_file(&mut self) {
        if let Some(clip) = self.tracks.clip {
            self.find_file_of(clip);
        }
    }

    pub(super) fn find_file_of(&mut self, clip: ClipId) {
        self.files.ask_for_sounds(Some(Over::Find(clip)), false);
    }

    /// Whether a clip's sound cannot be played, so that its file can be looked for.
    pub(super) fn is_lost(&self, clip: ClipId) -> bool {
        let clip = self.song().sound_clip(clip);
        let mut heard = clip.into_iter().flat_map(|clip| clip.heard());
        heard.any(|sound| self.loader.trouble(&sound.file).is_some())
    }
}
