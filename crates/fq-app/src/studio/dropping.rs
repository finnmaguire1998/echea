//! Sound files that someone drops on the window or chooses, on their way into the song.

use std::collections::{BTreeMap, BTreeSet};

use fq_engine::sample::SoundData;
use fq_media::Info;
use fq_model::{
    ClipId, ControlId, Key, Pad, PadId, PlacedSound, Recorded, SoundClip, SoundFile, SoundTimes,
    TrackId, TrackInfo, WhatSound, Zone,
};
use fq_time::bar_at;

use super::browser::loop_of;
use super::parts::Waiting;
use super::*;
use crate::effect_row;
use crate::export::Wanted;
use crate::{
    drop::{self, Over, Plan, Sign},
    file_key::{self, Of},
    loader::{Added, Batch, Trouble, recordings},
    loop_name::find_loop,
    rack,
    sound_panel::{OWN_PITCH, PLAY},
    track_list::{Landing, place_of},
    waveform::Asked,
};

pub const TOO_MUCH: &str = "A song can have 15 minutes of sounds in all.";
/// The sampler's controls for how far it is moved, and for its loop.
const TUNE: ControlId = ControlId(2);
const LOOP: ControlId = ControlId(8);
pub const TOO_MUCH_ON_TIMELINE: &str =
    "A song can have 30 minutes of sound on its timeline, and files above 48 kHz count for more.";
/// The 30 minutes, whatever the rates of the files.
const MOST_SECONDS: f64 = 1_800.0;
const TOO_MANY: &str = "A song can have 128 sound files.";

/// A sound of up to this many seconds plays to its end. A longer one stops with its key.
const LONGEST_HIT: u64 = 2;
/// How hard a new sound plays once by itself.
const VELOCITY: u8 = TRY_SOUND.1;

/// What a sampler's own pitch is at first.
const FIRST_PITCH: u8 = 48;

/// Files that are held over the window.
#[derive(Default)]
pub struct Hovering {
    files: drop::Files,
    /// `None` until the window says.
    point: Option<[f32; 2]>,
    sign: Option<Sign>,
}

/// A track or pad that an export leaves out, because its sound cannot be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Silent {
    /// Of the track or pad.
    name: String,
    what: What,
    sound: String,
    trouble: Trouble,
    /// The track it is on, and the pad if it is one.
    pub(super) track: TrackId,
    pub(super) pad: Option<PadId>,
}

impl Silent {
    /// The name of the track or pad, and "is missing" or "is damaged".
    pub(super) fn said(&self) -> (&str, &'static str) {
        let word = match self.trouble {
            Trouble::Missing => "is missing",
            _ => "is damaged",
        };
        (&self.name, word)
    }
}

/// What has a sound that cannot be played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Track,
    Pad,
    /// A file on the timeline. The rest of its track may be heard.
    File,
}

impl<O: Output> Studio<O> {
    /// Another file is held over the window. Draw again afterwards.
    pub fn hover_file(&mut self, path: PathBuf) {
        self.hovering.get_or_insert_default().files.add(path);
    }

    /// Whether [`move_files`](Self::move_files) wants to know where the pointer is.
    pub fn has_files_over(&self) -> bool {
        self.hovering.is_some()
    }

    /// The pointer that holds the files is here.
    pub fn move_files(&mut self, point: Option<[f32; 2]>) {
        if let Some(hovering) = &mut self.hovering {
            hovering.point = point;
        }
    }

    /// The files have left the window. Returns whether to draw again.
    pub fn leave_files(&mut self) -> bool {
        self.hovering.take().is_some()
    }

    /// Does what the label said. The files are all that were dropped together.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, point: Option<[f32; 2]>) {
        self.hovering = None;
        if self.waits_for_answer() {
            return;
        }
        // The box of Song details takes a picture, and nothing behind it takes anything.
        if self.shell().is_details_open() {
            if let Some(picture) = paths.iter().find(|path| crate::cover::is_picture(path)) {
                self.use_picture(picture);
            }
            return;
        }
        let over = self.over(point);
        // A pack is added to the instruments, wherever it is dropped.
        let (packs, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| is_pack(path));
        let (midi, paths): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|path| drop::is_midi(path));
        let only_others = paths.is_empty() && !(packs.is_empty() && midi.is_empty());
        packs.into_iter().for_each(|pack| self.packs.add(pack));
        if !only_others {
            self.use_files(&drop::Files::new(paths), over);
        }
        let track = over.and_then(|over| match over {
            Over::Track(id) | Over::Pad(id, _) => Some(id),
            Over::Time(track, _) => track,
            Over::Find(_) => None,
        });
        for path in midi {
            self.import_midi(&path, track);
        }
        self.refresh();
    }

    /// What a file dropped at this point is for: the track whose row that is, or the chosen
    /// one in the strip and in the Sound tab, where it can also be one of its pads.
    pub(super) fn over(&mut self, point: Option<[f32; 2]>) -> Option<Over> {
        let point = point?;
        // The list can be too short for a timeline. A sound track in it still takes a file,
        // where the cursor is.
        if !self.tracks.list.is_shown(&self.tree)
            && let Some(Landing::Track(place)) = self.tracks.list.drop_at(&self.tree, point, &[])
            && let Some(track) = self.track_at(place)
            && self.song().track(track).is_some_and(Track::is_sound)
        {
            let cursor = self.tracks.list.timeline().cursor();
            return Some(Over::Time(Some(track), cursor));
        }
        if let Some(at) = self.tracks.list.tick_at(&self.tree, point) {
            let landing = self.tracks.list.drop_at(&self.tree, point, &[]);
            let track = match landing {
                Some(Landing::Track(place)) => self.track_at(place),
                _ => None,
            };
            return Some(Over::Time(track, at));
        }
        if let Some(landing) = self.tracks.list.drop_at(&self.tree, point, &[]) {
            return match landing {
                Landing::Track(place) => self.track_at(place).map(Over::Track),
                Landing::New => None,
            };
        }
        // While its tab does not show, it is not there.
        if !self.shows(SOUND) {
            return None;
        }
        let is_in = |id| self.tree.rect(id).contains(point);
        if !is_in(self.ids.sound.id) {
            return None;
        }
        let track = self.tracks.chosen;
        let panel = &self.sound_panel;
        let mut pads = panel.board.pads.iter();
        let pad = pads.position(|id| panel.is_rack() && is_in(*id));
        Some(pad.map_or(Over::Track(track), |place| {
            Over::Pad(track, panel.pad_note(place))
        }))
    }

    /// Reads these files and puts them in the song, if [`drop::plan`] says so. `over` is
    /// what they are for.
    pub(super) fn use_files(&mut self, files: &drop::Files, over: Option<Over>) {
        let media = self.files.media();
        let (mut plan, mut why) = drop::plan(self.song(), files, over, media.is_some());
        // The same as the label that was shown while they were dragged.
        if matches!(plan, Plan::Clip(..) | Plan::SoundTracks(..))
            && let Some(refusal) = self.why_too_much(&files.paths)
        {
            (plan, why) = (Plan::Nothing, refusal);
        }
        if plan == Plan::Nothing {
            self.note_message = Some(why);
            return;
        }
        self.note_message = None;
        if let Some(media) = media {
            let paths = files.paths.clone();
            self.loader.add(paths, files.folders, plan, &media);
        }
    }

    /// Makes the sign say what dropping the files here would do, after a layout.
    pub(super) fn show_drop(&mut self, text: &mut TextSystem) {
        let Some(point) = self.hovering.as_ref().map(|hovering| hovering.point) else {
            return;
        };
        if self.shell().is_details_open() {
            return;
        }
        let over = self.over(point);
        let can_keep = self.files.media().is_some();
        let Some(mut hovering) = self.hovering.take() else {
            return;
        };
        // Packs and MIDI files go their own way when they are let go, so the label is
        // about the others.
        let paths = &hovering.files.paths;
        let others = paths
            .iter()
            .filter(|path| !drop::is_midi(path) && !is_pack(path));
        let others: Vec<_> = others.cloned().collect();
        let files =
            (!others.is_empty() && others.len() < paths.len()).then(|| drop::Files::new(others));
        let files = files.as_ref().unwrap_or(&hovering.files);
        let (mut plan, mut label) = drop::plan(self.song(), files, over, can_keep);
        if matches!(plan, Plan::Clip(..) | Plan::SoundTracks(..))
            && let Some(why) = self.why_too_much(&files.paths)
        {
            (plan, label) = (Plan::Nothing, why);
        }
        if let Plan::Clip(..) | Plan::SoundTracks(..) = plan {
            // Until a file has been read, whether it fits and how long it is are not known.
            let unread = |path: &PathBuf| self.loader.length(path).is_none();
            if files.paths.iter().any(unread) {
                label = format!("{label}, if it fits · Reading…");
            }
            self.show_clip_outline(&plan, label, &mut hovering, text);
            self.hovering = Some(hovering);
            return;
        }
        let list = &self.tracks.list;
        let mut also = Vec::new();
        let place = match plan {
            Plan::ReplacePad(_) | Plan::AddPads(..) if matches!(over, Some(Over::Pad(..))) => {
                also = self.pads_for(&plan, hovering.files.paths.len());
                self.sound_panel.board.top(&self.tree)
            }
            Plan::Nothing if matches!(over, Some(Over::Pad(..))) => {
                self.sound_panel.board.top(&self.tree)
            }
            Plan::Replace(track) | Plan::AddPads(track, _) => {
                let row = place_of(self.song(), track).map(Landing::Track);
                let row = row.filter(|row| {
                    point.and_then(|point| list.drop_at(&self.tree, point, &[])) == Some(*row)
                });
                match row {
                    Some(row) => list.landing_area(&self.tree, row),
                    None => self.tree.rect(self.ids.sound.id),
                }
            }
            _ => list.landing_area(&self.tree, Landing::New),
        };
        let same = |sign: &Sign| sign.label == label && sign.place == place && sign.also == also;
        if !hovering.sign.as_ref().is_some_and(same) {
            let mut sign = Sign::new(label, place);
            sign.also = also;
            hovering.sign = Some(sign);
        }
        if let Some(sign) = &mut hovering.sign {
            sign.shape(text);
        }
        self.hovering = Some(hovering);
    }

    /// Outlines the clips that would be made on the timeline, as long as their files, and
    /// puts the words below the first.
    fn show_clip_outline(
        &mut self,
        plan: &Plan,
        label: String,
        hovering: &mut Hovering,
        text: &mut TextSystem,
    ) {
        let (place, at) = match *plan {
            Plan::Clip(track, at) => (place_of(self.song(), track), at),
            Plan::SoundTracks(after, at) => {
                let after = after.and_then(|track| place_of(self.song(), track));
                (after.map(|place| place + 1), at)
            }
            _ => return,
        };
        let first = place.unwrap_or(self.song().tracks().count());
        let tempo = self.song().tempo();
        let mut outlines = Vec::new();
        for (down, path) in hovering.files.paths.iter().enumerate() {
            // Until it is known, a bar.
            let seconds = self.loader.length(path);
            let ticks = seconds.map_or(fq_time::bar_start(1), |seconds| {
                (seconds / tempo.samples_per_tick(1.0).max(f64::MIN_POSITIVE)).ceil() as i64
            });
            let area = self
                .tracks
                .list
                .clip_area(&self.tree, first + down, at..at + ticks.max(1));
            outlines.extend(area);
        }
        let song = self.tree.rect(self.ids.song);
        let top = outlines.first().copied().unwrap_or(song);
        let place = Rect::new(top.x, top.y + top.h + 2.0, song.w, drop::HEIGHT);
        let mut sign = Sign::beside(label, place, song);
        sign.also = outlines;
        sign.shape(text);
        hovering.sign = Some(sign);
    }

    /// Why these files would not go on the timeline, as far as is known before they are
    /// read.
    fn why_too_much(&mut self, paths: &[PathBuf]) -> Option<String> {
        // A file counts once, and one that the song has already adds nothing.
        let mut counted: BTreeSet<String> = self
            .song()
            .timeline_files()
            .filter_map(|sound| sound.file.split('.').next().map(str::to_owned))
            .collect();
        let (mut seconds, mut samples) = self.timeline_size(None);
        for path in paths {
            let length = self.loader.length(path);
            if let Some(why) = self.loader.why_not(path) {
                return Some(why.to_owned());
            }
            let new = self.loader.print(path);
            if new.is_none_or(|print| counted.insert(print.to_owned())) {
                seconds += length.unwrap_or(0.0);
                samples += self.loader.frames(path).unwrap_or(0);
            }
        }
        over_limit(seconds, samples).then(|| TOO_MUCH_ON_TIMELINE.into())
    }

    /// How many seconds and samples of sound the timeline holds, counting each file once,
    /// and not the one that is going.
    fn timeline_size(&self, without: Option<&str>) -> (f64, u64) {
        let files = self.song().timeline_files();
        let files = files.filter(|sound| Some(sound.file.as_str()) != without);
        size_of(files)
    }

    /// Fails if these files, in the place of `without`, would take the timeline past 30
    /// minutes.
    pub(super) fn check_timeline<'a>(
        &self,
        new: impl Iterator<Item = &'a SoundFile>,
        without: Option<&str>,
    ) -> Result<(), EditError> {
        let has: BTreeSet<_> = self
            .song()
            .timeline_files()
            .map(|sound| sound.file.as_str())
            .filter(|file| Some(*file) != without)
            .collect();
        let (seconds, samples) = size_of(new.filter(|sound| !has.contains(sound.file.as_str())));
        // Moving what is there adds nothing, even to a song that is over already.
        if samples == 0 {
            return Ok(());
        }
        let (held, held_samples) = self.timeline_size(without);
        let over = over_limit(held + seconds, held_samples + samples);
        (!over).then_some(()).ok_or(EditError::TooMuchSound)
    }

    /// Shows a clip where each file that is still being read will go.
    pub(super) fn show_reading(&mut self, text: &mut TextSystem) {
        let mut signs = Vec::new();
        let tempo = self.song().tempo();
        let waiting: Vec<_> = self
            .loader
            .waiting()
            .map(|batch| (batch.plan.clone(), batch.paths.clone()))
            .collect();
        for (plan, paths) in waiting {
            let (first, at) = match plan {
                Plan::Clip(track, at) => (place_of(self.song(), track), at),
                Plan::SoundTracks(after, at) => {
                    let after = after.and_then(|track| place_of(self.song(), track));
                    (after.map(|place| place + 1), at)
                }
                _ => continue,
            };
            let first = first.unwrap_or(self.song().tracks().count());
            for (down, path) in paths.iter().enumerate() {
                let ticks = self
                    .loader
                    .length(path)
                    .map_or(fq_time::bar_start(1), |seconds| {
                        (seconds / tempo.samples_per_tick(1.0)).ceil() as i64
                    });
                let place = first + down;
                let list = &self.tracks.list;
                let ticks = at..at + ticks.max(1);
                if let Some(area) = list.clip_area(&self.tree, place, ticks) {
                    let label = format!("{} · Reading…", drop::file_name(path));
                    let mut sign = Sign::new(label, area);
                    sign.shape(text);
                    signs.push(sign);
                }
            }
        }
        self.reading_clips = signs;
    }

    /// Where the pads are that a drop of this many files would change, as far as they show.
    fn pads_for(&self, plan: &Plan, count: usize) -> Vec<Rect> {
        let notes: Vec<_> = match *plan {
            Plan::ReplacePad(id) => {
                let pad = self.song().pad(id);
                pad.map(|pad| pad.info().note).into_iter().collect()
            }
            Plan::AddPads(track, from) => {
                let track = self.song().track(track).into_iter();
                let notes = track.flat_map(|track| rack::empty_notes(track, from));
                notes.take(count).collect()
            }
            _ => Vec::new(),
        };
        let bank = self.sound_panel.bank();
        let places = notes.iter().filter_map(|note| note.checked_sub(bank));
        let pads = places.filter_map(|place| self.sound_panel.board.pads.get(usize::from(place)));
        pads.map(|id| self.tree.rect(*id)).collect()
    }

    #[cfg(test)]
    pub(super) fn sign(&self) -> Option<&Sign> {
        self.hovering.as_ref()?.sign.as_ref()
    }

    pub(super) fn paint_drop(&self, scene: &mut Scene) {
        for sign in &self.reading_clips {
            sign.paint(self.tree.theme(), scene);
        }
        let sign = self.hovering.as_ref().and_then(|h| h.sign.as_ref());
        if let Some(sign) = sign {
            sign.paint(self.tree.theme(), scene);
        }
    }

    /// Takes in the sounds that are ready now. Returns whether anything changed.
    pub(super) fn follow_loader(&mut self) -> bool {
        let wait = self.export_wait.as_mut().map(|(wait, ..)| wait);
        let changed = self.loader.poll(wait);
        if changed {
            let sounds = self.loader.sounds().clone();
            self.sound.set_sounds(sounds, self.history.song());
            self.show_clips();
            self.show_sound();
            self.show_instrument();
        }
        self.start_export();
        self.add_loaded() || changed
    }

    /// Starts the export that waited, once every sound is ready, missing or damaged.
    pub(super) fn start_export(&mut self) {
        let ready = self.export_wait.take_if(|(wait, _)| wait.is_over());
        let Some((wait, waiting)) = ready else { return };
        self.loader.end_wait(None);
        self.export_silent = silent_tracks(&wait.song, |file| wait.trouble(file));
        // Only an export of the song is remembered for "Export again".
        let (place, wanted, replace, job) = match waiting {
            Waiting::Song(job) => {
                let replace = !job.keep_existing && crate::export::exists(&job.place);
                let wanted = Wanted {
                    stretch: job.stretch,
                    ..Wanted::default()
                };
                (job.place.clone(), wanted, replace, Some(job))
            }
            Waiting::Part {
                place,
                from,
                promise,
            } => {
                let replace = crate::export::exists(&place);
                let wanted = Wanted {
                    from,
                    promise,
                    stretch: None,
                };
                (place, wanted, replace, None)
            }
        };
        self.export_options.running = job;
        let cover = wait.song.details().cover.as_ref().map(|cover| {
            let media = self.files.media();
            let kept = media.and_then(|media| media.read(&cover.file).ok());
            kept.map(|kept| (kept, self.codec))
        });
        if matches!(cover, Some(None)) {
            self.export_ended = Some(Ended::Failed(crate::export::BAD_COVER.into()));
            return;
        }
        let cover = cover.flatten();
        match Export::start_part(wait.song, wait.sounds, place, cover, wanted, replace) {
            Ok(export) => self.export = Some(export),
            Err(error) => self.export_ended = Some(Ended::Failed(format!("{error}."))),
        }
    }

    /// Puts files that have been read in the song, unless something is being dragged. Returns
    /// whether anything changed.
    fn add_loaded(&mut self) -> bool {
        let mut changed = false;
        while self.loader.ready().is_some() && !self.is_dragging() {
            let media = self.files.media();
            let Some(batch) = self.loader.ready() else {
                break;
            };
            let is_kept = |added: &Added| {
                let media = media.as_ref();
                media.is_some_and(|media| media.has(&added.sound.file))
            };
            if !batch.added.iter().all(is_kept) {
                // The song was saved somewhere else meanwhile.
                if let Some(media) = &media {
                    self.loader.keep_again(media);
                    break;
                }
            }
            let Some(batch) = self.loader.take_ready() else {
                break;
            };
            changed = true;
            self.files_failed(&batch.failed);
            // As before any other edit that is not about the notes.
            self.keep_reshape();
            // On the timeline it is all or nothing, as the label says of files that have
            // been read when they are let go.
            let none_go_in = matches!(batch.plan, Plan::Clip(..) | Plan::SoundTracks(..))
                && !batch.failed.is_empty();
            self.note_message = if media.is_none() {
                Some(drop::NOWHERE.into())
            } else if none_go_in {
                batch.refused.first().cloned()
            } else {
                let refused = refused_text(&batch);
                let is_long = matches!(
                    batch.plan,
                    Plan::Clip(..) | Plan::SoundTracks(..) | Plan::Find(_)
                );
                let done = match batch.plan {
                    Plan::Replace(track) => self.replace_sound(track, batch.added).map(|()| None),
                    Plan::ReplacePad(pad) => self.replace_on_pad(pad, batch.added),
                    Plan::AddPads(track, from) => self.add_pads(track, from, batch.added),
                    Plan::Add => self.add_sounds(batch.added).map(|()| None),
                    Plan::Clip(track, at) => self.add_clip(track, at, batch.added).map(|()| None),
                    Plan::SoundTracks(after, at) => {
                        self.add_sound_tracks(after, at, batch.added).map(|()| None)
                    }
                    Plan::Find(old) => self.replace_file(&old, batch.added),
                    Plan::Nothing => Ok(None),
                };
                match done {
                    Ok(offer) => refused.or(offer),
                    Err(EditError::TooMuchSound) if is_long => Some(TOO_MUCH_ON_TIMELINE.into()),
                    Err(error) => Some(refusal_of(error)),
                }
            };
        }
        changed
    }

    /// The part of a new sound that a track plays, and the controls that what its file says
    /// sets.
    fn setup(&mut self, new: &Added) -> (Zone, Vec<(ControlId, f32)>) {
        let mut zone = Zone::whole(new.sound.clone());
        let mut controls = Vec::new();
        let points = new.info.loop_within(new.sound.frames);
        let long_enough = |(start, end): &(u64, u64)| end - start >= Zone::SHORTEST;
        if let Some((start, end)) = points.filter(long_enough) {
            (zone.loop_start, zone.loop_end) = (start, end);
            controls.extend([(PLAY, 1.0), (LOOP, 1.0)]);
        }
        if let Some(note) = new.info.root_note {
            controls.push((OWN_PITCH, f32::from(note)));
        }
        // It is remembered with the song's copy too, for the card.
        if let Some(key) = self.browser.keys.get(Of::Path(&new.from)) {
            self.browser.keys.set(Of::Copy(&new.sound.file), key);
        }
        if file_key::is_drums(&new.from) {
            self.browser.keys.set_drums_copy(&new.sound.file);
        }
        let sound = new.data.sampler();
        if let Some(shift) = sound.and_then(|data| self.shift_for(&new.from, data, &new.info)) {
            controls.push((TUNE, f32::from(shift)));
        }
        (zone, controls)
    }

    /// How far a file should move to fit the song's key, if that is wanted, it is a loop in a
    /// known key, and it does not fit as it is.
    pub(super) fn shift_for(&self, path: &Path, data: &SoundData, info: &Info) -> Option<i8> {
        let song = self.song().key().filter(|_| self.browser.fit_key)?;
        loop_of(path, data, info)?;
        let name = path.file_name()?.to_string_lossy();
        let own = file_key::own_key(&name, info.key.as_deref());
        let key = own.or_else(|| self.browser.keys.get(Of::Path(path)))?;
        let shift = key.shift_to_fit(song);
        (shift != 0 && !file_key::is_drums(path)).then_some(shift)
    }

    /// The key of the sound of a track, if it is a loop in a known key.
    fn loop_key(&self, id: TrackId) -> Option<Key> {
        let zone = self.song().track(id)?.zone()?;
        let sound = &zone.sound;
        let is_drums = file_key::is_drums(Path::new(&sound.name))
            || self.browser.keys.is_drums_copy(&sound.file);
        if is_drums {
            return None;
        }
        let info = self.loader.info(&sound.file)?;
        let seconds = sound.frames as f64 / f64::from(sound.sample_rate);
        find_loop(&sound.name, info.tempo, seconds)?;
        let own = file_key::own_key(&sound.name, info.key.as_deref());
        own.or_else(|| self.browser.keys.get(Of::Copy(&sound.file)))
    }

    /// The controls that the file of a track's sound set, and that should not stay for a new
    /// file.
    fn left_by_the_old(&self, id: TrackId, new: &Added) -> Vec<ControlId> {
        let Some(zone) = self.song().track(id).and_then(Track::zone) else {
            return Vec::new();
        };
        let info = self.loader.info(&zone.sound.file);
        let mut left = Vec::new();
        if info.is_some_and(|info| info.loop_within(zone.sound.frames).is_some()) {
            left.extend([PLAY, LOOP]);
        }
        if info.is_some_and(|info| info.root_note.is_some()) {
            left.push(OWN_PITCH);
        }
        let name = new.from.file_name().unwrap_or_default().to_string_lossy();
        let new_key = file_key::own_key(&name, new.info.key.as_deref())
            .or_else(|| self.browser.keys.get(Of::Path(&new.from)));
        let new_is_judged = self.browser.fit_key
            && new_key.is_some()
            && !file_key::is_drums(&new.from)
            && new
                .data
                .sampler()
                .and_then(|data| loop_of(&new.from, data, &new.info))
                .is_some();
        if self.loop_key(id).is_some() || new_is_judged {
            left.push(TUNE);
        }
        left
    }

    /// The file of the sound of this track, if it is a loop that no longer fits the song.
    pub(super) fn misfit(&self, id: TrackId) -> Option<String> {
        let song = self.song();
        let track = song.track(id).filter(|track| track.kind() == sampler::ID)?;
        let tune = track.instrument().1.control(TUNE).unwrap_or(0.0);
        let misfits = file_key::misfits(self.loop_key(id)?, tune, song.key()?);
        misfits.then(|| track.zone().map(|zone| zone.sound.file.clone()))?
    }

    /// Moves the chosen track's loop to the song's key, as one undo step.
    pub(super) fn fit_loop(&mut self) {
        let id = self.tracks.chosen;
        let key = self.loop_key(id).zip(self.song().key());
        let device = self.song().track(id).map(|track| track.instrument().0);
        let (Some((key, song)), Some(device)) = (key, device) else {
            return;
        };
        let shift = f32::from(key.shift_to_fit(song));
        self.keep_typed_names();
        let edit = Command::SetControl(device, TUNE, Some(shift));
        if self.history.apply_to(None, &[edit]).is_ok() {
            self.show_song();
        }
    }

    /// Gives a track another sound, as one undo step. Does nothing if the track is gone, or
    /// plays something else now.
    fn replace_sound(&mut self, id: TrackId, added: Vec<Added>) -> Result<(), EditError> {
        let Some(new) = added.into_iter().next() else {
            return Ok(());
        };
        let track = self.song().track(id);
        let Some(track) = track.filter(|track| track.kind() == sampler::ID) else {
            return Ok(());
        };
        let file = new.sound.file.clone();
        let old = track.zone().map(|zone| &zone.sound.file);
        // The file that was missing brings its start, end and loop back.
        let is_back = old == Some(&file) && self.loader.trouble(&file).is_some();
        let device = track.instrument().0;
        let has = track.instrument().1.clone();
        let left = self.left_by_the_old(id, &new);
        let (zone, controls) = self.setup(&new);
        let clear: Vec<_> = left
            .into_iter()
            .filter(|id| has.control(*id).is_some())
            .filter(|id| !controls.iter().any(|(set, _)| set == id))
            .map(|id| Command::SetControl(device, id, None))
            .collect();
        let set = Command::SetZone(device, Some(Box::new(zone)));
        let controls = controls
            .into_iter()
            .map(|(id, value)| Command::SetControl(device, id, Some(value)));
        let edits: Vec<_> = if is_back {
            Vec::new()
        } else {
            std::iter::once(set).chain(clear).chain(controls).collect()
        };
        self.keep_typed_names();
        self.history.apply_to(None, &edits)?;
        self.loader.insert(file, new.data);
        self.play_new(id);
        Ok(())
    }

    /// Makes a track for each sound, as one undo step.
    fn add_sounds(&mut self, added: Vec<Added>) -> Result<(), EditError> {
        self.keep_typed_names();
        // Each track gets its id and its name after the ones before it.
        let mut song = self.song().clone();
        let (mut edits, mut first) = (Vec::new(), None);
        for new in &added {
            let (zone, controls) = self.setup(new);
            let (add, id, clip) = self.track_for(&song, Some(&new.name), |_, track| {
                let mut sound = first_controls(new);
                for (id, value) in controls {
                    let set = sound.set_control(id, Some(value));
                    debug_assert!(set.is_ok(), "a few controls always fit");
                }
                track
                    .with_kind(sampler::ID)
                    .with_sound(sound)
                    .with_zone(Some(zone))
            });
            song.apply(add.clone())?;
            edits.push(add);
            first.get_or_insert((id, clip));
        }
        let Some((id, clip)) = first else {
            return Ok(());
        };
        self.history.apply_to(None, &edits)?;
        for Added { sound, data, .. } in added {
            self.loader.insert(sound.file, data);
        }
        self.set_chosen(id);
        self.tracks.clip = Some(clip);
        self.play_new(id);
        Ok(())
    }

    /// Puts a clip of the only sound on a sound track, cutting what it covers. If the track
    /// has gone meanwhile, it gets a new one.
    fn add_clip(&mut self, track: TrackId, at: i64, added: Vec<Added>) -> Result<(), EditError> {
        if !self.song().track(track).is_some_and(Track::is_sound) {
            return self.add_sound_tracks(None, at, added);
        }
        self.check_timeline(added.iter().map(|added| &added.sound), None)?;
        let Some(Added { sound, data, .. }) = added.into_iter().next() else {
            return Ok(());
        };
        self.keep_typed_names();
        let id = self.song().new_clip_id();
        let placed = PlacedSound {
            track,
            times: SoundTimes::whole(at, &sound),
            what: WhatSound::Add(sound.clone()),
        };
        let mut edits = self.song().place_all(&[], &[placed])?;
        edits.extend(self.loop_to_fit(at, std::slice::from_ref(&sound)));
        self.history.apply_to(None, &edits)?;
        self.loader.insert(sound.file, data);
        self.show_clip(track, id);
        Ok(())
    }

    /// Makes a sound track with a clip for each sound, as one undo step.
    fn add_sound_tracks(
        &mut self,
        after: Option<TrackId>,
        at: i64,
        added: Vec<Added>,
    ) -> Result<(), EditError> {
        self.check_timeline(added.iter().map(|added| &added.sound), None)?;
        self.keep_typed_names();
        let after = after.and_then(|track| place_of(self.song(), track));
        let mut song = self.song().clone();
        let (mut edits, mut first) = (Vec::new(), None);
        for (down, new) in added.iter().enumerate() {
            let id = song.new_track_id();
            let clip_id = song.new_clip_id();
            let mut info = song.new_track_info();
            info.name = tracks::free_name(&song, &new.name);
            let clip = SoundClip {
                times: SoundTimes::whole(at, &new.sound),
                sound: new.sound.clone(),
            };
            let track = Track::new(info, song.new_device_id())
                .with_kind(Track::SOUND)
                .with_sound_clip(clip_id, clip);
            let place = after.map_or(usize::MAX, |place| place + 1 + down);
            let add = Command::AddTrack(id, place, Box::new(track));
            song.apply(add.clone())?;
            edits.push(add);
            first.get_or_insert((id, clip_id));
        }
        let Some((track, clip)) = first else {
            return Ok(());
        };
        let sounds: Vec<_> = added.iter().map(|new| new.sound.clone()).collect();
        edits.extend(self.loop_to_fit(at, &sounds));
        self.history.apply_to(None, &edits)?;
        for Added { sound, data, .. } in added {
            self.loader.insert(sound.file, data);
        }
        self.show_clip(track, clip);
        Ok(())
    }

    /// The first sound in a song that has nothing else makes the loop long enough to hear
    /// all of it, in whole bars.
    fn loop_to_fit(&self, at: i64, sounds: &[SoundFile]) -> Option<Command> {
        let song = self.song();
        if song.notes().next().is_some() || song.timeline_files().next().is_some() {
            return None;
        }
        let tempo = song.tempo();
        let clip = |sound: &SoundFile| SoundClip {
            times: SoundTimes::whole(at, sound),
            sound: sound.clone(),
        };
        let end = sounds
            .iter()
            .map(|sound| clip(sound).whole_end(tempo))
            .max()?;
        let old = song.loop_range();
        let start = old.start.min(fq_time::bar_start(bar_at(at)));
        let last = fq_time::bar_start(bar_at(end - 1) + 1).min(Song::LONGEST);
        let length = last.max(old.start + old.length) - start;
        let new = fq_model::LoopRange {
            start,
            length,
            ..old
        };
        (new != old).then_some(Command::SetLoop(new))
    }

    /// Chooses a clip that has just been put in the song.
    fn show_clip(&mut self, track: TrackId, clip: ClipId) {
        self.set_chosen(track);
        self.tracks.clip = Some(clip);
        self.tracks.reveal = true;
        self.show_song();
    }

    /// Plays this sound wherever the file called `old` was played, as one undo step. Says
    /// what was done.
    fn replace_file(&mut self, old: &str, added: Vec<Added>) -> Result<Option<String>, EditError> {
        let Some(Added { sound, data, .. }) = added.into_iter().next() else {
            return Ok(None);
        };
        if sound.file != old {
            self.check_timeline(std::iter::once(&sound), Some(old))?;
        }
        let song = self.song();
        let (mut removes, mut adds) = (Vec::new(), Vec::new());
        let mut count = 0;
        let mut old_name = None;
        for (track, clips) in song.tracks() {
            for (id, clip) in clips.sound_clips() {
                if clip.sound.file != old {
                    continue;
                }
                count += 1;
                old_name = Some(clip.sound.name.clone());
                if sound.file == old {
                    continue;
                }
                let new = SoundClip {
                    times: times_in(clip, &sound),
                    sound: sound.clone(),
                };
                removes.push(Command::RemoveClip(id));
                adds.push(Command::AddSoundClip(track, id, Box::new(new)));
            }
        }
        let Some(old_name) = old_name else {
            return Ok(None);
        };
        removes.append(&mut adds);
        if !removes.is_empty() {
            self.history.apply_to(None, &removes)?;
        }
        let clips = if count == 1 { "clip" } else { "clips" };
        let (new_name, old_name) = (drop::short(&sound.name), drop::short(&old_name));
        let said = if sound.file == old {
            format!("“{old_name}” is back in {count} {clips}.")
        } else {
            format!("“{new_name}” now plays in {count} {clips} instead of “{old_name}”.")
        };
        self.loader.insert(sound.file, data);
        self.show_song();
        Ok(Some(said))
    }

    /// Makes a pad for each sound, as one undo step. They are on the empty notes of the track
    /// from this one on. Does nothing if the track is gone or is no drum rack any more.
    /// Returns what else could be done.
    fn add_pads(
        &mut self,
        id: TrackId,
        from: u8,
        added: Vec<Added>,
    ) -> Result<Option<String>, EditError> {
        self.keep_typed_names();
        let track = self.song().track(id);
        let Some(track) = track.filter(|track| track.kind() == Track::RACK) else {
            return Ok(None);
        };
        let color = track.info().color;
        let notes: Vec<_> = rack::empty_notes(track, from).take(added.len()).collect();
        if notes.len() < added.len() {
            return Err(EditError::TooManyPads);
        }
        // Each pad gets its ids after the ones before it.
        let mut song = self.song().clone();
        let (mut edits, mut pads) = (Vec::new(), Vec::new());
        for (new, note) in added.iter().zip(notes) {
            let pad = rack::sound_pad(&song, new.sound.clone(), &new.name, note, color);
            let pad_id = song.new_pad_id();
            let add = Command::AddPad(id, pad_id, Box::new(pad));
            song.apply(add.clone())?;
            edits.push(add);
            pads.push(pad_id);
        }
        let Some(first) = pads.first() else {
            return Ok(None);
        };
        self.history.apply_to(None, &edits)?;
        for Added { sound, data, .. } in added {
            self.loader.insert(sound.file, data);
        }
        self.play_new_pad(id, *first);
        Ok(pads.iter().find_map(|pad| hats(self.song(), id, *pad)))
    }

    /// Gives a pad another sound, as one undo step. Does nothing if the pad is gone. Returns
    /// what else could be done.
    fn replace_on_pad(
        &mut self,
        id: PadId,
        added: Vec<Added>,
    ) -> Result<Option<String>, EditError> {
        let Some(new) = added.into_iter().next() else {
            return Ok(None);
        };
        self.keep_typed_names();
        let song = self.song();
        let track = {
            let mut tracks = song.tracks();
            tracks.find(|(_, track)| track.pads().any(|(pad, _)| pad == id))
        };
        let (Some((track, _)), Some(pad)) = (track, song.pad(id)) else {
            return Ok(None);
        };
        let old = pad.zone().map(|zone| &zone.sound.file);
        // The file that was missing brings its start and end back.
        let is_back =
            old == Some(&new.sound.file) && self.loader.trouble(&new.sound.file).is_some();
        let edits = if is_back {
            Vec::new()
        } else {
            rack::replace_sound(song, id, new.sound.clone(), &new.name)
        };
        self.history.apply_to(None, &edits)?;
        self.loader.insert(new.sound.file, new.data);
        self.play_new_pad(track, id);
        Ok(hats(self.song(), track, id))
    }

    /// Shows a track with a new sound and plays it once, ready for the letters.
    fn play_new(&mut self, id: TrackId) {
        self.set_chosen(id);
        self.show_new();
        self.hear_track(id);
    }

    /// Plays the sound of a track once, unless the song plays.
    fn hear_track(&mut self, id: TrackId) {
        if !self.is_playing() {
            let song = self.history.song();
            let sound = song.track(id).map(|track| track.instrument().1);
            let pitch = sound.and_then(|sound| sound.control(OWN_PITCH));
            let pitch = pitch.map_or(FIRST_PITCH, |pitch| pitch as u8);
            self.sound.preview(pitch, VELOCITY, song);
        }
    }

    /// The same for a pad of a track.
    fn play_new_pad(&mut self, track: TrackId, id: PadId) {
        self.set_chosen(track);
        // This is about the track until the panel shows it.
        self.show_sound();
        self.sound_panel.choose_pad(Some(id));
        if let Some(pad) = self.song().pad(id) {
            let bank = rack::bank_of(pad.info().note);
            self.sound_panel.show_bank(bank);
        }
        self.show_new();
        if !self.is_playing() {
            self.hear_pad();
        }
    }

    /// Does what someone asked of the picture of a sound. Returns whether it was that.
    pub(super) fn follow_wave(&mut self, id: WidgetId) -> bool {
        let Some(asked) = self.sound_panel.take_wave(&mut self.tree, id) else {
            return false;
        };
        let (track, pad) = (self.tracks.chosen, self.sound_panel.pad());
        match asked {
            Some(Asked::Change(zone)) => {
                let song = self.song();
                let device = match pad {
                    Some(pad) => song.pad(pad).map(|pad| pad.instrument().0),
                    None => song.track(track).map(|track| track.instrument().0),
                };
                let set = |device| Command::SetZone(device, Some(Box::new(zone)));
                self.change_sound(device.map(set).into_iter().collect());
            }
            Some(Asked::Hear) if pad.is_some() => {
                if !self.is_playing() {
                    self.hear_pressed_pad(None);
                }
            }
            Some(Asked::Hear) => self.hear_track(track),
            None => {}
        }
        true
    }

    /// Shows the Sound tab with the instrument that has a new sound, ready for the letters.
    fn show_new(&mut self) {
        self.sound_panel.go_to(None);
        self.show_notes();
        self.show_sound();
        // Someone who is typing goes on typing.
        let is_typing = self.tree.takes_text();
        self.show_panel(SOUND, !is_typing);
        self.start_keys();
    }

    /// Which track or pad is silent because its sound is missing or damaged.
    pub(super) fn missing_text(&self) -> Option<String> {
        let song = self.song();
        let trouble = |file: &str| self.loader.trouble(file);
        let few = song.tracks().find_map(|(_, track)| {
            let recorded = track.recorded()?;
            let (sound, name) = (drop::short(&recorded.name), drop::short(&track.info().name));
            Some(match recordings_lost(recorded, trouble)? {
                Lost::All(trouble) => {
                    let word = trouble.word();
                    format!("The recordings of “{sound}” are {word}, so “{name}” is silent.")
                }
                Lost::Some(count) => format!(
                    "{} of “{sound}” cannot be played, so “{name}” may sound different.",
                    recordings(count)
                ),
            })
        });
        if few.is_some() {
            return few;
        }
        let mut all = song.tracks().flat_map(|(_, track)| {
            let pads = track.pads().map(|(_, pad)| (pad.zone(), &pad.info().name));
            std::iter::once((track.zone(), &track.info().name)).chain(pads)
        });
        all.find_map(|(zone, name)| {
            let sound = &zone?.sound;
            let word = self.loader.trouble(&sound.file)?.word();
            let (sound, name) = (drop::short(&sound.name), drop::short(name));
            Some(format!("“{sound}” is {word}, so “{name}” is silent."))
        })
        .or_else(|| {
            song.tracks().find_map(|(_, track)| {
                let mut files = track.sound_clips().map(|(_, clip)| &clip.sound);
                let (sound, trouble) =
                    files.find_map(|sound| Some((sound, trouble(&sound.file)?)))?;
                let (word, sound) = (trouble.word(), drop::short(&sound.name));
                let name = drop::short(&track.info().name);
                Some(format!(
                    "“{sound}” is {word}, so “{name}” plays without it."
                ))
            })
        })
    }
}

/// The stretch of another file that a clip plays, when it gets that file.
fn times_in(clip: &SoundClip, sound: &SoundFile) -> SoundTimes {
    let times = clip.times;
    if times.from == 0 && times.length == clip.sound.frames {
        return SoundTimes::whole(times.start, sound);
    }
    let scale = f64::from(sound.sample_rate) / f64::from(clip.sound.sample_rate.max(1));
    let shortest = SoundTimes::SHORTEST.min(sound.frames);
    let from = ((times.from as f64 * scale).round() as u64).min(sound.frames - shortest);
    let length = (times.length as f64 * scale).round() as u64;
    SoundTimes {
        start: times.start,
        from,
        length: length.clamp(shortest, sound.frames - from),
    }
}

/// What is missing or damaged of an instrument made of many recordings.
enum Lost {
    All(Trouble),
    /// How many.
    Some(usize),
}

fn recordings_lost(recorded: &Recorded, trouble: impl Fn(&str) -> Option<Trouble>) -> Option<Lost> {
    let all = &recorded.recordings;
    let lost: Vec<_> = all.iter().filter_map(|r| trouble(&r.sound.file)).collect();
    let first = *lost.first()?;
    Some(if lost.len() == all.len() {
        Lost::All(first)
    } else {
        Lost::Some(lost.len())
    })
}

/// Short sounds are hits, and long ones last for as long as their key.
fn first_controls(new: &Added) -> fq_model::Sound {
    let mut sound = fq_model::Sound::default();
    if new.sound.frames > LONGEST_HIT * u64::from(new.sound.sample_rate) {
        let set = sound.set_control(PLAY, Some(1.0));
        debug_assert!(set.is_ok(), "one control always fits");
    }
    sound
}

/// What to say if this pad has a closed hat that could stop an open one of its track. Only
/// the names of the files count.
fn hats(song: &Song, track: TrackId, closed: PadId) -> Option<String> {
    let has = |pad: &Pad, words: &[&str]| {
        let name = pad.zone().map(|zone| zone.sound.name.to_lowercase());
        name.is_some_and(|name| words.iter().all(|word| name.contains(word)))
    };
    let pad = song.pad(closed).filter(|pad| has(pad, &["closed"]))?;
    let mut others = song.track(track)?.pads();
    let (_, open) = others.find(|(id, other)| {
        *id != closed && has(other, &["open", "hat"]) && !other.info().cut_by.contains(&closed)
    })?;
    let [closed, open] = [pad, open].map(|pad| drop::short(&pad.info().name));
    Some(format!(
        "“{closed}” can stop “{open}”. Choose it under “Cut off by”."
    ))
}

/// Why nothing was added.
fn refusal_of(error: EditError) -> String {
    match error {
        EditError::TooMuchSound => TOO_MUCH.into(),
        EditError::TooManySounds => TOO_MANY.into(),
        EditError::TooManyTracks => track_list::FULL.into(),
        EditError::TooManyPads => "There is no room for more pads.".into(),
        EditError::TooManyEchoesAndReverbs => effect_row::SONG_FULL.into(),
        // The others cannot happen.
        error => format!("The sound could not be added: {error}."),
    }
}

/// What to say about files that did not go in, if there are any.
fn refused_text(batch: &Batch) -> Option<String> {
    let first = batch.refused.first()?;
    if batch.total == 1 {
        return Some(first.clone());
    }
    let (count, total) = (batch.refused.len(), batch.total);
    Some(format!("{count} of {total} files did not go in. {first}"))
}

/// The tracks and pads that would be heard if their sound could be played.
pub(super) fn silent_tracks(song: &Song, trouble: impl Fn(&str) -> Option<Trouble>) -> Vec<Silent> {
    let silent = |name: &str, zone: Option<&Zone>, what, track, pad| {
        let sound = &zone?.sound;
        Some(Silent {
            name: name.to_owned(),
            track,
            pad,
            what,
            sound: sound.name.clone(),
            trouble: trouble(&sound.file)?,
        })
    };
    let is_loud = |muted: bool, volume_db: f32| !muted && volume_db > TrackInfo::SILENT_DB;
    let mut all = Vec::new();
    let mut seen = BTreeSet::new();
    for (id, track) in song.tracks() {
        let info = track.info();
        if is_loud(info.muted, info.volume_db) {
            let files = track.sound_clips().map(|(_, clip)| &clip.sound);
            let files = files.filter(|sound| seen.insert(&sound.file));
            all.extend(files.filter_map(|sound| {
                Some(Silent {
                    name: sound.name.clone(),
                    track: id,
                    pad: None,
                    what: What::File,
                    sound: sound.name.clone(),
                    trouble: trouble(&sound.file)?,
                })
            }));
        }
        let played: BTreeSet<_> = track
            .clips()
            .flat_map(|(_, clip)| clip.notes())
            .map(|(_, note)| note.pitch)
            .collect();
        if played.is_empty() || !is_loud(info.muted, info.volume_db) {
            continue;
        }
        all.extend(silent(&info.name, track.zone(), What::Track, id, None));
        if let Some(recorded) = track.recorded()
            && let Some(Lost::All(trouble)) = recordings_lost(recorded, &trouble)
        {
            all.push(Silent {
                track: id,
                pad: None,
                name: info.name.clone(),
                what: What::Track,
                sound: recorded.name.clone(),
                trouble,
            });
        }
        all.extend(track.pads().filter_map(|(pad_id, pad)| {
            let info = pad.info();
            let is_heard = played.contains(&info.note) && is_loud(info.muted, info.volume_db);
            let zone = pad.zone().filter(|_| is_heard);
            silent(&info.name, zone, What::Pad, id, Some(pad_id))
        }));
    }
    all
}

/// Missing, damaged, or some of each.
fn trouble_of(silent: &[Silent]) -> Option<&'static str> {
    let first = silent.first()?.trouble;
    let same = silent.iter().all(|other| other.trouble == first);
    Some(if same {
        first.word()
    } else {
        "missing or damaged"
    })
}

/// What to say about an export that left something out.
pub fn exported_text(silent: &[Silent]) -> Option<String> {
    let word = trouble_of(silent)?;
    let count = |what| silent.iter().filter(|one| one.what == what).count();
    let (pads, files) = (count(What::Pad), count(What::File));
    Some(match silent {
        [one] if files > 0 => format!(
            "Exported without “{}”, because it is {word}.",
            drop::shorter(&one.name)
        ),
        _ if files == silent.len() => {
            format!("Exported without {files} sound files, because they are {word}.")
        }
        [one] => format!(
            "Exported, but “{}” is silent: its sound is {word}.",
            drop::shorter(&one.name)
        ),
        _ => {
            let what = match pads {
                _ if files > 0 => "tracks, pads and files",
                0 => "tracks",
                pads if pads == silent.len() => "pads",
                _ => "tracks and pads",
            };
            format!(
                "Exported, but {} {what} are silent: sounds are {word}.",
                silent.len()
            )
        }
    })
}

/// The longest of each thing that can be said about an export that left something out.
#[cfg(test)]
pub fn silent_examples(name: &str) -> [String; 5] {
    let silent = |what, trouble| Silent {
        name: name.into(),
        what,
        sound: name.into(),
        trouble,
        // The words do not depend on where it is.
        track: TrackId::new(0),
        pad: None,
    };
    let (missing, damaged) = (Trouble::Missing, Trouble::Damaged);
    let some = |what| {
        let mut some = vec![silent(what, missing); 10];
        some.extend(vec![silent(what, damaged); 10]);
        some
    };
    let mixed = [some(What::Track), some(What::Pad), some(What::File)].concat();
    [
        vec![silent(What::Track, damaged)],
        vec![silent(What::File, damaged)],
        [some(What::Track), some(What::Pad)].concat(),
        some(What::File),
        mixed,
    ]
    .map(|silent| exported_text(&silent).expect("something is silent"))
}

/// Why there is nothing to export, if that is because of sounds that cannot be played.
pub fn silent_text(silent: &[Silent]) -> Option<String> {
    let word = trouble_of(silent)?;
    let mut names: Vec<_> = silent.iter().map(|other| &other.sound).collect();
    names.sort();
    names.dedup();
    Some(match names[..] {
        [one] => format!(
            "“{}” is {word}, so the song makes no sound.",
            drop::short(one)
        ),
        _ => format!(
            "{} sounds are {word}, so the song makes no sound.",
            names.len()
        ),
    })
}

fn is_pack(path: &Path) -> bool {
    let ending = path.extension();
    ending.is_some_and(|ending| ending.eq_ignore_ascii_case("zip"))
}

/// The seconds and samples of these files, counting each file once.
fn size_of<'a>(sounds: impl Iterator<Item = &'a SoundFile>) -> (f64, u64) {
    let files: BTreeMap<_, _> = sounds.map(|sound| (&sound.file, sound)).collect();
    files.values().fold((0.0, 0), |(seconds, samples), sound| {
        let long = sound.frames as f64 / f64::from(sound.sample_rate.max(1));
        (seconds + long, samples + sound.frames)
    })
}

/// Whether this is more than a timeline can have. The song file counts samples, so files
/// above 48,000 a second reach its limit before 30 minutes.
fn over_limit(seconds: f64, samples: u64) -> bool {
    seconds > MOST_SECONDS || samples > Song::MOST_TIMELINE_SOUND
}
