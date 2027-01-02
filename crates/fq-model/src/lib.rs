//! The song being edited. It is the only source of truth: the interface and the
//! audio engine both follow it.
//!
//! Every change is a [`Command`]. Applying one returns the command that takes it
//! back, which is what [`History`] uses for undo.

#![forbid(unsafe_code)]

mod arrange;
mod arrange_sound;
mod change_key;
mod chord;
mod clip;
mod effect;
mod find_key;
mod history;
mod input;
mod key;
mod moves;
mod note_moves;
mod pad;
mod play;
mod record;
mod recorded;
mod sorted;
mod sound;
mod sound_clip;
mod swing;
mod takes;
mod timing;
mod track;
mod version;
pub mod words;
mod zone;

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use fq_time::{TICKS_PER_QUARTER, Tempo};

pub use arrange::{Placed, What};
pub use arrange_sound::{PlacedSound, WhatSound};
pub use change_key::{OutOfRange, change_key, semitones};
pub use chord::{Chord, ChordKind, Spread, Voicing};
pub use clip::{Clip, ClipId, ClipTimes, LoopRange, Pass};
pub use effect::Effect;
pub use find_key::{LikelyKey, likely_keys};
pub use history::{History, StepId};
pub use input::{Channels, InputSettings, KnownInput, Listen};
pub use key::{Key, Scale, sharp_name};
pub use moves::MoveKind;
pub use note_moves::{NoteMoveKind, NoteMoves};
pub use pad::{Pad, PadId, PadInfo};
pub use play::{Chords, Play, Player, follows, white_key};
pub use record::{Performance, PlayedPass};
pub use recorded::{Recorded, Recording};
pub use sound::{ControlId, DeviceId, PresetId, Sound};
pub use sound_clip::{SoundClip, SoundTimes};
pub use swing::Swing;
pub use takes::{
    Captured, Comp, CompId, Gap, Heard, Region, SoundPart, Take, TakeId, TakeInfo, Takes,
};
pub use timing::{Timing, quantised, quantised_among};
pub use track::{Instrument, Track, TrackId, TrackInfo};
pub use version::{Version, VersionId};
pub use words::WordLine;
pub use zone::{SoundFile, Zone};

/// The highest pitch and velocity in MIDI.
pub const MIDI_MAX: u8 = 127;

/// Identifies a note for as long as the song exists. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NoteId(u64);

impl NoteId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// A note in a clip. Times are in ticks from the start of the clip's content, not of the
/// song. A note may lie outside the part that the clip plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Note {
    /// A MIDI pitch from 0 to 127. 60 is middle C.
    pub pitch: u8,
    pub start: i64,
    pub length: i64,
    /// How hard the note is played, from 1 to 127.
    pub velocity: u8,
}

impl Note {
    /// The first tick after the note.
    pub fn end(&self) -> i64 {
        self.start.saturating_add(self.length)
    }
}

/// A row of effects: that of a whole track, or of one pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chain {
    Track(TrackId),
    Pad(PadId),
}

/// A change to a [`Song`].
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Adds a track before the one at this place, or puts back one that was
    /// removed, with everything in it. A place past the end means last. The ids
    /// come from [`Song::new_track_id`] and [`Song::new_clip_id`].
    AddTrack(TrackId, usize, Box<Track>),
    RemoveTrack(TrackId),
    /// Moves a track to this place in the list. One past the end means last.
    MoveTrack(TrackId, usize),
    /// Changes the name, colour, volume, pan or mute.
    ChangeTrack(TrackId, TrackInfo),
    /// Gives a track another instrument, with these settings. Its notes, effects and mix
    /// stay. The id comes from [`Song::new_device_id`].
    SetInstrument(TrackId, DeviceId, Box<Instrument>),
    /// Adds a note under an id from [`Song::new_note_id`], or puts back one that
    /// was removed.
    AddNote(ClipId, NoteId, Note),
    /// As [`AddNote`](Self::AddNote), for a note that bends or changes by itself.
    AddMovingNote(ClipId, NoteId, Note, Box<NoteMoves>),
    RemoveNote(NoteId),
    /// Moves, resizes or otherwise replaces a note, which keeps its id.
    ChangeNote(NoteId, Note),
    /// Replaces every point of one kind in a note. They must be in order of time.
    SetNoteMoves(NoteId, NoteMoveKind, Vec<(i64, i16)>),
    /// Switches a note on or off. One that is off is not heard, and is otherwise as any
    /// other.
    SwitchNote(NoteId, bool),
    /// Adds a clip under an id from [`Song::new_clip_id`], or puts back one that was
    /// removed, with its notes. [`Song::place`] makes room for it.
    AddClip(TrackId, ClipId, Box<Clip>),
    /// Removes a clip of notes or of sound.
    RemoveClip(ClipId),
    /// Moves or trims a clip, which can also go to another track.
    ChangeClip(ClipId, TrackId, ClipTimes),
    /// Adds a clip of sound to a sound track under an id from [`Song::new_clip_id`], or puts
    /// back one that was removed. [`Song::place_all`] makes room for it.
    AddSoundClip(TrackId, ClipId, Box<SoundClip>),
    /// Moves or trims a clip of sound, which can also go to another sound track.
    ChangeSoundClip(ClipId, TrackId, SoundTimes),
    /// Replaces everything that a control does in this part of a clip's content. After it, the
    /// control goes back to the value that it had there.
    SetMoves(ClipId, MoveKind, Range<i64>, Vec<(i64, i16)>),
    /// Changes how much closer to the grid a clip sounds than it was played. Its notes stay
    /// where they are. `None` is as played.
    SetTiming(ClipId, Option<Timing>),
    SetTempo(Tempo),
    /// Changes how late every second step of the song sounds. The notes stay where they are.
    SetSwing(Swing),
    /// The key of the song, or none.
    SetKey(Option<Key>),
    /// Gives a clip a key of its own, which can be none, or has it follow the song again.
    SetPartKey(ClipId, Option<Option<Key>>),
    /// Changes the volume of the whole song, in decibels. The limits are those of a track.
    SetMainVolume(f32),
    SetLoop(LoopRange),
    /// Adds an effect before the one at this place, or puts back one that was removed, with
    /// everything in it. A place past the end means last. The id comes from
    /// [`Song::new_device_id`].
    AddEffect(Chain, DeviceId, usize, Box<Effect>),
    RemoveEffect(DeviceId),
    /// Moves an effect to this place in its own row. One past the end means last.
    MoveEffect(DeviceId, usize),
    /// Switches an effect on or off.
    SwitchEffect(DeviceId, bool),
    /// Sets a control of an instrument or effect, in its real unit. `None` goes back
    /// to the default.
    SetControl(DeviceId, ControlId, Option<f32>),
    /// Says which preset the sound came from. `None` is the one that new tracks
    /// start with. This only names it. [`SetControl`](Self::SetControl) changes
    /// the sound.
    SetPreset(DeviceId, Option<PresetId>),
    /// Gives an instrument a sound to play, or another part of one. `None` takes it away.
    /// Works for any instrument, because the song does not know what they are. Effects have
    /// none.
    SetZone(DeviceId, Option<Box<Zone>>),
    /// Adds a pad to a drum rack under an id from [`Song::new_pad_id`], or puts back one
    /// that was removed, with everything in it.
    AddPad(TrackId, PadId, Box<Pad>),
    /// Removes a pad, and takes it out of every other pad's `cut_by`. Its notes stay.
    RemovePad(PadId),
    /// Changes everything about a pad but its sound. To take its notes along when it
    /// changes note, make a [`ChangeNote`](Self::ChangeNote) for each in the same step.
    ChangePad(PadId, PadInfo),
    /// Replaces some lines of the words.
    SpliceWords(words::Splice),
    /// Adds a version to a track, which does not play yet, under an id from
    /// [`Track::new_version_id`], or puts back one that was removed.
    AddVersion(TrackId, VersionId, Box<Version>),
    /// Removes a version that does not play: see [`Song::without_version`].
    RemoveVersion(TrackId, VersionId),
    /// Plays another version of a track. The one that played waits as it is.
    SwitchVersion(TrackId, VersionId),
    RenameVersion(TrackId, VersionId, String),
    /// Changes what a sound track listens to, and how it records.
    SetInput(TrackId, Box<InputSettings>),
    /// Replaces everything about a clip of sound, such as when it gets another take. It stays
    /// on its track.
    SetSoundClip(ClipId, Box<SoundClip>),
    /// Gives a clip with takes this comp, in place of any that has this id. `None` removes it,
    /// unless it is heard.
    SetComp(ClipId, CompId, Option<Box<Comp>>),
    /// Chooses which take or comp a clip plays.
    Hear(ClipId, Heard),
    /// Changes what people say about a take.
    ChangeTake(ClipId, TakeId, TakeInfo),
}

/// Why a command was refused. The song has not changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// A line of the words is not allowed, there are too many, or they are not there.
    BadWords,
    /// There is no such note.
    MissingNote,
    /// There is no such track.
    MissingTrack,
    /// There is no such clip.
    MissingClip,
    /// There is no such instrument or effect.
    MissingDevice,
    /// Something else already has this id.
    IdInUse,
    /// The note's pitch or velocity is outside the allowed range, or the note is outside
    /// the song.
    OutOfRange,
    /// Another note of the same pitch is in the way.
    Overlap,
    /// The song already has [`Song::MOST_NOTES`].
    TooManyNotes,
    /// The song already has [`Song::MOST_TRACKS`].
    TooManyTracks,
    /// A song always has at least one track.
    LastTrack,
    /// A track's name, colour, volume or pan is not allowed.
    BadTrack,
    /// The volume of the whole song is not allowed.
    BadVolume,
    /// The type of an instrument or effect is empty, longer than [`Track::MOST_KIND`], or
    /// has control characters.
    BadDevice,
    /// The track already has [`Track::MOST_EFFECTS`].
    TooManyEffects,
    /// A clip or loop is too short, or outside the song.
    BadTimes,
    /// A track holds notes or sound, and not both. Only one with notes has an instrument.
    NotesOrSound,
    /// The place of a clip of sound, or the part of the file that it plays, is not allowed.
    BadSoundClip,
    /// A file on the timeline is longer than [`Song::LONGEST_SOUND`].
    SoundTooLong,
    /// Another clip on the track is in the way.
    ClipOverlap,
    /// The song already has [`Song::MOST_CLIPS`].
    TooManyClips,
    /// Counting repeats, the song would play more than [`Song::MOST_HEARD`].
    TooMuchToPlay,
    /// A movement's time or value is not allowed, or two of one control are at the same time.
    BadMoves,
    /// The song already has [`Song::MOST_MOVES`].
    TooManyMoves,
    /// Counting repeats, the song would play more than [`Song::MOST_MOVES_HEARD`].
    TooManyMovesToPlay,
    /// A point in a note has a time or value that is not allowed, or they are not in order.
    BadNoteMoves,
    /// The note already has [`NoteMoves::MOST`].
    TooManyMovesInNote,
    /// The song already has [`Song::MOST_NOTE_MOVES`].
    TooManyNoteMoves,
    /// Counting repeats, the song would play more than [`Song::MOST_NOTE_MOVES_HEARD`].
    TooManyNoteMovesToPlay,
    /// A strength outside 1 to 100.
    BadTiming,
    /// Another grid, or a time outside 0 to half a step.
    BadSwing,
    /// A control's value is not a finite number.
    NotANumber,
    /// The sound already has [`Sound::MOST_CONTROLS`].
    TooManyControls,
    /// A name, place or length in a zone is not allowed.
    BadZone,
    /// An instrument has no recordings, too many, or one that is not allowed.
    BadRecording,
    /// The song already has [`Song::MOST_SOUND`], or [`Song::MOST_TIMELINE_SOUND`].
    TooMuchSound,
    /// The song already has [`Song::MOST_SOUND_FILES`].
    TooManySounds,
    /// The song already has [`Song::MOST_ECHOES_AND_REVERBS`].
    TooManyEchoesAndReverbs,
    /// There is no such pad.
    MissingPad,
    /// A pad's settings are not allowed, or its track is not a drum rack.
    BadPad,
    /// Another pad of the track has this note.
    NoteTaken,
    /// The track already has [`Track::MOST_PADS`], or the song [`Song::MOST_PADS`].
    TooManyPads,
    /// The track has no such version.
    MissingVersion,
    /// The version that plays cannot be removed.
    LastVersion,
    /// The name of a version is not allowed.
    BadVersion,
    /// The track already has [`Track::MOST_VERSIONS`].
    TooManyVersions,
    /// An input's id, name or channel is not allowed.
    BadInput,
    /// The clip has no such take or comp.
    MissingTake,
    /// A take or a comp is not allowed, or is still heard.
    BadTakes,
    /// The clip already has [`Takes::MOST`] or [`Takes::MOST_COMPS`], or the song
    /// [`Song::MOST_TAKES`].
    TooManyTakes,
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::BadWords => "the words cannot be changed like that",
            Self::MissingNote => "that note no longer exists",
            Self::MissingTrack => "that track no longer exists",
            Self::MissingClip => "that clip no longer exists",
            Self::MissingDevice => "that instrument or effect no longer exists",
            Self::IdInUse => "something else already has that id",
            Self::OutOfRange => "the note does not fit in the song",
            Self::Overlap => "another note is in the way",
            Self::TooManyNotes => "the song has no room for more notes",
            Self::TooManyTracks => "the song has no room for more tracks",
            Self::LastTrack => "a song needs at least one track",
            Self::BadTrack => "a track cannot have that name, colour, volume or pan",
            Self::BadVolume => "a song cannot have that volume",
            Self::BadDevice => "an instrument or effect cannot be of that type",
            Self::TooManyEffects => "the track has no room for more effects",
            Self::TooManyEchoesAndReverbs => "the song has no room for more echoes and reverbs",
            Self::BadTimes => "the clip or loop is too short, or outside the song",
            Self::NotesOrSound => "a track holds notes or sound, and not both",
            Self::BadSoundClip => "a clip cannot play that part of a sound there",
            Self::SoundTooLong => "a sound in the song can last 10 minutes at most",
            Self::ClipOverlap => "another clip is in the way",
            Self::TooManyClips => "the song has no room for more clips",
            Self::TooMuchToPlay => "the clips would repeat too many notes",
            Self::BadMoves => "the pedal or a wheel cannot move like that",
            Self::TooManyMoves => "the song has no room for more pedal and wheel movements",
            Self::TooManyMovesToPlay => "the clips would repeat too many pedal and wheel movements",
            Self::BadNoteMoves => "a note cannot move like that",
            Self::TooManyMovesInNote => "the note has no room for more movements",
            Self::TooManyNoteMoves => "the song has no room for more movements in its notes",
            Self::TooManyNoteMovesToPlay => "the clips would repeat too many movements in notes",
            Self::BadTiming => "a clip cannot have that timing",
            Self::BadSwing => "a song cannot have that swing",
            Self::NotANumber => "a control cannot have that value",
            Self::TooManyControls => "the sound has no room for more controls",
            Self::BadZone => "an instrument cannot play that part of a sound",
            Self::BadRecording => "an instrument cannot play those recordings",
            Self::TooMuchSound => "the song has no room for more sound",
            Self::TooManySounds => "the song has no room for more sound files",
            Self::MissingPad => "that pad no longer exists",
            Self::BadPad => "a pad cannot be like that there",
            Self::NoteTaken => "another pad has that note",
            Self::TooManyPads => "there is no room for more pads",
            Self::MissingVersion => "that version no longer exists",
            Self::LastVersion => "the version that plays cannot be removed",
            Self::BadVersion => "a version cannot have that name",
            Self::TooManyVersions => "the track has no room for more versions",
            Self::BadInput => "a track cannot listen to that",
            Self::MissingTake => "that take no longer exists",
            Self::BadTakes => "a clip cannot have takes like that",
            Self::TooManyTakes => "there is no room for more takes",
        })
    }
}

impl std::error::Error for EditError {}

/// Tracks that play together.
#[derive(Clone, Debug)]
pub struct Song {
    tempo: Tempo,
    swing: Swing,
    key: Option<Key>,
    main_volume_db: f32,
    loop_range: LoopRange,
    /// Shared, so that a copy of the song costs little.
    words: Arc<Vec<WordLine>>,
    /// From top to bottom. Never empty.
    tracks: Vec<(TrackId, Track)>,
    /// The clip that each note is in, so that no edit has to look for it.
    clip_of: HashMap<NoteId, ClipId>,
    // Each kind counts its own ids.
    next_track: u64,
    next_clip: u64,
    next_note: u64,
    next_device: u64,
    next_pad: u64,
}

/// Compares what the songs contain. The next free ids are only bookkeeping, and
/// undo does not wind them back.
impl PartialEq for Song {
    fn eq(&self, other: &Self) -> bool {
        self.tempo == other.tempo
            && self.swing == other.swing
            && self.key == other.key
            && self.main_volume_db == other.main_volume_db
            && self.loop_range == other.loop_range
            && self.tracks == other.tracks
            && self.words == other.words
    }
}

impl Default for Song {
    /// Two empty bars of 4/4 at 120 beats per minute, which repeat, with one track.
    fn default() -> Self {
        let length = fq_time::bar_start(2);
        let clip = Clip::new(ClipTimes::new(0, length));
        let track = Track::new(TrackInfo::first(), DeviceId(0)).with_clip(ClipId(0), clip);
        Self {
            key: None,
            tempo: Tempo::new(120.0).expect("120 is within the range of a tempo"),
            swing: Swing::STRAIGHT,
            main_volume_db: 0.0,
            loop_range: LoopRange {
                start: 0,
                length,
                on: true,
            },
            tracks: vec![(TrackId(0), track)],
            words: Arc::default(),
            clip_of: HashMap::new(),
            next_track: 1,
            next_clip: 1,
            next_note: 0,
            next_device: 1,
            next_pad: 0,
        }
    }
}

impl Song {
    /// 1,000 bars of 4/4, which is over half an hour at 120 beats per minute.
    pub const LONGEST: i64 = 4_000 * TICKS_PER_QUARTER;
    /// In all of the clips together.
    pub const MOST_NOTES: usize = 16_384;
    pub const MOST_CLIPS: usize = 1_024;
    /// The most notes that the song may play, counting each clip's notes once for every
    /// time its content repeats. More could take too much memory.
    pub const MOST_HEARD: usize = 131_072;
    /// The most movements of the pedal and the wheels. In all of the clips together.
    pub const MOST_MOVES: usize = 65_536;
    /// Counting repeats, like `MOST_HEARD`.
    pub const MOST_MOVES_HEARD: usize = 262_144;
    /// The most points that say how single notes move. In all of the clips together.
    pub const MOST_NOTE_MOVES: usize = 65_536;
    /// Counting repeats, like `MOST_HEARD`.
    pub const MOST_NOTE_MOVES_HEARD: usize = 262_144;
    /// More tracks than this could be too many to play in time.
    pub const MOST_TRACKS: usize = 16;
    /// 15 minutes at 48,000 samples a second, counting each file once.
    pub const MOST_SOUND: u64 = 43_200_000;
    /// The most samples in a file on the timeline: 10 minutes at 48,000 a second.
    pub const LONGEST_SOUND: u64 = 28_800_000;
    /// The most samples on the timeline: 30 minutes at 48,000 a second, counting each file
    /// once. What instruments play has room of its own: see [`MOST_SOUND`](Self::MOST_SOUND).
    pub const MOST_TIMELINE_SOUND: u64 = 86_400_000;
    /// Counting each file once. The app keeps every one of them open, and a Mac lets it open
    /// only 256 files. This leaves half of them for everything else.
    pub const MOST_SOUND_FILES: usize = 128;
    /// The most recordings of its recorded instruments, which count by themselves: one
    /// instrument can have 88. Two instruments can share some.
    pub const MOST_RECORDINGS: usize = 1_024;
    /// In all of the tracks together.
    pub const MOST_PADS: usize = 256;
    /// Echoes and reverbs, on all of the tracks and pads together, and clouds, halos and smears,
    /// which count as the same. Each one keeps seconds of sound ready, which is megabytes. A
    /// song may hold more, and only these are heard.
    pub const MOST_ECHOES_AND_REVERBS: usize = 128;

    /// As [`Song::default`], but with this track instead of an empty one. For
    /// reading a saved song.
    pub fn with_track(id: TrackId, track: Track) -> Result<Self, EditError> {
        let mut song = Self::default();
        song.tracks.clear();
        (song.next_track, song.next_clip, song.next_device) = (0, 0, 0);
        song.add_track(id, 0, track)?;
        Ok(song)
    }

    pub fn tempo(&self) -> Tempo {
        self.tempo
    }

    /// The volume of the whole song, in decibels, with the limits of a track's volume. 0
    /// leaves the sound as it is.
    pub fn main_volume_db(&self) -> f32 {
        self.main_volume_db
    }

    /// The words of the song, in the order that they are read.
    pub fn words(&self) -> &[WordLine] {
        &self.words
    }

    /// The part that repeats while the song plays.
    pub fn key(&self) -> Option<Key> {
        self.key
    }

    /// The key that a clip is in: its own, or else the song's.
    pub fn key_of(&self, clip: ClipId) -> Option<Key> {
        let own = self.clip(clip).and_then(|clip| clip.own_key());
        own.unwrap_or(self.key)
    }

    pub fn loop_range(&self) -> LoopRange {
        self.loop_range
    }

    /// The loop's length in ticks.
    pub fn loop_length(&self) -> i64 {
        self.loop_range.length
    }

    /// Where the last clip ends, of notes or of sound. 0 without clips.
    pub fn end(&self) -> i64 {
        // The last clip of a track is also the last to end.
        let tracks = || self.tracks.iter().map(|(_, track)| track);
        let notes = tracks().filter_map(|t| Some(t.clips.last()?.1.times.end()));
        let sounds = tracks().filter_map(|t| Some(t.sound_clips.last()?.1.whole_end(self.tempo)));
        notes.chain(sounds).max().unwrap_or(0)
    }

    /// Every track, from top to bottom. There is always at least one.
    pub fn tracks(&self) -> impl Iterator<Item = (TrackId, &Track)> + '_ {
        self.tracks.iter().map(|(id, track)| (*id, track))
    }

    pub fn track(&self, id: TrackId) -> Option<&Track> {
        let mut tracks = self.tracks();
        tracks.find(|(i, _)| *i == id).map(|(_, track)| track)
    }

    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        let (track, place) = self.find_clip(id)?;
        Some(&self.tracks[track].1.clips[place].1)
    }

    /// The first clip of a track, if it has one. For now, it is the only one that the app
    /// shows. All of them are played, and can be recorded into.
    pub fn first_clip(&self, track: TrackId) -> Option<(ClipId, &Clip)> {
        self.track(track)?.clips().next()
    }

    /// How many more notes a clip can take before the song has too many, or too many to play
    /// counting repeats. 0 if there is no such clip.
    pub fn room_in(&self, id: ClipId) -> usize {
        let Some(clip) = self.clip(id) else { return 0 };
        let notes = Self::MOST_NOTES.saturating_sub(self.clip_of.len());
        let heard = (Self::MOST_HEARD as u64).saturating_sub(self.heard());
        notes.min((heard / clip.times.pass_count()) as usize)
    }

    /// The track that a clip is in, of notes or of sound.
    pub fn track_of(&self, clip: ClipId) -> Option<TrackId> {
        let found = self
            .find_clip(clip)
            .or_else(|| self.find_sound_clip(clip))?;
        Some(self.tracks[found.0].0)
    }

    /// What an instrument or effect is set to.
    pub fn sound(&self, id: DeviceId) -> Option<&Sound> {
        let mut sounds = self.tracks().flat_map(|(_, track)| track.sounds());
        sounds.find(|(i, _)| *i == id).map(|(_, sound)| sound)
    }

    /// A pad, wherever it is.
    pub fn pad(&self, id: PadId) -> Option<&Pad> {
        let mut pads = self.tracks().flat_map(|(_, track)| track.pads());
        pads.find(|(i, _)| *i == id).map(|(_, pad)| pad)
    }

    /// The sound that an instrument plays, and which part of it.
    pub fn zone(&self, device: DeviceId) -> Option<&Zone> {
        self.zones()
            .find(|(id, _)| *id == device)
            .map(|(_, zone)| zone)
    }

    /// Every zone, with the instrument that plays it.
    fn zones(&self) -> impl Iterator<Item = (DeviceId, &Zone)> + '_ {
        self.tracks.iter().flat_map(|(_, track)| track.zones())
    }

    /// Every recording of its recorded instruments. Two can be the same.
    pub fn recordings(&self) -> impl Iterator<Item = &Recording> + '_ {
        let all = self.tracks.iter().filter_map(|(_, track)| track.recorded());
        all.flat_map(|recorded| &recorded.recordings)
    }

    /// Every file that the song uses, once.
    pub fn sound_files(&self) -> impl Iterator<Item = &SoundFile> + '_ {
        let mut seen = BTreeSet::new();
        let recordings = self.recordings().map(|recording| &recording.sound);
        let sounds = self.zone_files().chain(recordings);
        let sounds = sounds.chain(self.timeline_files());
        sounds.filter(move |sound| seen.insert(&sound.file))
    }

    /// Every file that a sampler plays, once. They are not recordings.
    pub fn zone_files(&self) -> impl Iterator<Item = &SoundFile> + '_ {
        let mut seen = BTreeSet::new();
        let sounds = self.zones().map(|(_, zone)| &zone.sound);
        sounds.filter(move |sound| seen.insert(&sound.file))
    }

    /// Every row of effects, with what it is the row of.
    pub(crate) fn rows(&self) -> impl Iterator<Item = (Chain, &[(DeviceId, Effect)])> + '_ {
        self.tracks.iter().flat_map(|(id, track)| {
            let pads = track.pads.iter();
            let pads = pads.map(|(id, pad)| (Chain::Pad(*id), &pad.effects[..]));
            std::iter::once((Chain::Track(*id), &track.effects[..])).chain(pads)
        })
    }

    /// An effect, wherever it is.
    pub fn effect(&self, id: DeviceId) -> Option<&Effect> {
        let mut effects = self.rows().flat_map(|(_, row)| row).map(|(id, e)| (*id, e));
        effects.find(|(i, _)| *i == id).map(|(_, effect)| effect)
    }

    /// Every note in every track. Within a clip, they go from the oldest to the
    /// newest.
    pub fn notes(&self) -> impl Iterator<Item = (NoteId, Note)> + '_ {
        let clips = self.tracks.iter().flat_map(|(_, track)| track.clips());
        clips.flat_map(|(_, clip)| clip.notes())
    }

    pub fn note(&self, id: NoteId) -> Option<Note> {
        self.clip(*self.clip_of.get(&id)?)?.note(id)
    }

    /// An id that no track has had.
    pub fn new_track_id(&self) -> TrackId {
        TrackId(self.next_track)
    }

    /// An id that no clip has had.
    pub fn new_clip_id(&self) -> ClipId {
        ClipId(self.next_clip)
    }

    /// An id that no note has had.
    pub fn new_note_id(&self) -> NoteId {
        NoteId(self.next_note)
    }

    /// An id that no instrument or effect has had.
    pub fn new_device_id(&self) -> DeviceId {
        DeviceId(self.next_device)
    }

    /// An id that no pad has had.
    pub fn new_pad_id(&self) -> PadId {
        PadId(self.next_pad)
    }

    /// What a new track is called and looks like, such as "Track 2" in the next
    /// colour.
    pub fn new_track_info(&self) -> TrackInfo {
        let infos = || self.tracks.iter().map(|(_, track)| &track.info);
        let name = (self.tracks.len() + 1..)
            .map(|number| format!("Track {number}"))
            .find(|name| infos().all(|info| info.name != *name))
            .expect("there are more numbers than tracks");
        let next = (self.tracks.len() % usize::from(TrackInfo::COLORS)) as u8;
        let mut colors = (0..TrackInfo::COLORS).map(|i| (next + i) % TrackInfo::COLORS);
        let unused = colors.find(|color| infos().all(|info| info.color != *color));
        TrackInfo {
            name,
            color: unused.unwrap_or(next),
            ..TrackInfo::first()
        }
    }

    /// Makes sure that new things get ids from these on, because a saved song
    /// may once have had more than it has now.
    pub fn start_ids_at(&mut self, track: TrackId, clip: ClipId, note: NoteId, device: DeviceId) {
        self.next_track = self.next_track.max(track.0);
        self.next_clip = self.next_clip.max(clip.0);
        self.next_note = self.next_note.max(note.0);
        self.next_device = self.next_device.max(device.0);
    }

    /// As [`start_ids_at`](Self::start_ids_at), for pads.
    pub fn start_pad_ids_at(&mut self, pad: PadId) {
        self.next_pad = self.next_pad.max(pad.0);
    }

    /// Makes a change, and returns the command that takes it back.
    pub fn apply(&mut self, command: Command) -> Result<Command, EditError> {
        Ok(match command {
            Command::SpliceWords(splice) => Command::SpliceWords(self.splice_words(splice)?),
            Command::AddVersion(track, id, version) => self.add_version(track, id, *version)?,
            Command::RemoveVersion(track, id) => self.remove_version(track, id)?,
            Command::SwitchVersion(track, id) => self.switch_version(track, id)?,
            Command::RenameVersion(track, id, name) => self.rename_version(track, id, name)?,
            Command::SetInput(track, input) => self.set_input(track, *input)?,
            Command::SetSoundClip(id, clip) => self.set_sound_clip(id, *clip)?,
            Command::SetComp(clip, id, comp) => self.set_comp(clip, id, comp.map(|comp| *comp))?,
            Command::Hear(clip, heard) => self.hear(clip, heard)?,
            Command::ChangeTake(clip, id, info) => self.change_take(clip, id, info)?,
            Command::AddTrack(id, place, track) => {
                self.add_track(id, place, *track)?;
                Command::RemoveTrack(id)
            }
            Command::RemoveTrack(id) => {
                let place = self.index_of(id)?;
                if self.tracks.len() == 1 {
                    return Err(EditError::LastTrack);
                }
                let (id, track) = self.tracks.remove(place);
                for (note, _) in track.every_clip().flat_map(|(_, clip)| clip.notes()) {
                    self.clip_of.remove(&note);
                }
                Command::AddTrack(id, place, Box::new(track))
            }
            Command::SetInstrument(track, id, instrument) => {
                let (old, instrument) = self.set_instrument(track, id, *instrument)?;
                Command::SetInstrument(track, old, Box::new(instrument))
            }
            Command::MoveTrack(id, to) => {
                let from = self.index_of(id)?;
                let track = self.tracks.remove(from);
                self.tracks.insert(to.min(self.tracks.len()), track);
                Command::MoveTrack(id, from)
            }
            Command::ChangeTrack(id, info) => {
                let place = self.index_of(id)?;
                let info = info.checked()?;
                let old = std::mem::replace(&mut self.tracks[place].1.info, info);
                Command::ChangeTrack(id, old)
            }
            Command::AddNote(clip_id, id, note) => {
                let clip = self.clip(clip_id).ok_or(EditError::MissingClip)?;
                if self.clip_of.contains_key(&id) {
                    return Err(EditError::IdInUse);
                }
                let next = id.0.checked_add(1).ok_or(EditError::OutOfRange)?;
                clip.check_note(id, &note)?;
                if self.clip_of.len() >= Self::MOST_NOTES {
                    return Err(EditError::TooManyNotes);
                }
                self.check_heard(clip.times.pass_count())?;
                self.clip_mut(clip_id)?.insert(id, note);
                self.clip_of.insert(id, clip_id);
                self.next_note = self.next_note.max(next);
                Command::RemoveNote(id)
            }
            Command::AddMovingNote(clip, id, note, moves) => {
                self.add_moving_note(clip, id, note, *moves)?
            }
            Command::SetNoteMoves(id, kind, points) => self.set_note_moves(id, kind, points)?,
            Command::SwitchNote(id, on) => self.switch_note(id, on)?,
            Command::RemoveNote(id) => {
                let clip = self.clip_with(id)?;
                let (old, moves) = self.clip_mut(clip)?.remove(id);
                self.clip_of.remove(&id);
                let old = old.ok_or(EditError::MissingNote)?;
                match moves {
                    Some(moves) => Command::AddMovingNote(clip, id, old, moves),
                    None => Command::AddNote(clip, id, old),
                }
            }
            Command::ChangeNote(id, note) => {
                let clip = self.clip_with(id)?;
                let clip = self.clip_mut(clip)?;
                clip.check_note(id, &note)?;
                let old = clip.insert(id, note);
                Command::ChangeNote(id, old.ok_or(EditError::MissingNote)?)
            }
            Command::AddClip(track, id, clip) => {
                let track = self.index_of(track)?;
                if self.tracks[track].1.is_sound() {
                    return Err(EditError::NotesOrSound);
                }
                let new = [(id, *clip)];
                let next = self.check_clips(new.iter())?;
                let [(id, clip)] = new;
                self.check_free(track, &clip.times, None)?;
                self.start_ids_at(TrackId(0), next.0, next.1, DeviceId(0));
                self.clip_of
                    .extend(clip.notes().map(|(note, _)| (note, id)));
                self.tracks[track].1.insert_clip(id, clip);
                Command::RemoveClip(id)
            }
            Command::AddSoundClip(track, id, clip) => self.add_sound_clip(track, id, *clip)?,
            Command::ChangeSoundClip(id, track, times) => {
                self.change_sound_clip(id, track, times)?
            }
            Command::RemoveClip(id) => {
                let Some((track, place)) = self.find_clip(id) else {
                    return self.remove_sound_clip(id);
                };
                let (track, from) = &mut self.tracks[track];
                let (id, clip) = from.clips.remove(place);
                for (note, _) in clip.notes() {
                    self.clip_of.remove(&note);
                }
                Command::AddClip(*track, id, Box::new(clip))
            }
            Command::ChangeClip(id, track, times) => {
                let (from, place) = self.find_clip(id).ok_or(EditError::MissingClip)?;
                let to = self.index_of(track)?;
                if self.tracks[to].1.is_sound() {
                    return Err(EditError::NotesOrSound);
                }
                if !times.are_allowed() {
                    return Err(EditError::BadTimes);
                }
                self.check_free(to, &times, Some(id))?;
                let clip = &self.tracks[from].1.clips[place].1;
                let more = clip.note_count() as u64 * times.pass_count();
                self.check_heard(more.saturating_sub(clip.heard()))?;
                let more = clip.move_count() as u64 * times.pass_count();
                self.check_moves(0, more.saturating_sub(clip.moves_heard()))?;
                let more = clip.note_move_count() as u64 * times.pass_count();
                self.check_note_moves(0, more.saturating_sub(clip.note_moves_heard()))?;
                let (id, mut clip) = self.tracks[from].1.clips.remove(place);
                let old = std::mem::replace(&mut clip.times, times);
                self.tracks[to].1.insert_clip(id, clip);
                Command::ChangeClip(id, self.tracks[from].0, old)
            }
            Command::SetMoves(clip, kind, range, new) => self.set_moves(clip, kind, range, &new)?,
            Command::SetTiming(clip, timing) => self.set_timing(clip, timing)?,
            Command::SetKey(key) => Command::SetKey(std::mem::replace(&mut self.key, key)),
            Command::SetPartKey(clip, key) => self.set_part_key(clip, key)?,
            Command::SetTempo(tempo) => {
                Command::SetTempo(std::mem::replace(&mut self.tempo, tempo))
            }
            Command::SetSwing(swing) => self.set_swing(swing)?,
            Command::SetMainVolume(volume_db) => {
                let new = track::checked_volume(volume_db).ok_or(EditError::BadVolume)?;
                Command::SetMainVolume(std::mem::replace(&mut self.main_volume_db, new))
            }
            Command::SetLoop(range) => {
                if !range.is_allowed() {
                    return Err(EditError::BadTimes);
                }
                Command::SetLoop(std::mem::replace(&mut self.loop_range, range))
            }
            Command::AddEffect(chain, id, place, effect) => {
                self.row_mut(chain)?;
                if self.sound(id).is_some() {
                    return Err(EditError::IdInUse);
                }
                let next = id.0.checked_add(1).ok_or(EditError::OutOfRange)?;
                effect.check()?;
                let row = self.row_mut(chain)?;
                if row.len() >= Track::MOST_EFFECTS {
                    return Err(EditError::TooManyEffects);
                }
                row.insert(place.min(row.len()), (id, *effect));
                self.next_device = self.next_device.max(next);
                Command::RemoveEffect(id)
            }
            Command::RemoveEffect(id) => {
                let (chain, place) = self.find_effect(id)?;
                let (id, effect) = self.row_mut(chain)?.remove(place);
                Command::AddEffect(chain, id, place, Box::new(effect))
            }
            Command::MoveEffect(id, to) => {
                let (chain, from) = self.find_effect(id)?;
                let row = self.row_mut(chain)?;
                let effect = row.remove(from);
                row.insert(to.min(row.len()), effect);
                Command::MoveEffect(id, from)
            }
            Command::SwitchEffect(id, on) => {
                let (chain, place) = self.find_effect(id)?;
                let effect = &mut self.row_mut(chain)?[place].1;
                Command::SwitchEffect(id, std::mem::replace(&mut effect.on, on))
            }
            Command::SetControl(device, id, value) => {
                let old = self.sound_mut(device)?.set_control(id, value)?;
                Command::SetControl(device, id, old)
            }
            Command::SetPreset(device, preset) => {
                Command::SetPreset(device, self.sound_mut(device)?.set_preset(preset))
            }
            Command::SetZone(device, zone) => {
                self.zone_mut(device)?;
                if let Some(zone) = &zone {
                    zone.check()?;
                    // Its track may have recordings as well, and keeps them.
                    let mut tracks = self.tracks.iter().map(|(_, track)| track);
                    let track = tracks.find(|track| track.instrument_id == device);
                    let kept = track.and_then(|track| track.recorded.as_deref());
                    self.check_sounds([&**zone], kept, Some(device))?;
                }
                let old = self.zone_mut(device)?;
                let old = std::mem::replace(old, zone.map(|zone| *zone));
                Command::SetZone(device, old.map(Box::new))
            }
            Command::AddPad(track, id, pad) => {
                self.add_pad(track, id, *pad)?;
                Command::RemovePad(id)
            }
            Command::RemovePad(id) => {
                let (track, place) = self.find_pad(id)?;
                let (track, from) = &mut self.tracks[track];
                let (_, mut pad) = from.pads.remove(place);
                for (other, rest) in &mut from.pads {
                    if rest.info.cut_by.remove(&id) {
                        pad.cuts.insert(*other);
                    }
                }
                Command::AddPad(*track, id, Box::new(pad))
            }
            Command::ChangePad(id, info) => {
                let (track, place) = self.find_pad(id)?;
                let info = info.checked()?;
                let pads = &self.tracks[track].1.pads;
                let mut others = pads.iter().filter(|(other, _)| *other != id);
                if others.any(|(_, pad)| pad.info.note == info.note) {
                    return Err(EditError::NoteTaken);
                }
                let there = |cut: &PadId| *cut != id && pads.iter().any(|(id, _)| id == cut);
                if !info.cut_by.iter().all(there) {
                    return Err(EditError::BadPad);
                }
                let pads = &mut self.tracks[track].1.pads;
                let old = std::mem::replace(&mut pads[place].1.info, info);
                pads.sort_by_key(|(_, pad)| pad.info.note);
                Command::ChangePad(id, old)
            }
        })
    }

    /// Returns the change that takes this one back.
    fn splice_words(&mut self, splice: words::Splice) -> Result<words::Splice, EditError> {
        let words::Splice { at, remove, insert } = splice;
        let end = at
            .checked_add(remove)
            .filter(|end| *end <= self.words.len());
        let end = end.ok_or(EditError::BadWords)?;
        let length = self.words.len() - remove;
        let fits = insert.len() <= WordLine::MOST.saturating_sub(length);
        if !fits || !insert.iter().all(WordLine::is_allowed) {
            return Err(EditError::BadWords);
        }
        let added = insert.len();
        let removed = Arc::make_mut(&mut self.words).splice(at..end, insert);
        Ok(words::Splice {
            at,
            remove: added,
            insert: removed.collect(),
        })
    }

    fn add_track(&mut self, id: TrackId, place: usize, mut track: Track) -> Result<(), EditError> {
        if self.track(id).is_some() {
            return Err(EditError::IdInUse);
        }
        let next = |id: u64| id.checked_add(1).ok_or(EditError::OutOfRange);
        let next_track = next(id.0)?;
        let mut devices = BTreeSet::new();
        let mut next_device = 0;
        for (device, _) in track.sounds() {
            if self.sound(device).is_some() || !devices.insert(device) {
                return Err(EditError::IdInUse);
            }
            next_device = next_device.max(next(device.0)?);
        }
        track.info = track.info.checked()?;
        if !track::is_good_kind(&track.kind) {
            return Err(EditError::BadDevice);
        }
        track.check_kind()?;
        track.check_input()?;
        for (_, effect) in &track.effects {
            effect.check()?;
        }
        if track.effects.len() > Track::MOST_EFFECTS {
            return Err(EditError::TooManyEffects);
        }
        if let Some(zone) = &track.zone {
            zone.check()?;
        }
        if let Some(recorded) = &track.recorded {
            recorded.check()?;
        }
        let next_pad = self.check_pads(&mut track)?;
        let zones = track.zones().map(|(_, zone)| zone);
        self.check_sounds(zones, track.recorded().map(|all| &**all), None)?;
        if self.tracks.len() >= Self::MOST_TRACKS {
            return Err(EditError::TooManyTracks);
        }
        let (next_clip, next_note) = self.check_clips(track.every_clip())?;
        // Only one of these has any, so they cannot have an id in common.
        let next_sound = self.check_sound_clips(track.every_sound_clip(), None)?;
        version::check_order(&track.clips, &track.sound_clips)?;
        self.start_ids_at(
            TrackId(next_track),
            next_clip.max(next_sound),
            next_note,
            DeviceId(next_device),
        );
        for (id, clip) in track.every_clip() {
            self.clip_of
                .extend(clip.notes().map(|(note, _)| (note, *id)));
        }
        self.start_pad_ids_at(next_pad);
        self.tracks
            .insert(place.min(self.tracks.len()), (id, track));
        Ok(())
    }

    /// Returns the instrument that the track had, and its id.
    fn set_instrument(
        &mut self,
        track: TrackId,
        id: DeviceId,
        new: Instrument,
    ) -> Result<(DeviceId, Instrument), EditError> {
        let place = self.index_of(track)?;
        if self.sound(id).is_some() {
            return Err(EditError::IdInUse);
        }
        let next = id.0.checked_add(1).ok_or(EditError::OutOfRange)?;
        if !track::is_good_kind(&new.kind) {
            return Err(EditError::BadDevice);
        }
        let track = &self.tracks[place].1;
        if track.is_sound() || new.kind == Track::SOUND {
            return Err(EditError::NotesOrSound);
        }
        // Only a drum rack has pads, and they must not be lost.
        if !track.pads.is_empty() && new.kind != Track::RACK {
            return Err(EditError::BadPad);
        }
        if let Some(zone) = &new.zone {
            zone.check()?;
        }
        if let Some(recorded) = &new.recorded {
            recorded.check()?;
        }
        let old = Some(track.instrument_id);
        self.check_sounds(&new.zone, new.recorded.as_deref(), old)?;
        self.next_device = self.next_device.max(next);
        let track = &mut self.tracks[place].1;
        let old = Instrument {
            kind: std::mem::replace(&mut track.kind, new.kind),
            sound: std::mem::replace(&mut track.sound, new.sound),
            zone: std::mem::replace(&mut track.zone, new.zone),
            recorded: std::mem::replace(&mut track.recorded, new.recorded),
        };
        Ok((std::mem::replace(&mut track.instrument_id, id), old))
    }

    /// Whether the pads of a track that is joining could all be in the song. Returns the id
    /// that the next pad may have.
    fn check_pads(&self, track: &mut Track) -> Result<PadId, EditError> {
        if track.pads.is_empty() {
            return Ok(PadId(0));
        }
        if track.kind != Track::RACK {
            return Err(EditError::BadPad);
        }
        let count: usize = self.tracks.iter().map(|(_, t)| t.pads.len()).sum();
        if track.pads.len() > Track::MOST_PADS || count + track.pads.len() > Self::MOST_PADS {
            return Err(EditError::TooManyPads);
        }
        let (mut ids, mut notes) = (BTreeSet::new(), BTreeSet::new());
        let mut next = 0;
        for (id, pad) in &mut track.pads {
            if self.pad(*id).is_some() || !ids.insert(*id) {
                return Err(EditError::IdInUse);
            }
            next = next.max(id.0.checked_add(1).ok_or(EditError::OutOfRange)?);
            pad.check()?;
            if !notes.insert(pad.info.note) {
                return Err(EditError::NoteTaken);
            }
            // Only a pad that joins on its own can have these.
            if !pad.cuts.is_empty() {
                return Err(EditError::BadPad);
            }
        }
        let fits = |(id, pad): &(PadId, Pad)| {
            let cut_by = &pad.info.cut_by;
            cut_by.iter().all(|cut| cut != id && ids.contains(cut))
        };
        if !track.pads.iter().all(fits) {
            return Err(EditError::BadPad);
        }
        Ok(PadId(next))
    }

    fn add_pad(&mut self, track: TrackId, id: PadId, mut pad: Pad) -> Result<(), EditError> {
        let place = self.index_of(track)?;
        let rack = &self.tracks[place].1;
        if rack.kind != Track::RACK {
            return Err(EditError::BadPad);
        }
        if self.pad(id).is_some() {
            return Err(EditError::IdInUse);
        }
        let next = |id: u64| id.checked_add(1).ok_or(EditError::OutOfRange);
        let next_pad = next(id.0)?;
        let mut devices = BTreeSet::new();
        let mut next_device = 0;
        for (device, _) in pad.sounds() {
            if self.sound(device).is_some() || !devices.insert(device) {
                return Err(EditError::IdInUse);
            }
            next_device = next_device.max(next(device.0)?);
        }
        pad.check()?;
        let count: usize = self.tracks.iter().map(|(_, t)| t.pads.len()).sum();
        if rack.pads.len() >= Track::MOST_PADS || count >= Self::MOST_PADS {
            return Err(EditError::TooManyPads);
        }
        if rack.pads.iter().any(|(_, o)| o.info.note == pad.info.note) {
            return Err(EditError::NoteTaken);
        }
        // Itself is not in the track yet, so it cannot be named.
        let there = |cut: &PadId| rack.pads.iter().any(|(id, _)| id == cut);
        if !pad.info.cut_by.iter().chain(&pad.cuts).all(there) {
            return Err(EditError::BadPad);
        }
        self.check_sounds(pad.zone(), None, None)?;
        let cuts = std::mem::take(&mut pad.cuts);
        let pads = &mut self.tracks[place].1.pads;
        for (other, rest) in pads.iter_mut() {
            if cuts.contains(other) {
                rest.info.cut_by.insert(id);
            }
        }
        let at = pads.partition_point(|(_, o)| o.info.note < pad.info.note);
        pads.insert(at, (id, pad));
        self.start_pad_ids_at(PadId(next_pad));
        self.next_device = self.next_device.max(next_device);
        Ok(())
    }

    /// Where a pad's track is in the list, and where the pad is in that track.
    fn find_pad(&self, id: PadId) -> Result<(usize, usize), EditError> {
        let mut tracks = self.tracks.iter().enumerate();
        let found = tracks.find_map(|(i, (_, track))| {
            let place = track.pads.iter().position(|(pad, _)| *pad == id)?;
            Some((i, place))
        });
        found.ok_or(EditError::MissingPad)
    }

    fn row_mut(&mut self, chain: Chain) -> Result<&mut Vec<(DeviceId, Effect)>, EditError> {
        Ok(match chain {
            Chain::Track(id) => {
                let place = self.index_of(id)?;
                &mut self.tracks[place].1.effects
            }
            Chain::Pad(id) => {
                let (track, place) = self.find_pad(id)?;
                &mut self.tracks[track].1.pads[place].1.effects
            }
        })
    }

    /// Whether these clips could all join the song, wherever they are. Returns the ids
    /// that the next clip and note may have.
    fn check_clips<'a>(
        &self,
        clips: impl Iterator<Item = &'a (ClipId, Clip)> + Clone,
    ) -> Result<(ClipId, NoteId), EditError> {
        if self.clip_count() + clips.clone().count() > Self::MOST_CLIPS {
            return Err(EditError::TooManyClips);
        }
        let mut clip_ids: BTreeSet<_> = self.clip_ids().collect();
        let mut note_ids = BTreeSet::new();
        let (mut next_clip, mut next_note) = (0, 0);
        let next = |id: u64| id.checked_add(1).ok_or(EditError::OutOfRange);
        for (id, clip) in clips.clone() {
            if !clip_ids.insert(*id) {
                return Err(EditError::IdInUse);
            }
            next_clip = next_clip.max(next(id.0)?);
            clip.check()?;
            for (id, _) in clip.notes() {
                if self.clip_of.contains_key(&id) || !note_ids.insert(id) {
                    return Err(EditError::IdInUse);
                }
                next_note = next_note.max(next(id.0)?);
            }
        }
        if self.clip_of.len() + note_ids.len() > Self::MOST_NOTES {
            return Err(EditError::TooManyNotes);
        }
        self.check_heard(clips.clone().map(|(_, clip)| clip.heard()).sum())?;
        self.check_moves(
            clips.clone().map(|(_, clip)| clip.move_count()).sum(),
            clips.clone().map(|(_, clip)| clip.moves_heard()).sum(),
        )?;
        self.check_note_moves(
            clips.clone().map(|(_, clip)| clip.note_move_count()).sum(),
            clips.clone().map(|(_, clip)| clip.note_moves_heard()).sum(),
        )?;
        Ok((ClipId(next_clip), NoteId(next_note)))
    }

    /// Whether the song has room for the sounds of these zones, and for a recorded instrument.
    /// What one instrument has now can be left out.
    fn check_sounds<'a>(
        &'a self,
        new: impl IntoIterator<Item = &'a Zone>,
        recorded: Option<&'a Recorded>,
        except: Option<DeviceId>,
    ) -> Result<(), EditError> {
        let mut new = new.into_iter().peekable();
        if new.peek().is_none() && recorded.is_none() {
            return Ok(());
        }
        let others = self.zones().filter(|(id, _)| Some(*id) != except);
        let zones = others.map(|(_, zone)| zone).chain(new);
        let tracks = self.tracks.iter().map(|(_, track)| track);
        let others = tracks.filter(|track| Some(track.instrument_id) != except);
        let recorded = others.filter_map(|t| t.recorded.as_deref()).chain(recorded);
        let recordings = recorded.flat_map(|recorded| &recorded.recordings);
        let timeline = self.timeline_files();
        zone::check_total(zones.map(|zone| &zone.sound), recordings, timeline)
    }

    /// The zone of an instrument, wherever it is.
    fn zone_mut(&mut self, device: DeviceId) -> Result<&mut Option<Zone>, EditError> {
        // A sound track has no instrument.
        let tracks = self.tracks.iter_mut().map(|(_, track)| track);
        let mut found = tracks.filter(|t| !t.is_sound()).flat_map(|track| {
            let pads = track.pads.iter_mut();
            let pads = pads.map(|(_, pad)| (pad.instrument_id, &mut pad.zone));
            std::iter::once((track.instrument_id, &mut track.zone)).chain(pads)
        });
        let found = found.find(|(id, _)| *id == device);
        found.map(|(_, zone)| zone).ok_or(EditError::MissingDevice)
    }

    /// Whether the song could play this many more notes, counting repeats.
    fn check_heard(&self, more: u64) -> Result<(), EditError> {
        if self.heard() + more > Self::MOST_HEARD as u64 {
            return Err(EditError::TooMuchToPlay);
        }
        Ok(())
    }

    fn heard(&self) -> u64 {
        self.all_clips().map(|(_, clip)| clip.heard()).sum()
    }

    /// Whether a track has room for a clip here. One clip can be left out.
    fn check_free(
        &self,
        track: usize,
        times: &ClipTimes,
        except: Option<ClipId>,
    ) -> Result<(), EditError> {
        let mut clips = self.tracks[track].1.clips.iter();
        if clips.any(|(id, clip)| Some(*id) != except && clip.times.overlap(times)) {
            return Err(EditError::ClipOverlap);
        }
        Ok(())
    }

    /// Those of every version of every track.
    fn all_clips(&self) -> impl Iterator<Item = &(ClipId, Clip)> + '_ {
        let tracks = self.tracks.iter();
        tracks.flat_map(|(_, track)| track.every_clip())
    }

    /// Where a track is in the list.
    fn index_of(&self, id: TrackId) -> Result<usize, EditError> {
        let place = self.tracks.iter().position(|(i, _)| *i == id);
        place.ok_or(EditError::MissingTrack)
    }

    /// Where a clip's track is in the list, and where the clip is in that track.
    fn find_clip(&self, id: ClipId) -> Option<(usize, usize)> {
        let mut tracks = self.tracks.iter().enumerate();
        tracks.find_map(|(i, (_, track))| {
            let place = track.clips.iter().position(|(clip, _)| *clip == id)?;
            Some((i, place))
        })
    }

    fn clip_mut(&mut self, id: ClipId) -> Result<&mut Clip, EditError> {
        let (track, place) = self.find_clip(id).ok_or(EditError::MissingClip)?;
        Ok(&mut self.tracks[track].1.clips[place].1)
    }

    /// The row that an effect is in, and where in it.
    fn find_effect(&self, id: DeviceId) -> Result<(Chain, usize), EditError> {
        let found = self.rows().find_map(|(chain, row)| {
            let place = row.iter().position(|(effect, _)| *effect == id)?;
            Some((chain, place))
        });
        found.ok_or(EditError::MissingDevice)
    }

    fn sound_mut(&mut self, id: DeviceId) -> Result<&mut Sound, EditError> {
        if let Ok((chain, place)) = self.find_effect(id) {
            return Ok(&mut self.row_mut(chain)?[place].1.sound);
        }
        for (_, track) in &mut self.tracks {
            if track.instrument_id == id && !track.is_sound() {
                return Ok(&mut track.sound);
            }
            if let Some((_, pad)) = track.pads.iter_mut().find(|(_, p)| p.instrument_id == id) {
                return Ok(&mut pad.sound);
            }
        }
        Err(EditError::MissingDevice)
    }

    /// The clip that this note is in.
    fn clip_with(&self, note: NoteId) -> Result<ClipId, EditError> {
        let clip = self.clip_of.get(&note).copied();
        // It can be in a version that does not play.
        let clip = clip.filter(|clip| self.find_clip(*clip).is_some());
        clip.ok_or(EditError::MissingNote)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use fq_time::grid::GridSize;

    use super::*;

    const STEP: i64 = fq_time::TICKS_PER_SIXTEENTH;
    /// The clip in the first track.
    pub const CLIP: ClipId = ClipId(0);
    /// The instrument of the first track.
    const SYNTH: DeviceId = DeviceId(0);
    const CUTOFF: ControlId = ControlId(30);

    pub fn note(pitch: u8, start: i64, length: i64) -> Note {
        Note {
            pitch,
            start: start * STEP,
            length: length * STEP,
            velocity: 100,
        }
    }

    fn add(song: &mut Song, note: Note) -> Result<NoteId, EditError> {
        let id = song.new_note_id();
        song.apply(Command::AddNote(CLIP, id, note)).map(|_| id)
    }

    fn two_bars() -> Clip {
        Clip::new(ClipTimes::new(0, fq_time::bar_start(2)))
    }

    /// The same numbers every time, each below the limit that is asked for.
    pub fn random_numbers(mut random: u64) -> impl FnMut(u64) -> u64 {
        move |limit| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        }
    }

    #[test]
    fn each_command_returns_its_opposite() {
        let mut song = Song::default();
        let (id, first, second) = (song.new_note_id(), note(60, 0, 1), note(62, 4, 2));
        let slow = Tempo::new(60.0).unwrap();
        for (command, opposite) in [
            (Command::AddNote(CLIP, id, first), Command::RemoveNote(id)),
            (
                Command::ChangeNote(id, second),
                Command::ChangeNote(id, first),
            ),
            (Command::RemoveNote(id), Command::AddNote(CLIP, id, second)),
            (Command::SetTempo(slow), Command::SetTempo(song.tempo())),
            (Command::SetMainVolume(-3.0), Command::SetMainVolume(0.0)),
            (Command::SetMainVolume(-0.0), Command::SetMainVolume(-3.0)),
            (
                Command::SetControl(SYNTH, CUTOFF, Some(800.0)),
                Command::SetControl(SYNTH, CUTOFF, None),
            ),
            (
                Command::SetControl(SYNTH, CUTOFF, None),
                Command::SetControl(SYNTH, CUTOFF, Some(800.0)),
            ),
            (
                Command::SetPreset(SYNTH, Some(PresetId(2))),
                Command::SetPreset(SYNTH, None),
            ),
        ] {
            assert_eq!(song.apply(command), Ok(opposite));
        }
        assert_eq!(song.tempo(), slow);
        // Equal songs are saved alike.
        assert!(song.main_volume_db().is_sign_positive());
    }

    #[test]
    fn a_main_volume_that_is_not_allowed_changes_nothing() {
        let mut song = Song::default();
        song.apply(Command::SetMainVolume(-3.0)).unwrap();
        let before = song.clone();
        for bad in [
            TrackInfo::SILENT_DB - 0.1,
            TrackInfo::LOUDEST_DB + 0.1,
            f32::NAN,
            f32::INFINITY,
        ] {
            let refused = song.apply(Command::SetMainVolume(bad));
            assert_eq!(refused, Err(EditError::BadVolume), "{bad}");
        }
        assert_eq!(song, before);
        // It is part of what the song contains.
        song.apply(Command::SetMainVolume(-4.0)).unwrap();
        assert_ne!(song, before);
    }

    #[test]
    fn ids_are_never_reused() {
        let mut song = Song::default();
        let id = add(&mut song, note(60, 0, 1)).unwrap();
        song.apply(Command::RemoveNote(id)).unwrap();
        assert_ne!(song.new_note_id(), id);
        // Undo puts the note back under the id it had.
        song.apply(Command::AddNote(CLIP, id, note(60, 0, 1)))
            .unwrap();
        assert_eq!(song.note(id), Some(note(60, 0, 1)));
    }

    #[test]
    fn a_saved_song_keeps_its_ids() {
        let mut song = Song::default();
        let id = NoteId::new(7);
        assert_eq!(id.number(), 7);
        song.apply(Command::AddNote(CLIP, id, note(60, 0, 1)))
            .unwrap();
        assert_eq!(song.new_note_id(), NoteId::new(8));
        for (next, note) in [(9, 20), (5, 10)] {
            song.start_ids_at(
                TrackId(next),
                ClipId(next + 1),
                NoteId(note),
                DeviceId(next + 2),
            );
        }
        assert_eq!(song.new_note_id(), NoteId::new(20));
        assert_eq!(
            (song.new_track_id(), song.new_clip_id()),
            (TrackId(9), ClipId(10))
        );
        assert_eq!(song.new_device_id(), DeviceId(11));
        // There would be no id left for the next note.
        let last = Command::AddNote(CLIP, NoteId::new(u64::MAX), note(62, 0, 1));
        assert_eq!(song.apply(last), Err(EditError::OutOfRange));
    }

    #[test]
    fn notes_of_one_pitch_cannot_overlap() {
        let mut song = Song::default();
        let id = add(&mut song, note(60, 4, 4)).unwrap();
        for blocked in [
            note(60, 4, 4),
            note(60, 3, 2),
            note(60, 7, 1),
            note(60, 0, 32),
        ] {
            assert_eq!(add(&mut song, blocked), Err(EditError::Overlap));
        }
        // Touching is fine, and so is another pitch.
        let after = add(&mut song, note(60, 8, 1)).unwrap();
        add(&mut song, note(60, 3, 1)).unwrap();
        add(&mut song, note(61, 4, 4)).unwrap();
        // A note does not get in its own way, but others still do.
        let shorter = Command::ChangeNote(id, note(60, 5, 2));
        assert!(song.apply(shorter).is_ok());
        let onto = Command::ChangeNote(after, note(60, 6, 1));
        assert_eq!(song.apply(onto), Err(EditError::Overlap));
    }

    #[test]
    fn bad_commands_change_nothing() {
        let mut song = Song::default();
        let id = add(&mut song, note(60, 0, 1)).unwrap();
        let before = song.clone();
        let silent = Note {
            velocity: 0,
            ..note(60, 2, 1)
        };
        let huge = Note {
            length: i64::MAX,
            ..note(60, 2, 1)
        };
        for bad in [
            note(128, 2, 1),
            note(60, -1, 1),
            note(60, 2, 0),
            note(60, 2, -1),
            note(60, 15_999, 2),
            silent,
            huge,
        ] {
            assert_eq!(add(&mut song, bad), Err(EditError::OutOfRange), "{bad:?}");
            let change = Command::ChangeNote(id, bad);
            assert_eq!(song.apply(change), Err(EditError::OutOfRange), "{bad:?}");
        }
        let missing = song.new_note_id();
        for (command, error) in [
            (Command::RemoveNote(missing), EditError::MissingNote),
            (
                Command::ChangeNote(missing, note(70, 0, 1)),
                EditError::MissingNote,
            ),
            (
                Command::AddNote(CLIP, id, note(70, 0, 1)),
                EditError::IdInUse,
            ),
        ] {
            assert_eq!(song.apply(command), Err(error));
        }
        assert_eq!(song, before);
    }

    #[test]
    fn a_full_song_refuses_more_notes() {
        let mut song = Song::default();
        let short = |i: i64| Note {
            pitch: (i % 128) as u8,
            start: i / 128,
            length: 1,
            velocity: 100,
        };
        for i in 0..Song::MOST_NOTES as i64 {
            add(&mut song, short(i)).unwrap();
        }
        let one_more = short(Song::MOST_NOTES as i64);
        assert_eq!(add(&mut song, one_more), Err(EditError::TooManyNotes));
        // Removing a note makes room, and undo can still put it back.
        let (first, _) = song.notes().next().unwrap();
        let undo = song.apply(Command::RemoveNote(first)).unwrap();
        song.apply(undo).unwrap();
        assert_eq!(song.notes().count(), Song::MOST_NOTES);
    }

    fn track(song: &Song) -> Box<Track> {
        let track = Track::new(song.new_track_info(), song.new_device_id());
        Box::new(track.with_clip(song.new_clip_id(), two_bars()))
    }

    /// Adds a track with an empty clip at the end.
    pub fn add_track(song: &mut Song) -> (TrackId, ClipId) {
        let (id, clip) = (song.new_track_id(), song.new_clip_id());
        let command = Command::AddTrack(id, usize::MAX, track(song));
        assert_eq!(song.apply(command), Ok(Command::RemoveTrack(id)));
        (id, clip)
    }

    fn info(song: &Song, id: TrackId) -> TrackInfo {
        song.track(id).unwrap().info().clone()
    }

    fn names(song: &Song) -> Vec<&str> {
        let infos = song.tracks().map(|(_, track)| track.info());
        infos.map(|info| info.name.as_str()).collect()
    }

    #[test]
    fn a_new_song_has_one_empty_track() {
        let song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        assert_eq!((id, names(&song)), (TrackId(0), vec!["Track 1"]));
        let info = track.info();
        assert_eq!((info.color, info.volume_db, info.muted), (0, 0.0, false));
        assert_eq!((info.pan, song.main_volume_db()), (0.0, 0.0));
        let clips: Vec<_> = track.clips().collect();
        assert_eq!(clips, [(ClipId(0), &two_bars())]);
        let (start, length) = (0, fq_time::bar_start(2));
        let on = true;
        assert_eq!(song.loop_range(), LoopRange { start, length, on });
        assert_eq!((song.loop_length(), song.end()), (length, length));
    }

    #[test]
    fn removing_a_track_can_be_undone() {
        let mut song = Song::default();
        let (bass, clip) = (song.new_track_id(), song.new_clip_id());
        let synth = song.new_device_id();
        song.apply(Command::AddTrack(bass, 0, track(&song)))
            .unwrap();
        song.apply(Command::SetControl(synth, CUTOFF, Some(800.0)))
            .unwrap();
        let id = song.new_note_id();
        song.apply(Command::AddNote(clip, id, note(40, 0, 4)))
            .unwrap();
        let quiet = TrackInfo {
            name: "Bass".into(),
            volume_db: -6.5,
            muted: true,
            ..info(&song, bass)
        };
        song.apply(Command::ChangeTrack(bass, quiet)).unwrap();
        let before = song.clone();

        let undo = song.apply(Command::RemoveTrack(bass)).unwrap();
        assert_eq!(song.note(id), None);
        let only = song.tracks().next().unwrap().0;
        let refused = song.apply(Command::RemoveTrack(only));
        assert_eq!(refused, Err(EditError::LastTrack));

        song.apply(undo).unwrap();
        assert_eq!(song, before);
        assert_eq!(names(&song), ["Bass", "Track 1"]);
        assert_ne!(song.new_track_id(), bass);
        assert_ne!(song.new_clip_id(), clip);
        assert_eq!(song.sound(synth).unwrap().control(CUTOFF), Some(800.0));
        assert_ne!(song.new_device_id(), synth);
    }

    #[test]
    fn each_track_has_its_own_sound() {
        let mut song = Song::default();
        let second = song.new_device_id();
        add_track(&mut song);
        let before = song.clone();
        let undo = song.apply(Command::SetControl(second, CUTOFF, Some(800.0)));
        assert_ne!(song, before, "a song with another sound is not the same");
        assert_eq!(song.sound(SYNTH), Some(&Sound::default()));
        assert_eq!(song.sound(second).unwrap().control(CUTOFF), Some(800.0));
        song.apply(undo.unwrap()).unwrap();
        assert_eq!(song, before);
        song.apply(Command::SetPreset(second, Some(PresetId(2))))
            .unwrap();
        assert_ne!(song, before, "nor is one with another preset");
    }

    #[test]
    fn each_track_command_returns_its_opposite() {
        let mut song = Song::default();
        let first = TrackId(0);
        let (second, _) = add_track(&mut song);
        let (third, _) = add_track(&mut song);
        let order = |song: &Song| song.tracks().map(|(id, _)| id).collect::<Vec<_>>();
        for (to, expected) in [
            (2, [second, third, first]),
            (0, [first, second, third]),
            (1, [second, first, third]),
            (99, [second, third, first]),
        ] {
            let before = song.clone();
            let undo = song.apply(Command::MoveTrack(first, to)).unwrap();
            assert_eq!(order(&song), expected);
            let after = song.clone();
            song.apply(undo).unwrap();
            assert_eq!(song, before);
            song = after;
        }
        let old = info(&song, second);
        let loud = TrackInfo {
            volume_db: TrackInfo::LOUDEST_DB,
            ..old.clone()
        };
        let undo = song.apply(Command::ChangeTrack(second, loud.clone()));
        assert_eq!(undo, Ok(Command::ChangeTrack(second, old)));
        assert_eq!(info(&song, second), loud);
    }

    #[test]
    fn notes_stay_in_their_own_tracks() {
        let mut song = Song::default();
        let (_, clip) = add_track(&mut song);
        let first = add(&mut song, note(60, 0, 4)).unwrap();
        // The same note in another track is not in the way.
        let id = song.new_note_id();
        song.apply(Command::AddNote(clip, id, note(60, 2, 4)))
            .unwrap();
        let notes = |song: &Song, clip| song.clip(clip).unwrap().notes().collect::<Vec<_>>();
        assert_eq!(notes(&song, CLIP), [(first, note(60, 0, 4))]);
        assert_eq!(notes(&song, clip), [(id, note(60, 2, 4))]);
        assert_eq!(song.notes().count(), 2);
        song.apply(Command::ChangeNote(id, note(60, 0, 1))).unwrap();
        assert_eq!(notes(&song, clip), [(id, note(60, 0, 1))]);
        // Ids are shared by the whole song.
        let same = Command::AddNote(CLIP, id, note(70, 0, 1));
        assert_eq!(song.apply(same), Err(EditError::IdInUse));
        let undo = song.apply(Command::RemoveNote(id)).unwrap();
        assert_eq!(undo, Command::AddNote(clip, id, note(60, 0, 1)));
        assert_eq!(notes(&song, CLIP).len(), 1);
    }

    #[test]
    fn new_tracks_have_a_name_and_colour_of_their_own() {
        let mut song = Song::default();
        while song.tracks().count() < Song::MOST_TRACKS {
            add_track(&mut song);
        }
        assert_eq!(names(&song)[14..], ["Track 15", "Track 16"]);
        let mut colors: Vec<_> = song.tracks().map(|(_, t)| t.info().color).collect();
        assert_eq!(colors[..9], [0, 1, 2, 3, 4, 5, 6, 7, 0]);
        colors.sort();
        assert_eq!(colors[..3], [0, 0, 1], "each is used twice");
        let one_more = Command::AddTrack(song.new_track_id(), 0, track(&song));
        assert_eq!(song.apply(one_more), Err(EditError::TooManyTracks));

        let mut song = Song::default();
        let (second, _) = add_track(&mut song);
        add_track(&mut song);
        song.apply(Command::RemoveTrack(second)).unwrap();
        let new = song.new_track_info();
        assert_eq!((new.name.as_str(), new.color), ("Track 4", 3));
    }

    #[test]
    fn bad_track_commands_change_nothing() {
        let mut song = Song::default();
        let first = TrackId(0);
        let (second, clip) = add_track(&mut song);
        let id = song.new_note_id();
        song.apply(Command::AddNote(clip, id, note(60, 0, 1)))
            .unwrap();
        let before = song.clone();
        let good = info(&song, first);
        let named = |name: &str| TrackInfo {
            name: name.into(),
            ..good.clone()
        };
        let volume = |volume_db| TrackInfo {
            volume_db,
            ..good.clone()
        };
        let pan = |pan| TrackInfo {
            pan,
            ..good.clone()
        };
        let color = TrackInfo {
            color: TrackInfo::COLORS,
            ..good.clone()
        };
        for bad in [
            named(""),
            named("  "),
            named("two\nlines"),
            named(&"é".repeat(TrackInfo::MOST_NAME + 1)),
            volume(TrackInfo::SILENT_DB - 0.1),
            volume(TrackInfo::LOUDEST_DB + 0.1),
            volume(f32::NAN),
            volume(f32::NEG_INFINITY),
            pan(-1.01),
            pan(1.01),
            pan(f32::NAN),
            color,
        ] {
            let change = Command::ChangeTrack(first, bad.clone());
            assert_eq!(song.apply(change), Err(EditError::BadTrack), "{bad:?}");
            let add = Track::new(bad, song.new_device_id());
            let add = Box::new(add);
            let add = Command::AddTrack(song.new_track_id(), 0, add);
            assert_eq!(song.apply(add), Err(EditError::BadTrack));
        }
        let (new, new_clip, new_note) =
            (song.new_track_id(), song.new_clip_id(), song.new_note_id());
        let new_synth = song.new_device_id();
        let with = |clip, notes: &[(NoteId, Note)]| {
            let filled = two_bars().with_notes(notes.iter().copied());
            Box::new(Track::new(good.clone(), new_synth).with_clip(clip, filled))
        };
        let playing = |synth| Box::new(Track::new(good.clone(), synth));
        let other = NoteId(new_note.0 + 1);
        for (command, error) in [
            (Command::RemoveTrack(new), EditError::MissingTrack),
            (Command::MoveTrack(new, 0), EditError::MissingTrack),
            (
                Command::ChangeTrack(new, good.clone()),
                EditError::MissingTrack,
            ),
            (
                Command::AddNote(new_clip, new_note, note(1, 0, 1)),
                EditError::MissingClip,
            ),
            (
                Command::AddTrack(second, 0, with(new_clip, &[])),
                EditError::IdInUse,
            ),
            (
                Command::AddTrack(new, 0, with(clip, &[])),
                EditError::IdInUse,
            ),
            (
                Command::AddTrack(new, 0, with(new_clip, &[(id, note(1, 0, 1))])),
                EditError::IdInUse,
            ),
            (
                Command::AddTrack(new, 0, with(new_clip, &[(new_note, note(1, 16_000, 1))])),
                EditError::OutOfRange,
            ),
            (
                Command::AddTrack(
                    new,
                    0,
                    with(
                        new_clip,
                        &[(other, note(1, 0, 2)), (new_note, note(1, 1, 2))],
                    ),
                ),
                EditError::Overlap,
            ),
            (
                Command::AddTrack(TrackId(u64::MAX), 0, with(new_clip, &[])),
                EditError::OutOfRange,
            ),
            (
                Command::AddTrack(new, 0, playing(SYNTH)),
                EditError::IdInUse,
            ),
            (
                Command::AddTrack(new, 0, playing(DeviceId(u64::MAX))),
                EditError::OutOfRange,
            ),
            (
                Command::SetControl(new_synth, CUTOFF, Some(1.0)),
                EditError::MissingDevice,
            ),
            (
                Command::SetPreset(new_synth, None),
                EditError::MissingDevice,
            ),
            (
                Command::SetControl(SYNTH, CUTOFF, Some(f32::INFINITY)),
                EditError::NotANumber,
            ),
        ] {
            assert_eq!(song.apply(command.clone()), Err(error), "{command:?}");
        }
        assert_eq!(song, before);
        assert_eq!(
            (song.new_track_id(), song.new_clip_id(), song.new_note_id()),
            (new, new_clip, new_note)
        );
        assert_eq!(song.new_device_id(), new_synth);
    }

    #[test]
    fn a_track_cannot_bring_too_many_notes() {
        let mut song = Song::default();
        let (id, clip) = add_track(&mut song);
        let short = |i: usize| Note {
            pitch: (i % 128) as u8,
            start: (i / 128) as i64,
            length: 1,
            velocity: 100,
        };
        for i in 0..Song::MOST_NOTES {
            let command = Command::AddNote(clip, NoteId(i as u64), short(i));
            song.apply(command).unwrap();
        }
        let undo = song.apply(Command::RemoveTrack(id)).unwrap();
        let extra = add(&mut song, short(0)).unwrap();
        assert_eq!(song.apply(undo.clone()), Err(EditError::TooManyNotes));
        song.apply(Command::RemoveNote(extra)).unwrap();
        song.apply(undo).unwrap();
        assert_eq!(song.notes().count(), Song::MOST_NOTES);
    }

    #[test]
    fn a_volume_or_pan_of_minus_zero_is_zero() {
        let mut song = Song::default();
        let zero = TrackInfo {
            volume_db: -0.0,
            pan: -0.0,
            ..info(&song, TrackId(0))
        };
        song.apply(Command::ChangeTrack(TrackId(0), zero)).unwrap();
        assert!(info(&song, TrackId(0)).volume_db.is_sign_positive());
        assert!(info(&song, TrackId(0)).pan.is_sign_positive());
    }

    fn times_of(song: &Song, track: TrackId) -> Vec<(ClipId, ClipTimes)> {
        let clips = song.track(track).unwrap().clips();
        clips.map(|(id, clip)| (id, clip.times())).collect()
    }

    #[test]
    fn each_clip_command_returns_its_opposite() {
        let mut song = Song::default();
        let first = TrackId(0);
        let (second, _) = add_track(&mut song);
        let bar = fq_time::bar_start(1);
        let id = song.new_clip_id();
        let clip = Clip::new(ClipTimes::new(4 * bar, bar));
        let clip = clip.with_notes([(NoteId(7), note(60, 0, 4))]);
        let moved = ClipTimes::new(2 * bar, 3 * bar);
        let was = clip.times();
        let mut after = clip.clone();
        after.times = moved;
        let range = LoopRange {
            start: bar,
            length: bar,
            on: false,
        };
        for (command, opposite) in [
            (
                Command::AddClip(first, id, Box::new(clip.clone())),
                Command::RemoveClip(id),
            ),
            (
                Command::ChangeClip(id, second, moved),
                Command::ChangeClip(id, first, was),
            ),
            (
                Command::RemoveClip(id),
                Command::AddClip(second, id, Box::new(after)),
            ),
            (Command::SetLoop(range), Command::SetLoop(song.loop_range())),
        ] {
            let before = song.clone();
            assert_eq!(song.apply(command.clone()), Ok(opposite.clone()));
            assert_ne!(song, before);
            let after = song.clone();
            assert_eq!(song.apply(opposite), Ok(command));
            assert_eq!(song, before);
            song = after;
        }
        assert_eq!(song.loop_range(), range);
        // Neither the clip nor its note gives its id to another.
        assert_eq!(song.new_clip_id(), ClipId(id.0 + 1));
        assert_eq!(song.new_note_id(), NoteId(8));
    }

    #[test]
    fn clips_are_in_order_and_can_change_track() {
        let mut song = Song::default();
        let first = TrackId(0);
        let (second, below) = add_track(&mut song);
        let at = |bar| ClipTimes::new(fq_time::bar_start(bar), fq_time::bar_start(1));
        let mut ids = Vec::new();
        for start in [6, 2, 4] {
            ids.push(song.new_clip_id());
            let clip = Box::new(Clip::new(at(start)));
            song.apply(Command::AddClip(first, song.new_clip_id(), clip))
                .unwrap();
        }
        let two_bars = two_bars().times();
        let expected = [
            (CLIP, two_bars),
            (ids[1], at(2)),
            (ids[2], at(4)),
            (ids[0], at(6)),
        ];
        assert_eq!(times_of(&song, first), expected);
        assert_eq!(song.end(), fq_time::bar_start(7));

        song.apply(Command::ChangeClip(ids[1], first, at(5)))
            .unwrap();
        song.apply(Command::ChangeClip(ids[0], second, at(3)))
            .unwrap();
        let expected = [(CLIP, two_bars), (ids[2], at(4)), (ids[1], at(5))];
        assert_eq!(times_of(&song, first), expected);
        assert_eq!(
            times_of(&song, second),
            [(below, two_bars), (ids[0], at(3))]
        );
        assert_eq!(song.track_of(ids[0]), Some(second));
        assert_eq!(song.track_of(song.new_clip_id()), None);

        for id in [CLIP, below, ids[0], ids[1], ids[2]] {
            song.apply(Command::RemoveClip(id)).unwrap();
        }
        assert_eq!(times_of(&song, first), []);
        assert_eq!(song.end(), 0);
    }

    #[test]
    fn bad_clip_commands_change_nothing() {
        let mut song = Song::default();
        let first = TrackId(0);
        let (second, below) = add_track(&mut song);
        let id = add(&mut song, note(60, 0, 1)).unwrap();
        let before = song.clone();
        let (new, new_note) = (song.new_clip_id(), song.new_note_id());
        let bar = fq_time::bar_start(1);
        let free = ClipTimes::new(4 * bar, bar);
        let bad = ClipTimes {
            offset: bar,
            ..free
        };
        let add = |track, id, times, notes: &[(NoteId, Note)]| {
            let clip = Clip::new(times).with_notes(notes.iter().copied());
            Command::AddClip(track, id, Box::new(clip))
        };
        let (new_track, info) = (song.new_track_id(), song.new_track_info());
        let synth = song.new_device_id();
        let with = |clips: &[(ClipId, ClipTimes, Option<NoteId>)]| {
            let mut track = Track::new(info.clone(), synth);
            for (id, times, inside) in clips {
                let notes = inside.map(|id| (id, note(60, 0, 1)));
                track = track.with_clip(*id, Clip::new(*times).with_notes(notes));
            }
            Command::AddTrack(new_track, 0, Box::new(track))
        };
        let other = ClipId(new.0 + 1);
        let last = ClipId(u64::MAX);
        let range = |start, length| {
            Command::SetLoop(LoopRange {
                start,
                length,
                on: true,
            })
        };
        let later = ClipTimes::new(9 * bar, bar);
        let cases = [
            (Command::RemoveClip(new), EditError::MissingClip),
            (
                Command::ChangeClip(new, first, free),
                EditError::MissingClip,
            ),
            (
                Command::ChangeClip(CLIP, song.new_track_id(), free),
                EditError::MissingTrack,
            ),
            (Command::ChangeClip(CLIP, first, bad), EditError::BadTimes),
            (
                Command::ChangeClip(CLIP, second, ClipTimes::new(bar, bar)),
                EditError::ClipOverlap,
            ),
            (
                add(song.new_track_id(), new, free, &[]),
                EditError::MissingTrack,
            ),
            (add(first, below, free, &[]), EditError::IdInUse),
            (add(first, last, free, &[]), EditError::OutOfRange),
            (add(first, new, bad, &[]), EditError::BadTimes),
            (
                add(first, new, ClipTimes::new(bar, bar), &[]),
                EditError::ClipOverlap,
            ),
            (
                add(first, new, free, &[(id, note(60, 0, 1))]),
                EditError::IdInUse,
            ),
            (
                add(first, new, free, &[(new_note, note(60, -1, 1))]),
                EditError::OutOfRange,
            ),
            (
                add(first, new, free, &[(NoteId(u64::MAX), note(60, 0, 1))]),
                EditError::OutOfRange,
            ),
            (
                add(
                    first,
                    new,
                    free,
                    &[(new_note, note(60, 0, 2)), (NoteId(99), note(60, 1, 2))],
                ),
                EditError::Overlap,
            ),
            (
                with(&[(new, free, None), (new, later, None)]),
                EditError::IdInUse,
            ),
            (
                with(&[(new, free, None), (other, free, None)]),
                EditError::ClipOverlap,
            ),
            (
                with(&[(new, free, Some(new_note)), (other, later, Some(new_note))]),
                EditError::IdInUse,
            ),
            (with(&[(new, bad, None)]), EditError::BadTimes),
            (
                with(&[(new, free, None), (last, later, None)]),
                EditError::OutOfRange,
            ),
            (range(-1, bar), EditError::BadTimes),
            (range(0, ClipTimes::SHORTEST - 1), EditError::BadTimes),
            (range(1, Song::LONGEST), EditError::BadTimes),
            (range(i64::MAX, i64::MAX), EditError::BadTimes),
        ];
        for (command, error) in cases {
            assert_eq!(song.apply(command.clone()), Err(error), "{command:?}");
            assert_eq!(song, before);
        }
        assert_eq!((song.new_clip_id(), song.new_note_id()), (new, new_note));
        // The ids in a new track are all used up, not only those of its last clip.
        let ids = [
            (other, free, Some(NoteId(50))),
            (new, later, Some(NoteId(40))),
        ];
        song.apply(with(&ids)).unwrap();
        assert_eq!(song.new_clip_id(), ClipId(other.0 + 1));
        assert_eq!(song.new_note_id(), NoteId(51));
    }

    #[test]
    fn a_song_has_a_limit_of_clips() {
        let mut song = Song::default();
        let (second, _) = add_track(&mut song);
        let clip = |i: usize| {
            let times = ClipTimes::new(fq_time::bar_start(i as i64), ClipTimes::SHORTEST);
            Box::new(Clip::new(times))
        };
        for i in 2..Song::MOST_CLIPS {
            let track = if i % 2 == 0 { TrackId(0) } else { second };
            let add = Command::AddClip(track, song.new_clip_id(), clip(2 + i / 2));
            song.apply(add).unwrap();
        }
        let one_more = Command::AddClip(second, song.new_clip_id(), clip(900));
        assert_eq!(song.apply(one_more.clone()), Err(EditError::TooManyClips));
        // Nor can a track bring too many.
        let undo = song.apply(Command::RemoveTrack(second)).unwrap();
        let one_more = match one_more {
            Command::AddClip(_, id, clip) => Command::AddClip(TrackId(0), id, clip),
            _ => unreachable!(),
        };
        let removed = song.apply(one_more).unwrap();
        assert_eq!(song.apply(undo.clone()), Err(EditError::TooManyClips));
        song.apply(removed).unwrap();
        song.apply(undo).unwrap();
        assert_eq!(song.all_clips().count(), Song::MOST_CLIPS);
    }

    #[test]
    fn a_song_has_a_limit_of_repeated_notes() {
        let mut song = Song::default();
        let track = TrackId(0);
        // A sixteenth that repeats for 1,000 bars, which is 16,000 times.
        let short = ClipTimes::new(0, STEP);
        let long = short.with_edges(0, Song::LONGEST).unwrap();
        song.apply(Command::ChangeClip(CLIP, track, long)).unwrap();
        for pitch in 0..8 {
            add(&mut song, note(pitch, 0, 1)).unwrap();
        }
        let before = song.clone();
        let too_much = Err(EditError::TooMuchToPlay);
        assert_eq!(add(&mut song, note(8, 0, 1)), too_much.map(|()| NoteId(0)));
        assert_eq!(song, before);

        let undo = song.apply(Command::ChangeClip(CLIP, track, short)).unwrap();
        let ninth = add(&mut song, note(8, 0, 1)).unwrap();
        assert_eq!(song.apply(undo.clone()), Err(EditError::TooMuchToPlay));
        // Nor with a clip or a track.
        let (notes, id) = (song.new_note_id(), song.new_clip_id());
        let notes = (0..9).map(|i| (NoteId(notes.0 + i), note(i as u8, 0, 1)));
        let clip = Clip::new(ClipTimes {
            start: STEP,
            ..long
        });
        let times = clip.times().with_edges(STEP, Song::LONGEST).unwrap();
        let clip = Clip::new(times).with_notes(notes);
        let command = Command::AddClip(track, id, Box::new(clip.clone()));
        assert_eq!(song.apply(command), Err(EditError::TooMuchToPlay));
        let new = Track::new(song.new_track_info(), song.new_device_id());
        let new = Box::new(new.with_clip(id, clip));
        let command = Command::AddTrack(song.new_track_id(), 0, new);
        assert_eq!(song.apply(command), Err(EditError::TooMuchToPlay));

        song.apply(Command::RemoveNote(ninth)).unwrap();
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn notes_outside_the_part_that_is_heard_are_kept() {
        let mut song = Song::default();
        let late = add(&mut song, note(60, 40, 4)).unwrap();
        let first = TrackId(0);
        let short = ClipTimes::new(0, STEP);
        song.apply(Command::ChangeClip(CLIP, first, short)).unwrap();
        assert_eq!(song.note(late), Some(note(60, 40, 4)));
        assert_eq!(song.clip(CLIP).unwrap().times(), short);
    }

    /// An edit of any kind, which the song may refuse.
    pub fn random_command(song: &Song, mut below: impl FnMut(u64) -> u64) -> Command {
        let new = note(58 + below(6) as u8, below(33) as i64, below(6) as i64);
        let ids: Vec<_> = song.notes().map(|(id, _)| id).collect();
        let some = ids.get(below(ids.len() as u64 + 1) as usize).copied();
        let some = some.unwrap_or(song.new_note_id());
        let count = song.tracks().count() as u64;
        let (id, track) = song.tracks().nth(below(count) as usize).unwrap();
        let place = below(count + 2) as usize;
        let row = track.effects().count() as u64;
        // An effect of the track or of one of its pads.
        let effects: Vec<_> = (track.effects().map(|(id, _)| id))
            .chain(
                track
                    .pads()
                    .flat_map(|(_, pad)| pad.effects().map(|(id, _)| id)),
            )
            .collect();
        let effect = effects.get(below(effects.len() as u64 + 1) as usize);
        let effect = effect.copied().unwrap_or(song.new_device_id());
        // An instrument or an effect.
        let devices: Vec<_> = track.sounds().map(|(id, _)| id).collect();
        let device = devices[below(devices.len() as u64) as usize];
        let clips: Vec<_> = track.clips().map(|(id, clip)| (id, clip.times())).collect();
        let clip = clips
            .get(below(clips.len().max(1) as u64) as usize)
            .copied();
        let (clip, times) = clip.unwrap_or((song.new_clip_id(), ClipTimes::new(0, 4 * STEP)));
        // A pad of this track, or one that is missing.
        let pads: Vec<_> = track.pads().map(|(id, _)| id).collect();
        let pad = pads.get(below(pads.len() as u64 + 1) as usize).copied();
        let pad = pad.unwrap_or(song.new_pad_id());
        let on_sound = song.tracks().filter(|(_, track)| track.is_sound());
        let sound_track = on_sound.last().map_or(id, |(id, _)| id);
        let sounds: Vec<_> = song.tracks().flat_map(|(_, t)| t.sound_clips()).collect();
        let sound = sounds.get(below(sounds.len() as u64 + 1) as usize);
        let sound = sound.map_or(song.new_clip_id(), |(id, _)| *id);
        // Some are refused, because another starts there or the track has notes.
        let sound_times = SoundTimes {
            start: below(16) as i64 * STEP,
            from: below(3) * 20_000,
            length: 10_000 + below(3) * 20_000,
        };
        let versions: Vec<_> = track.versions().map(|(id, _)| id).collect();
        let version = versions[below(versions.len() as u64) as usize];
        match below(67) {
            65 => {
                let clip = song.sound_clip(sound);
                let takes = clip.and_then(|clip| clip.takes.as_deref());
                let some = TakeId(below(3));
                let info = TakeInfo {
                    stars: below(7) as u8,
                    remark: "Good".into(),
                };
                match (below(6), takes, clip) {
                    (0, Some(_), _) => Command::Hear(sound, Heard::Take(some)),
                    (1, Some(_), _) => Command::Hear(sound, Heard::Comp(CompId(0))),
                    (2, Some(takes), _) => {
                        let comp = takes.choose(below(30_000)..40_000, some);
                        let comp = comp.map(|(_, comp)| Box::new(comp));
                        Command::SetComp(sound, CompId(below(2)), comp)
                    }
                    (3, Some(_), _) => Command::ChangeTake(sound, some, info),
                    (_, _, Some(clip)) => {
                        let takes = clip.as_takes();
                        let take = takes.all().next().unwrap().1.clone();
                        let (takes, id) = takes.with_new(take);
                        let takes = takes.with_heard(Heard::Take(id));
                        let clip = SoundClip::with_takes(takes, clip.times).unwrap();
                        Command::SetSoundClip(sound, Box::new(clip))
                    }
                    _ => Command::RemoveClip(sound),
                }
            }
            64 => {
                let input = InputSettings {
                    // Some are refused.
                    channels: Channels::Mono(below(3) as u32 * 512),
                    armed: below(2) == 0,
                    ..InputSettings::default()
                };
                Command::SetInput(sound_track, Box::new(input))
            }
            59 | 60 => {
                let name = ["Louder", ""][usize::from(below(5) == 0)];
                let mut new = Version::new(name);
                if below(2) == 0 {
                    let clip = Clip::new(ClipTimes::new(0, 4 * STEP));
                    let clip = clip.with_notes([(song.new_note_id(), self::note(60, 0, 1))]);
                    new = new.with_clip(song.new_clip_id(), clip);
                }
                Command::AddVersion(id, track.new_version_id(), Box::new(new))
            }
            61 | 62 => Command::SwitchVersion(id, version),
            63 => match below(2) {
                0 => Command::RemoveVersion(id, version),
                _ => Command::RenameVersion(id, version, "Quieter".into()),
            },
            50 | 51 => {
                let track =
                    Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
                Command::AddTrack(song.new_track_id(), place, Box::new(track))
            }
            52 | 53 => {
                let clip = SoundClip {
                    sound: zone::tests::sound(below(4), 60_000),
                    times: sound_times,
                    takes: None,
                };
                let to = [id, sound_track][below(2) as usize];
                Command::AddSoundClip(to, song.new_clip_id(), Box::new(clip))
            }
            54 => Command::RemoveClip(sound),
            55..58 | 66 => {
                let to = [id, sound_track][below(2) as usize];
                Command::ChangeSoundClip(sound, to, sound_times)
            }
            38 | 39 => {
                // Some are refused: a bad type, an id in use, or pads that would be lost.
                let kinds = [Track::SYNTH, "freequency.drum-kit", Track::RACK, ""];
                let instrument = Instrument {
                    kind: kinds[below(4) as usize].into(),
                    sound: Sound::default(),
                    zone: (below(3) == 0)
                        .then(|| Zone::whole(zone::tests::sound(below(4), 48_000))),
                    recorded: (below(3) == 0)
                        .then(|| recorded::tests::recorded(0..below(4) + 1, 5_000)),
                };
                let new = match below(4) {
                    0 => device,
                    _ => song.new_device_id(),
                };
                Command::SetInstrument(id, new, Box::new(instrument))
            }
            40..=42 => {
                let kind = MoveKind::ALL[below(3) as usize];
                let start = below(8) as i64;
                // Some are refused.
                let moves = (0..below(4))
                    .map(|_| (start + below(8) as i64, below(3) as i16))
                    .collect();
                Command::SetMoves(clip, kind, start..start + 1 + below(8) as i64, moves)
            }
            46 => Command::SwitchNote(some, below(2) == 0),
            43..=45 => {
                let kind = NoteMoveKind::ALL[below(3) as usize];
                // Some are refused.
                let points = (0..below(4) as i64).map(|i| (i, below(103) as i16 - 1));
                Command::SetNoteMoves(some, kind, points.collect())
            }
            47 => {
                let moves = NoteMoves::default().with(NoteMoveKind::Pitch, vec![(3, 50)]);
                Command::AddMovingNote(clip, song.new_note_id(), new, Box::new(moves))
            }
            48 | 49 => {
                let grid = GridSize::ALL[below(9) as usize];
                // Some are refused.
                let strength = [0, 50, 75, 100][below(4) as usize];
                let timing = (below(4) > 0).then_some(Timing { grid, strength });
                Command::SetTiming(clip, timing)
            }
            29 | 30 => {
                let rack = Track::new(song.new_track_info(), song.new_device_id())
                    .with_kind(Track::RACK)
                    .with_clip(song.new_clip_id(), two_bars());
                Command::AddTrack(song.new_track_id(), place, Box::new(rack))
            }
            31..=33 => {
                let new = Pad::new(pad::tests::info(58 + below(6) as u8), song.new_device_id());
                Command::AddPad(id, song.new_pad_id(), Box::new(new))
            }
            34 => Command::RemovePad(pad),
            35 | 36 => {
                let mut new = pad::tests::info(58 + below(6) as u8);
                new.muted = below(2) == 0;
                let other = pads.get(below(pads.len() as u64 + 1) as usize);
                new.cut_by = other.copied().into_iter().collect();
                Command::ChangePad(pad, new)
            }
            37 => {
                let new = Box::new(Effect::new("freequency.echo"));
                Command::AddEffect(Chain::Pad(pad), song.new_device_id(), 0, new)
            }
            27 | 28 => {
                // Some are refused. Three of the longest are too much for one song.
                let sound = zone::tests::sound(below(4), 15_000_000);
                let mut zone = Zone::whole(sound);
                zone.start = below(3) * 7_499_999;
                zone.loop_end -= below(3) * 7_499_999;
                Command::SetZone(device, (below(3) > 0).then(|| Box::new(zone)))
            }
            58 => Command::SetSwing(Swing {
                // Some are refused.
                grid: GridSize::ALL[2 + below(3) as usize],
                late: below(4) as i64 * 5_000,
            }),
            26 => Command::SetMainVolume(below(70) as f32 - 62.0),
            20..=22 => {
                let new = Box::new(Effect::new("freequency.echo").with_on(below(2) == 0));
                Command::AddEffect(
                    Chain::Track(id),
                    song.new_device_id(),
                    below(row + 2) as usize,
                    new,
                )
            }
            23 => Command::RemoveEffect(effect),
            24 => Command::MoveEffect(effect, below(row + 2) as usize),
            25 => Command::SwitchEffect(effect, below(2) == 0),
            0 | 1 => Command::RemoveNote(some),
            2..5 => Command::ChangeNote(some, new),
            5 => Command::SetTempo(Tempo::new(60.0 + below(3) as f64).unwrap()),
            6 => match below(3) {
                0 => Command::RemoveTrack(id),
                1 => Command::MoveTrack(id, place),
                _ => Command::AddTrack(song.new_track_id(), place, self::track(song)),
            },
            7 => {
                let info = TrackInfo {
                    volume_db: below(70) as f32 - 62.0,
                    // Some are refused.
                    pan: below(12) as f32 / 4.0 - 1.25,
                    muted: below(2) == 0,
                    ..track.info().clone()
                };
                Command::ChangeTrack(id, info)
            }
            8 => {
                let value = (below(3) > 0).then_some(below(4) as f32 - 1.5);
                Command::SetControl(device, ControlId(below(5) as u32), value)
            }
            9 => {
                let preset = below(4) as u32;
                Command::SetPreset(device, (preset > 0).then_some(PresetId(preset)))
            }
            10 | 11 => {
                let start = below(64) as i64 * STEP;
                let times = ClipTimes::new(start, (1 + below(16) as i64) * STEP);
                let clip = Clip::new(times).with_notes([(song.new_note_id(), new)]);
                Command::AddClip(id, song.new_clip_id(), Box::new(clip))
            }
            12 => Command::RemoveClip(clip),
            13 | 14 => {
                let start = times.start + (below(9) as i64 - 4) * STEP;
                let end = times.end() + (below(9) as i64 - 4) * STEP;
                let times = match below(2) {
                    0 => ClipTimes { start, ..times },
                    _ => times.with_edges(start, end).unwrap_or(times),
                };
                let to = song.tracks().nth(below(count) as usize).unwrap().0;
                Command::ChangeClip(clip, to, times)
            }
            15 => Command::SetLoop(LoopRange {
                start: below(3) as i64 * STEP,
                length: below(4) as i64 * STEP,
                on: below(2) == 0,
            }),
            _ => Command::AddNote(clip, song.new_note_id(), new),
        }
    }

    #[test]
    fn undoing_random_edits_restores_the_song() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        let (mut pad_edits, mut moves, mut in_notes, mut timings) = (0, 0, 0, 0);
        let mut sound_edits = 0;
        for _ in 0..50 {
            let mut song = Song::default();
            add(&mut song, note(60, 0, 4)).unwrap();
            let original = song.clone();
            let mut undo = Vec::new();
            for _ in 0..200 {
                let command = random_command(&song, &mut below);
                let done = song.apply(command);
                pad_edits += usize::from(matches!(
                    done,
                    Ok(Command::RemovePad(_) | Command::AddPad(..) | Command::ChangePad(..))
                ));
                moves += usize::from(matches!(done, Ok(Command::SetMoves(..))));
                timings += usize::from(matches!(done, Ok(Command::SetTiming(..))));
                in_notes += usize::from(matches!(
                    done,
                    Ok(Command::SetNoteMoves(..) | Command::AddMovingNote(..))
                ));
                sound_edits += usize::from(matches!(done, Ok(Command::ChangeSoundClip(..))));
                undo.extend(done);
            }
            assert!(undo.len() > 50, "too few edits were accepted to mean much");
            for command in undo.into_iter().rev() {
                song.apply(command).unwrap();
            }
            assert_eq!(song, original);
        }
        assert!(pad_edits > 100 && moves > 100, "{pad_edits} {moves}");
        assert!(in_notes > 100 && timings > 100, "{in_notes} {timings}");
        assert!(sound_edits > 50, "{sound_edits}");
    }

    #[test]
    fn a_track_keeps_its_instrument() {
        let mut song = Song::default();
        let id = song.new_track_id();
        let new = *track(&song);
        assert_eq!(new.kind(), Track::SYNTH);
        let kit = new.with_kind("freequency.drum-kit");
        let undo = song.apply(Command::AddTrack(id, 1, Box::new(kit))).unwrap();
        assert_eq!(song.track(id).unwrap().kind(), "freequency.drum-kit");
        let redo = song.apply(undo).unwrap();
        song.apply(redo).unwrap();
        assert_eq!(song.track(id).unwrap().kind(), "freequency.drum-kit");
    }

    fn instrument(kind: &str) -> Box<Instrument> {
        Box::new(Instrument {
            kind: kind.into(),
            sound: Sound::default(),
            zone: None,
            recorded: None,
        })
    }

    #[test]
    fn another_instrument_keeps_everything_but_the_sound() {
        let mut song = Song::default();
        add(&mut song, note(60, 0, 4)).unwrap();
        let id = song.tracks().next().unwrap().0;
        let synth = song.track(id).unwrap().instrument().0;
        let effect = Box::new(Effect::new("freequency.echo"));
        let echo = song.new_device_id();
        song.apply(Command::AddEffect(Chain::Track(id), echo, 0, effect))
            .unwrap();
        song.apply(Command::SetControl(synth, ControlId(1), Some(0.5)))
            .unwrap();
        let mut zone = Zone::whole(zone::tests::sound(1, 48_000));
        zone.start = 7;
        song.apply(Command::SetZone(synth, Some(Box::new(zone))))
            .unwrap();
        let before = song.clone();

        let kit = song.new_device_id();
        let command = Command::SetInstrument(id, kit, instrument("freequency.drum-kit"));
        let undo = song.apply(command).unwrap();
        let track = song.track(id).unwrap();
        assert_eq!(track.kind(), "freequency.drum-kit");
        assert_eq!(track.instrument(), (kit, &Sound::default()));
        assert_eq!(track.zone(), None);
        let old = before.track(id).unwrap();
        assert_eq!(track.info(), old.info());
        assert!(track.clips().eq(old.clips()));
        assert!(track.effects().eq(old.effects()));
        assert_eq!(song.sound(synth), None);
        // Ids are never used again.
        assert_ne!(song.new_device_id(), kit);

        let changed = song.clone();
        let redo = song.apply(undo).unwrap();
        assert_eq!(song.track(id), before.track(id));
        song.apply(redo).unwrap();
        assert_eq!(song.track(id), changed.track(id));
    }

    #[test]
    fn a_refused_instrument_changes_nothing() {
        let mut song = Song::default();
        let id = song.tracks().next().unwrap().0;
        let synth = song.track(id).unwrap().instrument().0;
        let (rack, _) = pad::tests::rack(&mut song);
        let new = Box::new(Pad::new(pad::tests::info(40), song.new_device_id()));
        song.apply(Command::AddPad(rack, song.new_pad_id(), new))
            .unwrap();
        let before = song.clone();
        let free = song.new_device_id();
        let long = "x".repeat(Track::MOST_KIND + 1);
        let kit = "freequency.drum-kit";
        for (command, error) in [
            (
                Command::SetInstrument(TrackId(99), free, instrument(kit)),
                EditError::MissingTrack,
            ),
            (
                Command::SetInstrument(id, synth, instrument(kit)),
                EditError::IdInUse,
            ),
            (
                Command::SetInstrument(id, DeviceId(u64::MAX), instrument(kit)),
                EditError::OutOfRange,
            ),
            (
                Command::SetInstrument(id, free, instrument("")),
                EditError::BadDevice,
            ),
            (
                Command::SetInstrument(id, free, instrument(&long)),
                EditError::BadDevice,
            ),
            // The pads would be lost.
            (
                Command::SetInstrument(rack, free, instrument(kit)),
                EditError::BadPad,
            ),
        ] {
            assert_eq!(song.apply(command), Err(error));
            assert_eq!(song, before);
        }
    }

    #[test]
    fn an_instrument_needs_a_sensible_id() {
        let mut song = Song::default();
        let before = song.clone();
        let mut add = |kind: &str| {
            let track = track(&song).with_kind(kind);
            song.apply(Command::AddTrack(song.new_track_id(), 1, Box::new(track)))
        };
        let longest = "é".repeat(Track::MOST_KIND);
        for bad in ["", "two\nlines", "\0", &format!("{longest}e")] {
            assert_eq!(add(bad), Err(EditError::BadDevice), "{bad:?}");
        }
        // One that no version knows is allowed.
        let undo = add(&longest).unwrap();
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn a_clip_has_room_for_as_many_notes_as_the_song_allows() {
        let short = |i: i64| note(60, i, 1);
        let mut song = Song::default();
        assert_eq!(song.room_in(CLIP), Song::MOST_NOTES);
        assert_eq!(song.room_in(ClipId(9)), 0);
        // One that repeats 1,000 times, so 131 notes is the most.
        let clip = song.new_clip_id();
        let end = 1_000 * ClipTimes::SHORTEST;
        let start = fq_time::bar_start(2);
        let times = ClipTimes::new(start, ClipTimes::SHORTEST);
        let times = times.with_edges(start, start + end).unwrap();
        let notes = (0..100).map(|i| (NoteId(i), short(i as i64)));
        let add = Clip::new(times).with_notes(notes);
        song.apply(Command::AddClip(TrackId(0), clip, Box::new(add)))
            .unwrap();
        for i in 100..131 {
            assert_eq!(song.room_in(clip), 131 - i);
            let add = Command::AddNote(clip, song.new_note_id(), short(i as i64));
            song.apply(add).unwrap();
        }
        assert_eq!((song.room_in(clip), song.room_in(CLIP)), (0, 72));
        let add = Command::AddNote(clip, song.new_note_id(), short(200));
        assert_eq!(song.apply(add), Err(EditError::TooMuchToPlay));
        for i in (0..72).rev() {
            let add = Command::AddNote(CLIP, song.new_note_id(), short(i));
            song.apply(add).unwrap();
            assert_eq!(song.room_in(CLIP), i as usize);
        }
        let add = Command::AddNote(CLIP, song.new_note_id(), short(200));
        assert_eq!(song.apply(add), Err(EditError::TooMuchToPlay));
    }

    #[test]
    fn songs_with_other_instruments_are_different() {
        let with = |kind: &str| {
            let track = Track::new(TrackInfo::first(), DeviceId(0)).with_kind(kind);
            Song::with_track(TrackId(0), track.with_clip(CLIP, two_bars())).unwrap()
        };
        assert_eq!(with(Track::SYNTH), Song::default());
        assert_ne!(with("freequency.drum-kit"), Song::default());
    }

    /// Adds an effect at the end of the first track's row.
    fn add_effect(song: &mut Song) -> DeviceId {
        let (track, id) = (song.tracks().next().unwrap().0, song.new_device_id());
        let effect = Box::new(Effect::new("freequency.echo"));
        let add = Command::AddEffect(Chain::Track(track), id, usize::MAX, effect);
        assert_eq!(song.apply(add), Ok(Command::RemoveEffect(id)));
        id
    }

    fn row(song: &Song) -> Vec<DeviceId> {
        let (_, track) = song.tracks().next().unwrap();
        track.effects().map(|(id, _)| id).collect()
    }

    #[test]
    fn removing_an_effect_can_be_undone() {
        let mut song = Song::default();
        let track = song.tracks().next().unwrap().0;
        let echo = song.new_device_id();
        let effect = Box::new(Effect::new("freequency.echo"));
        song.apply(Command::AddEffect(Chain::Track(track), echo, 0, effect))
            .unwrap();
        song.apply(Command::SetControl(echo, ControlId(3), Some(45.0)))
            .unwrap();
        song.apply(Command::SwitchEffect(echo, false)).unwrap();
        let before = song.clone();

        let undo = song.apply(Command::RemoveEffect(echo)).unwrap();
        assert_eq!(song.track(track).unwrap().effects().count(), 0);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        assert_ne!(song.new_device_id(), echo);
    }

    #[test]
    fn each_effect_command_returns_its_opposite() {
        let mut song = Song::default();
        let [a, b, c] = [(); 3].map(|()| add_effect(&mut song));
        for (to, expected, from) in [
            (2, [b, c, a], 0),
            (0, [a, b, c], 2),
            (1, [b, a, c], 0),
            (99, [b, c, a], 1),
        ] {
            let undo = song.apply(Command::MoveEffect(a, to));
            assert_eq!(undo, Ok(Command::MoveEffect(a, from)));
            assert_eq!(row(&song), expected);
        }
        for on in [false, false, true] {
            let was = song.effect(b).unwrap().is_on();
            let undo = song.apply(Command::SwitchEffect(b, on));
            assert_eq!(undo, Ok(Command::SwitchEffect(b, was)));
            assert_eq!(song.effect(b).unwrap().is_on(), on);
        }
        // Its controls and preset work as those of an instrument, which keeps its own.
        for (command, opposite) in [
            (
                Command::SetControl(b, CUTOFF, Some(1.0)),
                Command::SetControl(b, CUTOFF, None),
            ),
            (
                Command::SetPreset(b, Some(PresetId(2))),
                Command::SetPreset(b, None),
            ),
        ] {
            assert_eq!(song.apply(command), Ok(opposite));
        }
        assert_eq!(song.sound(b).unwrap().control(CUTOFF), Some(1.0));
        assert_eq!(song.sound(SYNTH), Some(&Sound::default()));
        // It goes back to where it was.
        let undo = song.apply(Command::RemoveEffect(c)).unwrap();
        assert_eq!(row(&song), [b, a]);
        song.apply(undo).unwrap();
        assert_eq!(row(&song), [b, c, a]);
    }

    #[test]
    fn effects_that_do_not_fit_are_refused() {
        let mut song = Song::default();
        let first = song.tracks().next().unwrap().0;
        let echo = add_effect(&mut song);
        let missing = song.new_device_id();
        let new = |kind: &str| Box::new(Effect::new(kind));
        let long = "x".repeat(Track::MOST_KIND + 1);
        let before = song.clone();
        for (command, error) in [
            // An instrument is not an effect.
            (Command::RemoveEffect(SYNTH), EditError::MissingDevice),
            (Command::MoveEffect(missing, 0), EditError::MissingDevice),
            (
                Command::SwitchEffect(missing, true),
                EditError::MissingDevice,
            ),
            (
                Command::AddEffect(Chain::Track(TrackId(9)), missing, 0, new("a")),
                EditError::MissingTrack,
            ),
            (
                Command::AddEffect(Chain::Track(first), SYNTH, 0, new("a")),
                EditError::IdInUse,
            ),
            (
                Command::AddEffect(Chain::Track(first), echo, 0, new("a")),
                EditError::IdInUse,
            ),
            (
                Command::AddEffect(Chain::Track(first), DeviceId(u64::MAX), 0, new("a")),
                EditError::OutOfRange,
            ),
            (
                Command::AddEffect(Chain::Track(first), missing, 0, new("")),
                EditError::BadDevice,
            ),
            (
                Command::AddEffect(Chain::Track(first), missing, 0, new("a\n")),
                EditError::BadDevice,
            ),
            (
                Command::AddEffect(Chain::Track(first), missing, 0, new(&long)),
                EditError::BadDevice,
            ),
        ] {
            assert_eq!(song.apply(command), Err(error));
        }
        assert_eq!(song, before);

        // The same for a track that brings its own.
        let id = song.new_track_id();
        let effect = || Effect::new("a");
        let track = |song: &Song| *self::track(song);
        let far = |i| DeviceId(100 + i);
        let mut full = track(&song);
        for i in 0..=Track::MOST_EFFECTS as u64 {
            full = full.with_effect(far(i), effect());
        }
        let twice = track(&song)
            .with_effect(far(0), effect())
            .with_effect(far(0), effect());
        for (bad, error) in [
            (full, EditError::TooManyEffects),
            (twice, EditError::IdInUse),
            (track(&song).with_effect(echo, effect()), EditError::IdInUse),
            (
                track(&song).with_effect(song.new_device_id(), effect()),
                EditError::IdInUse,
            ),
            (
                track(&song).with_effect(far(0), Effect::new("")),
                EditError::BadDevice,
            ),
        ] {
            let add = Command::AddTrack(id, 0, Box::new(bad));
            assert_eq!(song.apply(add), Err(error));
        }
        assert_eq!(song, before);
        let good = track(&song).with_effect(far(5), effect());
        let undo = song.apply(Command::AddTrack(id, 0, Box::new(good)));
        assert_eq!(song.new_device_id(), far(6));
        // The effects come and go with their track.
        let undo = song.apply(undo.unwrap()).unwrap();
        assert_eq!(song.effect(far(5)), None);
        song.apply(undo).unwrap();
        assert_eq!(song.effect(far(5)), Some(&effect()));
    }

    #[test]
    fn a_full_row_refuses_more_effects() {
        let mut song = Song::default();
        let ids = [(); Track::MOST_EFFECTS].map(|()| add_effect(&mut song));
        let first = song.tracks().next().unwrap().0;
        let add = Command::AddEffect(
            Chain::Track(first),
            song.new_device_id(),
            0,
            Box::new(Effect::new("a")),
        );
        assert_eq!(song.apply(add.clone()), Err(EditError::TooManyEffects));
        assert_eq!(row(&song), ids);
        song.apply(Command::RemoveEffect(ids[3])).unwrap();
        song.apply(add).unwrap();
    }
}
