//! Sound files that someone drops on the window or chooses, on their way into the song.

use std::collections::BTreeSet;

use fq_model::{Pad, PadId, Recorded, TrackId, TrackInfo, Zone};

use super::*;
use crate::effect_row;
use crate::{
    drop::{self, Over, Plan, Sign},
    loader::{Added, Batch, Trouble, recordings},
    rack, ready,
    sound_panel::{OWN_PITCH, PLAY},
    track_list::{Landing, place_of},
};

pub const TOO_MUCH: &str = "A song can have 15 minutes of sounds in all.";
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
        let over = self.over(point);
        // A pack is added to the instruments, wherever it is dropped.
        let is_pack = |path: &PathBuf| {
            let ending = path.extension();
            ending.is_some_and(|ending| ending.eq_ignore_ascii_case("zip"))
        };
        let (packs, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(is_pack);
        let (midi, paths): (Vec<_>, Vec<_>) =
            paths.into_iter().partition(|path| drop::is_midi(path));
        let only_others = paths.is_empty() && !(packs.is_empty() && midi.is_empty());
        packs.into_iter().for_each(|pack| self.packs.add(pack));
        if !only_others {
            self.use_files(&drop::Files::new(paths), over);
        }
        let track = over.map(|over| match over {
            Over::Track(id) | Over::Pad(id, _) => id,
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
        let (plan, why) = drop::plan(self.song(), files, over, media.is_some());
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
        let over = self.over(point);
        let can_keep = self.files.media().is_some();
        let Some(mut hovering) = self.hovering.take() else {
            return;
        };
        let (plan, label) = drop::plan(self.song(), &hovering.files, over, can_keep);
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
            Plan::Add | Plan::ReplacePad(_) | Plan::Nothing => {
                list.landing_area(&self.tree, Landing::New)
            }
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
        let sign = self.hovering.as_ref().and_then(|h| h.sign.as_ref());
        if let Some(sign) = sign {
            sign.paint(self.tree.theme(), scene);
        }
    }

    /// Takes in the sounds that are ready now. Returns whether anything changed.
    pub(super) fn follow_loader(&mut self) -> bool {
        let wait = self.export_wait.as_mut().map(|(wait, _)| wait);
        let changed = self.loader.poll(wait);
        if changed {
            let sounds = self.loader.sounds().clone();
            self.sound.set_sounds(sounds, self.history.song());
            self.show_sound();
            self.show_instrument();
        }
        self.start_export();
        self.add_loaded() || changed
    }

    /// Starts the export that waited, once every sound is ready, missing or damaged.
    pub(super) fn start_export(&mut self) {
        let ready = self.export_wait.take_if(|(wait, _)| wait.is_over());
        let Some((wait, place)) = ready else { return };
        self.loader.end_wait(None);
        self.export_silent = silent_tracks(&wait.song, |file| wait.trouble(file));
        match Export::start(wait.song, wait.sounds, place) {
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
            self.note_message = if media.is_none() {
                Some(drop::NOWHERE.into())
            } else {
                let refused = refused_text(&batch);
                let done = match batch.plan {
                    Plan::Replace(track) => self.replace_sound(track, batch.added).map(|()| None),
                    Plan::ReplacePad(pad) => self.replace_on_pad(pad, batch.added),
                    Plan::AddPads(track, from) => self.add_pads(track, from, batch.added),
                    Plan::Add => self.add_sounds(batch.added).map(|()| None),
                    Plan::Nothing => Ok(None),
                };
                match done {
                    Ok(offer) => refused.or(offer),
                    Err(error) => Some(refusal_of(error)),
                }
            };
        }
        changed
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
        let zone = Box::new(Zone::whole(new.sound));
        let device = track.instrument().0;
        let set = Command::SetZone(device, Some(zone));
        let mut edits = if is_back { Vec::new() } else { vec![set] };
        if !is_back {
            edits.extend(self.sound_panel.hand_back(self.song(), device));
        }
        self.keep_typed_names();
        let mut records = Vec::new();
        if let Some(found) = new.found.filter(|_| !is_back) {
            let mut song = self.song().clone();
            for edit in &edits {
                song.apply(edit.clone())?;
            }
            if let Some((more, record)) = ready::edits(&song, device, found, true) {
                edits.extend(more);
                records.push((device, record));
            }
        }
        self.history.apply_to(None, &edits)?;
        self.sound_panel.made_ready(records);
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
        let mut records = Vec::new();
        for new in &added {
            let (add, id, clip) = self.track_for(&song, Some(&new.name), |_, track| {
                track
                    .with_kind(sampler::ID)
                    .with_sound(first_controls(new))
                    .with_zone(Some(Zone::whole(new.sound.clone())))
            });
            song.apply(add.clone())?;
            edits.push(add);
            let device = song.track(id).map(|track| track.instrument().0);
            if let Some((device, found)) = device.zip(new.found)
                && let Some((more, record)) = ready::edits(&song, device, found, true)
            {
                for edit in &more {
                    song.apply(edit.clone())?;
                }
                edits.extend(more);
                records.push((device, record));
            }
            first.get_or_insert((id, clip));
        }
        let Some((id, clip)) = first else {
            return Ok(());
        };
        self.history.apply_to(None, &edits)?;
        self.sound_panel.made_ready(records);
        for Added { sound, data, .. } in added {
            self.loader.insert(sound.file, data);
        }
        self.set_chosen(id);
        self.tracks.clip = Some(clip);
        self.play_new(id);
        Ok(())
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
        let mut records = Vec::new();
        for (new, note) in added.iter().zip(notes) {
            let pad = rack::sound_pad(&song, new.sound.clone(), &new.name, note, color);
            let pad_id = song.new_pad_id();
            let add = Command::AddPad(id, pad_id, Box::new(pad));
            song.apply(add.clone())?;
            edits.push(add);
            let device = song.pad(pad_id).map(|pad| pad.instrument().0);
            if let Some((device, found)) = device.zip(new.found)
                && let Some((more, record)) = ready::edits(&song, device, found, false)
            {
                for edit in &more {
                    song.apply(edit.clone())?;
                }
                edits.extend(more);
                records.push((device, record));
            }
            pads.push(pad_id);
        }
        let Some(first) = pads.first() else {
            return Ok(None);
        };
        self.history.apply_to(None, &edits)?;
        self.sound_panel.made_ready(records);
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
        let mut edits = if is_back {
            Vec::new()
        } else {
            rack::replace_sound(song, id, new.sound.clone(), &new.name)
        };
        if !is_back {
            let device = song.pad(id).map(|pad| pad.instrument().0);
            let back = device.map(|device| self.sound_panel.hand_back(song, device));
            // A drum is taken out for a sampler, which has another id, so nothing is left.
            edits.extend(back.unwrap_or_default());
        }
        let mut records = Vec::new();
        if let Some(found) = new.found.filter(|_| !is_back) {
            let mut after = song.clone();
            for edit in &edits {
                after.apply(edit.clone())?;
            }
            let device = after.pad(id).map(|pad| pad.instrument().0);
            if let Some(device) = device
                && let Some((more, record)) = ready::edits(&after, device, found, false)
            {
                edits.extend(more);
                records.push((device, record));
            }
        }
        self.history.apply_to(None, &edits)?;
        self.sound_panel.made_ready(records);
        self.loader.insert(new.sound.file, new.data);
        self.play_new_pad(track, id);
        Ok(hats(self.song(), track, id))
    }

    /// Shows a track with a new sound and plays it once, ready for the letters.
    fn play_new(&mut self, id: TrackId) {
        self.set_chosen(id);
        self.show_new();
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
fn silent_tracks(song: &Song, trouble: impl Fn(&str) -> Option<Trouble>) -> Vec<Silent> {
    let silent = |name: &str, zone: Option<&Zone>, what| {
        let sound = &zone?.sound;
        Some(Silent {
            name: name.to_owned(),
            what,
            sound: sound.name.clone(),
            trouble: trouble(&sound.file)?,
        })
    };
    let is_loud = |muted: bool, volume_db: f32| !muted && volume_db > TrackInfo::SILENT_DB;
    let mut all = Vec::new();
    for (_, track) in song.tracks() {
        let info = track.info();
        if is_loud(info.muted, info.volume_db) {
            let mut seen = BTreeSet::new();
            let files = track.sound_clips().map(|(_, clip)| &clip.sound);
            let files = files.filter(|sound| seen.insert(&sound.file));
            all.extend(files.filter_map(|sound| {
                Some(Silent {
                    name: sound.name.clone(),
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
        all.extend(silent(&info.name, track.zone(), What::Track));
        if let Some(recorded) = track.recorded()
            && let Some(Lost::All(trouble)) = recordings_lost(recorded, &trouble)
        {
            all.push(Silent {
                name: info.name.clone(),
                what: What::Track,
                sound: recorded.name.clone(),
                trouble,
            });
        }
        all.extend(track.pads().filter_map(|(_, pad)| {
            let info = pad.info();
            let is_heard = played.contains(&info.note) && is_loud(info.muted, info.volume_db);
            silent(&info.name, pad.zone().filter(|_| is_heard), What::Pad)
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
