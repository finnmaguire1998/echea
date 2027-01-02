//! What the app does to the pads of a drum rack. Nothing here changes the song: each
//! function returns the edits, which are made as one undo step.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use fq_devices::{
    drum::DrumKind,
    drum_kit::{self, PLACES},
    one_drum::{self, DRUMS},
    presets::{KITS, Preset, PresetId},
    sampler,
};
use fq_model::{
    Command, ControlId, Instrument, Pad, PadId, PadInfo, Song, Sound, SoundFile, Track, TrackId,
    Zone,
};

use crate::{drop::track_name, sound_panel::OWN_PITCH};

/// How many pads show at once.
pub const BANK: u8 = 16;
/// The controls of one drum: Pitch, Length, Attack, Tone, Dirt and the drum's own.
const CONTROLS: u32 = 6;

/// Where each sixteen that can show starts. They are counted from note 36, and the ones at
/// the ends start where there are notes.
pub const BANKS: [u8; 9] = [0, 4, 20, 36, 52, 68, 84, 100, 112];

/// The first note of the sixteen that hold this one.
pub fn bank_of(note: u8) -> u8 {
    let found = BANKS.iter().rev().find(|bank| **bank <= note);
    *found.expect("the first starts at 0")
}

/// The sixteen above or below these, as far as there are.
pub fn step_bank(bank: u8, up: bool) -> u8 {
    let place = BANKS.iter().position(|other| *other == bank_of(bank));
    let place = place.unwrap_or(0);
    let next = if up {
        (place + 1).min(BANKS.len() - 1)
    } else {
        place.saturating_sub(1)
    };
    BANKS[next]
}

/// The first empty note from 36 on, which is where the pads that show at first start. There
/// always is one, because a rack has fewer pads than there are notes.
pub fn first_empty(track: &Track) -> u8 {
    empty_notes(track, BANKS[3]).next().unwrap_or(BANKS[3])
}

/// The notes without a pad, from this one on.
pub fn empty_notes(track: &Track, from: u8) -> impl Iterator<Item = u8> {
    let taken: BTreeSet<_> = track.pads().map(|(_, pad)| pad.info().note).collect();
    (from..=127).filter(move |note| !taken.contains(note))
}

/// The permanent ID of the instrument that plays this drum on its own.
pub fn drum_id(kind: DrumKind) -> &'static str {
    let found = one_drum::IDS.iter().find(|(other, _)| *other == kind);
    found.expect("every drum has an instrument").1
}

/// Which of [`DRUMS`] an instrument is, if it is one drum.
pub fn drum_of(kind: &str) -> Option<usize> {
    let (drum, _) = one_drum::IDS.iter().find(|(_, id)| *id == kind)?;
    DRUMS.iter().position(|place| place.kind == *drum)
}

/// Which of [`PLACES`] it is. A kit says nothing about the cymbals and percussion.
fn kit_drum_of(kind: &str) -> Option<usize> {
    drum_of(kind).filter(|drum| *drum < PLACES.len())
}

/// What one drum of a kit is set to: its volume, and the pad's controls.
fn drum_values(value: impl Fn(u32) -> Option<f32>, drum: usize) -> (f32, Sound) {
    let base = (drum as u32 + 1) * 10;
    let mut sound = Sound::default();
    for control in 1..=CONTROLS {
        let set = sound.set_control(ControlId(control), value(base + control));
        debug_assert!(set.is_ok(), "a kit has only good values");
    }
    let level = value(base).unwrap_or(0.0);
    (level.clamp(-60.0, 6.0), sound)
}

fn preset_values(preset: PresetId) -> &'static [(fq_engine::device::ParameterId, f32)] {
    let kit = KITS.iter().find(|kit| kit.id == preset);
    kit.map_or(&[], |kit: &Preset| kit.values)
}

fn value_in(values: &[(fq_engine::device::ParameterId, f32)], control: u32) -> Option<f32> {
    let found = values.iter().find(|(id, _)| id.0 == control);
    found.map(|(_, value)| *value)
}

/// A pad for the drum at this place of [`DRUMS`], with its name and note.
pub fn drum_pad(song: &Song, place: usize, note: u8, color: u8, device: u64) -> Pad {
    let info = PadInfo {
        note,
        name: DRUMS[place].name.into(),
        color,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: BTreeSet::new(),
    };
    let id = fq_model::DeviceId::new(song.new_device_id().number() + device);
    Pad::new(info, id).with_kind(drum_id(DRUMS[place].kind))
}

/// A sampler that this note plays as the sound was recorded.
fn sampler_at(note: u8) -> Sound {
    let mut sound = Sound::default();
    let set = sound.set_control(OWN_PITCH, Some(note.into()));
    debug_assert!(set.is_ok(), "one control always fits");
    sound
}

/// A new pad that plays a sound file.
pub fn sound_pad(song: &Song, sound: SoundFile, name: &str, note: u8, color: u8) -> Pad {
    let info = PadInfo {
        note,
        name: name.into(),
        color,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: BTreeSet::new(),
    };
    Pad::new(info, song.new_device_id())
        .with_kind(sampler::ID)
        .with_sound(sampler_at(note))
        .with_zone(Some(Zone::whole(sound)))
}

/// Gives a pad this sound file. Everything else about it stays, but a name that nobody has
/// changed becomes `name`.
pub fn replace_sound(song: &Song, id: PadId, sound: SoundFile, name: &str) -> Vec<Command> {
    let Some(pad) = song.pad(id) else {
        return Vec::new();
    };
    let old_name = match (drum_of(pad.kind()), pad.zone()) {
        (Some(drum), _) => Some(DRUMS[drum].name.to_owned()),
        (None, Some(zone)) => Some(track_name(Path::new(&zone.sound.name))),
        (None, None) => None,
    };
    let mut info = pad.info().clone();
    let is_renamed = old_name.is_none_or(|old| old != info.name);
    if !is_renamed {
        info.name = name.into();
    }
    let zone = Zone::whole(sound);
    let (device, _) = pad.instrument();
    if pad.kind() == sampler::ID {
        let mut commands = vec![Command::SetZone(device, Some(Box::new(zone)))];
        if info != *pad.info() {
            commands.push(Command::ChangePad(id, info));
        }
        return commands;
    }
    // No edit changes what plays a pad, so it is taken out and put back. What comes back from
    // taking it out knows which pads it stops.
    let mut without = song.clone();
    let Ok(Command::AddPad(track, _, old)) = without.apply(Command::RemovePad(id)) else {
        return Vec::new();
    };
    let new_device = song.new_device_id();
    let mut new = Pad::new(info, new_device)
        .with_kind(sampler::ID)
        .with_sound(sampler_at(pad.info().note))
        .with_zone(Some(zone))
        .with_cuts(old.cuts());
    for (effect_id, effect) in old.effects() {
        new = new.with_effect(effect_id, effect.clone());
    }
    let add = Command::AddPad(track, id, Box::new(new));
    vec![Command::RemovePad(id), add]
}

/// The six drums on their usual notes, on a track that is not in the song yet. With a kit,
/// they sound as it does. "Open hat" is cut off by "Closed hat".
pub fn new_rack(song: &Song, mut track: Track, kit: Option<PresetId>) -> Track {
    let values = kit.map_or(&[][..], preset_values);
    track = track.with_kind(Track::RACK).with_sound(Sound::default());
    let color = track.info().color;
    let first = song.new_pad_id().number();
    let mut drums: Vec<usize> = (0..PLACES.len()).collect();
    drums.sort_by_key(|place| PLACES[*place].pitch);
    let place_of = |kind| drums.iter().position(|d| PLACES[*d].kind == kind);
    let closed = place_of(DrumKind::ClosedHat).map(|i| PadId::new(first + i as u64));
    for (i, place) in drums.iter().enumerate() {
        // The track's instrument has the first new id.
        let pad = drum_pad(song, *place, PLACES[*place].pitch, color, 1 + i as u64);
        let (volume_db, sound) = drum_values(|id| value_in(values, id), *place);
        let mut info = pad.info().clone();
        info.volume_db = volume_db;
        if PLACES[*place].kind == DrumKind::OpenHat {
            info.cut_by.extend(closed);
        }
        let id = pad.instrument().0;
        let pad = Pad::new(info, id)
            .with_kind(drum_id(PLACES[*place].kind))
            .with_sound(sound);
        track = track.with_pad(PadId::new(first + i as u64), pad);
    }
    track
}

/// Makes a drum kit into a rack that sounds the same. Its notes, effects, name, volume
/// and clips stay.
pub fn turn_into_pads(song: &Song, id: TrackId) -> Vec<Command> {
    let Some(track) = song.track(id).filter(|track| track.kind() == drum_kit::ID) else {
        return Vec::new();
    };
    let (_, kit) = track.instrument();
    let values = |control| kit.control(ControlId(control));
    let rack = new_rack(
        song,
        Track::new(track.info().clone(), song.new_device_id()),
        None,
    );
    let mut pads = Vec::new();
    for (pad_id, pad) in rack.pads() {
        let drum = kit_drum_of(pad.kind()).expect("a new rack has only drums");
        let (volume_db, sound) = drum_values(values, drum);
        let mut info = pad.info().clone();
        info.volume_db = volume_db;
        let device = pad.instrument().0;
        let new = Pad::new(info, device)
            .with_kind(pad.kind())
            .with_sound(sound);
        pads.push((pad_id, new));
    }
    make_rack(song, id, pads)
}

/// Gives a track that has no pads these ones, as a rack.
pub fn make_rack(song: &Song, id: TrackId, pads: Vec<(PadId, Pad)>) -> Vec<Command> {
    let set = Instrument {
        kind: Track::RACK.into(),
        sound: Sound::default(),
        zone: None,
        recorded: None,
    };
    let device = song.new_device_id();
    let mut commands = vec![Command::SetInstrument(id, device, Box::new(set))];
    for (pad_id, pad) in pads {
        commands.push(Command::AddPad(id, pad_id, Box::new(pad)));
    }
    // A pad cannot name one that is not in the song yet, so the links come last.
    let linked = commands.iter_mut().filter_map(|command| match command {
        Command::AddPad(_, pad_id, pad) if !pad.info().cut_by.is_empty() => {
            let info = pad.info().clone();
            let (device, sound) = pad.instrument();
            let mut bare = info.clone();
            bare.cut_by.clear();
            **pad = Pad::new(bare, device)
                .with_kind(pad.kind().to_owned())
                .with_sound(sound.clone())
                .with_zone(pad.zone().cloned());
            Some(Command::ChangePad(*pad_id, info))
        }
        _ => None,
    });
    let linked: Vec<_> = linked.collect();
    commands.extend(linked);
    commands
}

/// Gives every pad that is a drum of the kit the sound it has there. Pads keep their
/// names, effects and notes.
pub fn use_kit(song: &Song, id: TrackId, kit: PresetId) -> Vec<Command> {
    let Some(track) = song.track(id) else {
        return Vec::new();
    };
    let values = preset_values(kit);
    let mut commands = Vec::new();
    for (pad_id, pad) in track.pads() {
        let Some(drum) = kit_drum_of(pad.kind()) else {
            continue;
        };
        let (volume_db, sound) = drum_values(|control| value_in(values, control), drum);
        let (device, old) = pad.instrument();
        for control in 1..=CONTROLS {
            let control = ControlId(control);
            if old.control(control) != sound.control(control) {
                let value = sound.control(control);
                commands.push(Command::SetControl(device, control, value));
            }
        }
        if pad.info().volume_db != volume_db {
            let mut info = pad.info().clone();
            info.volume_db = volume_db;
            commands.push(Command::ChangePad(pad_id, info));
        }
    }
    commands
}

/// The kit that the drums of a rack sound like, if there is one.
pub fn kit_of(track: &Track) -> Option<PresetId> {
    let drums = || {
        track
            .pads()
            .filter_map(|(_, pad)| Some((kit_drum_of(pad.kind())?, pad)))
    };
    drums().next()?;
    let is = |kit: &&Preset| {
        drums().all(|(drum, pad)| {
            let (volume_db, sound) = drum_values(|control| value_in(kit.values, control), drum);
            let (_, own) = pad.instrument();
            pad.info().volume_db == volume_db
                && (1..=CONTROLS)
                    .map(ControlId)
                    .all(|control| own.control(control) == sound.control(control))
        })
    };
    KITS.iter().find(is).map(|kit| kit.id)
}

/// Gives a pad another note, and takes its notes along. A pad that has that note already
/// takes the old one, with its notes.
#[cfg(test)]
fn move_pad(song: &Song, id: TrackId, pad: PadId, to: u8) -> Vec<Command> {
    let from = song.pad(pad).map(|pad| pad.info().note);
    let by = from.map_or(0, |from| i16::from(to) - i16::from(from));
    move_pads(song, id, &[pad], by).unwrap_or_default()
}

/// Gives these pads notes that are `by` higher, all together, with their notes of the
/// timeline. Pads in the way take the places that are left. `None` if there is no key that
/// far for one of them.
pub fn move_pads(song: &Song, id: TrackId, pads: &[PadId], by: i16) -> Option<Vec<Command>> {
    let track = song.track(id)?;
    let moving = track.pads().filter(|(id, _)| pads.contains(id));
    let from: BTreeSet<u8> = moving.map(|(_, pad)| pad.info().note).collect();
    if by == 0 || from.is_empty() {
        return Some(Vec::new());
    }
    let to = |note: u8| {
        let to = u8::try_from(i16::from(note) + by).ok();
        to.filter(|to| *to <= 127)
    };
    let targets: Option<BTreeSet<u8>> = from.iter().map(|note| to(*note)).collect();
    let targets = targets?;
    // Where each note goes: the chosen ones `by` higher, and what is in their way to the
    // places that they leave, in order.
    let mut map = BTreeMap::new();
    for note in &from {
        map.insert(*note, to(*note)?);
    }
    let in_the_way = targets.difference(&from);
    map.extend(in_the_way.copied().zip(from.difference(&targets).copied()));

    let mut removed = Vec::new();
    let mut added = Vec::new();
    for (clip_id, clip) in track.clips() {
        for (note_id, note) in clip.notes() {
            let Some(pitch) = map.get(&note.pitch).copied() else {
                continue;
            };
            removed.push(Command::RemoveNote(note_id));
            let note = fq_model::Note { pitch, ..note };
            added.push(Command::AddNote(clip_id, note_id, note));
        }
    }
    song.keep_note_moves(&mut added);
    let mut commands = removed;
    commands.extend(new_notes_for_pads(track, &map));
    // A sound file plays as it was recorded on whichever pad it is.
    for (_, pad) in track.pads() {
        let new = map.get(&pad.info().note);
        if let Some(note) = new.filter(|_| pad.kind() == sampler::ID) {
            let own = Some(f32::from(*note));
            commands.push(Command::SetControl(pad.instrument().0, OWN_PITCH, own));
        }
    }
    commands.extend(added);
    Some(commands)
}

/// The changes that give each pad the note that `map` has for its own, one at a time, and
/// never two pads on one note.
fn new_notes_for_pads(track: &Track, map: &BTreeMap<u8, u8>) -> Vec<Command> {
    let change = |id: PadId, pad: &Pad, note| {
        let mut info = pad.info().clone();
        info.note = note;
        Command::ChangePad(id, info)
    };
    let mut taken: BTreeSet<u8> = track.pads().map(|(_, pad)| pad.info().note).collect();
    // The pads that have not arrived: where each is now, and where it goes.
    let mut waiting: Vec<_> = track
        .pads()
        .filter_map(|(id, pad)| {
            let note = pad.info().note;
            Some((id, pad, note, *map.get(&note)?))
        })
        .collect();
    let mut commands = Vec::new();
    while !waiting.is_empty() {
        let free = waiting.iter().position(|(.., to)| !taken.contains(to));
        let (place, to) = match free {
            Some(place) => (place, waiting[place].3),
            None => {
                // They go round in a ring. One stands aside for a moment.
                let aside = (0..=127).find(|note| !taken.contains(note));
                let aside = aside.expect("a rack has fewer pads than there are notes");
                (0, aside)
            }
        };
        let (id, pad, now, goal) = waiting[place];
        commands.push(change(id, pad, to));
        taken.remove(&now);
        taken.insert(to);
        if to == goal {
            waiting.remove(place);
        } else {
            waiting[place].2 = to;
        }
    }
    commands
}

#[cfg(test)]
mod tests {
    use fq_model::{Clip, ClipTimes, History, Note, NoteMoveKind};

    use super::*;

    /// A song with one more track, which has these pads of a new drum track, and a clip.
    fn with_rack() -> (History, TrackId) {
        let song = Song::default();
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_clip(
            song.new_clip_id(),
            Clip::new(ClipTimes::new(0, fq_time::bar_start(2))),
        );
        let track = new_rack(&song, track, None);
        let mut history = History::new(song);
        history
            .apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        (history, id)
    }

    fn make(history: &mut History, commands: Vec<Command>) {
        history.apply_to(None, &commands).unwrap();
    }

    fn add_note(history: &mut History, track: TrackId, pitch: u8, start: i64) {
        let song = history.song();
        let clip = song.track(track).unwrap().clips().next().unwrap().0;
        let note = Note {
            pitch,
            velocity: 100,
            start,
            length: 100,
        };
        let add = Command::AddNote(clip, song.new_note_id(), note);
        history.apply(add).unwrap();
    }

    fn pitches(history: &History) -> Vec<(u8, i64)> {
        let notes = history.song().notes();
        let mut found: Vec<_> = notes.map(|(_, n)| (n.pitch, n.start)).collect();
        found.sort_unstable();
        found
    }

    fn pad_at(history: &History, track: TrackId, note: u8) -> Option<(PadId, &Pad)> {
        history
            .song()
            .track(track)
            .unwrap()
            .pads()
            .find(|(_, p)| p.info().note == note)
    }

    #[test]
    fn a_new_drum_track_has_the_six_drums_on_their_notes() {
        let (history, track) = with_rack();
        let track_ = history.song().track(track).unwrap();
        assert_eq!(track_.kind(), Track::RACK);
        let found: Vec<_> = track_
            .pads()
            .map(|(_, p)| (p.info().note, p.info().name.clone()))
            .collect();
        let mut expected: Vec<_> = PLACES
            .iter()
            .map(|p| (p.pitch, p.name.to_string()))
            .collect();
        expected.sort();
        assert_eq!(found, expected);
        let (closed, _) = pad_at(&history, track, 42).unwrap();
        let (_, open) = pad_at(&history, track, 46).unwrap();
        assert_eq!(open.info().cut_by, [closed].into());
        let linked = track_
            .pads()
            .filter(|(_, p)| !p.info().cut_by.is_empty())
            .count();
        assert_eq!(linked, 1);
    }

    #[test]
    fn a_kit_becomes_pads_that_keep_its_settings() {
        let song = Song::default();
        let (id, clip) = (song.new_track_id(), song.new_clip_id());
        let mut sound = Sound::default();
        // Kick level, kick pitch and tom tone.
        for (control, value) in [(10, -6.0), (11, 3.0), (64, -20.0)] {
            sound.set_control(ControlId(control), Some(value)).unwrap();
        }
        let kit = Track::new(song.new_track_info(), song.new_device_id())
            .with_kind(drum_kit::ID)
            .with_sound(sound)
            .with_clip(clip, Clip::new(ClipTimes::new(0, fq_time::bar_start(2))));
        let mut history = History::new(song);
        history
            .apply(Command::AddTrack(id, usize::MAX, Box::new(kit)))
            .unwrap();
        add_note(&mut history, id, 36, 0);
        let before = history.song().clone();
        let commands = turn_into_pads(history.song(), id);
        make(&mut history, commands);
        let (_, kick) = pad_at(&history, id, 36).unwrap();
        assert_eq!(kick.info().volume_db, -6.0);
        assert_eq!(kick.instrument().1.control(ControlId(1)), Some(3.0));
        assert_eq!(kick.instrument().1.controls().count(), 1);
        let (_, tom) = pad_at(&history, id, 45).unwrap();
        assert_eq!(tom.instrument().1.control(ControlId(4)), Some(-20.0));
        assert_eq!(pitches(&history), [(36, 0)]);
        assert!(history.undo());
        assert_eq!(*history.song(), before);
    }

    #[test]
    fn a_pad_moves_with_its_notes_and_swaps_with_one_in_the_way() {
        let (mut history, track) = with_rack();
        add_note(&mut history, track, 36, 0);
        add_note(&mut history, track, 38, 0);
        add_note(&mut history, track, 38, 960);
        let before = history.song().clone();
        let (kick, _) = pad_at(&history, track, 36).unwrap();
        let (snare, _) = pad_at(&history, track, 38).unwrap();
        let commands = move_pad(history.song(), track, kick, 38);
        make(&mut history, commands);
        assert_eq!(pad_at(&history, track, 38).unwrap().0, kick);
        assert_eq!(pad_at(&history, track, 36).unwrap().0, snare);
        assert_eq!(pitches(&history), [(36, 0), (36, 960), (38, 0)]);
        assert!(history.undo());
        assert_eq!(*history.song(), before);
        let commands = move_pad(history.song(), track, kick, 50);
        make(&mut history, commands);
        assert_eq!(pad_at(&history, track, 50).unwrap().0, kick);
        assert_eq!(pitches(&history), [(38, 0), (38, 960), (50, 0)]);
    }

    #[test]
    fn notes_that_move_by_themselves_still_do_on_another_pad() {
        let (mut history, track) = with_rack();
        add_note(&mut history, track, 36, 0);
        let (id, _) = history.song().notes().next().unwrap();
        let bend = Command::SetNoteMoves(id, NoteMoveKind::Pitch, vec![(0, 0), (9, 200)]);
        history.apply(bend).unwrap();
        let moves = history.song().note_moves(id).cloned();
        assert!(moves.is_some());
        let (kick, _) = pad_at(&history, track, 36).unwrap();
        let commands = move_pad(history.song(), track, kick, 50);
        make(&mut history, commands);
        assert_eq!(history.song().note_moves(id).cloned(), moves);
    }

    #[test]
    fn a_kit_is_given_to_the_drums_of_a_rack_and_recognised() {
        let (mut history, track) = with_rack();
        assert_eq!(
            kit_of(history.song().track(track).unwrap()),
            Some(KITS[0].id)
        );
        let before = history.song().clone();
        let commands = use_kit(history.song(), track, KITS[1].id);
        make(&mut history, commands);
        assert_eq!(
            kit_of(history.song().track(track).unwrap()),
            Some(KITS[1].id)
        );
        assert!(history.undo());
        assert_eq!(*history.song(), before);
    }

    #[test]
    fn a_kit_leaves_cymbals_and_percussion_alone() {
        let (mut history, track) = with_rack();
        for (i, drum) in (PLACES.len()..DRUMS.len()).enumerate() {
            let pad = drum_pad(history.song(), drum, 80 + i as u8, 0, 0);
            assert_eq!(pad.info().name, DRUMS[drum].name);
            assert_eq!(drum_of(pad.kind()), Some(drum));
            let (device, id) = (pad.instrument().0, history.song().new_pad_id());
            let add = Command::AddPad(track, id, Box::new(pad));
            history.apply(add).unwrap();
            let pitch = Command::SetControl(device, ControlId(1), Some(5.0));
            history.apply(pitch).unwrap();
        }
        let sounds = |history: &History| {
            let track = history.song().track(track).unwrap();
            let new = track.pads().filter(|(_, pad)| pad.info().note >= 80);
            new.map(|(_, pad)| (pad.info().clone(), pad.instrument().1.clone()))
                .collect::<Vec<_>>()
        };
        let before = sounds(&history);
        assert_eq!(before.len(), 6);
        let commands = use_kit(history.song(), track, KITS[1].id);
        make(&mut history, commands);
        assert_eq!(sounds(&history), before);
        let found = kit_of(history.song().track(track).unwrap());
        assert_eq!(found, Some(KITS[1].id));
    }

    #[test]
    fn banks_hold_sixteen_notes_from_36() {
        assert_eq!(bank_of(36), 36);
        assert_eq!(bank_of(51), 36);
        assert_eq!(bank_of(52), 52);
        assert_eq!(bank_of(35), 20);
        assert_eq!(bank_of(0), 0);
        assert_eq!(bank_of(127), 112);
        assert_eq!(step_bank(36, false), 20);
        assert_eq!(step_bank(112, true), 112);
        assert_eq!(step_bank(0, true), 4);
    }
}
