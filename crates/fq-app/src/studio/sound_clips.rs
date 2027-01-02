//! What the screen shows about the clips of sound, and what can be done with their files.

use std::{collections::BTreeMap, sync::Arc};

use fq_model::{ClipId, Song, SoundTimes};
use fq_time::TICKS_PER_SIXTEENTH;
use fq_ui::{button::Button, slider::Slider};

use super::{tracks::place_of_clip, *};
use crate::{
    drop::Over,
    loader::Trouble,
    shell::NotesPanel,
    timeline::FileState,
    wave_view::{Shown, WaveView},
};

/// Normalise raises the loudest sample to this, in decibels. The main output softens what is
/// above 0.8 of full level, which is just under 2 dB down.
const SAFE_PEAK: f64 = -2.0;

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
        let level = shown.as_ref().map_or(0, |shown| shown.level);
        view.expect("this widget is the wave").show(shown);
        let slider = self.tree.get_mut::<Slider>(self.ids.level);
        let slider = slider.expect("this widget is the level");
        slider.set_value(f64::from(level) / 10.0);
    }

    /// The chosen clip of sound, as the Wave tab shows it.
    fn shown_clip(&self) -> Option<Shown> {
        let song = self.song();
        let id = self.tracks.clip?;
        let clip = song.sound_clip(id)?;
        let track = song.track(self.tracks.chosen)?;
        let times = place_of_clip(song, id)?;
        let rate = clip.sound.sample_rate;
        let cursor = self.tracks.list.timeline().cursor();
        let per_tick = song.tempo().samples_per_tick(rate.into());
        let share = (cursor - times.start) as f64 * per_tick / clip.times.length as f64;
        Some(Shown {
            name: clip.sound.name.clone(),
            seconds: clip.times.length as f64 / f64::from(rate.max(1)),
            rate,
            bar: fq_time::bar_at(times.start),
            state: self.file_state(&clip.sound.file),
            level: clip.times.level,
            from: clip.times.from,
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
        let per_tick = song.tempo().samples_per_tick(clip.sound.sample_rate.into());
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

    /// Moves the sound inside the chosen clip this far to the right, as a share of the clip.
    /// The clip stays where it is.
    pub(super) fn slide_in_wave(&mut self, share: f64) {
        let Some(id) = self.tracks.clip else { return };
        let Some(clip) = self.song().sound_clip(id) else {
            return;
        };
        let samples = (share * clip.times.length as f64).round() as i64;
        self.slide(id, -samples);
    }

    /// The same by a sixteenth, later or earlier.
    pub(super) fn nudge_in_wave(&mut self, later: bool) {
        let Some(id) = self.tracks.clip else { return };
        let Some(clip) = self.song().sound_clip(id) else {
            return;
        };
        let per_tick = self
            .song()
            .tempo()
            .samples_per_tick(clip.sound.sample_rate.into());
        let samples = (per_tick * TICKS_PER_SIXTEENTH as f64).round() as i64;
        self.slide(id, if later { -samples } else { samples });
    }

    /// Starts the chosen clip this many samples later in its file. One that does not repeat
    /// stops at the file's ends.
    fn slide(&mut self, id: ClipId, by: i64) {
        let song = self.song();
        let (Some(clip), Some(track)) = (song.sound_clip(id), song.track_of(id)) else {
            return;
        };
        let (times, frames) = (clip.times, clip.sound.frames);
        let repeats = times.from.saturating_add(times.length) > frames;
        let from = if repeats {
            times.after(by, frames)
        } else {
            let last = (frames - times.length) as i64;
            (times.from as i64).saturating_add(by).clamp(0, last) as u64
        };
        if from == times.from {
            return;
        }
        let new = SoundTimes { from, ..times };
        self.apply(Command::ChangeSoundClip(id, track, new));
    }

    /// Gives the chosen clip this level, and remembers it for its file.
    pub(super) fn set_level(&mut self, db: f64) {
        let level = (db * 10.0).round() as i16;
        self.give_level(level.clamp(SoundTimes::QUIETEST, SoundTimes::LOUDEST));
    }

    fn give_level(&mut self, level: i16) {
        let Some(id) = self.tracks.clip else { return };
        let song = self.song();
        let (Some(clip), Some(track)) = (song.sound_clip(id), song.track_of(id)) else {
            return;
        };
        let file = clip.sound.file.clone();
        let times = SoundTimes {
            level,
            ..clip.times
        };
        if times != clip.times {
            self.apply(Command::ChangeSoundClip(id, track, times));
        }
        self.levels
            .remember(self.folder.as_deref(), &file, times.level);
    }

    /// Raises or lowers the chosen clip so that its loudest sample is just under where the
    /// main output would soften it.
    pub(super) fn normalise(&mut self) {
        let Some(peak) = self.peak_of_clip() else {
            self.note_message = Some("This clip cannot be read yet.".into());
            return;
        };
        if peak <= 0.0 {
            self.note_message = Some("This clip is silent.".into());
            return;
        }
        // Rounded down, so that it never goes over.
        let level = ((SAFE_PEAK - 20.0 * f64::from(peak).log10()) * 10.0).floor();
        let (low, high) = (SoundTimes::QUIETEST, SoundTimes::LOUDEST);
        self.give_level(level.clamp(low.into(), high.into()) as i16);
        self.history.end_step();
    }

    /// The loudest sample of the file that the chosen clip plays, where 1 is full level.
    fn peak_of_clip(&self) -> Option<f32> {
        let clip = self.song().sound_clip(self.tracks.clip?)?;
        let sound = self.loader.sounds().long(&clip.sound.file)?;
        let first = sound.levels().first()?;
        let frames = sound.frames();
        let from = usize::try_from(clip.times.from).ok()?;
        let length = usize::try_from(clip.times.length).ok()?.min(frames);
        let mut space = [0.0_f32; 4_096];
        let mut peak = 0.0_f32;
        for side in [Some(&first.left), first.right.as_ref()]
            .into_iter()
            .flatten()
        {
            // What repeats is read once.
            let mut done = 0;
            while done < length {
                let at = (from + done) % frames.max(1);
                let count = space.len().min(length - done).min(frames - at);
                let part = space.get_mut(..count)?;
                side.read(at as i64, part);
                peak = part.iter().fold(peak, |peak, s| peak.max(s.abs()));
                done += count.max(1);
            }
        }
        Some(peak)
    }

    /// Draws the shape in the Wave tab taller, or as it is again. No sound changes.
    pub(super) fn draw_taller(&mut self) {
        let view = self.tree.get_mut::<WaveView>(self.ids.wave);
        let view = view.expect("this widget is the wave");
        view.tall = !view.tall;
        let tall = view.tall;
        let button = self.tree.get_mut::<Button>(self.ids.taller);
        button.expect("this widget is a button").set_primary(tall);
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
        clip.is_some_and(|clip| self.loader.trouble(&clip.sound.file).is_some())
    }
}
