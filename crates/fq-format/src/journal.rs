//! The contents of `journal.log`: every edit since the last save.
//!
//! The first line names the version of `project.json` that the edits follow.
//! Then each line is one entry: every edit that one event made, or that everything so far
//! has been saved. A line counts only once it is complete, so an event is never recovered
//! by halves.

use fq_model::{
    Chain, ClipId, Command, CompId, ControlId, DeviceId, Heard, NoteId, PadId, PresetId, Song,
    SoundTimes, TakeId, TakeInfo, TrackId, VersionId, words::Splice,
};
use fq_time::Tempo;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    identity::{Identity, IdentityData},
    song_file::{
        ClipData, ControlData, EffectData, InfoData, InputData, InstrumentData, LaneData, LoopData,
        MovesData, MovingNoteData, NoteControlData, NoteData, PadData, PadInfoData, PlaceData,
        SoundClipData, SwingData, TimingData, TrackData, WordData, ZoneData, key_of_text, key_text,
        pad_ids,
    },
    take_data,
};

/// Version 1 had no tracks, version 2 no sounds, version 3 only synths, version 4 no edits
/// to clips or the loop, version 5 no effects, version 6 no pan or main volume, and
/// version 7 no song IDs and one edit on each line, version 8 no sound files, version 9 no
/// drum pads, version 10 could not give a track another instrument, version 11 had no
/// movements of the pedal and the wheels, version 12 no sound files on pads, version 13 no
/// movements of single notes, version 14 no timing, version 15 no key, version 16 no
/// instruments made of many recordings, version 17 no notes that were switched off, version 18
/// no clips of sound, version 19 no swing, version 20 no words, and version 21 no versions of a
/// track, takes or inputs. Edits that follow recovered
/// ones go into the same file, so lines of this version can come after a first line that says an
/// older one.
const VERSION: u32 = 22;

#[derive(Serialize)]
struct StartData<'a> {
    journal: u32,
    follows: &'a str,
    #[serde(flatten)]
    identity: IdentityData,
}

/// What must be right in the first line for its edits to be used.
#[derive(Deserialize)]
struct Start {
    journal: u32,
    /// The fingerprint of the project file.
    follows: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    /// Everything that one event did.
    Edits(Vec<Line>),
    /// Forget every entry before this, start from the project file with this fingerprint,
    /// and make these edits.
    Again {
        follows: String,
        edits: Vec<Line>,
    },
    Add {
        /// Version 1 leaves this out, and means the only clip there was.
        #[serde(default)]
        clip: u64,
        #[serde(flatten)]
        note: MovingNoteData,
    },
    Remove(u64),
    Change(NoteData),
    /// Replaces the points of one kind in a note.
    SetNoteMoves {
        note: u64,
        control: NoteControlData,
        points: Vec<(i64, i16)>,
    },
    /// The note, and whether it is on.
    SwitchNote {
        note: u64,
        on: bool,
    },
    Tempo(f64),
    Swing(SwingData),
    MainVolume(f32),
    AddTrack {
        at: usize,
        track: TrackData,
    },
    RemoveTrack(u64),
    /// The track, and its new place in the list.
    MoveTrack(u64, usize),
    ChangeTrack(InfoData),
    /// Another instrument for a track.
    Instrument {
        track: u64,
        /// Not flattened, because its controls could not be read back then.
        instrument: InstrumentData,
    },
    AddClip {
        track: u64,
        clip: ClipData,
    },
    /// A clip of notes or of sound.
    RemoveClip(u64),
    AddSound {
        track: u64,
        sound: SoundClipData,
    },
    /// Moves or trims a clip of sound.
    ChangeSound {
        id: u64,
        /// The one it goes to, or stays in.
        track: u64,
        start: i64,
        first_sample: u64,
        samples: u64,
    },
    /// Replaces a clip of sound. It stays on its track.
    SetSound(Box<SoundClipData>),
    /// The clip, and one of its comps as in the song file.
    SetComp(u64, Vec<Value>),
    /// The clip, and the comp to remove.
    RemoveComp(u64, u64),
    /// The clip, and the take that it plays.
    HearTake(u64, u64),
    /// The clip, and the comp that it plays.
    HearComp(u64, u64),
    ChangeTake {
        clip: u64,
        take: u64,
        stars: u8,
        remark: String,
    },
    ChangeClip {
        /// The one it goes to, or stays in.
        track: u64,
        #[serde(flatten)]
        clip: PlaceData,
    },
    /// Replaces what one control does from `start` to `end` in the content of a clip.
    SetMoves {
        clip: u64,
        control: ControlData,
        start: i64,
        end: i64,
        moves: MovesData,
    },
    Loop(LoopData),
    /// Lines of the words taken out and put in.
    Words {
        at: usize,
        remove: usize,
        insert: Vec<WordData>,
    },
    /// The clip, and how much closer to the grid it is heard. `null` is as played.
    Timing(u64, Option<TimingData>),
    /// The song's key, or "none".
    Key(String),
    /// The clip, and its own key. `null` follows the song's.
    PartKey(u64, Option<String>),
    /// In the row of a track, or of a pad. Exactly one of them is there.
    AddEffect {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pad: Option<u64>,
        at: usize,
        effect: EffectData,
    },
    RemoveEffect(u64),
    /// The effect, and its new place in its row.
    MoveEffect(u64, usize),
    SwitchEffect(u64, bool),
    /// The instrument or effect, its control, and the new value. `null` is the default.
    Control(u64, u32, Option<f32>),
    /// The instrument or effect, and its preset.
    Preset(u64, Option<u32>),
    /// The instrument, and the part of a sound that it plays, if any.
    Zone(u64, Option<ZoneData>),
    AddPad {
        track: u64,
        pad: Box<PadData>,
        /// The pads that it stops once it is back.
        cuts: Vec<u64>,
    },
    RemovePad(u64),
    ChangePad(PadInfoData),
    /// Adds a version to a track, which does not play yet.
    AddVersion {
        track: u64,
        version: LaneData,
    },
    /// The track, and its version.
    RemoveVersion(u64, u64),
    SwitchVersion(u64, u64),
    RenameVersion(u64, u64, String),
    /// What a track listens to.
    Input {
        track: u64,
        #[serde(flatten)]
        input: InputData,
    },
    /// The project file with this fingerprint has all of the edits above. This
    /// is written just before the file is replaced. If a crash comes between
    /// the two, the file still has its old fingerprint.
    Saved(String),
}

impl Line {
    /// `None` if it is not one good edit. `new` is for the instrument of a track from before
    /// version 3, which has none.
    fn command(self, new: DeviceId) -> Option<Command> {
        Some(match self {
            Self::Add { clip, note } => {
                let (id, note, moves) = note.parts()?;
                let clip = ClipId::new(clip);
                if moves.is_empty() {
                    Command::AddNote(clip, id, note)
                } else {
                    Command::AddMovingNote(clip, id, note, Box::new(moves))
                }
            }
            Self::SetNoteMoves {
                note,
                control,
                points,
            } => Command::SetNoteMoves(NoteId::new(note), control.into(), points),
            Self::Remove(id) => Command::RemoveNote(NoteId::new(id)),
            Self::SwitchNote { note, on } => Command::SwitchNote(NoteId::new(note), on),
            Self::Change(note) => {
                let (id, note) = note.parts()?;
                Command::ChangeNote(id, note)
            }
            Self::Tempo(bpm) => Command::SetTempo(Tempo::new(bpm)?),
            Self::Swing(swing) => Command::SetSwing(swing.swing()?),
            Self::MainVolume(volume_db) => Command::SetMainVolume(volume_db),
            Self::AddTrack { at, track } => {
                let (id, track) = track.parts(new)?;
                Command::AddTrack(id, at, Box::new(track))
            }
            Self::RemoveTrack(id) => Command::RemoveTrack(TrackId::new(id)),
            Self::MoveTrack(id, to) => Command::MoveTrack(TrackId::new(id), to),
            Self::ChangeTrack(info) => {
                let (id, info) = info.parts()?;
                Command::ChangeTrack(id, info)
            }
            Self::Instrument { track, instrument } => {
                let (id, instrument) = instrument.set()?;
                Command::SetInstrument(TrackId::new(track), id, Box::new(instrument))
            }
            Self::AddClip { track, clip } => {
                let (id, clip) = clip.parts()?;
                Command::AddClip(TrackId::new(track), id, Box::new(clip))
            }
            Self::RemoveClip(id) => Command::RemoveClip(ClipId::new(id)),
            Self::AddSound { track, sound } => {
                let (id, clip) = sound.parts()?;
                Command::AddSoundClip(TrackId::new(track), id, Box::new(clip))
            }
            Self::ChangeSound {
                id,
                track,
                start,
                first_sample,
                samples,
            } => {
                let times = SoundTimes {
                    start,
                    from: first_sample,
                    length: samples,
                };
                Command::ChangeSoundClip(ClipId::new(id), TrackId::new(track), times)
            }
            Self::SetSound(sound) => {
                let (id, clip) = sound.parts()?;
                Command::SetSoundClip(id, Box::new(clip))
            }
            Self::SetComp(clip, comp) => {
                let (id, comp) = take_data::comp(&comp)?;
                Command::SetComp(ClipId::new(clip), id, Some(Box::new(comp)))
            }
            Self::RemoveComp(clip, comp) => {
                Command::SetComp(ClipId::new(clip), CompId::new(comp), None)
            }
            Self::HearTake(clip, take) => {
                Command::Hear(ClipId::new(clip), Heard::Take(TakeId::new(take)))
            }
            Self::HearComp(clip, comp) => {
                Command::Hear(ClipId::new(clip), Heard::Comp(CompId::new(comp)))
            }
            Self::ChangeTake {
                clip,
                take,
                stars,
                remark,
            } => {
                let info = TakeInfo { stars, remark };
                Command::ChangeTake(ClipId::new(clip), TakeId::new(take), info)
            }
            Self::ChangeClip { track, clip } => {
                let (id, times) = clip.parts()?;
                Command::ChangeClip(id, TrackId::new(track), times)
            }
            Self::SetMoves {
                clip,
                control,
                start,
                end,
                moves,
            } => Command::SetMoves(
                ClipId::new(clip),
                control.into(),
                start..end,
                moves.points()?,
            ),
            Self::Timing(clip, timing) => {
                let timing = match timing {
                    Some(timing) => Some(timing.timing()?),
                    None => None,
                };
                Command::SetTiming(ClipId::new(clip), timing)
            }
            Self::Key(key) => Command::SetKey(key_of_text(&key)?),
            Self::PartKey(clip, key) => {
                let key = match key {
                    Some(key) => Some(key_of_text(&key)?),
                    None => None,
                };
                Command::SetPartKey(ClipId::new(clip), key)
            }
            Self::Loop(range) => Command::SetLoop(range.range()),
            Self::Words { at, remove, insert } => Command::SpliceWords(Splice {
                at,
                remove,
                insert: insert.into_iter().map(WordData::line).collect(),
            }),
            Self::AddEffect {
                track,
                pad,
                at,
                effect,
            } => {
                let chain = match (track, pad) {
                    (Some(track), None) => Chain::Track(TrackId::new(track)),
                    (None, Some(pad)) => Chain::Pad(PadId::new(pad)),
                    _ => return None,
                };
                let (id, effect) = effect.parts()?;
                Command::AddEffect(chain, id, at, Box::new(effect))
            }
            Self::RemoveEffect(id) => Command::RemoveEffect(DeviceId::new(id)),
            Self::MoveEffect(id, to) => Command::MoveEffect(DeviceId::new(id), to),
            Self::SwitchEffect(id, on) => Command::SwitchEffect(DeviceId::new(id), on),
            Self::Control(device, id, value) => {
                Command::SetControl(DeviceId::new(device), ControlId(id), value)
            }
            Self::Preset(device, preset) => {
                Command::SetPreset(DeviceId::new(device), preset.map(PresetId))
            }
            Self::Zone(device, zone) => {
                let zone = zone.map(|zone| Box::new(zone.zone()));
                Command::SetZone(DeviceId::new(device), zone)
            }
            Self::AddPad { track, pad, cuts } => {
                let (id, pad) = pad.parts()?;
                let pad = pad.with_cuts(pad_ids(cuts)?);
                Command::AddPad(TrackId::new(track), id, Box::new(pad))
            }
            Self::RemovePad(id) => Command::RemovePad(PadId::new(id)),
            Self::ChangePad(info) => {
                let (id, info) = info.parts()?;
                Command::ChangePad(id, info)
            }
            Self::AddVersion { track, version } => {
                let (id, version) = version.parts()?;
                Command::AddVersion(TrackId::new(track), id, Box::new(version))
            }
            Self::RemoveVersion(track, id) => {
                Command::RemoveVersion(TrackId::new(track), VersionId::new(id))
            }
            Self::SwitchVersion(track, id) => {
                Command::SwitchVersion(TrackId::new(track), VersionId::new(id))
            }
            Self::RenameVersion(track, id, name) => {
                Command::RenameVersion(TrackId::new(track), VersionId::new(id), name)
            }
            Self::Input { track, input } => {
                Command::SetInput(TrackId::new(track), Box::new(input.input()?))
            }
            Self::Edits(_) | Self::Again { .. } | Self::Saved(_) => return None,
        })
    }
}

fn text(line: &impl Serialize) -> String {
    let mut text = serde_json::to_string(line).expect("plain data always has a JSON form");
    text.push('\n');
    text
}

/// The first line, for edits to the project file with this fingerprint. It says which song
/// that is, so that the file can be written again if it is damaged.
pub fn start(follows: &str, identity: &Identity) -> String {
    text(&StartData {
        journal: VERSION,
        follows,
        identity: IdentityData::new(identity),
    })
}

/// The fingerprint of the project file that a journal follows, and which song it is. `None`
/// if the first line is damaged.
pub fn song_of(journal: &[u8]) -> Option<(String, Identity)> {
    let first = journal.split_inclusive(|byte| *byte == b'\n').next()?;
    let first: Value = serde_json::from_slice(first).ok()?;
    let follows = first.get("follows")?.as_str()?.to_owned();
    let identity = Identity::read(|name| first.get(name).cloned());
    Some((follows, identity))
}

/// An entry with everything that one event did.
pub fn entry(edits: &[Command]) -> String {
    text(&Line::Edits(edits.iter().map(line).collect()))
}

/// An entry that takes the place of all those before it. `follows` is the fingerprint of the
/// project file.
pub fn again(follows: &str, edits: &[Command]) -> String {
    text(&Line::Again {
        follows: follows.to_owned(),
        edits: edits.iter().map(line).collect(),
    })
}

fn line(edit: &Command) -> Line {
    match edit {
        Command::AddNote(clip, id, note) => Line::Add {
            clip: clip.number(),
            note: MovingNoteData::new(*id, *note, None),
        },
        Command::AddMovingNote(clip, id, note, moves) => Line::Add {
            clip: clip.number(),
            note: MovingNoteData::new(*id, *note, Some(moves)),
        },
        Command::SetNoteMoves(id, kind, points) => Line::SetNoteMoves {
            note: id.number(),
            control: (*kind).into(),
            points: points.clone(),
        },
        Command::RemoveNote(id) => Line::Remove(id.number()),
        Command::SwitchNote(id, on) => Line::SwitchNote {
            note: id.number(),
            on: *on,
        },
        Command::ChangeNote(id, note) => Line::Change(NoteData::new(*id, *note)),
        Command::SetTempo(tempo) => Line::Tempo(tempo.bpm()),
        Command::SetSwing(swing) => Line::Swing(SwingData::new(*swing)),
        Command::SetMainVolume(volume_db) => Line::MainVolume(*volume_db),
        Command::AddTrack(id, at, track) => Line::AddTrack {
            at: *at,
            track: TrackData::new(*id, track),
        },
        Command::RemoveTrack(id) => Line::RemoveTrack(id.number()),
        Command::MoveTrack(id, to) => Line::MoveTrack(id.number(), *to),
        Command::ChangeTrack(id, info) => Line::ChangeTrack(InfoData::new(*id, info)),
        Command::SetInstrument(track, id, instrument) => Line::Instrument {
            track: track.number(),
            instrument: InstrumentData::new(
                *id,
                &instrument.kind,
                &instrument.sound,
                instrument.zone.as_ref(),
                instrument.recorded.as_ref(),
            ),
        },
        Command::AddClip(track, id, clip) => Line::AddClip {
            track: track.number(),
            clip: ClipData::new(*id, clip),
        },
        Command::RemoveClip(id) => Line::RemoveClip(id.number()),
        Command::AddSoundClip(track, id, clip) => Line::AddSound {
            track: track.number(),
            sound: SoundClipData::new(*id, clip),
        },
        Command::SetSoundClip(id, clip) => Line::SetSound(Box::new(SoundClipData::new(*id, clip))),
        Command::SetComp(clip, id, Some(comp)) => {
            Line::SetComp(clip.number(), take_data::comp_line(*id, comp))
        }
        Command::SetComp(clip, id, None) => Line::RemoveComp(clip.number(), id.number()),
        Command::Hear(clip, Heard::Take(id)) => Line::HearTake(clip.number(), id.number()),
        Command::Hear(clip, Heard::Comp(id)) => Line::HearComp(clip.number(), id.number()),
        Command::ChangeTake(clip, take, info) => Line::ChangeTake {
            clip: clip.number(),
            take: take.number(),
            stars: info.stars,
            remark: info.remark.clone(),
        },
        Command::ChangeSoundClip(id, track, times) => Line::ChangeSound {
            id: id.number(),
            track: track.number(),
            start: times.start,
            first_sample: times.from,
            samples: times.length,
        },
        Command::ChangeClip(id, track, times) => Line::ChangeClip {
            track: track.number(),
            clip: PlaceData::new(*id, *times),
        },
        Command::SetMoves(clip, kind, range, moves) => {
            // A song takes them in any order, but a file has them in order.
            let mut moves = moves.clone();
            moves.sort_by_key(|(tick, _)| *tick);
            Line::SetMoves {
                clip: clip.number(),
                control: (*kind).into(),
                start: range.start,
                end: range.end,
                moves: MovesData::new(moves.into_iter()),
            }
        }
        Command::SetTiming(clip, timing) => {
            Line::Timing(clip.number(), timing.map(TimingData::new))
        }
        Command::SetKey(key) => Line::Key(key_text(*key)),
        Command::SetPartKey(clip, key) => Line::PartKey(clip.number(), key.map(key_text)),
        Command::SetLoop(range) => Line::Loop(LoopData::new(*range)),
        Command::SpliceWords(splice) => Line::Words {
            at: splice.at,
            remove: splice.remove,
            insert: splice.insert.iter().map(WordData::new).collect(),
        },
        Command::AddEffect(chain, id, at, effect) => Line::AddEffect {
            track: match chain {
                Chain::Track(track) => Some(track.number()),
                Chain::Pad(_) => None,
            },
            pad: match chain {
                Chain::Pad(pad) => Some(pad.number()),
                Chain::Track(_) => None,
            },
            at: *at,
            effect: EffectData::new(*id, effect),
        },
        Command::RemoveEffect(id) => Line::RemoveEffect(id.number()),
        Command::MoveEffect(id, to) => Line::MoveEffect(id.number(), *to),
        Command::SwitchEffect(id, on) => Line::SwitchEffect(id.number(), *on),
        Command::SetControl(device, id, value) => Line::Control(device.number(), id.0, *value),
        Command::SetPreset(device, preset) => {
            Line::Preset(device.number(), preset.map(|preset| preset.0))
        }
        Command::AddPad(track, id, pad) => Line::AddPad {
            track: track.number(),
            pad: Box::new(PadData::new(*id, pad)),
            cuts: pad.cuts().map(PadId::number).collect(),
        },
        Command::AddVersion(track, id, version) => Line::AddVersion {
            track: track.number(),
            version: LaneData::other(*id, version),
        },
        Command::RemoveVersion(track, id) => Line::RemoveVersion(track.number(), id.number()),
        Command::SwitchVersion(track, id) => Line::SwitchVersion(track.number(), id.number()),
        Command::RenameVersion(track, id, name) => {
            Line::RenameVersion(track.number(), id.number(), name.clone())
        }
        Command::SetInput(track, input) => Line::Input {
            track: track.number(),
            input: InputData::new(input),
        },
        Command::RemovePad(id) => Line::RemovePad(id.number()),
        Command::ChangePad(id, info) => Line::ChangePad(PadInfoData::new(*id, info)),
        Command::SetZone(device, zone) => {
            Line::Zone(device.number(), zone.as_deref().map(ZoneData::new))
        }
    }
}

/// Says that the project file with this fingerprint has every edit so far.
pub fn saved_line(fingerprint: &str) -> String {
    text(&Line::Saved(fingerprint.to_owned()))
}

/// What a journal adds to the last save.
#[derive(Debug, Default)]
pub struct Replay {
    /// The song with the unsaved edits, if there are any.
    pub unsaved: Option<Song>,
    /// How much of the journal is good, in bytes. More edits can follow there.
    pub good: usize,
    /// Why some of the journal could not be used, for the user to read.
    pub problem: Option<String>,
}

/// Makes all of these edits, or none of them. Returns whether it did.
fn apply_whole(song: &mut Song, edits: Vec<Line>) -> bool {
    let mut undo = Vec::with_capacity(edits.len());
    for edit in edits {
        let edit = edit.command(song.new_device_id());
        match edit.and_then(|edit| song.apply(edit).ok()) {
            Some(back) => undo.push(back),
            None => {
                for back in undo.into_iter().rev() {
                    song.apply(back).expect("the song was like this before");
                }
                return false;
            }
        }
    }
    true
}

/// How many damaged starts [`last_start`] looks past. Each can take a moment to make and undo,
/// and a journal made to do harm has room for hundreds of thousands.
const MOST_BAD_STARTS: usize = 100;

/// Finds the last entry that starts again from this version of the project file. Returns the
/// song after it, and where the entry after it begins.
fn last_start(entries: &[u8], saved: &Song, fingerprint: &str) -> Option<(Song, usize)> {
    let marker = saved_line(fingerprint);
    let mut song = None;
    let mut bad = 0;
    let mut end = entries.len();
    for line in entries.split_inclusive(|byte| *byte == b'\n').rev() {
        if line == marker.as_bytes() {
            return Some((saved.clone(), end));
        }
        if bad < MOST_BAD_STARTS
            && line.starts_with(b"{\"again\":")
            && let Ok(Line::Again { follows, edits }) = serde_json::from_slice(line)
            && follows == fingerprint
        {
            // Copied only once, because a file could be made with a great many of these.
            let song = song.get_or_insert_with(|| saved.clone());
            if apply_whole(song, edits) {
                return Some((song.clone(), end));
            }
            bad += 1;
        }
        end -= line.len();
    }
    None
}

/// Makes the edits in a journal again. `saved` is the song in the project file,
/// which has this fingerprint.
pub fn replay(journal: &[u8], saved: &Song, fingerprint: &str) -> Replay {
    // Whatever follows the last line break is an entry that was in progress.
    let whole = journal.iter().rposition(|byte| *byte == b'\n');
    let journal = &journal[..whole.map_or(0, |last| last + 1)];
    let lines = |text| <[u8]>::split_inclusive(text, |byte: &u8| *byte == b'\n');
    let Some(first) = lines(journal).next() else {
        return Replay::default();
    };
    let start: Option<Start> = serde_json::from_slice(first).ok();
    if start.as_ref().is_some_and(|start| start.journal > VERSION) {
        return Replay {
            problem: Some("The unsaved edits come from a newer version of Echea.".into()),
            ..Replay::default()
        };
    }

    let mut end = first.len();
    let mut replay = Replay::default();
    // The song so far, while the edits belong to this project file.
    let mut song = None;
    // Everything before the last start is in the file, or no longer counts.
    if let Some((after, place)) = last_start(&journal[end..], saved, fingerprint) {
        song = Some(after);
        end += place;
        replay.good = end;
    } else if start.is_some_and(|start| start.follows == fingerprint) {
        song = Some(saved.clone());
        replay.good = end;
    }
    let mut lost = 0;
    for line in lines(&journal[end..]) {
        end += line.len();
        let edits = match serde_json::from_slice(line) {
            // This was going to be another version of the file.
            Ok(Line::Saved(_)) => {
                if song.is_some() && lost == 0 {
                    replay.good = end;
                }
                continue;
            }
            // Those that can be used have been dealt with.
            Ok(Line::Again { .. }) | Err(_) => None,
            Ok(Line::Edits(edits)) => Some(edits),
            // Older versions had each edit on its own.
            Ok(edit) => Some(vec![edit]),
        };
        // A later entry may depend on one that was lost.
        let made = lost == 0
            && song
                .as_mut()
                .zip(edits)
                .is_some_and(|(song, edits)| apply_whole(song, edits));
        if made {
            replay.good = end;
        } else {
            lost += 1;
        }
    }
    if lost > 0 {
        replay.problem = Some(match (song.is_some(), lost) {
            (true, 1) => "The journal is damaged, so the last unsaved change is missing.".into(),
            (true, _) => {
                format!("The journal is damaged, so the last {lost} unsaved changes are missing.")
            }
            (false, 1) => {
                "There is 1 unsaved change that belongs to another version of the song.".into()
            }
            (false, _) => format!(
                "There are {lost} unsaved changes that belong to another version of the song."
            ),
        });
    }
    replay.unsaved = song.filter(|song| song != saved);
    replay
}
