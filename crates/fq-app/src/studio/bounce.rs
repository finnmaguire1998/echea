//! Bouncing and freezing tracks, and the other ways of making a sound out of them. The render
//! is on its own thread, as an export is, so the song keeps playing, and it can be cancelled.

use std::collections::BTreeSet;

use fq_compiler::Part;
use fq_devices::sampler;
use fq_model::SoundFile;
use fq_model::{
    ClipId, Command, DeviceId, Frozen, Pad, PadInfo, PlacedSound, SoundClip, SoundTimes, Track,
    TrackId, TrackInfo, WhatSound, Zone,
};

use super::arrange::Copied;
use super::dropping::TOO_MUCH_ON_TIMELINE;
use super::*;
use crate::loader::Wait;
use crate::track_list::place_of;

const BUSY: &str = "Wait for the sound to be made, or press Escape.";
const NOTHING: &str = "There is nothing to render on this track.";
const CHANGED: &str = "The clips have changed, so they were not joined.";
const NOWHERE: &str = "Save the song first, so that the sound has somewhere to go.";

/// What the rendered sound is for.
pub(super) enum Purpose {
    /// A new sound track below, with the source muted.
    Bounce,
    /// The track plays the render instead.
    Freeze,
    /// A new track whose instrument plays the render.
    Instrument,
    /// The clips are replaced by one clip of the render.
    Join(BTreeSet<ClipId>),
    /// The render goes at this tick, on this sound track or a new one.
    Paste { at: i64, to: Option<TrackId> },
}

impl Purpose {
    fn doing(&self) -> &'static str {
        match self {
            Self::Bounce => "Bouncing",
            Self::Freeze => "Freezing",
            Self::Instrument => "Making an instrument from",
            Self::Join(_) => "Joining",
            Self::Paste { .. } => "Pasting",
        }
    }
}

enum State {
    /// Waits for every sound of the song to be read.
    Waiting(Box<Wait>, Part),
    Running(Export),
    /// The new file, which is being read, and where it starts.
    Reading(SoundFile, i64),
}

/// A render that is being made.
pub(super) struct Render {
    purpose: Purpose,
    track: TrackId,
    /// The song as it was, to tell whether a frozen track is out of date.
    snapshot: Song,
    name: String,
    state: Option<State>,
}

impl<O: Output> Studio<O> {
    /// What to say while one is being made.
    pub(super) fn render_status(&self) -> Option<String> {
        let render = self.render.as_ref()?;
        let percent = match &render.state {
            Some(State::Running(export)) => export.percent(),
            Some(State::Reading(..)) => 100,
            _ => 0,
        };
        let name = crate::drop::short(&render.name);
        let doing = render.purpose.doing();
        Some(format!(
            "{doing} “{name}”: {percent}%. Press Escape to cancel."
        ))
    }

    /// Lets a render that a test holds back run.
    #[cfg(test)]
    pub(super) fn release_render(&self) {
        if let Some(State::Running(export)) = self.render.as_ref().and_then(|r| r.state.as_ref()) {
            export.release();
        }
    }

    pub(super) fn cancel_render(&mut self) {
        let Some(render) = self.render.take() else {
            return;
        };
        if matches!(render.state, Some(State::Waiting(..))) {
            self.loader.end_wait(None);
        }
        // Dropping an export cancels it.
        self.note_message = Some("Cancelled.".into());
    }

    /// Starts rendering `part` of `song`, which is usually the one that is open.
    fn start_render(&mut self, purpose: Purpose, song: Song, part: Part) {
        if self.render.is_some() || self.is_exporting() {
            self.note_message = Some(BUSY.into());
            return;
        }
        if self.files.media().is_none() {
            self.note_message = Some(NOWHERE.into());
            return;
        }
        let Some(track) = song.track(part.track) else {
            return;
        };
        if track.clips().next().is_none()
            && track.sound_clips().next().is_none()
            && track.frozen().is_none()
        {
            self.note_message = Some(NOTHING.into());
            return;
        }
        let name = track.info().name.clone();
        let wait = self.loader.wait_for(song);
        self.render = Some(Render {
            purpose,
            track: part.track,
            snapshot: self.song().clone(),
            name,
            state: Some(State::Waiting(Box::new(wait), part)),
        });
        self.follow_render();
    }

    /// Starts a render once every sound is ready, and uses it once it is made. Returns whether
    /// anything changed.
    pub(super) fn follow_render(&mut self) -> bool {
        let Some(render) = &mut self.render else {
            return false;
        };
        match render.state.take() {
            Some(State::Waiting(wait, part)) if wait.is_over() => {
                self.loader.end_wait(None);
                let Some(media) = self.files.media() else {
                    self.render = None;
                    self.note_message = Some(NOWHERE.into());
                    return true;
                };
                match Export::render(wait.song, wait.sounds, part, media, render.name.clone()) {
                    Ok(export) => render.state = Some(State::Running(export)),
                    Err(error) => {
                        self.render = None;
                        self.note_message = Some(format!("That was not done: {error}."));
                    }
                }
                true
            }
            Some(State::Running(mut export)) => {
                let Some(ended) = export.take_result() else {
                    render.state = Some(State::Running(export));
                    return false;
                };
                let Some(render) = self.render.take() else {
                    return false;
                };
                match ended {
                    Ended::Made { sound, start } => {
                        // Read before the song plays it, so that there is no gap.
                        if let Some(media) = self.files.media() {
                            self.loader.fetch(&sound, media);
                        }
                        let mut render = render;
                        render.state = Some(State::Reading(sound, start));
                        self.render = Some(render);
                    }
                    Ended::Silent => self.note_message = Some(NOTHING.into()),
                    Ended::Failed(why) => self.note_message = Some(why),
                    _ => {}
                }
                true
            }
            Some(State::Reading(sound, start)) if self.loader.has_fetched(&sound) => {
                let Some(render) = self.render.take() else {
                    return false;
                };
                self.use_render(render, sound, start);
                true
            }
            state => {
                render.state = state;
                false
            }
        }
    }

    fn use_render(&mut self, render: Render, sound: SoundFile, start: i64) {
        let Render {
            purpose,
            track,
            snapshot,
            name,
            ..
        } = render;
        if self.song().track(track).is_none() {
            self.note_message = Some(format!("“{name}” was removed, so nothing was done."));
            return;
        }
        let frozen_in = |song: &Song| song.track(track).and_then(Track::frozen).is_some();
        if matches!(purpose, Purpose::Freeze) && frozen_in(&snapshot) && !frozen_in(self.song()) {
            self.note_message = Some(format!("“{name}” was unfrozen, so it stays that way."));
            return;
        }
        if let Purpose::Join(clips) = &purpose
            && clips
                .iter()
                .any(|id| self.song().sound_clip(*id) != snapshot.sound_clip(*id))
        {
            self.note_message = Some(CHANGED.into());
            return;
        }
        // The frozen file of a track that is frozen again makes no more room.
        let without = self.song().track(track).and_then(Track::frozen);
        let without = matches!(purpose, Purpose::Freeze)
            .then(|| without.map(|frozen| frozen.sound.file.clone()))
            .flatten();
        let refused = match purpose {
            Purpose::Instrument => Ok(()),
            _ => self.check_timeline(std::iter::once(&sound), without.as_deref()),
        };
        if refused.is_err() {
            self.note_message = Some(TOO_MUCH_ON_TIMELINE.into());
            return;
        }
        self.keep_reshape();
        self.history.end_step();
        let before = self.song().clone();
        let made = match purpose {
            Purpose::Bounce => self.add_bounce(track, sound, start),
            Purpose::Freeze => self.freeze_to(track, &snapshot, sound, start),
            Purpose::Instrument => self.add_instrument(track, sound),
            Purpose::Join(clips) => self.replace_with_sound(track, &clips, sound, start),
            Purpose::Paste { at, to } => self.paste_sound(track, at, to, sound),
        };
        if let Err(error) = made {
            self.note_message = Some(format!("That was not done, because {error}."));
        }
        self.history.end_step();
        self.choose_after(&before);
        self.show_song();
    }

    /// A sound track below the source with the render, at its volume and pan, and the source
    /// muted, as one undo step.
    fn add_bounce(
        &mut self,
        source: TrackId,
        sound: SoundFile,
        start: i64,
    ) -> Result<(), EditError> {
        let Some(info) = self.song().track(source).map(|t| t.info().clone()) else {
            return Ok(());
        };
        let place = place_of(self.song(), source).map_or(usize::MAX, |place| place + 1);
        let id = self.song().new_track_id();
        let clip_id = self.song().new_clip_id();
        let mut new = self.song().new_track_info();
        new.name = tracks::free_name(self.song(), &format!("{} bounce", info.name));
        new.volume_db = info.volume_db;
        new.pan = info.pan;
        let clip = SoundClip {
            times: SoundTimes::whole(start, &sound),
            sound,
        };
        let track = Track::new(new, self.song().new_device_id())
            .with_kind(Track::SOUND)
            .with_sound_clip(clip_id, clip);
        let muted = TrackInfo {
            muted: true,
            ..info
        };
        let commands = [
            Command::AddTrack(id, place, Box::new(track)),
            Command::ChangeTrack(source, muted),
        ];
        self.history.apply_to(None, &commands)?;
        self.tracks.chosen = id;
        self.tracks.clip = Some(clip_id);
        Ok(())
    }

    /// Replaces a track by itself with another frozen sound, or none, as one undo step.
    fn set_frozen(&mut self, id: TrackId, frozen: Option<Frozen>) -> Result<(), EditError> {
        let song = self.song();
        let Some(track) = song.track(id).cloned() else {
            return Ok(());
        };
        let place = place_of(song, id).unwrap_or(usize::MAX);
        let mut commands = vec![
            Command::RemoveTrack(id),
            Command::AddTrack(id, place, Box::new(track.with_frozen(frozen))),
        ];
        // A song keeps at least one track, so another stands in while it is gone.
        if song.tracks().count() == 1 {
            let other = song.new_track_id();
            let stand_in = Track::new(song.new_track_info(), song.new_device_id());
            commands.insert(0, Command::AddTrack(other, 1, Box::new(stand_in)));
            commands.push(Command::RemoveTrack(other));
        }
        self.history.apply_to(None, &commands)?;
        Ok(())
    }

    fn freeze_to(
        &mut self,
        id: TrackId,
        snapshot: &Song,
        sound: SoundFile,
        start: i64,
    ) -> Result<(), EditError> {
        let frozen = Frozen {
            sound,
            start,
            fingerprint: snapshot.fingerprint(id),
        };
        self.set_frozen(id, Some(frozen))
    }

    fn add_instrument(&mut self, source: TrackId, sound: SoundFile) -> Result<(), EditError> {
        let name = self.song().track(source).map(|t| t.info().name.clone());
        let name = format!("{} instrument", name.unwrap_or_default());
        let song = self.song().clone();
        let (add, id, clip) = self.track_for(&song, Some(&name), |_, track| {
            track
                .with_kind(sampler::ID)
                .with_zone(Some(Zone::whole(sound)))
        });
        self.history.apply_to(None, &[add])?;
        self.tracks.chosen = id;
        self.tracks.clip = Some(clip);
        Ok(())
    }

    fn replace_with_sound(
        &mut self,
        track: TrackId,
        clips: &BTreeSet<ClipId>,
        sound: SoundFile,
        start: i64,
    ) -> Result<(), EditError> {
        let id = self.song().new_clip_id();
        let clip = SoundClip {
            times: SoundTimes::whole(start, &sound),
            sound,
        };
        let mut commands: Vec<_> = clips.iter().map(|id| Command::RemoveClip(*id)).collect();
        commands.push(Command::AddSoundClip(track, id, Box::new(clip)));
        self.history.apply_to(None, &commands)?;
        self.tracks.chosen = track;
        self.tracks.clip = Some(id);
        Ok(())
    }

    fn paste_sound(
        &mut self,
        source: TrackId,
        at: i64,
        to: Option<TrackId>,
        sound: SoundFile,
    ) -> Result<(), EditError> {
        let to = to.filter(|to| self.song().track(*to).is_some_and(Track::is_sound));
        let Some(track) = to else {
            let name = self.song().track(source).map(|t| t.info().name.clone());
            let name = format!("{} sound", name.unwrap_or_default());
            let id = self.song().new_track_id();
            let clip_id = self.song().new_clip_id();
            let mut info = self.song().new_track_info();
            info.name = tracks::free_name(self.song(), &name);
            let clip = SoundClip {
                times: SoundTimes::whole(at, &sound),
                sound,
            };
            let track = Track::new(info, self.song().new_device_id())
                .with_kind(Track::SOUND)
                .with_sound_clip(clip_id, clip);
            let place = place_of(self.song(), source).map_or(usize::MAX, |place| place + 1);
            let add = Command::AddTrack(id, place, Box::new(track));
            self.history.apply_to(None, &[add])?;
            self.tracks.chosen = id;
            self.tracks.clip = Some(clip_id);
            return Ok(());
        };
        let id = self.song().new_clip_id();
        let placed = PlacedSound {
            track,
            times: SoundTimes::whole(at, &sound),
            what: WhatSound::Add(sound),
        };
        let commands = self.song().place_all(&[], &[placed])?;
        self.history.apply_to(None, &commands)?;
        self.tracks.chosen = track;
        self.tracks.clip = Some(id);
        Ok(())
    }

    pub(super) fn bounce_track(&mut self, effects: bool) {
        let part = Part {
            track: self.tracks.chosen,
            effects,
            clips: None,
        };
        self.start_render(Purpose::Bounce, self.song().clone(), part);
    }

    pub(super) fn make_instrument(&mut self) {
        let part = self.whole_track();
        self.start_render(Purpose::Instrument, self.song().clone(), part);
    }

    fn whole_track(&self) -> Part {
        Part {
            track: self.tracks.chosen,
            effects: true,
            clips: None,
        }
    }

    /// Whether the chosen track is frozen.
    pub(super) fn is_frozen(&self) -> bool {
        let track = self.song().track(self.tracks.chosen);
        track.is_some_and(|track| track.frozen().is_some())
    }

    /// Freezes the chosen track, or unfreezes it.
    pub(super) fn freeze_or_unfreeze(&mut self) {
        if self.is_frozen() {
            self.keep_reshape();
            self.history.end_step();
            if let Err(error) = self.set_frozen(self.tracks.chosen, None) {
                self.note_message = Some(format!("That was not done, because {error}."));
            }
            self.history.end_step();
            self.show_song();
        } else {
            self.freeze(self.tracks.chosen);
        }
    }

    /// Renders this track as it is now, without what it is frozen to, and freezes it to that.
    pub(super) fn freeze(&mut self, id: TrackId) {
        let Some(track) = self.song().track(id) else {
            return;
        };
        if track.is_sound() {
            self.note_message = Some("A track of sound is light already.".into());
            return;
        }
        let song = self.song().thawed(id).into_owned();
        let part = Part {
            track: id,
            effects: true,
            clips: None,
        };
        self.start_render(Purpose::Freeze, song, part);
    }

    /// Joins the chosen clips into one: notes by merging them, and sound by rendering them
    /// into a new file.
    pub(super) fn join_clips(&mut self) {
        let chosen: BTreeSet<_> = self
            .tracks
            .list
            .timeline()
            .selection()
            .into_iter()
            .collect();
        let Some((track, sound)) = joinable(self.song(), &chosen) else {
            self.note_message = Some("Choose two or more clips on one track.".into());
            return;
        };
        if sound {
            let part = Part {
                track,
                effects: false,
                clips: Some(chosen.clone()),
            };
            self.start_render(Purpose::Join(chosen), self.song().clone(), part);
            return;
        }
        let Some(commands) = self.song().join(&chosen) else {
            return;
        };
        self.keep_reshape();
        self.history.end_step();
        let before = self.song().clone();
        if let Err(error) = self.history.apply_to(None, &commands) {
            self.note_message = Some(format!("That was not done, because {error}."));
        }
        self.history.end_step();
        self.choose_after(&before);
        self.show_song();
    }

    /// Pastes what the copied clips sounded like, at the cursor. It goes on the chosen track
    /// if that holds sound, and otherwise on a new one.
    pub(super) fn paste_as_sound(&mut self) {
        let at = self.tracks.list.timeline().cursor();
        self.paste_as_sound_at(at, self.tracks.chosen);
    }

    /// The same, at this tick and on this track.
    pub(super) fn paste_as_sound_at(&mut self, at: i64, on: TrackId) {
        let Some(source) = self.copied_track() else {
            self.note_message = Some("Copy clips of one track in this song first.".into());
            return;
        };
        let Some((song, clips)) = self.with_copied_clips(source) else {
            self.note_message = Some("The track they came from is gone.".into());
            return;
        };
        let to = Some(on).filter(|id| *id != source);
        let part = Part {
            track: source,
            effects: true,
            clips: Some(clips),
        };
        self.start_render(Purpose::Paste { at, to }, song, part);
    }

    /// The one track that every copied clip came from.
    pub(super) fn copied_track(&self) -> Option<TrackId> {
        let mut tracks = self.copied.iter().map(Copied::track);
        let first = tracks.next()?;
        first.filter(|_| tracks.all(|track| track == first))
    }

    /// The song with only the copied clips on their track, and the ids of those.
    fn with_copied_clips(&self, source: TrackId) -> Option<(Song, BTreeSet<ClipId>)> {
        let mut song = self.song().clone();
        let track = song.track(source)?;
        let old: Vec<_> = (track.clips().map(|(id, _)| id))
            .chain(track.sound_clips().map(|(id, _)| id))
            .collect();
        for id in old {
            song.apply(Command::RemoveClip(id)).ok()?;
        }
        for copied in &self.copied {
            let commands = copied.put_on(&song, source).ok()?;
            for command in commands {
                song.apply(command).ok()?;
            }
        }
        let track = song.track(source)?;
        let ids = (track.clips().map(|(id, _)| id))
            .chain(track.sound_clips().map(|(id, _)| id))
            .collect();
        Some((song, ids))
    }
}

/// The wait that the loader keeps filling, if a render waits for sounds.
pub(super) fn waiting(render: &mut Option<Render>) -> Option<&mut Wait> {
    match render.as_mut()?.state.as_mut()? {
        State::Waiting(wait, _) => Some(wait),
        State::Running(_) | State::Reading(..) => None,
    }
}

/// The track of these clips, and whether they are of sound, if they can be joined.
pub(super) fn joinable(song: &Song, clips: &BTreeSet<ClipId>) -> Option<(TrackId, bool)> {
    let mut tracks = clips.iter().map(|id| song.track_of(*id));
    let first = tracks.next()??;
    let sound = song.track(first)?.is_sound();
    (clips.len() > 1 && tracks.all(|track| track == Some(first))).then_some((first, sound))
}

impl<O: Output> Studio<O> {
    /// The file that every clip of this track of sound plays, with the part of it that the
    /// first clip plays, if there is only one file.
    pub(super) fn one_file_of(&self, id: TrackId) -> Option<(SoundFile, u64, u64)> {
        let track = self.song().track(id)?;
        if let Some(zone) = track.zone().filter(|_| track.kind() == sampler::ID) {
            return Some((zone.sound.clone(), zone.start, zone.end));
        }
        let mut clips = track.sound_clips();
        let (_, first) = clips.next()?;
        let file = &first.sound;
        clips
            .all(|(_, clip)| clip.sound.file == file.file)
            .then(|| {
                let from = first.times.from;
                (file.clone(), from, from + first.times.length)
            })
    }

    /// A new drum track whose first pad plays the one file of this track, at the volume
    /// and pan of the track, which is muted.
    pub(super) fn make_drum_pad(&mut self) {
        let source = self.tracks.chosen;
        let Some((sound, start, end)) = self.one_file_of(source) else {
            return;
        };
        let Some(info) = self.song().track(source).map(|t| t.info().clone()) else {
            return;
        };
        let song = self.song().clone();
        let mut zone = Zone::whole(sound);
        (zone.start, zone.end) = (start, end);
        (zone.loop_start, zone.loop_end) = (start, end);
        let pad_info = PadInfo {
            note: FIRST_PAD,
            name: drum_name(&info.name),
            color: info.color,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: Default::default(),
        };
        let pad_id = song.new_pad_id();
        let pad = Pad::new(pad_info, DeviceId::new(song.new_device_id().number() + 1))
            .with_kind(sampler::ID)
            .with_zone(Some(zone));
        let name = format!("{} drums", info.name);
        let (add, id, clip) = self.track_for(&song, Some(&name), |_, track| {
            track.with_kind(Track::RACK).with_pad(pad_id, pad)
        });
        let muted = TrackInfo {
            muted: true,
            ..info
        };
        self.keep_reshape();
        self.history.end_step();
        let before = self.song().clone();
        let commands = [add, Command::ChangeTrack(source, muted)];
        if let Err(error) = self.history.apply_to(None, &commands) {
            self.note_message = Some(format!("That was not done, because {error}."));
        } else {
            self.tracks.chosen = id;
            self.tracks.clip = Some(clip);
        }
        self.history.end_step();
        self.choose_after(&before);
        self.show_song();
    }
}

/// The note of the first pad of a drum kit.
const FIRST_PAD: u8 = 36;

fn drum_name(name: &str) -> String {
    name.chars().take(TrackInfo::MOST_NAME).collect()
}
