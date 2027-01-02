//! The user's own sounds. Each is a very small song folder in the library, holding one track
//! with its instrument and, if the whole track was saved, its effects. The reader that opens
//! songs reads them, so a damaged one is treated the same way.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use fq_devices::presets::PresetId;
use fq_format::{EXTENSION, Identity, Media, OpenError, Project};
use fq_model::{
    Chain, Command, DeviceId, Effect, Instrument, Pad, PadId, Song, Track, TrackId, TrackInfo,
};

use crate::instruments::Item;

/// Marks the number of a user's own sound. Packs mark theirs with the highest bit.
pub const OWN: u32 = 0x4000_0000;
/// The most characters in a name, so that it fits in a folder's name.
pub const MOST_NAME: usize = 60;
/// The most sounds that are listed, so that a very full folder cannot stop the app.
const MOST_SOUNDS: usize = 2_000;

/// What the track in the folder is called, which says what was saved.
const WHOLE: &str = "Track sound";
const INSTRUMENT: &str = "Instrument sound";

pub const NEWER: &str = "made by a newer Echea";
pub const DAMAGED: &str = "damaged";

/// Every sound of the user's that this run has listed, for the box that finds actions.
static SEEN: Mutex<BTreeMap<u32, Item>> = Mutex::new(BTreeMap::new());

pub fn remember(item: Item) {
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.insert(item.id.0, item);
}

pub fn seen(id: PresetId) -> Option<Item> {
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.get(&id.0).copied()
}

/// Whether this is the number of a user's own sound.
pub fn is_own(id: PresetId) -> bool {
    id.0 & (OWN | 0x8000_0000) == OWN
}

/// A new number from a name and the time, for a sound that keeps it when it is renamed.
pub fn new_id(name: &str, now: SystemTime) -> PresetId {
    let since = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let bytes = name.bytes().chain(since.as_nanos().to_le_bytes());
    let hash = bytes.fold(0x811C_9DC5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    PresetId(hash & 0x3FFF_FFFF | OWN)
}

/// A sound that can be used.
#[derive(Clone)]
pub struct Held {
    pub id: PresetId,
    /// Its effects come with it.
    pub whole: bool,
    pub track: Track,
    /// Where its sound files are.
    pub media: Media,
}

#[derive(Clone)]
pub struct Saved {
    pub name: String,
    pub folder: PathBuf,
    /// Or why it cannot be used.
    pub held: Result<Held, &'static str>,
}

/// A name with nothing that a folder's name cannot have. `None` if nothing is left.
pub fn clean(name: &str) -> Option<String> {
    let name = name.replace(|c: char| c.is_control() || c == '/' || c == ':', " ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name
        .trim_start_matches('.')
        .chars()
        .take(MOST_NAME)
        .collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

pub fn folder_of(sounds: &Path, name: &str) -> PathBuf {
    sounds.join(format!("{name}.{EXTENSION}"))
}

/// The name, or with the first number from 2 that is free.
pub fn free_name(sounds: &Path, name: &str) -> String {
    let taken = |name: &str| fs::symlink_metadata(folder_of(sounds, name)).is_ok();
    if !taken(name) {
        return name.into();
    }
    let short: String = name.chars().take(MOST_NAME - 5).collect();
    let mut numbered = (2..).map(|number| format!("{} {number}", short.trim_end()));
    numbered
        .find(|name| !taken(name))
        .expect("there are always more numbers")
}

/// Every sound in the folder, in the order of their names. Damaged ones are listed too.
pub fn list(sounds: &Path) -> Vec<Saved> {
    read_all(sounds, true)
}

/// The same for the folder that holds how new instruments and effects start, whose sounds
/// keep the preset that they had.
pub fn list_starts(starts: &Path) -> Vec<Saved> {
    read_all(starts, false)
}

fn read_all(sounds: &Path, own: bool) -> Vec<Saved> {
    let entries = fs::read_dir(sounds).into_iter().flatten().flatten();
    let folders = entries.map(|entry| entry.path()).filter(|path| {
        path.extension().is_some_and(|ending| ending == EXTENSION)
            && path.is_dir()
            && !path.is_symlink()
    });
    let mut folders: Vec<_> = folders.take(MOST_SOUNDS).collect();
    folders.sort_by_key(|folder| folder.to_string_lossy().to_lowercase());
    let mut seen = BTreeSet::new();
    let list = folders.into_iter().filter_map(|folder| {
        let name = folder.file_stem()?.to_string_lossy().into_owned();
        // Left by a save that was stopped part of the way.
        if name.starts_with('.') {
            return None;
        }
        let held = read(&folder, own).map(|mut held| {
            // A folder that was copied by hand has the number of the first one.
            while own && !seen.insert(held.id.0) {
                held.id = new_id(&name, SystemTime::now());
            }
            held
        });
        Some(Saved { name, folder, held })
    });
    list.collect()
}

fn read(folder: &Path, own: bool) -> Result<Held, &'static str> {
    let opened = Project::read_saved(folder).map_err(|error| match error {
        OpenError::Newer => NEWER,
        _ => DAMAGED,
    })?;
    if !opened.problems.is_empty() {
        return Err(DAMAGED);
    }
    let mut tracks = opened.song.tracks();
    let (Some((_, track)), None) = (tracks.next(), tracks.next()) else {
        return Err(DAMAGED);
    };
    let whole = match track.info().name.as_str() {
        WHOLE => true,
        INSTRUMENT => false,
        _ => return Err(DAMAGED),
    };
    let id = track.instrument().1.preset().map(|id| PresetId(id.0));
    let id = match id {
        Some(id) if is_own(id) => id,
        _ if own => return Err(DAMAGED),
        id => id.unwrap_or(PresetId(0)),
    };
    Ok(Held {
        id,
        whole,
        track: track.clone(),
        media: opened.media,
    })
}

/// A copy of what makes the sound of a track, with ids that are free in `song`, and no clips.
/// Without `effects`, only the instrument and its pads.
fn copy(song: &Song, from: &Track, info: TrackInfo, effects: bool, id: Option<PresetId>) -> Track {
    let mut next = song.new_device_id().number();
    let mut device = || {
        let now = next;
        next = next.saturating_add(1);
        DeviceId::new(now)
    };
    let (_, sound) = from.instrument();
    let mut sound = sound.clone();
    if let Some(id) = id {
        sound.set_preset(Some(fq_model::PresetId(id.0)));
    }
    let mut track = Track::new(info, device())
        .with_kind(from.kind())
        .with_sound(sound)
        .with_zone(from.zone().cloned())
        .with_recorded(from.recorded().cloned());
    if effects {
        for (_, effect) in from.effects() {
            track = track.with_effect(device(), effect.clone());
        }
    }
    // Pads name one another, so all their new ids come first.
    let first = song.new_pad_id().number();
    let pads: BTreeMap<PadId, PadId> = from
        .pads()
        .zip(first..)
        .map(|((old, _), new)| (old, PadId::new(new)))
        .collect();
    for (old, pad) in from.pads() {
        let mut info = pad.info().clone();
        info.cut_by = info
            .cut_by
            .iter()
            .filter_map(|id| pads.get(id).copied())
            .collect();
        let (_, sound) = pad.instrument();
        let mut new = Pad::new(info, device())
            .with_kind(pad.kind())
            .with_sound(sound.clone())
            .with_zone(pad.zone().cloned());
        for (_, effect) in pad.effects() {
            new = new.with_effect(device(), effect.clone());
        }
        track = track.with_pad(pads[&old], new);
    }
    track
}

/// The one-track song that is saved.
fn one_track(track: &Track, whole: bool, id: Option<PresetId>) -> Result<Song, String> {
    let mut song = Song::default();
    let info = TrackInfo {
        name: if whole { WHOLE } else { INSTRUMENT }.into(),
        ..song.new_track_info()
    };
    let old = song.tracks().next().map(|(id, _)| id);
    let new = copy(&song, track, info, whole, id);
    let add = Command::AddTrack(song.new_track_id(), 1, Box::new(new));
    let removed = old.map(Command::RemoveTrack);
    for command in [Some(add), removed].into_iter().flatten() {
        song.apply(command).map_err(|error| format!("{error:?}"))?;
    }
    Ok(song)
}

/// What is wrong, said to the user.
fn failed(what: &str, error: impl std::fmt::Display) -> String {
    format!("The sound could not be {what}. {error}")
}

/// Keeps the sound of this track under this name, with copies of its sound files from `from`.
/// A sound that is already there under the name is replaced. Returns its folder.
pub fn save(
    sounds: &Path,
    name: &str,
    id: Option<PresetId>,
    track: &Track,
    whole: bool,
    from: Option<&Media>,
) -> Result<PathBuf, String> {
    let song = one_track(track, whole, id).map_err(|error| failed("saved", error))?;
    fs::create_dir_all(sounds).map_err(|error| failed("saved", error))?;
    let folder = folder_of(sounds, name);
    // Written beside it first, so that a fault leaves the old one as it was.
    let new = folder_of(sounds, &format!(".saving {name}"));
    let old = folder_of(sounds, &format!(".old {name}"));
    for leftover in [&new, &old] {
        let _ = fs::remove_dir_all(leftover);
    }
    let identity = Identity::new(SystemTime::now());
    let made = Project::create(&new, &song, &identity, from)
        .map_err(|error| failed("saved", error))
        .and_then(|project| project.close().map_err(|error| failed("saved", error)));
    let placed = made.and_then(|()| {
        let had = fs::symlink_metadata(&folder).is_ok();
        if had {
            fs::rename(&folder, &old).map_err(|error| failed("saved", error))?;
        }
        fs::rename(&new, &folder).map_err(|error| {
            let _ = fs::rename(&old, &folder);
            failed("saved", error)
        })
    });
    for leftover in [&new, &old] {
        let _ = fs::remove_dir_all(leftover);
    }
    placed.map(|()| folder)
}

/// Gives a sound another name. If the name is taken, a number is added.
pub fn rename(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let sounds = folder.parent().unwrap_or(Path::new("."));
    let old = folder.file_stem().unwrap_or_default().to_string_lossy();
    if old == name {
        return Ok(folder.to_owned());
    }
    // A Mac sees one folder in names that differ only in their capitals.
    let name = if old.to_lowercase() == name.to_lowercase() {
        name.to_owned()
    } else {
        free_name(sounds, name)
    };
    let new = folder_of(sounds, &name);
    fs::rename(folder, &new).map_err(|error| failed("renamed", error))?;
    Ok(new)
}

pub fn delete(folder: &Path) -> io::Result<()> {
    fs::remove_dir_all(folder)
}

/// `base`, which is a new track with clips, with this sound, and with the preset that it
/// was saved with.
pub fn started(song: &Song, held: &Held, base: &Track) -> Track {
    let info = base.info().clone();
    let mut track = copy(song, &held.track, info, false, None);
    for (id, clip) in base.clips() {
        track = track.with_clip(id, clip.clone());
    }
    track
}

/// `base`, which is a new track with clips, with this sound.
pub fn on_new(song: &Song, held: &Held, base: &Track) -> Track {
    let info = base.info().clone();
    let mut track = copy(song, &held.track, info, held.whole, Some(held.id));
    for (id, clip) in base.clips() {
        track = track.with_clip(id, clip.clone());
    }
    track
}

/// The edits that give a track this sound. Only with `whole` do its effects change.
pub fn use_on(song: &Song, id: TrackId, held: &Held) -> Vec<Command> {
    let Some(track) = song.track(id) else {
        return Vec::new();
    };
    let info = track.info().clone();
    let new = copy(song, &held.track, info, held.whole, Some(held.id));
    let mut commands: Vec<_> = track
        .pads()
        .map(|(pad, _)| Command::RemovePad(pad))
        .collect();
    if held.whole {
        commands.extend(track.effects().map(|(id, _)| Command::RemoveEffect(id)));
    }
    let (device, sound) = new.instrument();
    let instrument = Instrument {
        kind: new.kind().into(),
        sound: sound.clone(),
        zone: new.zone().cloned(),
        recorded: new.recorded().cloned(),
    };
    commands.push(Command::SetInstrument(id, device, Box::new(instrument)));
    // A pad cannot name one that is not in the song yet, so those links come last.
    let mut links = Vec::new();
    for (pad_id, pad) in new.pads() {
        let mut info = pad.info().clone();
        if !info.cut_by.is_empty() {
            links.push(Command::ChangePad(pad_id, info.clone()));
            info.cut_by.clear();
        }
        let (device, sound) = pad.instrument();
        let mut bare = Pad::new(info, device)
            .with_kind(pad.kind())
            .with_sound(sound.clone())
            .with_zone(pad.zone().cloned());
        for (effect, what) in pad.effects() {
            bare = bare.with_effect(effect, what.clone());
        }
        commands.push(Command::AddPad(id, pad_id, Box::new(bare)));
    }
    commands.extend(links);
    for (place, (effect, what)) in new.effects().enumerate() {
        let what: Box<Effect> = Box::new(what.clone());
        commands.push(Command::AddEffect(Chain::Track(id), effect, place, what));
    }
    commands
}

/// What a sound is for the song file: its instrument, controls and effects, without ids.
#[cfg(test)]
pub fn heard_as(track: &Track) -> (String, fq_model::Sound, Vec<Effect>) {
    let (_, sound) = track.instrument();
    let mut sound = sound.clone();
    sound.set_preset(None);
    let effects = track.effects().map(|(_, effect)| effect.clone());
    (track.kind().into(), sound, effects.collect())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use fq_model::ControlId;

    use super::*;

    fn folder() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("fq-own-sounds-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    /// A song whose first track has a changed sound and an effect.
    fn changed() -> (Song, TrackId) {
        let mut song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        let (device, _) = track.instrument();
        let effect = song.new_device_id();
        for command in [
            Command::SetControl(device, ControlId(30), Some(700.0)),
            Command::AddEffect(
                Chain::Track(id),
                effect,
                0,
                Box::new(Effect::new("freequency.echo")),
            ),
        ] {
            song.apply(command).unwrap();
        }
        (song, id)
    }

    fn keep(sounds: &Path, name: &str, whole: bool) -> Held {
        let (song, id) = changed();
        let track = song.track(id).unwrap();
        let id = new_id(name, SystemTime::now());
        save(sounds, name, Some(id), track, whole, None).unwrap();
        let found = list(sounds).into_iter().find(|saved| saved.name == name);
        found.unwrap().held.ok().unwrap()
    }

    fn used(held: &Held) -> (Song, TrackId) {
        let mut song = Song::default();
        let id = song.tracks().next().unwrap().0;
        for command in use_on(&song, id, held) {
            song.apply(command).unwrap();
        }
        (song, id)
    }

    #[test]
    fn a_whole_sound_comes_back_in_another_song_with_its_effects() {
        let sounds = folder();
        let held = keep(&sounds, "Mine", true);
        assert!(held.whole && is_own(held.id));
        let (song, id) = used(&held);
        let (before, first) = changed();
        assert_eq!(
            heard_as(song.track(id).unwrap()),
            heard_as(before.track(first).unwrap())
        );
    }

    #[test]
    fn an_instrument_sound_leaves_the_effects_of_the_track_alone() {
        let sounds = folder();
        let held = keep(&sounds, "Only the synth", false);
        let (mut song, id) = changed();
        let effects: Vec<_> = song.track(id).unwrap().effects().map(|e| e.0).collect();
        for command in use_on(&song, id, &held) {
            song.apply(command).unwrap();
        }
        let now: Vec<_> = song.track(id).unwrap().effects().map(|e| e.0).collect();
        assert_eq!(now, effects);
        assert_eq!(held.track.effects().count(), 0);
    }

    #[test]
    fn saving_again_replaces_and_renaming_keeps_the_number() {
        let sounds = folder();
        let held = keep(&sounds, "Mine", false);
        let (song, id) = changed();
        let track = song.track(id).unwrap();
        save(&sounds, "Mine", Some(held.id), track, true, None).unwrap();
        let all = list(&sounds);
        assert_eq!(all.len(), 1);
        let again = all[0].held.as_ref().ok().unwrap();
        assert!(again.whole);
        assert_eq!(again.id, held.id);
        let renamed = rename(&all[0].folder, "Yours").unwrap();
        let all = list(&sounds);
        assert_eq!(all[0].name, "Yours");
        assert_eq!(all[0].held.as_ref().ok().unwrap().id, held.id);
        delete(&renamed).unwrap();
        assert!(list(&sounds).is_empty());
    }

    #[test]
    fn a_damaged_one_is_listed_as_such_and_the_others_still_work() {
        let sounds = folder();
        keep(&sounds, "Good", false);
        keep(&sounds, "Bad", false);
        let song = folder_of(&sounds, "Bad").join("project.json");
        fs::write(song, "{ not a song").unwrap();
        let all = list(&sounds);
        let names: Vec<_> = all
            .iter()
            .map(|one| (one.name.as_str(), one.held.is_ok()))
            .collect();
        assert_eq!(names, [("Bad", false), ("Good", true)]);
        assert_eq!(all[0].held.as_ref().err(), Some(&DAMAGED));
    }

    #[test]
    fn names_are_made_safe_and_free() {
        assert_eq!(clean("  a/b:c \u{7} "), Some("a b c".into()));
        assert_eq!(clean(" .. "), None);
        assert_eq!(clean(&"x".repeat(200)).unwrap().len(), MOST_NAME);
        let sounds = folder();
        keep(&sounds, "Mine", false);
        assert_eq!(free_name(&sounds, "Mine"), "Mine 2");
        assert_eq!(free_name(&sounds, "Other"), "Other");
    }
}
