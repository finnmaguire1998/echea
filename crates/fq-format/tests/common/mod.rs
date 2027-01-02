//! Shared by the tests: random songs, and folders that clean up after themselves.

// Each test file uses only part of this.
#![allow(dead_code)]

use std::{
    collections::BTreeSet,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::SystemTime,
};

use fq_format::{Identity, OpenError, Opened, Project};
use fq_model::{
    Captured, Chain, Channels, Clip, ClipId, ClipTimes, Command, CompId, ControlId, DeviceId,
    Effect, Gap, Heard, History, InputSettings, Instrument, KnownInput, Listen, LoopRange,
    MoveKind, Note, NoteMoveKind, NoteMoves, Pad, PadInfo, PresetId, Recorded, Recording, Song,
    Sound, SoundClip, SoundFile, SoundTimes, Swing, TakeId, TakeInfo, Timing, Track, TrackInfo,
    Version, WordLine, Zone, words::Splice,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo, bar_start, grid::GridSize};

/// Instruments that a track can have. No version knows the last one.
pub const KINDS: [&str; 3] = [Track::SYNTH, "freequency.drum-kit", "someone.\"organ\" {2}"];

/// Effects that a track can have. No version knows the last one.
pub const EFFECTS: [&str; 2] = ["freequency.echo", "someone.\"on\": {\"controls\": ["];

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }

    /// As played, now and then.
    pub fn timing(&mut self) -> Option<Timing> {
        (self.below(4) > 0).then(|| Timing {
            grid: GridSize::ALL[self.below(9) as usize],
            strength: 1 + self.below(100) as u8,
        })
    }

    /// An edit of any kind, which the song may refuse.
    pub fn command(&mut self, song: &Song) -> Command {
        let note = Note {
            pitch: 40 + self.below(40) as u8,
            start: self.below(32) as i64 * STEP + self.below(3) as i64,
            length: (1 + self.below(4) as i64) * STEP - 2,
            velocity: 1 + self.below(127) as u8,
        };
        let ids: Vec<_> = song.notes().map(|(id, _)| id).collect();
        let some = ids.get(self.below(ids.len() as u64 + 1) as usize).copied();
        let some = some.unwrap_or(song.new_note_id());
        let count = song.tracks().count() as u64;
        let (id, track) = song.tracks().nth(self.below(count) as usize).unwrap();
        let place = self.below(count + 2) as usize;
        let row: Vec<_> = track.effects().map(|(id, _)| id).collect();
        let effect = row.get(self.below(row.len() as u64 + 1) as usize).copied();
        // The instrument, or one of the effects.
        let device = effect.unwrap_or(track.instrument().0);
        let effect = effect.unwrap_or(song.new_device_id());
        let clips: Vec<_> = track.clips().map(|(id, clip)| (id, clip.times())).collect();
        let clip = clips.get(self.below(clips.len().max(1) as u64) as usize);
        let missing = (song.new_clip_id(), ClipTimes::new(0, 4 * STEP));
        let (clip, times) = clip.copied().unwrap_or(missing);
        let pads: Vec<_> = track.pads().map(|(id, _)| id).collect();
        let pad = pads
            .get(self.below(pads.len() as u64 + 1) as usize)
            .copied();
        let pad = pad.unwrap_or(song.new_pad_id());
        let pad_device = song.pad(pad).map(|pad| pad.instrument().0);
        let sounds: Vec<_> = track.sound_clips().collect();
        let old = sounds.get(self.below(sounds.len() as u64 + 1) as usize);
        let versions: Vec<_> = track.versions().map(|(id, _)| id).collect();
        let version = versions[self.below(versions.len() as u64) as usize];
        // Names that could be taken for something else in the file.
        let version_name = ["Loud", "\"clips\": [{", "\\\"}", "\"parked\": 🎹"];
        let version_name = version_name[self.below(4) as usize];
        match self.below(54) {
            // Seldom, because what waits in another version is not in anyone's way.
            53 => match self.below(12) {
                10 | 11 if old.is_some() => self.takes_command(*old.unwrap()),
                0..3 => {
                    let mut new = Version::new(version_name);
                    if !track.is_sound() && self.below(2) == 0 {
                        new = new.with_clip(song.new_clip_id(), self.clip(song));
                    }
                    Command::AddVersion(id, track.new_version_id(), Box::new(new))
                }
                3..6 => Command::SwitchVersion(id, version),
                6 => Command::RemoveVersion(id, version),
                8 | 9 => {
                    let channel = self.below(1_000) as u32;
                    // Names that could be taken for something else in the file.
                    let input = KnownInput {
                        id: version_name.into(),
                        name: ["Mic", "\"lanes\": [{"][self.below(2) as usize].into(),
                    };
                    let input = InputSettings {
                        input: (self.below(3) > 0).then_some(input),
                        channels: [Channels::Mono, Channels::Stereo][self.below(2) as usize](
                            channel,
                        ),
                        armed: self.below(2) == 0,
                        listen: [Listen::Auto, Listen::Always, Listen::Off][self.below(3) as usize],
                        with_effects: self.below(2) == 0,
                        replaces: self.below(2) == 0,
                    };
                    Command::SetInput(id, Box::new(input))
                }
                _ => Command::RenameVersion(id, version, version_name.into()),
            },
            45 | 46 => {
                let track = new_sound_track(song);
                Command::AddTrack(song.new_track_id(), place, Box::new(track))
            }
            47 | 48 => {
                // Names that could be taken for something else in the file.
                const NAMES: [&str; 4] = ["Loop.wav", "\"sounds\": [{", "\\\"}", "\"samples\": 🎹"];
                let frames = 64 + self.below(2_000_000);
                let sound = SoundFile {
                    file: format!("{:016x}.wav", self.below(1 << 62)),
                    name: NAMES[self.below(4) as usize].into(),
                    sample_rate: 1 + self.below(1 << 32).min(u64::from(u32::MAX) - 1) as u32,
                    frames,
                };
                let times = self.sound_times(frames);
                let clip = Box::new(SoundClip::new(sound, times));
                Command::AddSoundClip(id, song.new_clip_id(), clip)
            }
            49 => Command::RemoveClip(old.map_or(song.new_clip_id(), |(id, _)| *id)),
            50 | 51 => {
                let (clip, frames) = old.map_or((song.new_clip_id(), 64), |(id, clip)| {
                    (*id, clip.sound.frames)
                });
                let to = song.tracks().nth(self.below(count) as usize).unwrap().0;
                Command::ChangeSoundClip(clip, to, self.sound_times(frames))
            }
            52 => {
                let count = song.words().len() as u64;
                let at = self.below(count + 1) as usize;
                let remove = self.below(2).min(count - at as u64) as usize;
                let word = |random: &mut Self| {
                    let at = (random.below(3) > 0).then(|| random.below(64) as i64 * STEP);
                    WordLine::new(
                        ["", "la", "\"notes\": [{", "über"][random.below(4) as usize],
                        at,
                    )
                };
                let insert = (0..self.below(3)).map(|_| word(self)).collect();
                Command::SpliceWords(Splice { at, remove, insert })
            }
            43 | 44 => Command::SetTiming(clip, self.timing()),
            39..=41 => {
                let kind = NoteMoveKind::ALL[self.below(3) as usize];
                Command::SetNoteMoves(some, kind, self.points(kind))
            }
            42 => {
                let moves = Box::new(self.note_moves());
                Command::AddMovingNote(clip, song.new_note_id(), note, moves)
            }
            34 | 35 => {
                let mut sound = Sound::default();
                sound.set_preset((self.below(2) > 0).then(|| PresetId(self.below(9) as u32)));
                for _ in 0..self.below(3) {
                    let value = self.below(100) as f32 / 7.0;
                    let control = ControlId(self.below(5) as u32);
                    sound.set_control(control, Some(value)).unwrap();
                }
                let file = SoundFile {
                    file: format!("{:016x}.wav", self.below(1 << 62)),
                    name: "Kick.wav".into(),
                    sample_rate: 48_000,
                    frames: 64 + self.below(1_000),
                };
                let instrument = Instrument {
                    kind: KINDS[self.below(3) as usize].into(),
                    sound,
                    zone: (self.below(4) == 0).then(|| Zone::whole(file)),
                    recorded: (self.below(3) == 0).then(|| self.recorded()),
                };
                Command::SetInstrument(id, song.new_device_id(), Box::new(instrument))
            }
            36..=38 => {
                let kind = MoveKind::ALL[self.below(3) as usize];
                let start = self.below(8) as i64 * STEP;
                let end = start + (1 + self.below(8) as i64) * STEP;
                let moves = self.moves(kind, start..end);
                Command::SetMoves(clip, kind, start..end, moves)
            }
            26 => {
                let rack = new_track(song).with_kind(Track::RACK);
                Command::AddTrack(song.new_track_id(), place, Box::new(rack))
            }
            27 | 28 => {
                let new = Pad::new(self.pad_info(), song.new_device_id());
                let file = format!("{:016x}.wav", self.below(1 << 62));
                let zone = (self.below(2) == 0).then(|| Zone::whole(sound(&file, 5_000)));
                let new = new.with_kind(KINDS[self.below(3) as usize]).with_zone(zone);
                Command::AddPad(id, song.new_pad_id(), Box::new(new))
            }
            29 => Command::RemovePad(pad),
            30 => {
                let mut info = self.pad_info();
                let other = pads.get(self.below(pads.len() as u64 + 1) as usize);
                info.cut_by = other.copied().into_iter().collect();
                Command::ChangePad(pad, info)
            }
            31 => {
                let new = Effect::new(EFFECTS[self.below(2) as usize]);
                Command::AddEffect(Chain::Pad(pad), song.new_device_id(), 0, Box::new(new))
            }
            32 | 33 => {
                let value = (self.below(4) > 0).then_some(self.below(100) as f32 / 7.0);
                let device = pad_device.unwrap_or(song.new_device_id());
                Command::SetControl(device, ControlId(self.below(5) as u32), value)
            }
            24 | 25 => {
                // Names that could be taken for something else in the file.
                const NAMES: [&str; 4] = ["Kick.wav", "\"clips\": [{", "\\\"}", "\"notes\": 🎹"];
                let frames = 64 + self.below(2_000_000);
                let mut zone = Zone::whole(SoundFile {
                    file: format!("{:016x}.wav", self.below(1 << 62)),
                    name: NAMES[self.below(4) as usize].into(),
                    sample_rate: 1 + self.below(1 << 32).min(u64::from(u32::MAX) - 1) as u32,
                    frames,
                });
                zone.start = self.below(frames - 63);
                zone.loop_end = zone.loop_start + 64 + self.below(frames - 63);
                let own = track.instrument().0;
                let device = pad_device.filter(|_| self.below(2) == 0).unwrap_or(own);
                Command::SetZone(device, (self.below(4) > 0).then(|| Box::new(zone)))
            }
            23 => Command::SetMainVolume(self.below(6_600_001) as f32 / 1e5 - 60.0),
            18 | 19 => {
                let mut new = Effect::new(EFFECTS[self.below(2) as usize]);
                new = new.with_on(self.below(2) == 0);
                let place = self.below(row.len() as u64 + 2) as usize;
                Command::AddEffect(Chain::Track(id), song.new_device_id(), place, Box::new(new))
            }
            20 => Command::RemoveEffect(effect),
            21 => Command::MoveEffect(effect, self.below(row.len() as u64 + 2) as usize),
            22 => Command::SwitchEffect(effect, self.below(2) == 0),
            12 | 13 => {
                let new = self.clip(song);
                Command::AddClip(id, song.new_clip_id(), Box::new(new))
            }
            14 => Command::RemoveClip(clip),
            15 | 16 => {
                let mut to =
                    |place: i64| (place + self.below(64) as i64 * STEP / 4 - 8 * STEP).max(0);
                let (start, end) = (to(times.start), to(times.end()));
                let times = times.with_edges(start, end).unwrap_or(times);
                let track = song.tracks().nth(self.below(count) as usize).unwrap().0;
                Command::ChangeClip(clip, track, times)
            }
            17 => Command::SetLoop(LoopRange {
                start: self.below(9) as i64 * STEP + self.below(2) as i64,
                length: self.below(9) as i64 * STEP + self.below(2) as i64,
                on: self.below(2) == 0,
            }),
            // Any number at all, including those that no version knows.
            10 => {
                let id =
                    ControlId([self.below(5), self.below(1 << 32)][self.below(2) as usize] as u32);
                let value = f32::from_bits(self.below(1 << 32) as u32);
                Command::SetControl(device, id, (self.below(4) > 0).then_some(value))
            }
            11 => {
                let preset = PresetId(self.below(1 << 32) as u32);
                Command::SetPreset(device, (self.below(3) > 0).then_some(preset))
            }
            8 => match self.below(4) {
                0 => Command::RemoveTrack(id),
                1 => Command::MoveTrack(id, place),
                _ => {
                    let track = new_track(song).with_kind(KINDS[self.below(3) as usize]);
                    Command::AddTrack(song.new_track_id(), place, Box::new(track))
                }
            },
            9 => {
                // Names that could be taken for something else in the file.
                const NAMES: [&str; 5] = ["Bass", "{\"lanes\": [", "\\\"}", "\"notes\"", "Süß 🎹"];
                let info = TrackInfo {
                    name: NAMES[self.below(5) as usize].into(),
                    color: self.below(8) as u8,
                    volume_db: self.below(6_600_001) as f32 / 1e5 - 60.0,
                    pan: self.below(2_000_001) as f32 / 1e6 - 1.0,
                    muted: self.below(2) == 0,
                };
                Command::ChangeTrack(id, info)
            }
            0 => Command::RemoveNote(some),
            1 | 2 => Command::ChangeNote(some, note),
            // Not a round number, to show that nothing is lost.
            3 => Command::SetTempo(Tempo::new(20.0 + self.below(2800) as f64 / 10.1).unwrap()),
            4 => {
                let grid = [GridSize::Eighth, GridSize::Sixteenth][self.below(2) as usize];
                let late = self.below(grid.ticks() as u64 / 2 + 1) as i64;
                Command::SetSwing(Swing { grid, late })
            }
            _ => Command::AddNote(clip, song.new_note_id(), note),
        }
    }

    /// Any part of a file with this many samples, in the first 32 bars.
    fn sound_times(&mut self, frames: u64) -> SoundTimes {
        let from = self.below(frames - 63);
        SoundTimes {
            start: self.below(32 * 16 * STEP as u64) as i64,
            from,
            length: 64 + self.below(frames - from - 63),
        }
    }

    /// An instrument of up to four recordings, with any allowed values.
    fn recorded(&mut self) -> Arc<Recorded> {
        // Names that could be taken for something else in the file.
        const NAMES: [&str; 4] = ["Grand", "\"zones\": [{", "\\\"}", "\"recording\": \"🎹"];
        let recordings = (0..=self.below(4)).map(|_| {
            let frames = 64 + self.below(1_000_000);
            let start = self.below(frames - 63);
            let plays_on = self.below(3) == 0;
            let low = self.below(128) as u8;
            Recording {
                sound: SoundFile {
                    file: format!("{:016x}.ogg", self.below(1 << 62)),
                    name: NAMES[self.below(4) as usize].into(),
                    sample_rate: 48_000,
                    frames,
                },
                key: self.below(128) as u8,
                keys: (low, low + self.below(128 - u64::from(low)) as u8),
                soft: self.below(2) == 0,
                cents: self.below(2_001) as f32 / 9.3 - 100.0,
                gain_db: self.below(2_001) as f32 / 93.0 - 10.0,
                repeat: (!plays_on && self.below(2) == 0).then_some((start, frames)),
                plays_on,
            }
        });
        let recordings = recordings.collect();
        let name = NAMES[self.below(4) as usize].into();
        Arc::new(Recorded { name, recordings })
    }

    /// A clip of any allowed shape with a note, somewhere in the first 32 bars.
    fn clip(&mut self, song: &Song) -> Clip {
        let mut ticks = |least: i64, most: i64| least + self.below((most - least) as u64) as i64;
        let loop_start = ticks(0, 2) * ticks(0, 8 * STEP);
        let loop_length = ticks(STEP, 40 * STEP);
        let times = ClipTimes {
            start: ticks(0, 32 * 16) * STEP,
            length: ticks(STEP, 60 * STEP),
            offset: ticks(0, loop_start + loop_length),
            loop_start,
            loop_length,
        };
        let note = Note {
            pitch: 90,
            start: ticks(0, 50 * STEP),
            length: STEP,
            velocity: 64,
        };
        let kind = MoveKind::ALL[self.below(3) as usize];
        let clip = Clip::new(times).with_moves(kind, self.moves(kind, 0..40 * STEP));
        let id = song.new_note_id();
        clip.with_notes([(id, note)])
            .with_note_moves(id, self.note_moves())
    }

    /// Something about the takes of this clip. It gets some if it has none.
    fn takes_command(&mut self, (id, clip): (ClipId, &SoundClip)) -> Command {
        // Names that could be taken for something else in the file.
        const NAMES: [&str; 4] = ["Best", "\"clips\": [{", "\"comps\": [", "[7, 8]"];
        let name = NAMES[self.below(4) as usize];
        let Some(takes) = clip.takes.as_ref().filter(|_| self.below(3) > 0) else {
            let mut takes = clip.as_takes();
            for _ in 0..1 + self.below(3) {
                let mut take = takes.all().next().unwrap().1.clone();
                take.at -= self.below(3) as i64;
                take.info.remark = name.into();
                take.info.stars = self.below(6) as u8;
                let gap = |n| Gap {
                    at: n,
                    silent: n * 7,
                    cut: n % 2,
                };
                take.captured = (self.below(3) > 0).then(|| {
                    Arc::new(Captured {
                        place: self.below(9) as i64 - 4,
                        correction: self.below(900) as i64,
                        gaps: (0..self.below(3)).map(gap).collect(),
                        too_loud: (0..self.below(3)).collect(),
                    })
                });
                takes = takes.with_new(take).0;
            }
            let clip = SoundClip::with_takes(takes, clip.times).unwrap();
            return Command::SetSoundClip(id, Box::new(clip));
        };
        let take = TakeId::new(self.below(takes.count() as u64));
        let comp = CompId::new(self.below(2));
        match self.below(5) {
            0 => Command::Hear(id, Heard::Take(take)),
            1 => Command::Hear(id, Heard::Comp(comp)),
            2 => {
                let info = TakeInfo {
                    stars: self.below(6) as u8,
                    remark: name.into(),
                };
                Command::ChangeTake(id, take, info)
            }
            3 => Command::SetComp(id, comp, None),
            _ => {
                let start = self.below(20_000);
                let chosen = takes.choose(start..start + 9_000, take);
                let chosen = chosen.map(|(_, chosen)| {
                    let mut chosen = chosen.with_shift(1, self.below(500) as i64 - 250);
                    chosen.name = name.into();
                    chosen.regions[0].gain_db = self.below(100) as f32 / 9.3;
                    Box::new(chosen)
                });
                Command::SetComp(id, comp, chosen)
            }
        }
    }

    /// Up to four points of a note, with any allowed values.
    fn points(&mut self, kind: NoteMoveKind) -> Vec<(i64, i16)> {
        let values = kind.values();
        let count = i64::from(*values.end()) - i64::from(*values.start()) + 1;
        let mut tick = 0;
        let points = (0..self.below(5)).map(|_| {
            tick += 1 + self.below(STEP as u64) as i64;
            (tick - 1, values.start() + self.below(count as u64) as i16)
        });
        points.collect()
    }

    fn note_moves(&mut self) -> NoteMoves {
        let kinds = NoteMoveKind::ALL.into_iter();
        kinds.fold(NoteMoves::default(), |moves, kind| {
            moves.with(kind, self.points(kind))
        })
    }

    /// Up to five movements in order, with any allowed values.
    fn moves(&mut self, kind: MoveKind, range: Range<i64>) -> Vec<(i64, i16)> {
        let values = kind.values();
        let count = i64::from(*values.end()) - i64::from(*values.start()) + 1;
        let mut moves = Vec::new();
        let mut tick = range.start;
        for _ in 0..self.below(6) {
            tick += self.below((range.end - tick) as u64) as i64;
            moves.push((tick, values.start() + self.below(count as u64) as i16));
            tick += 1;
            if tick >= range.end {
                break;
            }
        }
        moves
    }

    pub fn edit(&mut self, history: &mut History, count: usize) {
        for _ in 0..count {
            let command = self.command(history.song());
            history.end_step();
            let _ = history.apply(command);
            if self.below(10) == 0 {
                history.undo();
            }
        }
    }

    /// Settings for a pad, with a name that could be taken for something else in the file.
    fn pad_info(&mut self) -> PadInfo {
        const NAMES: [&str; 4] = ["Kick", "\"cut_by\": [", "\"note\":", "{\"instrument\":"];
        PadInfo {
            note: 36 + self.below(24) as u8,
            name: NAMES[self.below(4) as usize].into(),
            color: self.below(8) as u8,
            volume_db: self.below(6_600_001) as f32 / 1e5 - 60.0,
            pan: self.below(2_000_001) as f32 / 1e6 - 1.0,
            muted: self.below(2) == 0,
            cut_by: BTreeSet::new(),
        }
    }

    /// A song with a drum rack that has some pads.
    pub fn rack_song(&mut self) -> Song {
        let mut history = History::default();
        let rack = new_track(history.song()).with_kind(Track::RACK);
        let (id, clip) = (history.song().new_track_id(), history.song().new_clip_id());
        assert!(rack.clips().any(|(c, _)| c == clip));
        history
            .apply(Command::AddTrack(id, 1, Box::new(rack)))
            .unwrap();
        for _ in 0..8 {
            let new = Pad::new(self.pad_info(), history.song().new_device_id());
            let add = Command::AddPad(id, history.song().new_pad_id(), Box::new(new));
            let _ = history.apply(add);
        }
        self.edit(&mut history, 200);
        history.song().clone()
    }

    pub fn song(&mut self) -> Song {
        let mut history = History::default();
        self.edit(&mut history, 100);
        history.song().clone()
    }
}

/// Saves a new song in a folder.
pub fn create(folder: &Path, song: &Song) -> Result<Project, OpenError> {
    create_from(folder, song, None)
}

/// Saves a song that came from another project in a folder, with its sounds.
pub fn create_from(
    folder: &Path,
    song: &Song,
    from: Option<&Project>,
) -> Result<Project, OpenError> {
    let from = from.map(Project::media);
    let identity = Identity::new(SystemTime::now());
    Project::create(folder, song, &identity, from.as_ref())
}

/// Saves a new song in a folder and closes it.
pub fn saved(folder: &Folder, song: &Song) -> PathBuf {
    let path = folder.join("Song.echea");
    create(&path, song).unwrap().close().unwrap();
    path
}

/// What the file of a new song holds.
pub fn text_of(song: &Song) -> String {
    let folder = Folder::new();
    fs::read_to_string(saved(&folder, song).join("project.json")).unwrap()
}

/// Opens a project whose file holds this text, and checks that nothing in the
/// folder changes unless it can be edited.
pub fn open_text(text: &str) -> Result<Opened, OpenError> {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("project.json"), text).unwrap();
    let before = contents(&path);
    let opened = Project::open(&path);
    if !matches!(&opened, Ok(opened) if opened.project.is_some()) {
        assert_eq!(contents(&path), before);
    }
    opened
}

/// A sound file with a name that people might use.
pub fn sound(file: &str, frames: u64) -> SoundFile {
    SoundFile {
        file: file.into(),
        name: "Kick 04.wav".into(),
        sample_rate: 44_100,
        frames,
    }
}

/// Gives the first instrument all of this sound.
pub fn set_sound(file: &str) -> Command {
    let zone = Zone::whole(sound(file, 1_000));
    Command::SetZone(first_synth(), Some(Box::new(zone)))
}

pub fn song_with_sound(file: &str) -> Song {
    let mut song = Song::default();
    song.apply(set_sound(file)).unwrap();
    song
}

/// A track with an empty clip of two bars, and ids that are free.
pub fn new_track(song: &Song) -> Track {
    let track = Track::new(song.new_track_info(), song.new_device_id());
    track.with_clip(song.new_clip_id(), two_bars())
}

/// An empty sound track, with ids that are free.
pub fn new_sound_track(song: &Song) -> Track {
    Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND)
}

pub fn two_bars() -> Clip {
    Clip::new(ClipTimes::new(0, bar_start(2)))
}

/// The instrument that a new song has.
pub fn first_synth() -> DeviceId {
    DeviceId::new(0)
}

/// The clip that a new song has.
pub fn first_clip() -> ClipId {
    ClipId::new(0)
}

/// A new, empty folder that is deleted at the end of the test.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("fq-format-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Every file in a folder and what it holds.
pub fn contents(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect();
    files.sort();
    files
}
