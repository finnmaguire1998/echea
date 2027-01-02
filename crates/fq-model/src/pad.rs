//! The pads of a drum rack: up to 64 sounds in one track, each played by its own note.

use std::collections::BTreeSet;

use crate::track::is_good_kind;
use crate::{DeviceId, EditError, Effect, Sound, Track, TrackInfo, Zone};

/// Identifies a pad for as long as the song exists. Never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PadId(pub(crate) u64);

impl PadId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// What a person can change about a pad, apart from its sound.
#[derive(Clone, Debug, PartialEq)]
pub struct PadInfo {
    /// The note that plays it. No two pads of a track share one.
    pub note: u8,
    /// These five have the same limits as in [`TrackInfo`].
    pub name: String,
    pub color: u8,
    pub volume_db: f32,
    pub pan: f32,
    pub muted: bool,
    /// A hit on any of these pads stops this one. Never itself.
    pub cut_by: BTreeSet<PadId>,
}

impl PadInfo {
    /// The same, if a pad may be like this. Whether the other pads are there is checked by
    /// the song.
    pub(crate) fn checked(mut self) -> Result<Self, EditError> {
        let info = TrackInfo {
            name: self.name,
            color: self.color,
            volume_db: self.volume_db,
            pan: self.pan,
            muted: self.muted,
        };
        let info = info.checked().map_err(|_| EditError::BadPad)?;
        if self.note > crate::MIDI_MAX {
            return Err(EditError::BadPad);
        }
        (self.name, self.volume_db, self.pan) = (info.name, info.volume_db, info.pan);
        Ok(self)
    }
}

/// A sound with its own effects.
#[derive(Clone, Debug, PartialEq)]
pub struct Pad {
    pub(crate) info: PadInfo,
    pub(crate) instrument_id: DeviceId,
    pub(crate) kind: String,
    pub(crate) sound: Sound,
    pub(crate) zone: Option<Zone>,
    /// In the order that the sound travels.
    pub(crate) effects: Vec<(DeviceId, Effect)>,
    /// The pads that this one stopped before it was removed, so that undo can put that
    /// back. Always empty while the pad is in a song.
    pub(crate) cuts: BTreeSet<PadId>,
}

impl Pad {
    /// A pad with a synth that has its default sound.
    pub fn new(info: PadInfo, instrument: DeviceId) -> Self {
        Self {
            info,
            instrument_id: instrument,
            kind: Track::SYNTH.into(),
            sound: Sound::default(),
            zone: None,
            effects: Vec::new(),
            cuts: BTreeSet::new(),
        }
    }

    /// Gives the pad another instrument, by its permanent ID. Checked when it joins a song.
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = kind.into();
        self
    }

    /// Gives the instrument this sound.
    pub fn with_sound(mut self, sound: Sound) -> Self {
        self.sound = sound;
        self
    }

    /// Gives the instrument a sound to play, or takes it away. Checked when the pad joins a
    /// song.
    pub fn with_zone(mut self, zone: Option<Zone>) -> Self {
        self.zone = zone;
        self
    }

    /// Adds an effect after the others. Checked when the pad joins a song.
    pub fn with_effect(mut self, id: DeviceId, effect: Effect) -> Self {
        self.effects.push((id, effect));
        self
    }

    /// Says which pads this one stops when it is put back into a song. For reading a journal.
    pub fn with_cuts(mut self, cuts: impl IntoIterator<Item = PadId>) -> Self {
        self.cuts = cuts.into_iter().collect();
        self
    }

    pub fn info(&self) -> &PadInfo {
        &self.info
    }

    /// What plays the note, and what it is set to.
    pub fn instrument(&self) -> (DeviceId, &Sound) {
        (self.instrument_id, &self.sound)
    }

    /// The sound that its instrument plays, and which part of it. Most instruments need none.
    pub fn zone(&self) -> Option<&Zone> {
        self.zone.as_ref()
    }

    /// The permanent ID of its instrument, which this version may not have.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// In the order that the sound travels.
    pub fn effects(&self) -> impl Iterator<Item = (DeviceId, &Effect)> + '_ {
        self.effects.iter().map(|(id, effect)| (*id, effect))
    }

    /// The pads that this one stops when it is put back into a song. Empty unless it was
    /// removed from one.
    pub fn cuts(&self) -> impl Iterator<Item = PadId> + '_ {
        self.cuts.iter().copied()
    }

    /// The instrument and every effect.
    pub(crate) fn sounds(&self) -> impl Iterator<Item = (DeviceId, &Sound)> + '_ {
        let effects = self.effects().map(|(id, effect)| (id, &effect.sound));
        std::iter::once(self.instrument()).chain(effects)
    }

    /// Whether a song may have a pad like this, apart from its ids and its note.
    pub(crate) fn check(&mut self) -> Result<(), EditError> {
        self.info = self.info.clone().checked()?;
        if !is_good_kind(&self.kind) {
            return Err(EditError::BadDevice);
        }
        // There are no pads inside pads.
        if self.kind == Track::RACK {
            return Err(EditError::BadPad);
        }
        if let Some(zone) = &self.zone {
            zone.check()?;
        }
        for (_, effect) in &self.effects {
            effect.check()?;
        }
        if self.effects.len() > Track::MOST_EFFECTS {
            return Err(EditError::TooManyEffects);
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use fq_time::TICKS_PER_SIXTEENTH as STEP;

    use super::*;
    use crate::tests::note;
    use crate::{
        Chain, Clip, ClipId, ClipTimes, Command, ControlId, History, Note, PresetId, Song, TrackId,
        TrackInfo,
    };

    pub fn info(note: u8) -> PadInfo {
        PadInfo {
            note,
            name: format!("Pad {note}"),
            color: 1,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: BTreeSet::new(),
        }
    }

    pub fn pad(song: &Song, note: u8) -> Pad {
        Pad::new(info(note), song.new_device_id())
    }

    /// Adds an empty rack at the end, with a clip.
    pub fn rack(song: &mut Song) -> (TrackId, ClipId) {
        let (id, clip) = (song.new_track_id(), song.new_clip_id());
        let track = Track::new(song.new_track_info(), song.new_device_id())
            .with_kind(Track::RACK)
            .with_clip(clip, Clip::new(ClipTimes::new(0, fq_time::bar_start(2))));
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        (id, clip)
    }

    fn add(song: &mut Song, track: TrackId, note: u8) -> Result<PadId, EditError> {
        let id = song.new_pad_id();
        let new = pad(song, note);
        song.apply(Command::AddPad(track, id, Box::new(new)))
            .map(|_| id)
    }

    fn cut_by(song: &Song, id: PadId) -> Vec<PadId> {
        song.pad(id)
            .unwrap()
            .info()
            .cut_by
            .iter()
            .copied()
            .collect()
    }

    fn change(song: &mut Song, id: PadId, edit: impl FnOnce(&mut PadInfo)) -> Command {
        let mut info = song.pad(id).unwrap().info().clone();
        edit(&mut info);
        song.apply(Command::ChangePad(id, info)).unwrap()
    }

    #[test]
    fn each_pad_command_returns_its_opposite() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let empty = song.clone();
        let (id, new) = (song.new_pad_id(), pad(&song, 36));
        let undo = song.apply(Command::AddPad(track, id, Box::new(new.clone())));
        assert_eq!(undo, Ok(Command::RemovePad(id)));
        assert_eq!(song.pad(id), Some(&new));
        assert_ne!(song, empty);
        let before = song.clone();
        let louder = PadInfo {
            volume_db: 3.0,
            ..info(38)
        };
        let undo = song.apply(Command::ChangePad(id, louder.clone())).unwrap();
        assert_eq!(undo, Command::ChangePad(id, info(36)));
        assert_eq!(song.pad(id).unwrap().info(), &louder);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        let undo = song.apply(Command::RemovePad(id)).unwrap();
        assert_eq!(undo, Command::AddPad(track, id, Box::new(new)));
        assert_eq!(song.pad(id), None);
        assert_eq!(song, empty);
        assert_ne!(song.new_pad_id(), id);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn pads_are_in_order_of_their_notes() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let ids: Vec<_> = [50, 36, 42]
            .map(|note| add(&mut song, track, note).unwrap())
            .to_vec();
        let order = |song: &Song| {
            let pads = song.track(track).unwrap().pads();
            pads.map(|(id, _)| id).collect::<Vec<_>>()
        };
        assert_eq!(order(&song), [ids[1], ids[2], ids[0]]);
        change(&mut song, ids[1], |info| info.note = 60);
        assert_eq!(order(&song), [ids[2], ids[0], ids[1]]);
        assert_eq!(song.track(TrackId(0)).unwrap().pads().count(), 0);
    }

    #[test]
    fn a_removed_pad_comes_back_with_everything_that_it_cut() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let [a, b, c] = [36, 37, 38].map(|note| add(&mut song, track, note).unwrap());
        change(&mut song, a, |info| info.cut_by = [b, c].into());
        change(&mut song, b, |info| info.cut_by = [a].into());
        change(&mut song, c, |info| info.cut_by = [a, b].into());
        let before = song.clone();
        let undo = song.apply(Command::RemovePad(a)).unwrap();
        assert_eq!(cut_by(&song, b), []);
        assert_eq!(cut_by(&song, c), [b]);
        let redo = song.apply(undo.clone()).unwrap();
        assert_eq!(song, before);
        assert_eq!(redo, Command::RemovePad(a));
        // Two at once, undone in reverse.
        let first = song.apply(Command::RemovePad(a)).unwrap();
        let second = song.apply(Command::RemovePad(b)).unwrap();
        song.apply(second).unwrap();
        song.apply(first).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn pads_have_sounds_and_effects_of_their_own() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        let instrument = song.pad(id).unwrap().instrument().0;
        let control = ControlId(30);
        song.apply(Command::SetControl(instrument, control, Some(2.0)))
            .unwrap();
        song.apply(Command::SetPreset(instrument, Some(PresetId(2))))
            .unwrap();
        assert_eq!(song.sound(instrument).unwrap().control(control), Some(2.0));

        let [first, second] = [(); 2].map(|()| {
            let effect = song.new_device_id();
            let new = Box::new(Effect::new("freequency.echo"));
            let add = Command::AddEffect(Chain::Pad(id), effect, usize::MAX, new);
            assert_eq!(song.apply(add), Ok(Command::RemoveEffect(effect)));
            effect
        });
        let row = |song: &Song| {
            let effects = song.pad(id).unwrap().effects();
            effects.map(|(id, _)| id).collect::<Vec<_>>()
        };
        let before = song.clone();
        let undo = song.apply(Command::MoveEffect(second, 0)).unwrap();
        assert_eq!(row(&song), [second, first]);
        song.apply(undo).unwrap();
        let undo = song.apply(Command::SwitchEffect(first, false)).unwrap();
        assert!(!song.effect(first).unwrap().is_on());
        song.apply(undo).unwrap();
        song.apply(Command::SetControl(first, control, Some(1.0)))
            .unwrap();
        assert_eq!(song.sound(first).unwrap().control(control), Some(1.0));
        song.apply(Command::SetControl(first, control, None))
            .unwrap();
        let undo = song.apply(Command::RemoveEffect(first)).unwrap();
        assert!(matches!(
            undo,
            Command::AddEffect(Chain::Pad(chain), ..) if chain == id
        ));
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        assert_eq!(song.track(track).unwrap().effects().count(), 0);
        // A device id is used only once, wherever it is.
        let taken = Command::AddEffect(
            Chain::Track(track),
            first,
            0,
            Box::new(Effect::new("freequency.echo")),
        );
        assert_eq!(song.apply(taken), Err(EditError::IdInUse));
        let taken = Pad::new(info(40), instrument);
        let add = Command::AddPad(track, song.new_pad_id(), Box::new(taken));
        assert_eq!(song.apply(add), Err(EditError::IdInUse));
        // Removing the pad takes them with it.
        let undo = song.apply(Command::RemovePad(id)).unwrap();
        assert_eq!(song.sound(instrument), None);
        assert_eq!(song.effect(first), None);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn a_rack_is_removed_and_put_back_with_its_pads() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        let instrument = song.pad(id).unwrap().instrument().0;
        let before = song.clone();
        let undo = song.apply(Command::RemoveTrack(track)).unwrap();
        assert_eq!(song.pad(id), None);
        assert_eq!(song.sound(instrument), None);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        assert_ne!(song.new_pad_id(), id);
        assert_ne!(song.new_device_id(), instrument);
    }

    #[test]
    fn notes_stay_when_their_pad_goes() {
        let mut song = Song::default();
        let (track, clip) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        let hit = song.new_note_id();
        song.apply(Command::AddNote(clip, hit, note(36, 0, 1)))
            .unwrap();
        song.apply(Command::RemovePad(id)).unwrap();
        assert_eq!(song.note(hit), Some(note(36, 0, 1)));
    }

    #[test]
    fn moving_a_pad_takes_its_notes_in_one_step() {
        let mut song = Song::default();
        let (track, clip) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        let hit = song.new_note_id();
        song.apply(Command::AddNote(clip, hit, note(36, 0, 2)))
            .unwrap();
        let orphan = song.new_note_id();
        song.apply(Command::AddNote(clip, orphan, note(40, 1, 2)))
            .unwrap();
        let mut history = History::new(song);
        let before = history.song().clone();
        let moved = |to| {
            let step = Note {
                pitch: to,
                start: 0,
                length: 2 * STEP,
                velocity: 100,
            };
            [
                Command::ChangePad(id, info(to)),
                Command::ChangeNote(hit, step),
            ]
        };
        // Note 40 has a note in the way, so nothing changes.
        assert_eq!(history.apply_to(None, &moved(40)), Err(EditError::Overlap));
        assert_eq!(history.song(), &before);
        history.apply_to(None, &moved(38)).unwrap();
        assert_eq!(history.song().note(hit).unwrap().pitch, 38);
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(history.redo());
        assert_eq!(history.song().pad(id).unwrap().info().note, 38);
    }

    #[test]
    fn a_drag_of_two_pads_is_small_and_leaves_no_step_if_it_comes_back() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let ids = [36, 38].map(|note| add(&mut song, track, note).unwrap());
        let mut history = History::new(song.clone());
        let level = |history: &History, id, volume_db| {
            let mut info = history.song().pad(id).unwrap().info().clone();
            info.volume_db = volume_db;
            Command::ChangePad(id, info)
        };
        // Each movement of the pointer changes one and then the other.
        for volume_db in [-1.0, -2.0, -3.0, 0.0] {
            for id in ids {
                let command = level(&history, id, volume_db);
                history.apply(command).unwrap();
            }
            assert_eq!(history.undo.last().map(Vec::len), Some(2));
        }
        history.end_step();
        assert!(!history.can_undo());
    }

    #[test]
    fn a_rack_takes_64_pads_and_a_song_256() {
        let mut song = Song::default();
        let mut racks = Vec::new();
        for _ in 0..4 {
            let (track, _) = rack(&mut song);
            for note in 0..Track::MOST_PADS as u8 {
                add(&mut song, track, note).unwrap();
            }
            racks.push(track);
        }
        assert_eq!(add(&mut song, racks[0], 100), Err(EditError::TooManyPads));
        let (fifth, _) = rack(&mut song);
        assert_eq!(add(&mut song, fifth, 100), Err(EditError::TooManyPads));
        // A whole rack is refused too.
        let mut track = Track::new(song.new_track_info(), song.new_device_id());
        track = track.with_kind(Track::RACK).with_pad(
            song.new_pad_id(),
            Pad::new(info(1), DeviceId(song.new_device_id().number() + 1)),
        );
        let add = Command::AddTrack(song.new_track_id(), 0, Box::new(track));
        assert_eq!(song.apply(add), Err(EditError::TooManyPads));
    }

    #[test]
    fn bad_pad_commands_change_nothing() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        let other = add(&mut song, track, 37).unwrap();
        let (elsewhere, _) = rack(&mut song);
        let far = add(&mut song, elsewhere, 36).unwrap();
        let before = song.clone();
        let missing = song.new_pad_id();
        let next = song.new_device_id();
        let add_to = |track, note, edit: &dyn Fn(&mut Pad)| {
            let mut new = Pad::new(info(note), next);
            edit(&mut new);
            Command::AddPad(track, missing, Box::new(new))
        };
        let changed = |edit: &dyn Fn(&mut PadInfo)| {
            let mut new = info(36);
            edit(&mut new);
            Command::ChangePad(id, new)
        };
        for (command, error) in [
            (Command::RemovePad(missing), EditError::MissingPad),
            (Command::ChangePad(missing, info(1)), EditError::MissingPad),
            (changed(&|i| i.note = 37), EditError::NoteTaken),
            (changed(&|i| i.note = 128), EditError::BadPad),
            (changed(&|i| i.name = " ".into()), EditError::BadPad),
            (changed(&|i| i.color = TrackInfo::COLORS), EditError::BadPad),
            (changed(&|i| i.volume_db = f32::NAN), EditError::BadPad),
            (changed(&|i| i.pan = 2.0), EditError::BadPad),
            (changed(&|i| i.cut_by = [id].into()), EditError::BadPad),
            (changed(&|i| i.cut_by = [missing].into()), EditError::BadPad),
            (changed(&|i| i.cut_by = [far].into()), EditError::BadPad),
            (add_to(track, 36, &|_| {}), EditError::NoteTaken),
            (add_to(TrackId(0), 40, &|_| {}), EditError::BadPad),
            (add_to(TrackId(99), 40, &|_| {}), EditError::MissingTrack),
            (
                add_to(track, 40, &|p| p.kind = Track::RACK.into()),
                EditError::BadPad,
            ),
            (
                add_to(track, 40, &|p| p.kind = String::new()),
                EditError::BadDevice,
            ),
            (
                add_to(track, 40, &|p| p.info.cut_by = [missing].into()),
                EditError::BadPad,
            ),
            (
                add_to(track, 40, &|p| p.cuts = [far].into()),
                EditError::BadPad,
            ),
            (
                add_to(track, 40, &|p| {
                    p.effects = vec![(next, Effect::new("freequency.echo"))];
                }),
                EditError::IdInUse,
            ),
            (
                add_to(track, 40, &|p| {
                    let ids = 1..=Track::MOST_EFFECTS as u64 + 1;
                    let effect = |i| (DeviceId(next.0 + i), Effect::new("freequency.echo"));
                    p.effects = ids.map(effect).collect();
                }),
                EditError::TooManyEffects,
            ),
            (
                Command::AddPad(track, id, Box::new(Pad::new(info(40), next))),
                EditError::IdInUse,
            ),
        ] {
            assert_eq!(song.apply(command.clone()), Err(error), "{command:?}");
        }
        assert_eq!(song, before);
        assert_eq!(song.new_pad_id(), missing);
        assert_eq!(cut_by(&song, other), []);
    }

    #[test]
    fn dragging_a_pads_volume_is_one_small_step() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        let mut history = History::new(song);
        let before = history.song().clone();
        for i in 1..1000 {
            let volume = PadInfo {
                volume_db: -(i % 50) as f32,
                ..info(36)
            };
            history.apply(Command::ChangePad(id, volume)).unwrap();
        }
        history.end_step();
        history.take_changes();
        // Setting what it already is changes nothing.
        let same = history.song().pad(id).unwrap().info().clone();
        history.apply(Command::ChangePad(id, same)).unwrap();
        assert_eq!(history.take_changes(), []);
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(!history.can_undo());
    }

    #[test]
    fn a_volume_or_pan_of_minus_zero_is_zero_on_a_pad() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let id = add(&mut song, track, 36).unwrap();
        change(&mut song, id, |info| {
            (info.volume_db, info.pan) = (-0.0, -0.0);
        });
        let info = song.pad(id).unwrap().info();
        assert!(info.volume_db.is_sign_positive() && info.pan.is_sign_positive());
    }
}
