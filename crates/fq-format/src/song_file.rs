//! The contents of `project.json`.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use fq_model::{
    Channels, Clip, ClipId, ClipTimes, Command, ControlId, DeviceId, EditError, Effect,
    InputSettings, Key, KnownInput, Listen, LoopRange, MoveKind, Note, NoteId, NoteMoveKind,
    NoteMoves, Pad, PadId, PadInfo, PresetId, Recorded, Recording, Scale, Song, Sound, SoundClip,
    SoundFile, SoundTimes, Swing, Timing, Track, TrackId, TrackInfo, Version, VersionId, WordLine,
    Zone, words::Splice,
};
use fq_time::{Tempo, bar_at, bar_start, grid::GridSize};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    identity::{Identity, IdentityData},
    layout,
    take_data::{self, TakesData},
};

const FORMAT: &str = "freequency";
/// Raise this when older versions of the app could not read a file without
/// losing something, and convert older files after reading them.
///
/// Version 1 had one list of notes instead of tracks. Version 2 did not store how a
/// track sounds. In version 3 every instrument was a synth, and the app replaced any
/// other with one. In version 4 every track had one clip of two bars, and the app left out
/// any others. Version 5 had no effects. Version 6 had no pan or main volume. Version 7 had
/// no song IDs. Version 8 had no sound files. Version 9 had no drum pads. Version 10
/// had no movements of the pedal and the wheels. In version 11 no pad had a sound file. In
/// version 12 notes could not move by themselves. In version 13 every clip was heard as it was
/// played. In version 14 songs had no key. Version 15 had no instruments made of many
/// recordings. In version 16 no note could be switched off. Version 17 had no sound tracks.
/// Version 18 had no swing, and version 19 no words. In version 20 every track had one version,
/// no clip had takes, and no track had an input.
const VERSION: u32 = 21;
/// Ids stay below this, because every JSON reader keeps such numbers exact.
pub const LARGEST_ID: u64 = 1 << 53;
/// A song whose ids have come this far must get new ones before anyone adds to
/// it. Real songs never do, and this leaves plenty until [`LARGEST_ID`].
const HIGH_ID: u64 = 1 << 52;
/// The only place that a track's sound can go in this version.
const MAIN_OUTPUT: &str = "main";

/// Times are in ticks, with 80,640 to a quarter note. A song is always in 4/4 in this
/// version, so the file does not say so.
///
/// Some parts have a place here before the app can use them, so that songs keep
/// their shape: groups, takes and live performance.
#[derive(Serialize)]
struct SongData {
    format: &'static str,
    version: u32,
    /// These come first, so that a file cut short is most likely to have them.
    #[serde(flatten)]
    identity: IdentityData,
    tempo: f64,
    /// This comes before the tracks, so that a file cut short is more likely to have it.
    main_volume_db: f32,
    next_track_id: u64,
    next_clip_id: u64,
    next_note_id: u64,
    next_device_id: u64,
    /// Left out until the song has had a pad.
    #[serde(skip_serializing_if = "is_zero")]
    next_pad_id: u64,
    /// This comes before the tracks, so that a file cut short is more likely to have it.
    #[serde(rename = "loop")]
    loop_range: LoopData,
    /// The key of the song, if it has one. A list, so that it can one day change on the way.
    /// It is there from version 14 on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    keys: Vec<String>,
    /// It is there from version 19 on. One that is straight is written too.
    swing: SwingData,
    /// The words of the song. Left out while it has none. They are there from version 20 on,
    /// and come before the tracks, so that a file cut short is more likely to have them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    words: Vec<WordData>,
    /// The rows of the live grid. Always empty for now.
    scenes: [(); 0],
    tracks: Vec<TrackData>,
}

fn is_zero(number: &u64) -> bool {
    *number == 0
}

/// A line of the words. No name in it is that of something else in the file, so that a
/// damaged file can still be read.
#[derive(Debug, Serialize, Deserialize)]
pub struct WordData {
    line: String,
    /// Where it starts. Left out until it has been given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sung_at: Option<i64>,
}

impl WordData {
    pub fn new(line: &WordLine) -> Self {
        Self {
            line: line.text.clone(),
            sung_at: line.at,
        }
    }

    pub fn line(self) -> WordLine {
        WordLine::new(self.line, self.sung_at)
    }
}

/// The part of the song that repeats.
#[derive(Debug, Serialize, Deserialize)]
pub struct LoopData {
    start: i64,
    length: i64,
    on: bool,
}

/// How late every second step of the song sounds, in ticks.
#[derive(Debug, Serialize, Deserialize)]
pub struct SwingData {
    /// Of one step.
    grid: i64,
    late: i64,
}

impl SwingData {
    pub fn new(swing: Swing) -> Self {
        Self {
            grid: swing.grid.ticks(),
            late: swing.late,
        }
    }

    /// `None` if there is no such grid. The song refuses what else is not allowed.
    pub fn swing(&self) -> Option<Swing> {
        let mut grids = GridSize::ALL.into_iter();
        let grid = grids.find(|grid| grid.ticks() == self.grid)?;
        Some(Swing {
            grid,
            late: self.late,
        })
    }
}

/// What a person can change about a track.
#[derive(Debug, Serialize, Deserialize)]
pub struct InfoData {
    id: u64,
    name: String,
    color: u8,
    volume_db: f32,
    /// Always there from version 7 on.
    #[serde(default)]
    pan: f32,
    muted: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct TrackData {
    #[serde(flatten)]
    info: InfoData,
    /// Always there from version 3 on.
    instrument: Option<InstrumentData>,
    /// In the order that the sound travels. Always there from version 6 on. Together with
    /// the instrument, this is a chain. Anything that holds a chain later on, such as a
    /// drum pad, can use the same two names.
    #[serde(default)]
    effects: Vec<EffectData>,
    /// The pads of a drum rack. Left out if there are none, and always before the lanes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pads: Vec<PadData>,
    /// What a sound track listens to. Left out while it is as usual. Always before the lanes,
    /// and there from version 21 on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input: Option<InputData>,
    /// The group it belongs to. Always `null` for now.
    parent: Option<u64>,
    output: String,
    active_lane: u64,
    /// The versions of the track, in the order they were made. Only the active one plays.
    lanes: Vec<LaneData>,
    /// Clips for live performance. Always empty for now.
    slots: Vec<Value>,
}

/// This comes before the notes, so that a file cut short is more likely to have it.
#[derive(Debug, Serialize, Deserialize)]
pub struct InstrumentData {
    id: u64,
    /// This can be an instrument that only a later version knows.
    #[serde(rename = "type")]
    kind: String,
    preset: Option<u32>,
    /// What an instrument made of many recordings is called. Left out for any other. This comes
    /// before the controls, so that a file cut short is more likely to have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recorded: Option<String>,
    /// Every control that has been set, by its number. This and the preset can have
    /// numbers that only a later version knows.
    controls: BTreeMap<u32, f32>,
    /// The sounds that it plays. A list, so that an instrument can have several later on. This
    /// version knows none or one. Always there from version 9 on.
    #[serde(default)]
    zones: Vec<ZoneData>,
    /// The recordings that it is made of. Left out for any other instrument, and never in a
    /// pad.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recordings: Vec<RecordingData>,
}

/// One of the many recordings of an instrument. None of these names is that of something else
/// in the file, so that a damaged file can still be read.
#[derive(Debug, Serialize, Deserialize)]
pub struct RecordingData {
    /// Its file in `media/`.
    recording: String,
    name: String,
    sample_rate: u32,
    frames: u64,
    recorded_key: u8,
    lowest_key: u8,
    highest_key: u8,
    soft: bool,
    cents: f32,
    gain_db: f32,
    repeat: Option<(u64, u64)>,
    plays_on: bool,
}

/// A sound file in `media/`, and which part of it plays.
#[derive(Debug, Serialize, Deserialize)]
pub struct ZoneData {
    file: String,
    name: String,
    sample_rate: u32,
    frames: u64,
    start: u64,
    end: u64,
    loop_start: u64,
    loop_end: u64,
}

/// What a person can change about a pad, apart from its sound.
#[derive(Debug, Serialize, Deserialize)]
pub struct PadInfoData {
    id: u64,
    note: u8,
    name: String,
    color: u8,
    volume_db: f32,
    pan: f32,
    muted: bool,
    cut_by: Vec<u64>,
}

/// A pad of a drum rack, with the same two names for its sound as a track.
#[derive(Debug, Serialize, Deserialize)]
pub struct PadData {
    #[serde(flatten)]
    info: PadInfoData,
    instrument: InstrumentData,
    effects: Vec<EffectData>,
}

/// The same as an instrument, and whether it is switched on.
#[derive(Debug, Serialize, Deserialize)]
pub struct EffectData {
    id: u64,
    #[serde(rename = "type")]
    kind: String,
    on: bool,
    preset: Option<u32>,
    controls: BTreeMap<u32, f32>,
}

/// What a sound track listens to, and how it records. None of its names is that of something
/// else in the file, so that a damaged file can still be read.
#[derive(Debug, Serialize, Deserialize)]
pub struct InputData {
    /// `null` until one has been chosen.
    input_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input_name: Option<String>,
    first_channel: u32,
    stereo: bool,
    armed: bool,
    listen: ListenData,
    with_effects: bool,
    replaces: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ListenData {
    Auto,
    Always,
    Off,
}

impl InputData {
    pub fn new(input: &InputSettings) -> Self {
        let (first_channel, stereo) = match input.channels {
            Channels::Mono(first) => (first, false),
            Channels::Stereo(first) => (first, true),
        };
        Self {
            input_id: input.input.as_ref().map(|input| input.id.clone()),
            input_name: input.input.as_ref().map(|input| input.name.clone()),
            first_channel,
            stereo,
            armed: input.armed,
            listen: match input.listen {
                Listen::Auto => ListenData::Auto,
                Listen::Always => ListenData::Always,
                Listen::Off => ListenData::Off,
            },
            with_effects: input.with_effects,
            replaces: input.replaces,
        }
    }

    /// `None` if the input has no name.
    pub fn input(self) -> Option<InputSettings> {
        let input = match self.input_id {
            Some(id) => Some(KnownInput {
                id,
                name: self.input_name?,
            }),
            None => None,
        };
        Some(InputSettings {
            input,
            channels: if self.stereo {
                Channels::Stereo(self.first_channel)
            } else {
                Channels::Mono(self.first_channel)
            },
            armed: self.armed,
            listen: match self.listen {
                ListenData::Auto => Listen::Auto,
                ListenData::Always => Listen::Always,
                ListenData::Off => Listen::Off,
            },
            with_effects: self.with_effects,
            replaces: self.replaces,
        })
    }
}

/// One version of a track. None of its names but `id` and `clips` is that of something else in
/// the file, so that a damaged file can still be read.
#[derive(Debug, Serialize, Deserialize)]
pub struct LaneData {
    id: u64,
    /// Left out while it is the only one, and has the usual name. It is there from version 21 on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version_name: Option<String>,
    /// Another version plays. This says the same as the active lane of the track, for a file
    /// where that is damaged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    parked: bool,
    /// In order of their start.
    clips: Vec<ClipData>,
    /// Those of a sound track, in order of their start. Left out for any other track. They are
    /// there from version 18 on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sounds: Vec<SoundClipData>,
}

/// A clip of sound. Where it ends follows from the tempo, so the file does not say.
///
/// The names that are not in every clip are not those of something else in the file, so that a
/// damaged file can still be read.
#[derive(Debug, Serialize, Deserialize)]
pub struct SoundClipData {
    id: u64,
    /// In ticks.
    start: i64,
    /// Its file in `media/`.
    sound_file: String,
    name: String,
    sample_rate: u32,
    frames: u64,
    /// The first sample that it plays, and how many. Samples of the file itself.
    first_sample: u64,
    samples: u64,
    #[serde(flatten)]
    takes: TakesData,
}

impl SoundClipData {
    pub fn new(id: ClipId, clip: &SoundClip) -> Self {
        Self {
            id: id.number(),
            start: clip.times.start,
            sound_file: clip.sound.file.clone(),
            name: clip.sound.name.clone(),
            sample_rate: clip.sound.sample_rate,
            frames: clip.sound.frames,
            first_sample: clip.times.from,
            samples: clip.times.length,
            takes: TakesData::new(clip.takes.as_deref()),
        }
    }

    /// `None` if the id is too large, or the takes cannot be read. The rest is checked when it
    /// joins a song.
    pub fn parts(self) -> Option<(ClipId, SoundClip)> {
        let takes = match self.takes.is_empty() {
            true => None,
            false => Some(Arc::new(self.takes.takes()?)),
        };
        let clip = SoundClip {
            sound: SoundFile {
                file: self.sound_file,
                name: self.name,
                sample_rate: self.sample_rate,
                frames: self.frames,
            },
            times: SoundTimes {
                start: self.start,
                from: self.first_sample,
                length: self.samples,
            },
            takes,
        };
        (self.id < LARGEST_ID).then_some((ClipId::new(self.id), clip))
    }
}

/// Where a clip is, and which part of its content it plays.
#[derive(Debug, Serialize, Deserialize)]
pub struct PlaceData {
    id: u64,
    start: i64,
    length: i64,
    offset: i64,
    loop_start: i64,
    loop_length: i64,
}

/// What a control does in a clip, as one list: time, value, time, value.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MovesData(Vec<i64>);

impl MovesData {
    pub fn new(moves: impl Iterator<Item = (i64, i16)>) -> Self {
        Self(
            moves
                .flat_map(|(tick, value)| [tick, value.into()])
                .collect(),
        )
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `None` if these cannot be times in order, each with a value.
    pub fn points(&self) -> Option<Vec<(i64, i16)>> {
        let (pairs, []) = self.0.as_chunks() else {
            return None;
        };
        let point = |[tick, value]: &[i64; 2]| Some((*tick, i16::try_from(*value).ok()?));
        let points: Vec<_> = pairs.iter().map(point).collect::<Option<_>>()?;
        points.is_sorted_by(|a, b| a.0 < b.0).then_some(points)
    }
}

/// Which control it is.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlData {
    Pedal,
    Bend,
    Wheel,
}

impl From<MoveKind> for ControlData {
    fn from(kind: MoveKind) -> Self {
        match kind {
            MoveKind::Pedal => Self::Pedal,
            MoveKind::Bend => Self::Bend,
            MoveKind::Wheel => Self::Wheel,
        }
    }
}

impl From<ControlData> for MoveKind {
    fn from(control: ControlData) -> Self {
        match control {
            ControlData::Pedal => Self::Pedal,
            ControlData::Bend => Self::Bend,
            ControlData::Wheel => Self::Wheel,
        }
    }
}

/// The names of the lists of movements in a clip, and what the user reads about each.
const MOVES: [(MoveKind, &str, &str); 3] = [
    (MoveKind::Pedal, "pedal", "sustain pedal"),
    (MoveKind::Bend, "bend", "pitch wheel"),
    (MoveKind::Wheel, "wheel", "modulation wheel"),
];

/// A key as it is written: "5 major" is F major, and "none" is no key.
pub fn key_text(key: Option<Key>) -> String {
    key.map_or_else(
        || "none".into(),
        |key| format!("{} {}", key.root(), key.scale.name().to_lowercase()),
    )
}

/// `None` if the text is no key that this version knows.
pub fn key_of_text(text: &str) -> Option<Option<Key>> {
    if text == "none" {
        return Some(None);
    }
    let (root, scale) = text.split_once(' ')?;
    let root: u8 = root.parse().ok().filter(|root| *root < 12)?;
    let mut scales = Scale::ALL.into_iter();
    let scale = scales.find(|other| other.name().to_lowercase() == scale)?;
    Some(Some(Key::new(root, scale)))
}

/// What the file has for a clip's own key. `Err` if it cannot be read.
type ReadKey = Result<Option<Option<Key>>, ()>;

/// A clip is a window onto its notes, so trimming it can hide some.
#[derive(Debug, Serialize, Deserialize)]
pub struct ClipData {
    #[serde(flatten)]
    place: PlaceData,
    /// The clip's own key, if it does not follow the song's: see [`key_text`]. It is there
    /// from version 14 on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    /// This and the wheels come before the notes, so that a damaged file still gives up its
    /// notes. Each is left out if it never moves. They are there from version 11 on.
    #[serde(default, skip_serializing_if = "MovesData::is_empty")]
    pedal: MovesData,
    #[serde(default, skip_serializing_if = "MovesData::is_empty")]
    bend: MovesData,
    #[serde(default, skip_serializing_if = "MovesData::is_empty")]
    wheel: MovesData,
    /// It is `null` if the clip is heard as it was played. It is there from version 13 on.
    #[serde(default)]
    timing: Option<TimingData>,
    notes: Vec<MovingNoteData>,
}

/// How much closer to the grid a clip is heard than it was played.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct TimingData {
    /// The length of a step in ticks, so that a new name for it never changes a file.
    grid: i64,
    /// In percent.
    strength: u8,
}

impl TimingData {
    pub fn new(timing: Timing) -> Self {
        Self {
            grid: timing.grid.ticks(),
            strength: timing.strength,
        }
    }

    /// `None` if this version cannot use it.
    pub fn timing(self) -> Option<Timing> {
        let grid = (GridSize::ALL.into_iter()).find(|size| size.ticks() == self.grid)?;
        let strength = self.strength;
        let is_allowed = (1..=100).contains(&strength);
        is_allowed.then_some(Timing { grid, strength })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteData {
    id: u64,
    pitch: u8,
    start: i64,
    length: i64,
    velocity: u8,
}

impl NoteData {
    pub fn new(id: NoteId, note: Note) -> Self {
        Self {
            id: id.number(),
            pitch: note.pitch,
            start: note.start,
            length: note.length,
            velocity: note.velocity,
        }
    }

    /// `None` if the id is too large.
    pub fn parts(self) -> Option<(NoteId, Note)> {
        let note = Note {
            pitch: self.pitch,
            start: self.start,
            length: self.length,
            velocity: self.velocity,
        };
        (self.id < LARGEST_ID).then_some((NoteId::new(self.id), note))
    }
}

/// Points in a note: each is a time from its start, and a value.
type PointsData = Vec<(i64, i16)>;

/// A note, and how it moves by itself. Each list comes after the rest of the note, so that a
/// damaged one still gives up its note, and is left out if it is empty. They are there from
/// version 12 on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovingNoteData {
    #[serde(flatten)]
    note: NoteData,
    /// The note is switched off. Left out when it is not. It is there from version 17 on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    off: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pitch_moves: PointsData,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    brightness_moves: PointsData,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    loudness_moves: PointsData,
}

/// The names of those lists.
const NOTE_MOVES: [(NoteMoveKind, &str); 3] = [
    (NoteMoveKind::Pitch, "pitch_moves"),
    (NoteMoveKind::Brightness, "brightness_moves"),
    (NoteMoveKind::Loudness, "loudness_moves"),
];

impl MovingNoteData {
    pub fn new(id: NoteId, note: Note, moves: Option<&NoteMoves>) -> Self {
        let points = |kind| moves.map_or(Vec::new(), |moves| moves.points(kind).to_vec());
        Self {
            note: NoteData::new(id, note),
            off: moves.is_some_and(|moves| !moves.is_on()),
            pitch_moves: points(NoteMoveKind::Pitch),
            brightness_moves: points(NoteMoveKind::Brightness),
            loudness_moves: points(NoteMoveKind::Loudness),
        }
    }

    /// `None` if the id is too large. The movements are checked when the note joins a song.
    pub fn parts(self) -> Option<(NoteId, Note, NoteMoves)> {
        let (id, note) = self.note.parts()?;
        let moves = NoteMoves::default()
            .with(NoteMoveKind::Pitch, self.pitch_moves)
            .with(NoteMoveKind::Brightness, self.brightness_moves)
            .with(NoteMoveKind::Loudness, self.loudness_moves)
            .with_on(!self.off);
        Some((id, note, moves))
    }
}

/// Which list of points in a note it is.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteControlData {
    Pitch,
    Brightness,
    Loudness,
}

impl From<NoteMoveKind> for NoteControlData {
    fn from(kind: NoteMoveKind) -> Self {
        match kind {
            NoteMoveKind::Pitch => Self::Pitch,
            NoteMoveKind::Brightness => Self::Brightness,
            NoteMoveKind::Loudness => Self::Loudness,
        }
    }
}

impl From<NoteControlData> for NoteMoveKind {
    fn from(control: NoteControlData) -> Self {
        match control {
            NoteControlData::Pitch => Self::Pitch,
            NoteControlData::Brightness => Self::Brightness,
            NoteControlData::Loudness => Self::Loudness,
        }
    }
}

impl InfoData {
    pub fn new(id: TrackId, info: &TrackInfo) -> Self {
        Self {
            id: id.number(),
            name: info.name.clone(),
            color: info.color,
            volume_db: info.volume_db,
            pan: info.pan,
            muted: info.muted,
        }
    }

    /// `None` if the id is too large.
    pub fn parts(self) -> Option<(TrackId, TrackInfo)> {
        let info = TrackInfo {
            name: self.name,
            color: self.color,
            volume_db: self.volume_db,
            pan: self.pan,
            muted: self.muted,
        };
        (self.id < LARGEST_ID).then_some((TrackId::new(self.id), info))
    }
}

impl PadInfoData {
    pub fn new(id: PadId, info: &PadInfo) -> Self {
        Self {
            id: id.number(),
            note: info.note,
            name: info.name.clone(),
            color: info.color,
            volume_db: info.volume_db,
            pan: info.pan,
            muted: info.muted,
            cut_by: info.cut_by.iter().map(|id| id.number()).collect(),
        }
    }

    /// `None` if an id is too large.
    pub fn parts(self) -> Option<(PadId, PadInfo)> {
        let info = PadInfo {
            note: self.note,
            name: self.name,
            color: self.color,
            volume_db: self.volume_db,
            pan: self.pan,
            muted: self.muted,
            cut_by: pad_ids(self.cut_by)?,
        };
        (self.id < LARGEST_ID).then_some((PadId::new(self.id), info))
    }
}

/// `None` if one is too large.
pub fn pad_ids(numbers: Vec<u64>) -> Option<BTreeSet<PadId>> {
    let id = |number| (number < LARGEST_ID).then_some(PadId::new(number));
    numbers.into_iter().map(id).collect()
}

impl PadData {
    pub fn new(id: PadId, pad: &Pad) -> Self {
        let (instrument, sound) = pad.instrument();
        Self {
            info: PadInfoData::new(id, pad.info()),
            instrument: InstrumentData::new(instrument, pad.kind(), sound, pad.zone(), None),
            effects: (pad.effects())
                .map(|(id, effect)| EffectData::new(id, effect))
                .collect(),
        }
    }

    /// `None` if this version cannot use all of it. The rest is checked when it joins a
    /// song.
    pub fn parts(self) -> Option<(PadId, Pad)> {
        let (id, info) = self.info.parts()?;
        let instrument = self.instrument.parts()?;
        if instrument.recorded.is_some() {
            return None;
        }
        let mut pad = Pad::new(info, instrument.id?)
            .with_kind(instrument.kind)
            .with_sound(instrument.sound)
            .with_zone(instrument.zone);
        for effect in self.effects {
            let (id, effect) = effect.parts()?;
            pad = pad.with_effect(id, effect);
        }
        Some((id, pad))
    }
}

impl InstrumentData {
    pub fn new(
        id: DeviceId,
        kind: &str,
        sound: &Sound,
        zone: Option<&Zone>,
        recorded: Option<&Arc<Recorded>>,
    ) -> Self {
        let recordings = recorded.map_or(&[][..], |recorded| &recorded.recordings);
        Self {
            id: id.number(),
            kind: kind.into(),
            preset: sound.preset().map(|preset| preset.0),
            controls: controls(sound),
            recorded: recorded.map(|recorded| recorded.name.clone()),
            zones: zone.map(ZoneData::new).into_iter().collect(),
            recordings: recordings.iter().map(RecordingData::new).collect(),
        }
    }

    /// As [`parts`](Self::parts), for giving a track that is in the song this instrument.
    pub fn set(self) -> Option<(DeviceId, fq_model::Instrument)> {
        let Instrument {
            id,
            kind,
            sound,
            zone,
            recorded,
        } = self.parts()?;
        let instrument = fq_model::Instrument {
            kind,
            sound,
            zone,
            recorded,
        };
        Some((id?, instrument))
    }

    /// `None` if this version cannot use all of it. Its type and its sound file are checked
    /// when the track joins a song.
    fn parts(self) -> Option<Instrument> {
        let sound = sound(self.preset, self.controls)?;
        let mut zones = self.zones.into_iter().map(ZoneData::zone);
        let zone = zones.next();
        let recordings = self.recordings.into_iter().map(RecordingData::recording);
        let recordings: Vec<_> = recordings.collect();
        let recorded = match self.recorded {
            Some(name) => Some(Arc::new(Recorded { name, recordings })),
            None if recordings.is_empty() => None,
            None => return None,
        };
        (self.id < LARGEST_ID && zones.next().is_none()).then_some(Instrument {
            id: Some(DeviceId::new(self.id)),
            kind: self.kind,
            sound,
            zone,
            recorded,
        })
    }
}

impl RecordingData {
    fn new(recording: &Recording) -> Self {
        let (lowest_key, highest_key) = recording.keys;
        Self {
            recording: recording.sound.file.clone(),
            name: recording.sound.name.clone(),
            sample_rate: recording.sound.sample_rate,
            frames: recording.sound.frames,
            recorded_key: recording.key,
            lowest_key,
            highest_key,
            soft: recording.soft,
            cents: recording.cents,
            gain_db: recording.gain_db,
            repeat: recording.repeat,
            plays_on: recording.plays_on,
        }
    }

    /// Checked when it joins a song.
    fn recording(self) -> Recording {
        Recording {
            sound: SoundFile {
                file: self.recording,
                name: self.name,
                sample_rate: self.sample_rate,
                frames: self.frames,
            },
            key: self.recorded_key,
            keys: (self.lowest_key, self.highest_key),
            soft: self.soft,
            cents: self.cents,
            gain_db: self.gain_db,
            repeat: self.repeat,
            plays_on: self.plays_on,
        }
    }
}

impl ZoneData {
    pub fn new(zone: &Zone) -> Self {
        Self {
            file: zone.sound.file.clone(),
            name: zone.sound.name.clone(),
            sample_rate: zone.sound.sample_rate,
            frames: zone.sound.frames,
            start: zone.start,
            end: zone.end,
            loop_start: zone.loop_start,
            loop_end: zone.loop_end,
        }
    }

    /// Checked when it joins a song.
    pub fn zone(self) -> Zone {
        Zone {
            sound: SoundFile {
                file: self.file,
                name: self.name,
                sample_rate: self.sample_rate,
                frames: self.frames,
            },
            start: self.start,
            end: self.end,
            loop_start: self.loop_start,
            loop_end: self.loop_end,
        }
    }
}

impl EffectData {
    pub fn new(id: DeviceId, effect: &Effect) -> Self {
        let sound = effect.sound();
        Self {
            id: id.number(),
            kind: effect.kind().into(),
            on: effect.is_on(),
            preset: sound.preset().map(|preset| preset.0),
            controls: controls(sound),
        }
    }

    /// `None` if this version cannot use all of it. Its type is checked when it joins a
    /// song.
    pub fn parts(self) -> Option<(DeviceId, Effect)> {
        let effect = Effect::new(self.kind)
            .with_sound(sound(self.preset, self.controls)?)
            .with_on(self.on);
        (self.id < LARGEST_ID).then_some((DeviceId::new(self.id), effect))
    }
}

fn controls(sound: &Sound) -> BTreeMap<u32, f32> {
    sound.controls().map(|(id, value)| (id.0, value)).collect()
}

/// `None` if a control has a value that is not allowed, or there are too many.
fn sound(preset: Option<u32>, controls: BTreeMap<u32, f32>) -> Option<Sound> {
    let mut sound = Sound::default();
    sound.set_preset(preset.map(PresetId));
    for (id, value) in controls {
        sound.set_control(ControlId(id), Some(value)).ok()?;
    }
    Some(sound)
}

impl LoopData {
    pub fn new(range: LoopRange) -> Self {
        let LoopRange { start, length, on } = range;
        Self { start, length, on }
    }

    pub fn range(self) -> LoopRange {
        let Self { start, length, on } = self;
        LoopRange { start, length, on }
    }
}

impl PlaceData {
    pub fn new(id: ClipId, times: ClipTimes) -> Self {
        Self {
            id: id.number(),
            start: times.start,
            length: times.length,
            offset: times.offset,
            loop_start: times.loop_start,
            loop_length: times.loop_length,
        }
    }

    /// `None` if the id is too large.
    pub fn parts(self) -> Option<(ClipId, ClipTimes)> {
        let times = ClipTimes {
            start: self.start,
            length: self.length,
            offset: self.offset,
            loop_start: self.loop_start,
            loop_length: self.loop_length,
        };
        (self.id < LARGEST_ID).then_some((ClipId::new(self.id), times))
    }
}

impl ClipData {
    pub fn new(id: ClipId, clip: &Clip) -> Self {
        Self {
            place: PlaceData::new(id, clip.times()),
            pedal: MovesData::new(clip.moves(MoveKind::Pedal)),
            bend: MovesData::new(clip.moves(MoveKind::Bend)),
            wheel: MovesData::new(clip.moves(MoveKind::Wheel)),
            timing: clip.timing().map(TimingData::new),
            key: clip.own_key().map(key_text),
            notes: (clip.notes())
                .map(|(id, note)| MovingNoteData::new(id, note, clip.note_moves(id)))
                .collect(),
        }
    }

    /// `None` if this version cannot use all of it. Its times are checked when it joins a
    /// song.
    pub fn parts(self) -> Option<(ClipId, Clip)> {
        let (id, times) = self.place.parts()?;
        let timing = match self.timing {
            Some(timing) => Some(timing.timing()?),
            None => None,
        };
        let own_key = match &self.key {
            Some(text) => Some(key_of_text(text)?),
            None => None,
        };
        let count = self.notes.len();
        let mut moving = Vec::new();
        let notes = self.notes.into_iter().filter_map(MovingNoteData::parts);
        let notes = notes.map(|(id, note, moves)| {
            if !moves.is_empty() {
                moving.push((id, moves));
            }
            (id, note)
        });
        let mut clip = Clip::new(times)
            .with_moves(MoveKind::Pedal, self.pedal.points()?)
            .with_moves(MoveKind::Bend, self.bend.points()?)
            .with_moves(MoveKind::Wheel, self.wheel.points()?)
            .with_timing(timing)
            .with_key(own_key)
            .with_notes(notes);
        for (id, moves) in moving {
            clip = clip.with_note_moves(id, moves);
        }
        // Fewer if an id was too large, or was there twice.
        (clip.notes().count() == count).then_some((id, clip))
    }
}

impl LaneData {
    fn new<'a>(
        id: VersionId,
        name: Option<&str>,
        parked: bool,
        clips: impl Iterator<Item = (ClipId, &'a Clip)>,
        sounds: impl Iterator<Item = (ClipId, &'a SoundClip)>,
    ) -> Self {
        Self {
            id: id.number(),
            version_name: name.map(str::to_owned),
            parked,
            clips: clips.map(|(id, clip)| ClipData::new(id, clip)).collect(),
            sounds: sounds
                .map(|(id, clip)| SoundClipData::new(id, clip))
                .collect(),
        }
    }

    /// A version that does not play.
    pub fn other(id: VersionId, version: &Version) -> Self {
        let (clips, sounds) = (version.clips(), version.sound_clips());
        Self::new(id, Some(version.name()), true, clips, sounds)
    }

    /// `None` if this version of the app cannot use all of it.
    pub fn parts(self) -> Option<(VersionId, Version)> {
        let id = (self.id < LARGEST_ID).then_some(VersionId::new(self.id))?;
        let name = self.version_name.unwrap_or_else(|| Version::FIRST.into());
        let mut version = Version::new(name);
        for clip in self.clips {
            let (id, clip) = clip.parts()?;
            version = version.with_clip(id, clip);
        }
        for clip in self.sounds {
            let (id, clip) = clip.parts()?;
            version = version.with_sound_clip(id, clip);
        }
        Some((id, version))
    }
}

impl TrackData {
    pub fn new(id: TrackId, track: &Track) -> Self {
        let others = track.other_versions();
        let mut lanes: Vec<_> = others.map(|(id, v)| LaneData::other(id, v)).collect();
        let (own, name) = (track.versions())
            .find(|(id, _)| *id == track.version())
            .expect("one version of a track plays");
        let is_plain = lanes.is_empty() && name == Version::FIRST;
        let name = (!is_plain).then_some(name);
        let place = lanes.partition_point(|lane| lane.id < own.number());
        let own = LaneData::new(own, name, false, track.clips(), track.sound_clips());
        lanes.insert(place, own);
        Self {
            info: InfoData::new(id, track.info()),
            instrument: Some(InstrumentData::new(
                track.instrument().0,
                track.kind(),
                track.instrument().1,
                track.zone(),
                track.recorded(),
            )),
            effects: (track.effects())
                .map(|(id, effect)| EffectData::new(id, effect))
                .collect(),
            pads: track
                .pads()
                .map(|(id, pad)| PadData::new(id, pad))
                .collect(),
            input: (*track.input() != InputSettings::default())
                .then(|| InputData::new(track.input())),
            parent: None,
            output: MAIN_OUTPUT.into(),
            active_lane: track.version().number(),
            lanes,
            slots: Vec::new(),
        }
    }

    /// `None` if this version cannot use all of it. A track from before version 3
    /// gets a synth with the default sound and the id `new`.
    pub fn parts(self, new: DeviceId) -> Option<(TrackId, Track)> {
        let (id, info) = self.info.parts()?;
        let instrument = match self.instrument {
            Some(instrument) => instrument.parts()?,
            None => Instrument::default(),
        };
        let known = self.parent.is_none() && self.output == MAIN_OUTPUT && self.slots.is_empty();
        let mut track = instrument.track(info, new);
        for effect in self.effects {
            let (id, effect) = effect.parts()?;
            track = track.with_effect(id, effect);
        }
        for pad in self.pads {
            let (id, pad) = pad.parts()?;
            track = track.with_pad(id, pad);
        }
        if let Some(input) = self.input {
            track = track.with_input(input.input()?);
        }
        let mut has_active = false;
        for lane in self.lanes {
            let (id, version) = lane.parts()?;
            if id.number() != self.active_lane || has_active {
                track = track.with_other_version(id, version);
                continue;
            }
            has_active = true;
            track = track.with_version(id, version.name());
            for (id, clip) in version.clips() {
                track = track.with_clip(id, clip.clone());
            }
            for (id, clip) in version.sound_clips() {
                track = track.with_sound_clip(id, clip.clone());
            }
        }
        (known && has_active).then_some((id, track))
    }
}

/// The text of a file that holds this song.
pub fn write(song: &Song, identity: &Identity) -> String {
    let data = SongData {
        format: FORMAT,
        version: VERSION,
        identity: IdentityData::new(identity),
        tempo: song.tempo().bpm(),
        main_volume_db: song.main_volume_db(),
        next_track_id: song.new_track_id().number(),
        next_clip_id: song.new_clip_id().number(),
        next_note_id: song.new_note_id().number(),
        next_device_id: song.new_device_id().number(),
        next_pad_id: song.new_pad_id().number(),
        loop_range: LoopData::new(song.loop_range()),
        keys: song
            .key()
            .map(|key| key_text(Some(key)))
            .into_iter()
            .collect(),
        words: song.words().iter().map(WordData::new).collect(),
        swing: SwingData::new(song.swing()),
        scenes: [],
        tracks: song
            .tracks()
            .map(|(id, track)| TrackData::new(id, track))
            .collect(),
    };
    let mut text = layout::to_string(&data).expect("plain data always has a JSON form");
    text.push('\n');
    text
}

#[derive(Debug)]
pub struct Loaded {
    pub song: Song,
    pub identity: Identity,
    /// What was wrong with the file, for the user to read. The song has
    /// everything else.
    pub problems: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Unreadable {
    NotAProject,
    Newer,
}

/// Reads as much as possible of a file.
pub fn read(bytes: &[u8]) -> Result<Loaded, Unreadable> {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return salvage(&String::from_utf8_lossy(bytes));
    };
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(Unreadable::NotAProject);
    }
    let mut reader = Reader::default();
    let version = value.get("version").and_then(Value::as_f64);
    reader.check_version(version)?;
    reader.loop_range = value.get("loop").map(LoopData::deserialize);
    reader.keys = value.get("keys").cloned();
    match value.get("words").map(|words| words.as_array()) {
        Some(Some(words)) => words.iter().for_each(|word| reader.add_word(word)),
        Some(None) => reader.unread_word = true,
        None => {}
    }
    reader.swing = value.get("swing").map(SwingData::deserialize);
    let list = |name| value.get(name).and_then(Value::as_array);
    let tracks = list("tracks").filter(|_| version != Some(1.0));
    match (tracks, list("notes")) {
        (Some(tracks), _) => {
            if tracks.is_empty() {
                reader.problems.push("The list of tracks is empty.".into());
            }
            if value.get("scenes") != Some(&json!([])) {
                let unknown = "Some of the song is not known to this version of Echea, so \
                               it was left out.";
                reader.problems.push(unknown.into());
            }
            for track in tracks {
                reader.add_track(track);
            }
        }
        (None, Some(notes)) => {
            if version.is_some_and(|version| version > 1.0) {
                reader
                    .problems
                    .push("The list of tracks is missing.".into());
            }
            for note in notes {
                reader.add_note(ReadNote::new(note));
            }
        }
        (None, None) => {
            let missing = "The list of tracks and notes is missing.";
            reader.problems.push(missing.into());
        }
    }
    let number = |name| value.get(name).and_then(Value::as_f64);
    let identity = Identity::read(|name| value.get(name).cloned());
    let mut loaded = reader.finish(identity, number("tempo"), number("main_volume_db"));
    let next = |name| value.get(name).and_then(Value::as_u64).unwrap_or(0);
    loaded.song.start_ids_at(
        TrackId::new(next("next_track_id")),
        ClipId::new(next("next_clip_id")),
        NoteId::new(next("next_note_id")),
        DeviceId::new(next("next_device_id")),
    );
    loaded
        .song
        .start_pad_ids_at(PadId::new(next("next_pad_id")));
    Ok(loaded)
}

/// Finds what it can in a file that is not valid JSON, such as one that was cut
/// short.
fn salvage(text: &str) -> Result<Loaded, Unreadable> {
    if !text.contains("\"format\"") || !text.contains("\"freequency\"") {
        return Err(Unreadable::NotAProject);
    }
    let mut reader = Reader::default();
    reader.problems.push(
        "Part of the project file could not be read, so some of the song may be missing.".into(),
    );
    reader.check_version(number_after(text, "\"version\""))?;
    // Each piece starts at a bracket and is read once, whatever is inside it.
    // Otherwise a file could be made to take hours.
    let (mut waits_for_instrument, mut waits_for_lane) = (false, false);
    let mut waits_for_pad_instrument = false;
    // An instrument or effect whose controls come next.
    let mut device: Option<(Device, Value)> = None;
    // The timing of a clip comes between its other fields and its notes, unless it has none.
    let (mut waits_for_timing, mut waits_for_notes) = (false, false);
    for piece in pieces(text) {
        let is_timing = std::mem::take(&mut waits_for_timing);
        let has_clip = std::mem::take(&mut waits_for_notes);
        let (Piece::Whole(object) | Piece::Start(object)) = piece else {
            // A clip whose bracket is damaged. Its notes are not for the one before, unless
            // they come straight after its timing.
            if let Piece::Loose(text) = piece
                && text.contains("\"notes\":")
                && !(has_clip && starts_with_notes(text))
                && reader.tracks > 0
            {
                reader.start_clip(&json!({}));
            }
            continue;
        };
        // Without its last bracket, it goes on until the first note.
        if is_timing && !object.contains("\"pitch\":") {
            reader.add_timing(&serde_json::from_str(object).unwrap_or(json!(false)));
            waits_for_notes = !object.contains("\"notes\":");
            continue;
        }
        if object.contains("\"line\":") {
            if let Ok(word) = serde_json::from_str(object) {
                reader.add_word(&word);
            }
            continue;
        }
        if let Some((kind, mut fields)) = device.take() {
            let is_whole = matches!(piece, Piece::Whole(_));
            if is_whole {
                fields["controls"] = serde_json::from_str(object).unwrap_or_default();
            }
            reader.add_device(kind, &fields);
            if is_whole {
                continue;
            }
        }
        // A pad starts like a track, but has a note and what it is cut by. No name of anything
        // else in the file is like these.
        if object.contains("\"cut_by\":") || object.contains("\"note\":") {
            // If the start of its track is damaged, it is not for the one before.
            if !waits_for_lane {
                reader.start_track(&json!({}));
                waits_for_lane = true;
            }
            waits_for_instrument = false;
            reader.start_pad(&before(object, "\"instrument\":").unwrap_or_default());
            waits_for_pad_instrument = true;
            continue;
        }
        // What a track listens to comes before its lanes.
        if object.contains("\"input_id\":") {
            if waits_for_lane {
                reader.set_input(&serde_json::from_str(object).unwrap_or_default());
            }
            continue;
        }
        // A track starts with what a person can change about it. Then come its
        // instrument, effects, lane and clips. Before version 3, the lane is first.
        // If a bracket is damaged, two of these can be in one piece.
        // With its colon, a name is not mistaken for what a track is called.
        let track = before(object, "\"instrument\":").or(before(object, "\"lanes\":"));
        let lane = object.contains("\"clips\":");
        // Sound files come after the controls of the instrument. No name of anything else in
        // the file is like these. One of them can be damaged, but hardly both.
        let is_zone = object.contains("\"file\":") || object.contains("\"loop_end\":");
        if is_zone && track.is_none() && !lane {
            // If the start of its track is damaged, it is not for the one before.
            if waits_for_lane {
                reader.add_zone(&serde_json::from_str(object).unwrap_or_default());
            }
            continue;
        }
        // So do recordings.
        let is_recording =
            object.contains("\"recording\":") || object.contains("\"recorded_key\":");
        if is_recording && track.is_none() && !lane {
            if waits_for_lane {
                reader.add_recording(&serde_json::from_str(object).unwrap_or_default());
            }
            continue;
        }
        // So do clips of sound, after the list of clips.
        let is_sound = object.contains("\"sound_file\":") || object.contains("\"first_sample\":");
        if is_sound && track.is_none() && !lane {
            let clip = serde_json::from_str(object);
            reader.add_sound_clip(&clip.unwrap_or_else(|_| take_data::rescued(object)));
            continue;
        }
        // The names of the notes or of the times can be damaged, but hardly both.
        let clip = clip_before_notes(object)
            .or(object.contains("\"loop_length\":").then(|| json!({})))
            // Version 1 had notes without a clip.
            .filter(|clip| reader.tracks > 0 || clip.get("loop_length").is_some());
        let is_known = track.is_some() || lane || clip.is_some();
        if let Some(track) = track {
            reader.start_track(&track);
            (waits_for_instrument, waits_for_lane) = (true, true);
        }
        if lane {
            let lane = before(object, "\"clips\":").unwrap_or_default();
            // The lanes of a track are in order. If this is not the next one, the start of its
            // track is damaged, and its clips are not for the one before.
            if !std::mem::take(&mut waits_for_lane) && !reader.is_next_lane(&lane) {
                reader.start_track(&json!({}));
            }
            waits_for_instrument = false;
            let is_parked = lane.get("parked") == Some(&json!(true));
            reader.start_lane(&lane, !is_parked);
        }
        if let Some(clip) = clip {
            reader.start_clip(&clip);
            let has_timing = reader.has_timing || object.contains("\"timing\":");
            if has_timing && !object.contains("\"notes\":") {
                // Without its first bracket, the timing is in this piece.
                let is_whole = matches!(piece, Piece::Whole(_));
                (waits_for_timing, waits_for_notes) = (!is_whole, is_whole);
            }
        }
        if is_known {
            continue;
        }
        if let Some(fields) = before(object, "\"controls\":")
            && reader.in_pad
        {
            let is_instrument = std::mem::take(&mut waits_for_pad_instrument);
            let kind = if is_instrument && !object.contains("\"on\":") {
                Device::Instrument
            } else {
                Device::Effect
            };
            device = Some((kind, fields));
        } else if let Some(fields) = before(object, "\"controls\":") {
            // Effects come between the instrument and the lane, and only they can be off.
            let is_effect = object.contains("\"on\":") || (waits_for_lane && !waits_for_instrument);
            // Each track has one instrument, so this one's track has a damaged start. So
            // does an effect that comes after a lane.
            let is_lost = if is_effect {
                !waits_for_lane
            } else {
                !waits_for_instrument
            };
            if is_lost {
                reader.start_track(&json!({}));
                waits_for_lane = true;
            }
            waits_for_instrument = false;
            let kind = if is_effect {
                Device::Effect
            } else {
                Device::Instrument
            };
            device = Some((kind, fields));
        } else if matches!(piece, Piece::Whole(_))
            && let Some(note) = ReadNote::salvage(object)
        {
            reader.add_note(Some(note));
        } else if let Ok(range) = serde_json::from_str(object) {
            reader.loop_range = Some(Ok(range));
        }
    }
    if let Some((kind, fields)) = device {
        reader.add_device(kind, &fields);
    }
    // If the file ends within the points of a note, the note itself is still whole.
    if let Some(start) = text.rfind('{').map(|start| &text[start..])
        && !start.contains('}')
        && let Some(note) = ReadNote::salvage(start)
    {
        reader.add_note(Some(note));
    }
    // So are the takes that come before the end of the file.
    if let Some(clip) = text.rfind("{\n").map(|start| &text[start..])
        && clip.contains("\"sound_file\":")
        && clip.contains("\"takes\":")
        && !clip.lines().any(|line| line.trim_start().starts_with('}'))
    {
        reader.add_sound_clip(&take_data::rescued(clip));
    }
    let number = |name| number_after(text, name);
    let identity = Identity::read(|name| whole_value_after(text, name));
    reader.keys = text.split_once("\"keys\":").map(|(_, list)| {
        let end = list.find(']').map_or(0, |end| end + 1);
        serde_json::from_str(&list[..end]).unwrap_or_default()
    });
    reader.swing = text.split_once("\"swing\":").map(|(_, swing)| {
        let end = swing.find('}').map_or(0, |end| end + 1);
        serde_json::from_str(&swing[..end])
    });
    let volume = number("\"main_volume_db\"");
    Ok(reader.finish(identity, number("\"tempo\""), volume))
}

/// What is left of a damaged clip of sound that has takes. `None` if there is nothing.
fn mended_sound_clip(value: &Value) -> Option<(ClipId, SoundClip)> {
    let takes = take_data::mended(value)?;
    let number = |name| value.get(name).and_then(Value::as_u64);
    let id = ClipId::new(number("id")?);
    let start = value.get("start").and_then(Value::as_i64)?;
    let frames = takes.frames();
    let from = number("first_sample").unwrap_or(0);
    let from = if from < frames { from } else { 0 };
    let most = frames - from;
    let times = SoundTimes {
        start,
        from,
        length: number("samples").map_or(most, |samples| samples.min(most)),
    };
    Some((id, SoundClip::with_takes(takes, times)?))
}

/// What a track can have for its sound.
#[derive(Clone, Copy)]
enum Device {
    Instrument,
    Effect,
}

fn starts_with_notes(text: &str) -> bool {
    let text = text.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
    text.starts_with("\"notes\":")
}

/// Part of a damaged file.
#[derive(Clone, Copy)]
enum Piece<'a> {
    /// An object with no others inside it.
    Whole(&'a str),
    /// An object, as far as the first one inside it.
    Start(&'a str),
    /// What is between the end of an object and the start of the next.
    Loose(&'a str),
}

/// Splits a text at its curly brackets, except those inside names.
fn pieces(text: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut start = None;
    let mut end = 0;
    let (mut in_string, mut escaped) = (false, false);
    text.bytes().enumerate().filter_map(move |(at, byte)| {
        let is_escaped = std::mem::take(&mut escaped);
        match byte {
            // A string never goes on to the next line. So if a quote is lost, only
            // the rest of its line is misread.
            b'\n' => in_string = false,
            _ if is_escaped => {}
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            b'{' if !in_string => {
                return Some(match start.replace(at) {
                    Some(from) => Piece::Start(&text[from..at]),
                    None => Piece::Loose(&text[end..at]),
                });
            }
            b'}' if !in_string => {
                end = at + 1;
                let from = start.take()?;
                return Some(Piece::Whole(&text[from..=at]));
            }
            _ => {}
        }
        None
    })
}

/// The fields of an object that come before this one, if it is there. They are
/// empty if they are damaged.
fn before(start: &str, name: &str) -> Option<Value> {
    let (fields, _) = start.rsplit_once(name)?;
    let fields = fields.trim_end().trim_end_matches(',');
    Some(serde_json::from_str(&format!("{fields}}}")).unwrap_or(json!({})))
}

/// The fields of a clip that come before its notes. If they cannot be read together, its lists
/// of movements and its timing are read one by one, so that damage to one leaves the rest as it
/// was. A list that cannot be read is `null`, and such a timing is `false`. If the timing is in
/// the next piece of the file, it is `null` here.
fn clip_before_notes(start: &str) -> Option<Value> {
    // A track has lanes too, and names a clip's fields only inside them.
    let names = MOVES.map(|(_, name, _)| format!("\"{name}\":"));
    let timing = start.split_once("\"timing\":");
    let first = names.iter().filter_map(|name| start.find(name));
    let first = first.chain(timing.map(|(before, _)| before.len())).min();
    let fields = before(start, "\"notes\":");
    let (Some(first), None | Some(Value::Object(_))) = (first, &fields) else {
        return fields;
    };
    if let Some(Value::Object(whole)) = &fields
        && !whole.is_empty()
    {
        return fields;
    }
    let place = start[..first].trim_end().trim_end_matches(',');
    let mut clip: Value = serde_json::from_str(&format!("{place}}}")).unwrap_or(json!({}));
    for ((_, name, _), quoted) in MOVES.iter().zip(&names) {
        if let Some((_, list)) = start.split_once(quoted) {
            let end = list.find(']').map_or(0, |end| end + 1);
            clip[*name] = serde_json::from_str(&list[..end]).unwrap_or_default();
        }
    }
    if let Some((_, timing)) = timing {
        let timing = timing.trim_start();
        let is_good = timing.is_empty() || timing.starts_with("null");
        clip["timing"] = if is_good { json!(null) } else { json!(false) };
    }
    Some(clip)
}

pub fn has_high_ids(song: &Song) -> bool {
    let (track, clip) = (song.new_track_id().number(), song.new_clip_id().number());
    let (note, device) = (song.new_note_id().number(), song.new_device_id().number());
    let pad = song.new_pad_id().number();
    track.max(clip).max(note).max(device).max(pad) >= HIGH_ID
}

/// The same clip, whose notes get these ids.
fn with_low_notes(clip: &Clip, notes: &mut impl Iterator<Item = NoteId>) -> Clip {
    // In this order, `zip` takes no id that it does not use.
    let ids: Vec<_> = clip.notes().zip(notes).collect();
    let notes = ids.iter().map(|((_, note), id)| (*id, *note));
    let mut low = Clip::new(clip.times())
        .with_moves_of(clip)
        .with_timing(clip.timing())
        .with_key(clip.own_key())
        .with_notes(notes);
    for ((old, _), id) in &ids {
        if let Some(moves) = clip.note_moves(*old) {
            low = low.with_note_moves(*id, moves.clone());
        }
    }
    low
}

/// The same song with ids from 0. Journals for the original do not match it.
pub fn with_low_ids(song: &Song) -> Song {
    let (mut clips, mut notes) = ((0..).map(ClipId::new), (0..).map(NoteId::new));
    let mut devices = (0..).map(DeviceId::new);
    let mut device = || devices.next().expect("there are more numbers than devices");
    // Every pad's new id comes first, because pads name one another.
    let pad_ids: BTreeMap<PadId, PadId> = (song.tracks())
        .flat_map(|(_, track)| track.pads().map(|(id, _)| id))
        .zip((0..).map(PadId::new))
        .collect();
    let mut tracks = (0..).zip(song.tracks()).map(|(number, (_, track))| {
        let mut new = Track::new(track.info().clone(), device())
            .with_kind(track.kind())
            .with_sound(track.instrument().1.clone())
            .with_zone(track.zone().cloned())
            .with_recorded(track.recorded().cloned())
            .with_input(track.input().clone());
        for (_, effect) in track.effects() {
            new = new.with_effect(device(), effect.clone());
        }
        for (id, pad) in track.pads() {
            let mut info = pad.info().clone();
            info.cut_by = info.cut_by.iter().map(|id| pad_ids[id]).collect();
            let mut low = Pad::new(info, device())
                .with_kind(pad.kind())
                .with_sound(pad.instrument().1.clone())
                .with_zone(pad.zone().cloned());
            for (_, effect) in pad.effects() {
                low = low.with_effect(device(), effect.clone());
            }
            new = new.with_pad(pad_ids[&id], low);
        }
        for ((_, clip), id) in track.clips().zip(clips.by_ref()) {
            new = new.with_clip(id, with_low_notes(clip, &mut notes));
        }
        for ((_, clip), id) in track.sound_clips().zip(clips.by_ref()) {
            new = new.with_sound_clip(id, clip.clone());
        }
        // Theirs are numbers within the track, and are low unless someone changed the file.
        for (number, (id, name)) in (0..).zip(track.versions()) {
            let id_now = VersionId::new(number);
            let Some((_, version)) = track.other_versions().find(|(other, _)| *other == id) else {
                new = new.with_version(id_now, name);
                continue;
            };
            let mut low = Version::new(name);
            for ((_, clip), id) in version.clips().zip(clips.by_ref()) {
                low = low.with_clip(id, with_low_notes(clip, &mut notes));
            }
            for ((_, clip), id) in version.sound_clips().zip(clips.by_ref()) {
                low = low.with_sound_clip(id, clip.clone());
            }
            new = new.with_other_version(id_now, low);
        }
        (TrackId::new(number), new)
    });
    let (id, first) = tracks.next().expect("a song has at least one track");
    let mut low = Song::with_track(id, first).expect("only the ids are different");
    let whole = [
        Command::SetTempo(song.tempo()),
        Command::SetSwing(song.swing()),
        Command::SetMainVolume(song.main_volume_db()),
        Command::SetLoop(song.loop_range()),
        Command::SetKey(song.key()),
        Command::SpliceWords(Splice {
            at: 0,
            remove: 0,
            insert: song.words().to_vec(),
        }),
    ];
    let rest = tracks.map(|(id, track)| Command::AddTrack(id, usize::MAX, Box::new(track)));
    for command in whole.into_iter().chain(rest) {
        low.apply(command).expect("only the ids are different");
    }
    low
}

fn number_after(text: &str, name: &str) -> Option<f64> {
    let (_, rest) = text.split_once(name)?;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && !"+-.".contains(c));
    rest[..end.unwrap_or(rest.len())].parse().ok()
}

/// A value on a line of its own. `None` if it might have been cut short.
fn whole_value_after(text: &str, name: &str) -> Option<Value> {
    let (_, rest) = text.split_once(&format!("\"{name}\""))?;
    let (value, _) = rest.trim_start().strip_prefix(':')?.split_once(',')?;
    serde_json::from_str(value).ok()
}

/// What a file says about a track's instrument.
struct Instrument {
    /// `None` if the file has no number that can be used.
    id: Option<DeviceId>,
    kind: String,
    sound: Sound,
    zone: Option<Zone>,
    recorded: Option<Arc<Recorded>>,
}

impl Default for Instrument {
    fn default() -> Self {
        Self {
            id: None,
            kind: Track::SYNTH.into(),
            sound: Sound::default(),
            zone: None,
            recorded: None,
        }
    }
}

impl Instrument {
    /// A track with this instrument. `new` is its number if it has none.
    fn track(self, info: TrackInfo, new: DeviceId) -> Track {
        Track::new(info, self.id.unwrap_or(new))
            .with_kind(self.kind)
            .with_sound(self.sound)
            .with_zone(self.zone)
            .with_recorded(self.recorded)
    }
}

/// The sound file of an instrument, if a song can have it.
fn zone_of(value: &Value) -> Option<Zone> {
    let zone = ZoneData::deserialize(value).ok()?.zone();
    let song = Song::default();
    let (_, track) = song.tracks().next().expect("a song has at least one track");
    let track = track.clone().with_zone(Some(zone.clone()));
    Song::with_track(TrackId::new(0), track)
        .is_ok()
        .then_some(zone)
}

fn bad_version_name(track: &str) -> String {
    format!("The name of a version of “{track}” could not be read, so it has the usual one.")
}

/// What to say about more sound files than this version can play. `name` is that of a track or
/// pad, in quotes.
fn several_files(name: &str) -> String {
    format!(
        "{name} has several sound files, which this version of Echea cannot play together, \
         so only the first was kept."
    )
}

/// What to say about a sound file that the song has no room for.
fn no_room(name: &str, error: EditError) -> String {
    format!(
        "The sound file of {name} was left out, because the song has {}.",
        too_much(error)
    )
}

fn too_much(error: EditError) -> &'static str {
    match error {
        EditError::TooManySounds => "too many sound files",
        _ => "too much sound",
    }
}

/// Whether a track may have an instrument of this type, even an unknown one.
fn is_allowed(kind: &str) -> bool {
    let info = Song::default().new_track_info();
    let track = Track::new(info, DeviceId::new(0)).with_kind(kind);
    Song::with_track(TrackId::new(0), track).is_ok()
}

/// The type of an instrument or effect, if it can have it.
fn kind_of(value: &Value) -> Option<&str> {
    let kind = value.get("type").and_then(Value::as_str);
    kind.filter(|kind| is_allowed(kind))
}

/// Reads the settings of a track or a pad. Gives `usual` for each one that is missing or
/// not allowed, with the names of those that should have been there.
fn read_info(value: &Value, usual: TrackInfo, has_pan: bool) -> (TrackInfo, Vec<&'static str>) {
    let (mut info, mut bad) = (usual, Vec::new());
    let good = |info: &TrackInfo| {
        let track = Track::new(info.clone(), DeviceId::new(0));
        Song::with_track(TrackId::new(0), track).is_ok()
    };
    let mut set = |what, change: &dyn Fn(&mut TrackInfo) -> Option<()>| {
        let mut changed = info.clone();
        if change(&mut changed).is_some() && good(&changed) {
            info = changed;
        } else {
            bad.push(what);
        }
    };
    set("name", &|info| {
        info.name = value.get("name")?.as_str()?.into();
        Some(())
    });
    set("colour", &|info| {
        info.color = value.get("color")?.as_u64()?.try_into().ok()?;
        Some(())
    });
    set("volume", &|info| {
        info.volume_db = value.get("volume_db")?.as_f64()? as f32;
        Some(())
    });
    if has_pan {
        set("pan", &|info| {
            info.pan = value.get("pan")?.as_f64()? as f32;
            Some(())
        });
    }
    set("mute", &|info| {
        info.muted = value.get("muted")?.as_bool()?;
        Some(())
    });
    (info, bad)
}

/// The preset and controls of an instrument or effect. Says what could not be read, which
/// gets its usual value.
fn sound_of(value: &Value, bad: &mut Vec<String>) -> Sound {
    let mut sound = Sound::default();
    let number = |value: &Value| value.as_u64()?.try_into().ok();
    match value.get("preset") {
        Some(Value::Null) => {}
        preset => match preset.and_then(number) {
            Some(preset) => drop(sound.set_preset(Some(PresetId(preset)))),
            None => bad.push("preset".into()),
        },
    }
    match value.get("controls").and_then(Value::as_object) {
        Some(controls) => {
            let mut set = |id: &str, value: &Value| {
                let (id, value) = (id.parse().ok()?, value.as_f64()?);
                sound.set_control(ControlId(id), Some(value as f32)).ok()
            };
            let skipped = controls
                .iter()
                .filter(|(id, value)| set(id, value).is_none());
            match skipped.count() {
                0 => {}
                1 => bad.push("1 control".into()),
                count => bad.push(format!("{count} controls")),
            }
        }
        None => bad.push("controls".into()),
    }
    sound
}

/// The number of an instrument or effect, if it can be used.
fn device_id(value: &Value) -> Option<DeviceId> {
    let id = value.get("id").and_then(Value::as_u64);
    id.filter(|id| *id < LARGEST_ID).map(DeviceId::new)
}

/// Where the notes that come next go.
#[derive(Clone, Copy, Default)]
enum Into {
    /// The start of their clip is missing.
    #[default]
    Unknown,
    /// Their clip was skipped.
    Nowhere,
    Clip(ClipId),
    /// The last of [`Reader::lost`].
    Lost,
}

/// The lists of movements that the file has for a clip. `None` for one that cannot be read.
type ReadMoves = Vec<(MoveKind, Option<Vec<(i64, i16)>>)>;

fn moves_of(clip: &Value) -> ReadMoves {
    let lists = MOVES.iter().filter_map(|(kind, name, _)| {
        let list = MovesData::deserialize(clip.get(name)?).ok();
        Some((*kind, list.and_then(|list| list.points())))
    });
    lists.collect()
}

/// What the file has for the timing of a clip. `Err` if it cannot be read.
type ReadTiming = Result<Option<Timing>, ()>;

fn timing_of(value: &Value) -> ReadTiming {
    let data = Option::<TimingData>::deserialize(value).map_err(drop)?;
    data.map(|data| data.timing().ok_or(())).transpose()
}

/// A note, as far as it could be read.
struct ReadNote {
    note: NoteData,
    off: bool,
    moves: Vec<(NoteMoveKind, Vec<(i64, i16)>)>,
    /// How many of its points could not be read.
    damaged: usize,
}

impl ReadNote {
    /// `None` if the note itself is damaged.
    fn new(value: &Value) -> Option<Self> {
        let mut read = Self {
            note: NoteData::deserialize(value).ok()?,
            off: value.get("off") == Some(&Value::Bool(true)),
            moves: Vec::new(),
            damaged: 0,
        };
        for (kind, name) in NOTE_MOVES {
            let Some(list) = value.get(name) else {
                continue;
            };
            let Some(list) = list.as_array() else {
                read.damaged += 1;
                continue;
            };
            let mut points: Vec<(i64, i16)> = Vec::new();
            for point in list {
                let fits = |(tick, value): &(i64, i16)| {
                    let is_later = points.last().is_none_or(|(last, _)| last < tick);
                    is_later && (0..Song::LONGEST).contains(tick) && kind.values().contains(value)
                };
                match Deserialize::deserialize(point).ok().filter(fits) {
                    Some(point) => points.push(point),
                    None => read.damaged += 1,
                }
            }
            read.moves.push((kind, points));
        }
        Some(read)
    }

    /// Reads the text of a note. If it is damaged after the note itself, its points are read
    /// one by one.
    fn salvage(object: &str) -> Option<Self> {
        if let Ok(value) = serde_json::from_str(object) {
            return Self::new(&value);
        }
        let mut lists: Vec<_> = NOTE_MOVES
            .iter()
            .filter_map(|(_, name)| Some((object.find(&format!("\"{name}\""))?, *name)))
            .collect();
        lists.sort_unstable();
        let (first, _) = lists.first()?;
        let fields = object[..*first].trim_end().trim_end_matches(',');
        let mut value: Value = serde_json::from_str(&format!("{fields}}}")).ok()?;
        for (i, (start, name)) in lists.iter().enumerate() {
            let end = lists.get(i + 1).map_or(object.len(), |(next, _)| *next);
            let points = object[*start..end].split('[').skip(1);
            // Nothing is between the bracket of the whole list and that of its first point.
            let points = points.filter(|point| !point.trim().is_empty());
            let point = |text: &str| {
                let (point, _) = text.split_once(']')?;
                serde_json::from_str(&format!("[{point}]")).ok()
            };
            value[*name] = points
                .map(|text| point(text).unwrap_or(Value::Null))
                .collect();
        }
        Self::new(&value)
    }
}

/// A clip that cannot be where the file says, or whose place is damaged.
struct LostClip {
    /// `None` if the file has no number that can be used.
    id: Option<ClipId>,
    why: &'static str,
    moves: ReadMoves,
    timing: ReadTiming,
    own_key: ReadKey,
    /// Each with its place in the file.
    notes: Vec<(usize, ReadNote)>,
}

/// A pad that was read, but is not in the song yet.
struct ReadPad {
    /// `None` if the file has no number that can be used.
    id: Option<PadId>,
    info: PadInfo,
    /// The numbers that the file has, which may name pads that are not there.
    cut_by: Vec<u64>,
    /// Without one, nobody knows what the pad plays, so it is skipped.
    instrument: Option<(Option<DeviceId>, String, Sound)>,
    zone: Option<Zone>,
    /// How many sound files the file had so far.
    zones: usize,
    effects: Vec<(Option<DeviceId>, Effect)>,
    /// How many effects the file had so far.
    effect_count: usize,
    /// Which pad of its track it is in the file.
    number: usize,
}

/// Builds a song from a file, and remembers what was wrong with it.
#[derive(Default)]
struct Reader {
    words: Vec<WordLine>,
    /// A line of the words could not be read.
    unread_word: bool,
    /// `None` until there is a track.
    song: Option<Song>,
    problems: Vec<String>,
    /// What the file says about the loop, if it is there.
    loop_range: Option<serde_json::Result<LoopData>>,
    /// What the file says about the key, if it is there.
    keys: Option<Value>,
    /// What the file says about the swing, if it is there.
    swing: Option<serde_json::Result<SwingData>>,
    /// The file is new enough to have a swing.
    has_swing: bool,
    /// The file is new enough to have one.
    has_loop: bool,
    /// A track that is not in the song yet, because its instrument comes later.
    started: Option<(TrackId, TrackInfo)>,
    /// The instrument of that track.
    instrument: Option<Instrument>,
    /// The sound file of that instrument.
    zone: Option<Zone>,
    /// How many sound files that instrument had in the file so far.
    zones: usize,
    /// What that instrument is called, if it is made of recordings.
    recorded: Option<String>,
    /// Those recordings.
    recordings: Vec<Recording>,
    /// How many of them were damaged, or had no place.
    bad_recordings: usize,
    /// The effects of that track. `None` if the file has no number that can be used.
    effects: Vec<(Option<DeviceId>, Effect)>,
    /// How many effects that track had in the file so far.
    effect_count: usize,
    /// The pads of that track.
    pads: Vec<ReadPad>,
    /// How many pads that track had in the file so far.
    pad_count: usize,
    /// How many of them came after it was full.
    skipped_pads: usize,
    /// What is read next belongs to the latest pad.
    in_pad: bool,
    /// The latest pad was skipped, and so is what belongs to it.
    pad_skipped: bool,
    /// What that track listens to, if the file says so.
    input: Option<InputSettings>,
    /// The type of the instrument of that track could not be read.
    kind_lost: bool,
    /// That track has clips of sound.
    has_sound: bool,
    /// The file is new enough to say how each track sounds.
    has_sounds: bool,
    /// The file is new enough to have effects.
    has_effects: bool,
    /// The file is new enough to have a pan for each track, and a main volume.
    has_pan: bool,
    /// The file is new enough to have the timing of each clip.
    has_timing: bool,
    /// The track that clips go to. `None` before the first one, or if there is no
    /// room for it.
    track: Option<TrackId>,
    /// How many tracks the file had so far.
    tracks: usize,
    /// How many clips the tracks that were not skipped had so far.
    clips: usize,
    into: Into,
    /// The latest version of this track, which the clips go to.
    version: Option<VersionId>,
    /// What the file calls it, until its track is in the song.
    version_name: Option<String>,
    /// The version of this track that plays.
    active: Option<VersionId>,
    /// The latest version was skipped, and so are its clips.
    version_skipped: bool,
    /// How many versions of this track were.
    skipped_versions: usize,
    /// The file has this version's list of clips, and they were all where it says.
    has_clips: bool,
    /// Clips of this track that go after the others, once those are known.
    lost: Vec<LostClip>,
    /// How many notes this track had in the file so far.
    notes: usize,
    /// How many notes of the whole file were looked at.
    looked_at: usize,
    skipped_clips: usize,
    skipped_notes: usize,
}

impl Reader {
    fn add_word(&mut self, value: &Value) {
        let line = WordData::deserialize(value).ok().map(WordData::line);
        match line.filter(|line| line.is_allowed() && self.words.len() < WordLine::MOST) {
            Some(line) => self.words.push(line),
            None => self.unread_word = true,
        }
    }

    fn check_version(&mut self, version: Option<f64>) -> Result<(), Unreadable> {
        match version {
            Some(version) if version > f64::from(VERSION) => return Err(Unreadable::Newer),
            Some(version) if (1..=VERSION).any(|known| version == f64::from(known)) => {
                self.has_sounds = version >= 3.0;
                self.has_loop = version >= 5.0;
                self.has_effects = version >= 6.0;
                self.has_pan = version >= 7.0;
                self.has_timing = version >= 14.0;
                self.has_swing = version >= 19.0;
            }
            _ => self.problems.push("The version number is missing.".into()),
        }
        Ok(())
    }

    /// Adds a track with everything in it.
    fn add_track(&mut self, value: &Value) {
        self.start_track(value);
        if let Some(instrument) = value.get("instrument") {
            self.set_instrument(instrument);
        }
        let effects = value.get("effects").and_then(Value::as_array);
        for effect in effects.into_iter().flatten() {
            self.add_effect(effect);
        }
        if effects.is_none()
            && self.has_effects
            && let Some((_, info)) = &self.started
        {
            self.problems
                .push(format!("The effects of “{}” are missing.", info.name));
        }
        match value.get("pads") {
            None => {}
            Some(Value::Array(pads)) => pads.iter().for_each(|pad| {
                self.start_pad(pad);
                if let Some(instrument) = pad.get("instrument") {
                    self.set_instrument(instrument);
                }
                let effects = pad.get("effects").and_then(Value::as_array);
                if effects.is_none()
                    && let Some((_, info)) = &self.started
                {
                    let problem = format!("The effects of a pad of “{}” are missing.", info.name);
                    self.problems.push(problem);
                }
                for effect in effects.into_iter().flatten() {
                    self.add_effect(effect);
                }
            }),
            Some(_) => {
                if let Some((_, info)) = &self.started {
                    let problem = format!(
                        "The pads of “{}” could not be read, so they were left out.",
                        info.name
                    );
                    self.problems.push(problem);
                }
            }
        }
        if let Some(input) = value.get("input") {
            self.set_input(input);
        }
        let lanes = value.get("lanes").and_then(Value::as_array);
        let sounds = lanes.into_iter().flatten();
        let mut sounds = sounds.filter_map(|lane| lane.get("sounds")?.as_array());
        self.has_sound = sounds.any(|sounds| !sounds.is_empty());
        fn list<'a>(value: Option<&'a Value>, name: &str) -> Option<&'a Vec<Value>> {
            value?.get(name)?.as_array()
        }
        let lanes = list(Some(value), "lanes").map_or(&[][..], Vec::as_slice);
        let active = value.get("active_lane");
        let is_active = |lane: &Value| lane.get("id") == active;
        let active = lanes.iter().position(is_active).unwrap_or(0);
        let mut good = is_active(lanes.get(active).unwrap_or(&Value::Null));
        for (place, lane) in lanes.iter().enumerate() {
            let clips = list(Some(lane), "clips");
            if clips.is_some() || lanes.len() > 1 {
                self.start_lane(lane, place == active);
            }
            good &= clips.is_some() && lane.get("sounds").is_none_or(Value::is_array);
            for clip in clips.into_iter().flatten() {
                self.start_clip(clip);
                let notes = list(Some(clip), "notes");
                good &= notes.is_some();
                for note in notes.into_iter().flatten() {
                    self.add_note(ReadNote::new(note));
                }
            }
            for sound in list(Some(lane), "sounds").into_iter().flatten() {
                self.add_sound_clip(sound);
            }
        }
        self.finish_track();
        // Everything that has a place in the file but no use yet.
        let known = good
            && value.get("parent") == Some(&Value::Null)
            && value.get("output") == Some(&json!(MAIN_OUTPUT))
            && value.get("slots") == Some(&json!([]));
        if !known && let Some(name) = self.name() {
            self.problems.push(format!(
                "Some of “{name}” is damaged, or not known to this version of Echea, so it \
                 was left out."
            ));
        }
    }

    /// Reads everything about a track except its instrument, effects and clips. What cannot be
    /// read gets its usual value.
    fn start_track(&mut self, value: &Value) {
        self.end_track();
        (self.version, self.version_name, self.active) = (None, None, None);
        (self.version_skipped, self.skipped_versions) = (false, 0);
        self.tracks += 1;
        self.effects.clear();
        self.effect_count = 0;
        self.pads.clear();
        (self.pad_count, self.skipped_pads) = (0, 0);
        (self.in_pad, self.pad_skipped, self.kind_lost) = (false, false, false);
        self.has_sound = false;
        self.input = None;
        (self.zone, self.zones) = (None, 0);
        self.recorded = None;
        self.recordings.clear();
        self.bad_recordings = 0;
        self.notes = 0;
        self.track = None;
        if self.tracks > Song::MOST_TRACKS {
            return;
        }
        let usual = match &self.song {
            Some(song) => song.new_track_info(),
            None => {
                let song = Song::default();
                let first = song.tracks().next().map(|(_, track)| track.info().clone());
                first.expect("a song has at least one track")
            }
        };
        let has_pan = self.has_pan || value.get("pan").is_some();
        let (info, bad) = read_info(value, usual, has_pan);
        if !bad.is_empty() {
            self.problems.push(format!(
                "“{}” is missing its {}, so it has the usual one.",
                info.name,
                bad.join(", ")
            ));
        }
        let id = value.get("id").and_then(Value::as_u64);
        let id = id.filter(|id| *id < LARGEST_ID).map(TrackId::new);
        let taken = |id| {
            let song = self.song.as_ref();
            song.is_some_and(|song| song.track(id).is_some())
        };
        let id = match id.filter(|id| !taken(*id)) {
            Some(id) => id,
            None => {
                let problem = format!("“{}” had a damaged number, so it has a new one.", info.name);
                self.problems.push(problem);
                self.song
                    .as_ref()
                    .map_or(TrackId::new(0), Song::new_track_id)
            }
        };
        self.started = Some((id, info));
    }

    /// Reads the instrument of the track that was started. What cannot be read gets
    /// its usual value.
    fn set_instrument(&mut self, value: &Value) {
        if self.in_pad {
            self.set_pad_instrument(value);
            return;
        }
        let Some((_, info)) = &self.started else {
            return;
        };
        let mut bad = Vec::new();
        let kind = kind_of(value);
        // Without a type, nobody knows what the numbers mean.
        let sound = if kind.is_some() {
            sound_of(value, &mut bad)
        } else {
            bad.push("instrument".into());
            self.kind_lost = true;
            Sound::default()
        };
        if !bad.is_empty() {
            self.problems.push(format!(
                "Part of the sound of “{}” could not be read, so it has the usual one there: {}.",
                info.name,
                bad.join(", ")
            ));
        }
        let id = device_id(value).filter(|id| !self.is_used(*id));
        if id.is_none() {
            self.problems.push(format!(
                "The instrument of “{}” had a damaged number, so it has a new one.",
                info.name
            ));
        }
        let kind = kind.unwrap_or(Track::SYNTH).into();
        self.instrument = Some(Instrument {
            id,
            kind,
            sound,
            zone: None,
            recorded: None,
        });
        let name = value.get("recorded").and_then(Value::as_str);
        self.recorded = name.map(str::to_owned);
        self.add_zones(value);
        self.add_recordings(value);
    }

    /// Reads what the track that was started listens to.
    fn set_input(&mut self, value: &Value) {
        let Some((_, info)) = &self.started else {
            return;
        };
        let data = InputData::deserialize(value).ok();
        let input = data.and_then(InputData::input).filter(|input| {
            // The rest of a song does not matter to it.
            let track = Track::new(info.clone(), DeviceId::new(0)).with_kind(Track::SOUND);
            Song::with_track(TrackId::new(0), track.with_input(input.clone())).is_ok()
        });
        if input.is_none() {
            self.problems.push(format!(
                "The input of “{}” could not be read, so it has to be chosen again.",
                info.name
            ));
        }
        self.input = input;
    }

    /// Reads the sound files of an instrument.
    fn add_zones(&mut self, instrument: &Value) {
        match instrument.get("zones") {
            None => {}
            Some(Value::Array(zones)) => zones.iter().for_each(|zone| self.add_zone(zone)),
            // This says that it cannot be read.
            Some(damaged) => self.add_zone(damaged),
        }
    }

    /// Reads the recordings of an instrument.
    fn add_recordings(&mut self, instrument: &Value) {
        match instrument.get("recordings") {
            None => {}
            Some(Value::Array(all)) => all.iter().for_each(|one| self.add_recording(one)),
            Some(_) => self.bad_recordings += 1,
        }
    }

    /// Reads the next recording of the track that was started. Pads have none.
    fn add_recording(&mut self, value: &Value) {
        let data = RecordingData::deserialize(value).ok();
        let recording = data
            .map(RecordingData::recording)
            .filter(Recording::is_good);
        match recording.filter(|_| !self.in_pad && self.recordings.len() < Recorded::MOST) {
            Some(recording) => self.recordings.push(recording),
            None => self.bad_recordings += 1,
        }
    }

    /// The recorded instrument of the track that was started, if it has one.
    fn finish_recordings(&mut self, track: &str) -> Option<Arc<Recorded>> {
        let name = self.recorded.take();
        let recordings = std::mem::take(&mut self.recordings);
        let bad = std::mem::take(&mut self.bad_recordings);
        // Without any, it would say that it has all of them.
        if bad > 0 || (name.is_some() && recordings.is_empty()) {
            self.problems.push(format!(
                "Some of the recordings of “{track}” could not be read, so they were left out."
            ));
        }
        let name = name.filter(|name| SoundFile::is_good_name(name));
        let name = name.unwrap_or_else(|| track.to_owned());
        (!recordings.is_empty()).then(|| Arc::new(Recorded { name, recordings }))
    }

    /// Reads the next sound file of the track that was started, or of its latest pad. There
    /// can be only one, so this skips the others.
    fn add_zone(&mut self, value: &Value) {
        let Some((_, info)) = &self.started else {
            return;
        };
        if self.in_pad && self.pad_skipped {
            return;
        }
        let (zone, zones, name) = match self.pads.last_mut().filter(|_| self.in_pad) {
            Some(pad) => {
                let name = format!("the pad “{}” of “{}”", pad.info.name, info.name);
                (&mut pad.zone, &mut pad.zones, name)
            }
            None => (&mut self.zone, &mut self.zones, format!("“{}”", info.name)),
        };
        *zones += 1;
        if *zones > 1 {
            // The end of the track says how many there were.
            return;
        }
        *zone = zone_of(value);
        if zone.is_none() {
            self.problems.push(format!(
                "The sound file of {name} could not be read, so it was left out."
            ));
        }
    }

    /// Whether something in the song, or in the track that was started, has this number.
    fn is_used(&self, id: DeviceId) -> bool {
        let song = self.song.as_ref();
        let taken = |effects: &[(Option<DeviceId>, Effect)]| {
            effects.iter().any(|(effect, _)| *effect == Some(id))
        };
        let in_pad = |pad: &ReadPad| {
            let instrument = pad.instrument.as_ref();
            instrument.is_some_and(|(used, ..)| *used == Some(id)) || taken(&pad.effects)
        };
        song.is_some_and(|song| song.sound(id).is_some())
            || self.pads.iter().any(in_pad)
            || self.instrument.as_ref().is_some_and(|i| i.id == Some(id))
            || taken(&self.effects)
    }

    fn add_device(&mut self, kind: Device, value: &Value) {
        match kind {
            Device::Instrument => self.set_instrument(value),
            Device::Effect => self.add_effect(value),
        }
    }

    /// Reads the next effect of the track that was started. Without a type, it is skipped.
    fn add_effect(&mut self, value: &Value) {
        let Some((_, info)) = &self.started else {
            return;
        };
        if self.in_pad && self.pad_skipped {
            return;
        }
        let pad = self.pads.last_mut().filter(|_| self.in_pad);
        let (name, number) = match pad {
            Some(pad) => {
                pad.effect_count += 1;
                let name = format!("the pad “{}” of “{}”", pad.info.name, info.name);
                (name, pad.effect_count)
            }
            None => {
                self.effect_count += 1;
                (format!("“{}”", info.name), self.effect_count)
            }
        };
        if number > Track::MOST_EFFECTS {
            // The end of the track says how many there were.
            return;
        }
        let Some(kind) = kind_of(value) else {
            self.problems.push(format!(
                "Effect {number} of {name} could not be read, so it was skipped."
            ));
            return;
        };
        let mut bad = Vec::new();
        let on = value.get("on").and_then(Value::as_bool);
        if on.is_none() {
            bad.push("switch".into());
        }
        let effect = Effect::new(kind)
            .with_sound(sound_of(value, &mut bad))
            .with_on(on.unwrap_or(true));
        if !bad.is_empty() {
            self.problems.push(format!(
                "Part of effect {number} of {name} could not be read, so it has the usual \
                 one there: {}.",
                bad.join(", ")
            ));
        }
        let id = device_id(value).filter(|id| !self.is_used(*id));
        if id.is_none() {
            self.problems.push(format!(
                "Effect {number} of {name} had a damaged number, so it has a new one."
            ));
        }
        match self.pads.last_mut().filter(|_| self.in_pad) {
            Some(pad) => pad.effects.push((id, effect)),
            None => self.effects.push((id, effect)),
        }
    }

    /// Reads what a person can change about the next pad of the track that was started. Its
    /// instrument and effects come next. Without a note of its own, it is skipped.
    fn start_pad(&mut self, value: &Value) {
        let Some((_, track)) = &self.started else {
            return;
        };
        let track = track.name.clone();
        self.in_pad = true;
        self.pad_skipped = true;
        self.pad_count += 1;
        let number = self.pad_count;
        if self.pads.len() >= Track::MOST_PADS {
            self.skipped_pads += 1;
            return;
        }
        let note = value.get("note").and_then(Value::as_u64);
        let note = note.and_then(|note| u8::try_from(note).ok());
        let Some(note) = note.filter(|note| *note <= fq_model::MIDI_MAX) else {
            self.problems.push(format!(
                "Pad {number} of “{track}” could not be read, so it was skipped."
            ));
            return;
        };
        if self.pads.iter().any(|pad| pad.info.note == note) {
            self.problems.push(format!(
                "Pad {number} of “{track}” has the same note as another, so it was skipped."
            ));
            return;
        }
        let usual = TrackInfo {
            name: format!("Pad {number}"),
            color: 0,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
        };
        // The limits are those of a track.
        let (info, mut bad) = read_info(value, usual, true);
        let cut_by = value.get("cut_by").and_then(Value::as_array);
        let cut_by: Option<Vec<_>> = cut_by.and_then(|ids| ids.iter().map(Value::as_u64).collect());
        if cut_by.is_none() {
            bad.push("list of pads that stop it");
        }
        if !bad.is_empty() {
            self.problems.push(format!(
                "The pad “{}” of “{track}” is missing its {}, so it has the usual one.",
                info.name,
                bad.join(", ")
            ));
        }
        let info = PadInfo {
            note,
            name: info.name,
            color: info.color,
            volume_db: info.volume_db,
            pan: info.pan,
            muted: info.muted,
            cut_by: BTreeSet::new(),
        };
        let id = value.get("id").and_then(Value::as_u64);
        let id = id.filter(|id| *id < LARGEST_ID).map(PadId::new);
        let taken = |id: &PadId| {
            let song = self.song.as_ref();
            song.is_some_and(|song| song.pad(*id).is_some())
                || self.pads.iter().any(|pad| pad.id == Some(*id))
        };
        let id = id.filter(|id| !taken(id));
        if id.is_none() {
            self.problems.push(format!(
                "The pad “{}” of “{track}” had a damaged number, so it has a new one.",
                info.name
            ));
        }
        self.pad_skipped = false;
        self.pads.push(ReadPad {
            id,
            info,
            cut_by: cut_by.unwrap_or_default(),
            instrument: None,
            zone: None,
            zones: 0,
            effects: Vec::new(),
            effect_count: 0,
            number,
        });
    }

    fn set_pad_instrument(&mut self, value: &Value) {
        let (Some((_, track)), false) = (&self.started, self.pad_skipped) else {
            return;
        };
        let track = track.name.clone();
        let Some(kind) = kind_of(value).filter(|kind| *kind != Track::RACK) else {
            return;
        };
        let mut bad = Vec::new();
        let sound = sound_of(value, &mut bad);
        let Some(name) = self.pads.last().map(|pad| pad.info.name.clone()) else {
            return;
        };
        if !bad.is_empty() {
            self.problems.push(format!(
                "Part of the sound of the pad “{name}” of “{track}” could not be read, so it \
                 has the usual one there: {}.",
                bad.join(", ")
            ));
        }
        let id = device_id(value).filter(|id| !self.is_used(*id));
        if id.is_none() {
            self.problems.push(format!(
                "The instrument of the pad “{name}” of “{track}” had a damaged number, so it \
                 has a new one."
            ));
        }
        if let Some(pad) = self.pads.last_mut() {
            pad.instrument = Some((id, kind.into(), sound));
        }
        self.add_zones(value);
        self.add_recordings(value);
    }

    /// Gives a rack its pads, once all of them have been read. New numbers for devices
    /// start at `next`. Also returns the sound file of each pad that has one, with its
    /// instrument and the name of the pad. They join the song last, because it may not have
    /// room for all of them.
    fn add_pads(
        &mut self,
        mut track: Track,
        mut next: u64,
    ) -> (Track, Vec<(DeviceId, Zone, String)>) {
        let mut zones = Vec::new();
        let mut pads = std::mem::take(&mut self.pads);
        let name = track.info().name.clone();
        pads.retain(|pad| {
            let whole = pad.instrument.is_some();
            if !whole {
                self.problems.push(format!(
                    "Pad {} of “{name}” could not be read, so it was skipped.",
                    pad.number
                ));
            }
            whole
        });
        if !pads.is_empty() && track.kind() != Track::RACK {
            self.problems.push(format!(
                "“{name}” is not a drum rack, so its pads were left out."
            ));
            return (track, zones);
        }
        let song = self.song.as_ref();
        let others: usize = song.map_or(0, |song| {
            song.tracks().map(|(_, track)| track.pads().count()).sum()
        });
        let room = Song::MOST_PADS.saturating_sub(others);
        let skipped = std::mem::take(&mut self.skipped_pads) + pads.len().saturating_sub(room);
        pads.truncate(room);
        if skipped > 0 {
            self.problems.push(format!(
                "“{name}” has too many pads, so the last {skipped} were skipped."
            ));
        }
        // New numbers come after all of those in the song and in this track.
        let new_pad = song.map_or(0, |song| song.new_pad_id().number());
        let after = pads.iter().filter_map(|pad| pad.id);
        let after = after.map(|id| id.number() + 1).max().unwrap_or(0);
        let mut new_pads = (after.max(new_pad)..).map(PadId::new);
        let ids: Vec<_> = pads
            .iter()
            .map(|pad| {
                pad.id
                    .or_else(|| new_pads.next())
                    .unwrap_or(PadId::new(after))
            })
            .collect();
        let kept: BTreeSet<_> = ids.iter().copied().collect();
        for (mut pad, id) in pads.into_iter().zip(ids) {
            let links = pad.cut_by.len();
            pad.info.cut_by = (pad.cut_by.into_iter())
                .filter(|cut| *cut < LARGEST_ID)
                .map(PadId::new)
                .filter(|cut| *cut != id && kept.contains(cut))
                .collect();
            if pad.info.cut_by.len() < links {
                self.problems.push(format!(
                    "The pad “{}” of “{name}” was stopped by a pad that is not there.",
                    pad.info.name
                ));
            }
            let Some((instrument, kind, sound)) = pad.instrument else {
                continue;
            };
            let mut or_new = |id: Option<DeviceId>| {
                id.unwrap_or_else(|| {
                    next += 1;
                    DeviceId::new(next - 1)
                })
            };
            let instrument = or_new(instrument);
            let pad_name = format!("the pad “{}” of “{name}”", pad.info.name);
            if pad.zones > 1 {
                self.problems.push(several_files(&pad_name));
            }
            if let Some(zone) = pad.zone {
                zones.push((instrument, zone, pad_name));
            }
            let mut new = Pad::new(pad.info, instrument)
                .with_kind(kind)
                .with_sound(sound);
            for (id, effect) in pad.effects {
                new = new.with_effect(or_new(id), effect);
            }
            track = track.with_pad(id, new);
        }
        (track, zones)
    }

    /// Adds the track that was started to the song, without clips. Does nothing if
    /// there is none.
    fn finish_track(&mut self) {
        let Some((id, info)) = self.started.take() else {
            return;
        };
        let instrument = self.instrument.take();
        if instrument.is_none() && self.has_sounds {
            self.problems.push(format!(
                "The sound of “{}” is missing, so it has the usual one.",
                info.name
            ));
        }
        let lost_kind = instrument.is_none() || std::mem::take(&mut self.kind_lost);
        let mut instrument = instrument.unwrap_or_default();
        instrument.recorded = self.finish_recordings(&info.name);
        // Only a rack has pads, so one that lost its type is still a rack. The same goes for
        // recordings.
        if lost_kind && !self.pads.is_empty() {
            instrument.kind = Track::RACK.into();
        } else if lost_kind && instrument.recorded.is_some() {
            instrument.kind = Track::RECORDED.into();
        } else if lost_kind && (self.has_sound || self.input.is_some()) {
            instrument.kind = Track::SOUND.into();
        }
        self.in_pad = false;
        // The sound file may still be there if the rest of the instrument is damaged.
        instrument.zone = self.zone.take();
        if std::mem::take(&mut self.zones) > 1 {
            self.problems
                .push(several_files(&format!("“{}”", info.name)));
        }
        let has_instrument = instrument.zone.is_some()
            || instrument.recorded.is_some()
            || instrument.sound != Sound::default();
        if instrument.kind == Track::SOUND && has_instrument {
            (instrument.zone, instrument.recorded) = (None, None);
            instrument.sound = Sound::default();
            self.problems.push(format!(
                "“{}” is a sound track, which has no instrument, so its instrument was left out.",
                info.name
            ));
        }
        let effects = std::mem::take(&mut self.effects);
        let skipped = std::mem::take(&mut self.effect_count).saturating_sub(Track::MOST_EFFECTS);
        if skipped > 0 {
            self.problems.push(format!(
                "“{}” has too many effects, so the last {skipped} were skipped.",
                info.name
            ));
        }
        // New numbers come after all of those that the song and this track have.
        let song = self.song.as_ref().map(Song::new_device_id);
        let in_pads = self.pads.iter().flat_map(|pad| {
            let instrument = pad.instrument.as_ref().and_then(|(id, ..)| *id);
            let effects = pad.effects.iter().filter_map(|(id, _)| *id);
            effects.chain(instrument)
        });
        let ids = effects
            .iter()
            .filter_map(|(id, _)| *id)
            .chain(instrument.id)
            .chain(in_pads);
        let after = ids.map(|id| id.number() + 1);
        let next = after.chain(song.map(DeviceId::number)).max().unwrap_or(0);
        let mut new = (next..).map(DeviceId::new);
        let mut or_new =
            |id: Option<DeviceId>| id.or_else(|| new.next()).unwrap_or(DeviceId::new(next));
        instrument.id = Some(or_new(instrument.id));
        let mut track = instrument.track(info, DeviceId::new(next));
        for (id, effect) in effects {
            track = track.with_effect(or_new(id), effect);
        }
        // Those of the pads that have none come after these.
        let next = new.next().map_or(next, DeviceId::number);
        let (track, zones) = self.add_pads(track, next);
        let version = self.version.unwrap_or_default();
        let name = self.version_name.take();
        let input = self.input.take();
        if input.is_some() && !track.is_sound() {
            let name = &track.info().name;
            let problem = format!("“{name}” is not a sound track, so its input was left out.");
            self.problems.push(problem);
        }
        let input = input.filter(|_| track.is_sound()).unwrap_or_default();
        let track = track.with_input(input);
        let track = track.with_version(version, name.as_deref().unwrap_or(Version::FIRST));
        let name = track.info().name.clone();
        let mut add = |track: Track| match &mut self.song {
            Some(song) => {
                let add = Command::AddTrack(id, usize::MAX, Box::new(track));
                song.apply(add).map(drop)
            }
            None => Song::with_track(id, track).map(|song| self.song = Some(song)),
        };
        let result = match add(track.clone()) {
            Err(error @ (EditError::TooMuchSound | EditError::TooManySounds)) => {
                self.problems.push(match track.recorded() {
                    Some(_) => format!(
                        "The recordings of “{name}” were left out, because the song has {}.",
                        too_much(error)
                    ),
                    None => no_room(&format!("“{name}”"), error),
                });
                add(track.with_zone(None).with_recorded(None))
            }
            result => result,
        };
        match result {
            Ok(()) => self.track = Some(id),
            Err(error) => {
                let problem = format!("Track {} was skipped: {error}.", self.tracks);
                self.problems.push(problem);
                return;
            }
        }
        for (instrument, zone, name) in zones {
            let set = Command::SetZone(instrument, Some(Box::new(zone)));
            let song = self.song.as_mut();
            if let Some(Err(error)) = song.map(|song| song.apply(set)) {
                self.problems.push(no_room(&name, error));
            }
        }
    }

    /// Whether this could be the next version of the latest track.
    fn is_next_lane(&self, lane: &Value) -> bool {
        let id = lane.get("id").and_then(Value::as_u64);
        lane.get("version_name").is_some()
            && self
                .version
                .zip(id)
                .is_some_and(|(last, id)| last.number() < id)
    }

    /// The clips of a version of the latest track come next. There may be none.
    fn start_lane(&mut self, lane: &Value, is_active: bool) {
        self.in_pad = false;
        let id = lane.get("id").and_then(Value::as_u64);
        let id = id.filter(|id| *id < LARGEST_ID).map(VersionId::new);
        let name = lane.get("version_name");
        let good = name.and_then(Value::as_str);
        let good = good.filter(|name| SoundFile::is_good_name(name));
        if self.version.is_none() {
            // Its track is not in the song yet, because its kind may depend on what comes next.
            let id = id.unwrap_or_default();
            self.version = Some(id);
            self.version_name = good.map(str::to_owned);
            self.active = is_active.then_some(id);
            self.has_clips = true;
            if name.is_some()
                && good.is_none()
                && let Some((_, info)) = &self.started
            {
                let problem = bad_version_name(&info.name);
                self.problems.push(problem);
            }
            return;
        }
        self.end_lane();
        self.has_clips = true;
        self.version_skipped = true;
        let (Some(track), Some(song)) = (self.track, &mut self.song) else {
            return;
        };
        let Some(on) = song.track(track) else { return };
        let id = id.filter(|id| on.versions().all(|(other, _)| other != *id));
        let new = id.unwrap_or(on.new_version_id());
        let usual = on.new_version_name();
        let version = Version::new(good.map_or(usual, str::to_owned));
        let on_name = on.info().name.clone();
        for command in [
            Command::AddVersion(track, new, Box::new(version)),
            Command::SwitchVersion(track, new),
        ] {
            if song.apply(command).is_err() {
                self.skipped_versions += 1;
                return;
            }
        }
        self.version_skipped = false;
        self.version = Some(new);
        if is_active {
            self.active = Some(new);
        }
        if id.is_none() {
            self.problems.push(format!(
                "A version of “{on_name}” had a damaged number, so it has a new one."
            ));
        }
        if good.is_none() {
            self.problems.push(bad_version_name(&on_name));
        }
    }

    /// Everything of the latest version has been read.
    fn end_lane(&mut self) {
        self.finish_track();
        self.place_lost();
        self.into = Into::Unknown;
        if !std::mem::take(&mut self.has_clips)
            && let (Some(track), Some(song)) = (self.track, &mut self.song)
            && song
                .track(track)
                .is_some_and(|track| track.clips().next().is_none())
        {
            // Without a clip, there would be nowhere to draw. It is only refused if there
            // is no room for another.
            let clip = Clip::new(ClipTimes::new(0, bar_start(2)));
            let _ = song.apply(Command::AddClip(track, song.new_clip_id(), Box::new(clip)));
        }
    }

    /// Adds the next clip of sound to the latest track, or says why not.
    fn add_sound_clip(&mut self, value: &Value) {
        self.has_sound = true;
        self.finish_track();
        let (Some(track), Some(song)) = (self.track, &mut self.song) else {
            return;
        };
        if self.version_skipped {
            return;
        }
        self.clips += 1;
        if self.clips > Song::MOST_CLIPS {
            self.skipped_clips += 1;
            return;
        }
        let mut value = value.clone();
        let number = value.get("id").and_then(Value::as_u64);
        let id = number.filter(|id| *id < LARGEST_ID).map(ClipId::new);
        let id = id.filter(|id| !song.has_clip(*id));
        // The rest of it can still be good.
        value["id"] = json!(id.unwrap_or(song.new_clip_id()).number());
        let data = SoundClipData::deserialize(&value).ok();
        let mut read = data.and_then(SoundClipData::parts);
        let is_good = |(_, clip): &(ClipId, SoundClip)| clip.check().is_ok();
        let mut is_mended = false;
        if !read.as_ref().is_some_and(is_good)
            && let Some(mended) = mended_sound_clip(&value)
        {
            (read, is_mended) = (Some(mended), true);
        }
        let Some((new, clip)) = read else {
            return self.skip_sound_clip("it could not be read");
        };
        let added = song.apply(Command::AddSoundClip(track, new, Box::new(clip)));
        if is_mended
            && added.is_ok()
            && let Some(name) = self.name()
        {
            self.problems.push(format!(
                "Some takes of a sound on “{name}” could not be read, or what was chosen from \
                 them, so that was left out."
            ));
        }
        match added {
            Ok(_) if id.is_none() => {
                if let Some(name) = self.name() {
                    self.problems.push(format!(
                        "A sound on “{name}” had a damaged number, so it has a new one."
                    ));
                }
            }
            Ok(_) => {}
            Err(EditError::ClipOverlap) => {
                self.skip_sound_clip("another starts at the same place");
            }
            Err(error) => self.skip_sound_clip(&error.to_string()),
        }
    }

    fn skip_sound_clip(&mut self, why: &str) {
        if let Some(name) = self.name() {
            let problem = format!("A sound on “{name}” was left out: {why}.");
            self.problems.push(problem);
        }
    }

    /// Adds a clip without notes to the latest track. If it cannot be where the file says,
    /// its notes are kept until the end of the track.
    fn start_clip(&mut self, value: &Value) {
        self.finish_track();
        self.into = Into::Nowhere;
        let (Some(track), Some(song)) = (self.track, &mut self.song) else {
            return;
        };
        if self.version_skipped {
            return;
        }
        self.clips += 1;
        if self.clips > Song::MOST_CLIPS {
            self.skipped_clips += 1;
            return;
        }
        if song.track(track).is_some_and(Track::is_sound) {
            if let Some(name) = self.name() {
                self.problems.push(format!(
                    "“{name}” is a sound track, so a clip of notes was left out."
                ));
            }
            return;
        }
        let number = value.get("id").and_then(Value::as_u64);
        let id = number.filter(|id| *id < LARGEST_ID).map(ClipId::new);
        let is_free =
            |id: &ClipId| !song.has_clip(*id) && self.lost.iter().all(|lost| lost.id != Some(*id));
        let id = id.filter(is_free);
        let time = |name| value.get(name).and_then(Value::as_i64);
        let times = || {
            Some(ClipTimes {
                start: time("start")?,
                length: time("length")?,
                offset: time("offset")?,
                loop_start: time("loop_start")?,
                loop_length: time("loop_length")?,
            })
        };
        let timing = match value.get("timing") {
            Some(timing) => timing_of(timing),
            // Of some, nothing could be read.
            None if self.has_timing && *value != json!({}) => Err(()),
            None => Ok(None),
        };
        let own_key = value
            .get("key")
            .map(|key| key.as_str().and_then(key_of_text).ok_or(()));
        let own_key = own_key.transpose();
        let why = match times() {
            Some(times) => {
                let new = id.unwrap_or(song.new_clip_id());
                let add = Command::AddClip(track, new, Box::new(Clip::new(times)));
                match song.apply(add) {
                    Ok(_) => {
                        self.into = Into::Clip(new);
                        if id.is_none()
                            && let Some(name) = self.name()
                        {
                            self.problems.push(format!(
                                "A clip in “{name}” had a damaged number, so it has a new one."
                            ));
                        }
                        self.add_moves(new, moves_of(value));
                        self.set_timing(new, timing);
                        self.set_part_key(new, own_key);
                        return;
                    }
                    Err(EditError::ClipOverlap) => "was in the way of another",
                    Err(_) => "had damaged times",
                }
            }
            None => "had damaged times",
        };
        self.has_clips = false;
        self.into = Into::Lost;
        self.lost.push(LostClip {
            id,
            why,
            moves: moves_of(value),
            timing,
            own_key,
            notes: Vec::new(),
        });
    }

    /// Gives a new clip of the latest track its movements. Says which could not be used.
    fn add_moves(&mut self, clip: ClipId, moves: ReadMoves) {
        for (kind, points) in moves {
            let Some(song) = &mut self.song else { return };
            let result = match points {
                Some(points) => {
                    let all = 0..Song::LONGEST;
                    song.apply(Command::SetMoves(clip, kind, all, points))
                }
                None => Err(EditError::BadMoves),
            };
            let why = match result {
                Ok(_) => continue,
                Err(EditError::BadMoves) => "could not be read, so they were left out".to_owned(),
                Err(error) => format!("were left out: {error}"),
            };
            let what = MOVES.iter().find(|(other, ..)| *other == kind);
            if let (Some(name), Some((.., what))) = (self.name(), what) {
                let problem = format!("The movements of the {what} in a clip of “{name}” {why}.");
                self.problems.push(problem);
            }
        }
    }

    /// Gives the latest clip the timing that the file has after its other fields.
    fn add_timing(&mut self, value: &Value) {
        let timing = timing_of(value);
        match (self.into, self.lost.last_mut()) {
            (Into::Clip(clip), _) => self.set_timing(clip, timing),
            (Into::Lost, Some(lost)) => lost.timing = timing,
            _ => {}
        }
    }

    /// Gives a new clip of the latest track its timing, or says that it could not be read.
    fn set_timing(&mut self, clip: ClipId, timing: ReadTiming) {
        let Some(song) = &mut self.song else { return };
        let set = timing.map(|timing| song.apply(Command::SetTiming(clip, timing)));
        if !matches!(set, Ok(Ok(_)))
            && let Some(name) = self.name()
        {
            self.problems.push(format!(
                "The timing of a clip in “{name}” could not be read, so you now hear its notes \
                 as they were played."
            ));
        }
    }

    /// Gives a new clip the key that the file has for it, or says that it could not be read.
    fn set_part_key(&mut self, clip: ClipId, key: ReadKey) {
        let Some(song) = &mut self.song else { return };
        if let Ok(key) = key {
            // The clip was just added.
            let _ = song.apply(Command::SetPartKey(clip, key));
        } else if let Some(name) = self.name() {
            self.problems.push(format!(
                "The key of a clip in “{name}” could not be read, so it follows the song's."
            ));
        }
    }

    /// Adds the latest track with everything in it, and plays the right version of it.
    fn end_track(&mut self) {
        self.end_lane();
        self.version_skipped = false;
        let skipped = std::mem::take(&mut self.skipped_versions);
        if let (Some(track), Some(song)) = (self.track, &mut self.song) {
            // If nobody knows which it was, it is the first.
            let first = song.track(track).and_then(|track| track.versions().next());
            let active = self.active.take().or(first.map(|(id, _)| id));
            if let Some(active) = active {
                // It is there.
                let _ = song.apply(Command::SwitchVersion(track, active));
            }
        }
        if skipped > 0
            && let Some(name) = self.name()
        {
            self.problems.push(format!(
                "“{name}” has too many versions, so {skipped} were skipped."
            ));
        }
    }

    fn place_lost(&mut self) {
        for lost in std::mem::take(&mut self.lost) {
            let LostClip {
                id,
                why,
                moves,
                timing,
                own_key,
                notes,
            } = lost;
            let (Some(track), Some(song)) = (self.track, &mut self.song) else {
                return;
            };
            // Only as long as the notes that can be used.
            let ends = notes.iter().filter_map(|(_, read)| {
                let (_, note) = read.note.parts()?;
                (note.start >= 0 && note.end() <= Song::LONGEST).then_some(note.end())
            });
            let bars = ends.max().map_or(0, |end| bar_at(end - 1) + 1);
            let mut what = "it was left out";
            let mut placed = None;
            if bars > 0 {
                let last = song.track(track).and_then(|track| track.clips().last());
                let end = last.map_or(0, |(_, clip)| clip.times().end());
                let times = ClipTimes::new(bar_start(bar_at(end - 1) + 1), bar_start(bars));
                let id = id.filter(|id| !song.has_clip(*id));
                let id = id.unwrap_or(song.new_clip_id());
                let add = Command::AddClip(track, id, Box::new(Clip::new(times)));
                (what, placed) = match song.apply(add) {
                    Ok(_) => ("its notes are now in a clip after the others", Some(id)),
                    Err(_) => ("it was left out, because there is no room after them", None),
                };
            }
            if let Some(name) = self.name() {
                let problem = format!("A clip in “{name}” {why}, so {what}.");
                self.problems.push(problem);
            }
            if let Some(clip) = placed {
                self.add_moves(clip, moves);
                self.set_timing(clip, timing);
                self.set_part_key(clip, own_key);
                for (number, note) in notes {
                    self.add_note_to(clip, number, Some(note));
                }
            }
        }
    }

    /// Adds a note to the latest clip, or says why not.
    fn add_note(&mut self, note: Option<ReadNote>) {
        self.finish_track();
        self.notes += 1;
        if self.tracks > 0 && self.track.is_none() {
            // Its track was skipped.
            return;
        }
        if self.tracks > 0 && matches!(self.into, Into::Unknown) {
            self.start_clip(&json!({}));
        }
        self.looked_at += 1;
        if self.looked_at > Song::MOST_NOTES {
            self.skipped_notes += 1;
            return;
        }
        let number = self.notes;
        if self.tracks == 0 {
            // The file has no tracks, so they go to the clip of a new song.
            let song = self.song.get_or_insert_default();
            let clips = song.tracks().flat_map(|(_, track)| track.clips());
            let first = clips.map(|(id, _)| id).next();
            self.into = first.map_or(Into::Nowhere, Into::Clip);
        }
        match (self.into, note, self.lost.last_mut()) {
            (Into::Clip(clip), note, _) => self.add_note_to(clip, number, note),
            (Into::Lost, Some(note), Some(lost)) => lost.notes.push((number, note)),
            (Into::Lost, None, _) => self.skip_note(number, EditError::OutOfRange),
            _ => {}
        }
    }

    fn add_note_to(&mut self, clip: ClipId, number: usize, read: Option<ReadNote>) {
        let song = self.song.get_or_insert_default();
        let parts = read.and_then(|read| {
            let parts = read.note.parts()?;
            Some((parts, read.off, read.moves, read.damaged))
        });
        let Some(((id, note), off, moves, damaged)) = parts else {
            return self.skip_note(number, EditError::OutOfRange);
        };
        if let Err(error) = song.apply(Command::AddNote(clip, id, note)) {
            return self.skip_note(number, error);
        }
        if off {
            // It was just added, so it is there.
            let _ = song.apply(Command::SwitchNote(id, false));
        }
        let mut refused = None;
        for (kind, points) in moves {
            let set = song.apply(Command::SetNoteMoves(id, kind, points));
            refused = refused.or(set.err());
        }
        let of = self.of_track();
        if damaged > 0 {
            let (points, were) = match damaged {
                1 => ("1 point".to_owned(), "it was"),
                _ => (format!("{damaged} points"), "they were"),
            };
            self.problems.push(format!(
                "{points} in the movements of note {number}{of} could not be read, so {were} \
                 left out."
            ));
        }
        if let Some(error) = refused {
            self.problems.push(format!(
                "Some movements of note {number}{of} were left out: {error}."
            ));
        }
    }

    fn skip_note(&mut self, number: usize, error: EditError) {
        let of = self.of_track();
        self.problems.push(format!(
            "Note {number}{of} in the file was skipped: {error}."
        ));
    }

    /// Which track a note is of, for a message.
    fn of_track(&self) -> String {
        match self.name() {
            Some(name) if self.tracks > 0 => format!(" of “{name}”"),
            _ => String::new(),
        }
    }

    /// The name of the latest track, unless it was skipped.
    fn name(&self) -> Option<&str> {
        let track = self.song.as_ref()?.track(self.track?)?;
        Some(&track.info().name)
    }

    fn finish(
        mut self,
        identity: Identity,
        bpm: Option<f64>,
        main_volume_db: Option<f64>,
    ) -> Loaded {
        self.end_track();
        let mut loaded = Loaded {
            song: self.song.unwrap_or_default(),
            identity,
            problems: self.problems,
        };
        let song = &mut loaded.song;
        let tempo = bpm.and_then(Tempo::new);
        match tempo.map(|tempo| song.apply(Command::SetTempo(tempo))) {
            Some(Ok(_)) => {}
            _ => loaded.problems.push(format!(
                "The tempo could not be read, so it is now {} bpm.",
                song.tempo().bpm()
            )),
        }
        let volume = main_volume_db.map(|volume_db| volume_db as f32);
        let good = match volume {
            Some(volume_db) => song.apply(Command::SetMainVolume(volume_db)).is_ok(),
            None => !self.has_pan,
        };
        if !good {
            let problem = "The main volume could not be read, so it is now 0 dB.";
            loaded.problems.push(problem.into());
        }
        if let Some(keys) = self.keys {
            let first = keys.as_array().and_then(|keys| keys.first());
            match first.and_then(Value::as_str).and_then(key_of_text) {
                Some(key) => {
                    // A key is always allowed.
                    let _ = song.apply(Command::SetKey(key));
                }
                None => {
                    let problem = "The key could not be read, so the song has none.";
                    loaded.problems.push(problem.into());
                }
            }
        }
        let words = Splice {
            at: 0,
            remove: 0,
            insert: self.words,
        };
        // Each line was checked as it was read.
        let _ = song.apply(Command::SpliceWords(words));
        if self.unread_word {
            let problem = "Some of the words could not be read, so they were left out.";
            loaded.problems.push(problem.into());
        }
        let good = match self.swing {
            Some(Ok(data)) => {
                let swing = data.swing();
                swing.is_some_and(|swing| song.apply(Command::SetSwing(swing)).is_ok())
            }
            Some(Err(_)) => false,
            None => !self.has_swing,
        };
        if !good {
            let problem = "The swing could not be read, so the song now plays straight.";
            loaded.problems.push(problem.into());
        }
        let range = match self.loop_range {
            Some(Ok(range)) => song.apply(Command::SetLoop(range.range())).is_ok(),
            Some(Err(_)) => false,
            None => !self.has_loop,
        };
        if !range {
            let problem = "The loop could not be read, so it is now the first two bars.";
            loaded.problems.push(problem.into());
        }
        let skipped_tracks = self.tracks.saturating_sub(Song::MOST_TRACKS);
        for (what, skipped) in [
            ("tracks", skipped_tracks),
            ("clips", self.skipped_clips),
            ("notes", self.skipped_notes),
        ] {
            if skipped > 0 {
                loaded.problems.push(format!(
                    "The song has too many {what}, so the last {skipped} were skipped."
                ));
            }
        }
        loaded
    }
}
