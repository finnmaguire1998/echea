//! Tracks, which hold the clips.

use std::sync::Arc;

use crate::{
    Clip, ClipId, DeviceId, EditError, Effect, KitDials, Pad, PadId, Recorded, Sound, SoundClip,
    Zone,
};

/// Identifies a track for as long as the song exists. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrackId(pub(crate) u64);

impl TrackId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// What a person can change about a track, apart from its notes.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackInfo {
    /// From 1 to [`MOST_NAME`](Self::MOST_NAME) characters, with no control
    /// characters. Not only spaces.
    pub name: String,
    /// A place in the palette, from 0 up to [`COLORS`](Self::COLORS).
    pub color: u8,
    /// In decibels, from [`SILENT_DB`](Self::SILENT_DB) to
    /// [`LOUDEST_DB`](Self::LOUDEST_DB). 0 leaves the sound as it is.
    pub volume_db: f32,
    /// From -1, which is left, to 1, which is right. 0 leaves the sound as it is.
    pub pan: f32,
    pub muted: bool,
}

/// This volume in decibels, if a track or the song may have it.
pub(crate) fn checked_volume(volume_db: f32) -> Option<f32> {
    // This also refuses what is not a number.
    let good = (TrackInfo::SILENT_DB..=TrackInfo::LOUDEST_DB).contains(&volume_db);
    // Turns -0.0 into 0.0, so that equal songs are saved alike.
    good.then_some(volume_db + 0.0)
}

impl TrackInfo {
    pub const MOST_NAME: usize = 100;
    pub const COLORS: u8 = 8;
    /// This and below is silence.
    pub const SILENT_DB: f32 = -60.0;
    pub const LOUDEST_DB: f32 = 6.0;

    /// What the first track of a song is like.
    pub(crate) fn first() -> Self {
        Self {
            name: "Track 1".into(),
            color: 0,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
        }
    }

    /// The same, if a track may be like this.
    pub(crate) fn checked(mut self) -> Result<Self, EditError> {
        let name = &self.name;
        let good = !name.trim().is_empty()
            && name.chars().count() <= Self::MOST_NAME
            && !name.chars().any(char::is_control)
            && self.color < Self::COLORS
            // This also refuses what is not a number.
            && (-1.0..=1.0).contains(&self.pan);
        if !good {
            return Err(EditError::BadTrack);
        }
        self.volume_db = checked_volume(self.volume_db).ok_or(EditError::BadTrack)?;
        // Turns -0.0 into 0.0, so that equal songs are saved alike.
        self.pan += 0.0;
        Ok(self)
    }
}

/// What plays a track's notes, as [`Command::SetInstrument`](crate::Command::SetInstrument)
/// gives it to one.
#[derive(Clone, Debug, PartialEq)]
pub struct Instrument {
    /// Its permanent ID, as [`Track::kind`].
    pub kind: String,
    pub sound: Sound,
    /// The sound that it plays, if it plays one.
    pub zone: Option<Zone>,
    /// The recordings that it plays, if it is made of them.
    pub recorded: Option<Arc<Recorded>>,
}

/// A part of the song with its own sound, volume and clips.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub(crate) info: TrackInfo,
    /// See [`is_locked`](Self::is_locked).
    pub(crate) locked: bool,
    pub(crate) instrument_id: DeviceId,
    pub(crate) kind: String,
    pub(crate) sound: Sound,
    pub(crate) zone: Option<Zone>,
    pub(crate) recorded: Option<Arc<Recorded>>,
    /// In the order that the sound travels.
    pub(crate) effects: Vec<(DeviceId, Effect)>,
    /// In order of their start. In a song, they do not overlap.
    pub(crate) clips: Vec<(ClipId, Clip)>,
    /// In order of their start, which all differ. Only a sound track has any.
    pub(crate) sound_clips: Vec<(ClipId, SoundClip)>,
    /// In order of their notes. Only a drum rack has any.
    pub(crate) pads: Vec<(PadId, Pad)>,
    /// What changes all of them together. Only a rack hears it.
    pub(crate) kit: KitDials,
}

impl Track {
    /// What a track has unless [`with_kind`](Self::with_kind) says otherwise.
    pub const SYNTH: &str = "freequency.synth";
    /// The most characters in the ID of an instrument or effect.
    pub const MOST_KIND: usize = 100;
    pub const MOST_EFFECTS: usize = 8;
    /// The kind of a track that has pads instead of one instrument.
    pub const RACK: &str = "freequency.drum-rack";
    pub const MOST_PADS: usize = 64;
    /// The kind of a track whose instrument is made of many recordings.
    pub const RECORDED: &str = "freequency.recorded";
    /// The kind of a track that holds clips of sound instead of notes, and has no instrument.
    pub const SOUND: &str = "freequency.sound";

    /// A track without clips, and a synth with its default sound.
    pub fn new(info: TrackInfo, instrument: DeviceId) -> Self {
        Self {
            info,
            locked: false,
            instrument_id: instrument,
            kind: Self::SYNTH.into(),
            sound: Sound::default(),
            zone: None,
            recorded: None,
            effects: Vec::new(),
            clips: Vec::new(),
            sound_clips: Vec::new(),
            pads: Vec::new(),
            kit: KitDials::default(),
        }
    }

    /// Adds a clip. For reading a saved song and for new tracks. Checked when the track
    /// joins a song.
    pub fn with_clip(mut self, id: ClipId, clip: Clip) -> Self {
        self.insert_clip(id, clip);
        self
    }

    pub(crate) fn insert_clip(&mut self, id: ClipId, clip: Clip) {
        let start = clip.times.start;
        let place = self.clips.partition_point(|(_, c)| c.times.start < start);
        self.clips.insert(place, (id, clip));
    }

    /// Gives the instrument this sound.
    pub fn with_sound(mut self, sound: Sound) -> Self {
        self.sound = sound;
        self
    }

    /// Gives the instrument a sound to play, or takes it away. For new tracks, and for reading
    /// a saved song. Checked when the track joins a song.
    pub fn with_zone(mut self, zone: Option<Zone>) -> Self {
        self.zone = zone;
        self
    }

    /// Gives the instrument many recordings to play, or takes them away. For new tracks, and
    /// for reading a saved song. Checked when the track joins a song.
    pub fn with_recorded(mut self, recorded: Option<Arc<Recorded>>) -> Self {
        self.recorded = recorded;
        self
    }

    /// Gives the track another instrument, by its permanent ID. For new tracks, and
    /// for reading a saved song. Checked when the track joins a song.
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

    /// Adds an effect after the others. For new tracks, and for reading a saved song.
    /// Checked when the track joins a song.
    pub fn with_effect(mut self, id: DeviceId, effect: Effect) -> Self {
        self.effects.push((id, effect));
        self
    }

    /// Adds a pad to a drum rack. For new tracks, and for reading a saved song. Checked
    /// when the track joins a song.
    pub fn with_pad(mut self, id: PadId, pad: Pad) -> Self {
        let note = pad.info.note;
        let place = self.pads.partition_point(|(_, p)| p.info.note <= note);
        self.pads.insert(place, (id, pad));
        self
    }

    /// Turns the dials of a drum rack. For reading a saved song. Checked when the track joins
    /// a song.
    pub fn with_kit(mut self, dials: KitDials) -> Self {
        self.kit = dials;
        self
    }

    /// Where the dials that change every pad are.
    pub fn kit(&self) -> KitDials {
        self.kit
    }

    pub fn info(&self) -> &TrackInfo {
        &self.info
    }

    /// Its name, colour, place and clips cannot be changed until it is unlocked.
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// The same track, locked or not. For reading a saved song.
    pub fn with_lock(mut self, locked: bool) -> Self {
        self.locked = locked;
        self
    }

    /// What plays the notes, and what it is set to.
    pub fn instrument(&self) -> (DeviceId, &Sound) {
        (self.instrument_id, &self.sound)
    }

    /// The sound that its instrument plays, and which part of it. Most instruments need none.
    pub fn zone(&self) -> Option<&Zone> {
        self.zone.as_ref()
    }

    /// The recordings that its instrument plays, if it is made of them.
    pub fn recorded(&self) -> Option<&Arc<Recorded>> {
        self.recorded.as_ref()
    }

    /// The zone of its instrument, and those of its pads, each with its instrument.
    pub(crate) fn zones(&self) -> impl Iterator<Item = (DeviceId, &Zone)> + '_ {
        let own = self.zone().map(|zone| (self.instrument_id, zone));
        let pads = self.pads.iter();
        let pads = pads.filter_map(|(_, pad)| Some((pad.instrument_id, pad.zone()?)));
        own.into_iter().chain(pads)
    }

    /// The permanent ID of its instrument, which this version may not have.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// In the order that the sound travels.
    pub fn effects(&self) -> impl Iterator<Item = (DeviceId, &Effect)> + '_ {
        self.effects.iter().map(|(id, effect)| (*id, effect))
    }

    /// In order of their notes. Empty for every other kind.
    pub fn pads(&self) -> impl Iterator<Item = (PadId, &Pad)> + '_ {
        self.pads.iter().map(|(id, pad)| (*id, pad))
    }

    /// The instrument and every effect, and those of every pad.
    pub(crate) fn sounds(&self) -> impl Iterator<Item = (DeviceId, &Sound)> + '_ {
        let effects = self.effects().map(|(id, effect)| (id, &effect.sound));
        let pads = self.pads.iter().flat_map(|(_, pad)| pad.sounds());
        std::iter::once(self.instrument())
            .chain(effects)
            .chain(pads)
    }

    /// In order of their start.
    pub fn clips(&self) -> impl Iterator<Item = (ClipId, &Clip)> + '_ {
        self.clips.iter().map(|(id, clip)| (*id, clip))
    }
}

/// Whether an instrument or effect may have this ID.
pub(crate) fn is_good_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.chars().count() <= Track::MOST_KIND
        && !kind.chars().any(char::is_control)
}
