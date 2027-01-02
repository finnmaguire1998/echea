//! Plays instruments made of many recordings, with real files.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use fq_model::{Instrument, Note, Recorded, Recording, SoundFile, Track};

use super::{drop_tests::wav, file_tests::Folder, tests::Test, *};

const RATE: u32 = 48_000;
const KEYS: [u8; 3] = [48, 60, 72];

/// A steady sine for each key, which has a loop, and is a wave long enough to hear.
fn recordings(t: &Test) -> Vec<Recording> {
    let media = t.studio.files.media().unwrap();
    let all = KEYS.iter().map(|key| {
        // A whole number of waves, 200 samples each at the middle key.
        let wave = 200.0 / ((f32::from(*key) - 60.0) / 12.0).exp2();
        let samples: Vec<_> = (0..24_000)
            .map(|i| 0.25 * (i as f32 / wave * std::f32::consts::TAU).sin())
            .collect();
        let file = media.add_recording(&wav(RATE, &samples), "wav").unwrap();
        Recording {
            sound: SoundFile {
                file,
                name: format!("Key {key}.wav"),
                sample_rate: RATE,
                frames: 24_000,
            },
            key: *key,
            keys: (0, 127),
            soft: false,
            cents: 0.0,
            gain_db: 0.0,
            repeat: Some((4_000, 24_000)),
            plays_on: false,
        }
    });
    all.collect()
}

impl Test {
    fn use_instrument(&mut self, recordings: Vec<Recording>) {
        let recorded = Recorded {
            name: "Concert grand".into(),
            recordings,
        };
        let instrument = Instrument {
            kind: Track::RECORDED.into(),
            sound: fq_model::Sound::default(),
            zone: None,
            recorded: Some(Arc::new(recorded)),
        };
        let song = self.studio.song();
        let track = song.tracks().next().unwrap().0;
        let set = Command::SetInstrument(track, song.new_device_id(), Box::new(instrument));
        self.studio.apply(set);
        self.studio.refresh();
    }

    /// Gives the first track a recorded instrument, and some notes.
    fn use_recordings(&mut self) -> Vec<Recording> {
        let recordings = recordings(self);
        self.use_instrument(recordings.clone());
        let track = self.studio.song().tracks().next().unwrap().1;
        let clip = track.clips().next().unwrap().0;
        for (i, key) in KEYS.into_iter().enumerate() {
            let note = Note {
                pitch: key + 1,
                start: 4 * i as i64 * TICKS_PER_SIXTEENTH,
                length: 3 * TICKS_PER_SIXTEENTH,
                velocity: 100,
            };
            let add = Command::AddNote(clip, self.studio.song().new_note_id(), note);
            self.studio.apply(add);
        }
        self.studio.history.end_step();
        self.studio.refresh();
        recordings
    }

    fn state(&self) -> &str {
        self.studio.sound_panel.recorded_state(&self.studio.tree)
    }

    /// Exports the song, and returns the file.
    fn exported(&mut self, place: PathBuf) -> Vec<u8> {
        self.export();
        self.export_to(place.clone());
        self.finish();
        fs::read(place).unwrap()
    }
}

fn file_of(project: &Path, recording: &Recording) -> PathBuf {
    project.join("media").join(&recording.sound.file)
}

#[test]
fn a_song_with_a_recorded_instrument_sounds_the_same_on_another_computer() {
    let folder = Folder::new();
    let mut t = folder.start();
    let used = t.use_recordings();
    t.wait_for_sounds();
    t.studio.choose_place(0, &mut t.text);
    assert!(t.level_of_letter() > 0.02);
    let before = t.exported(folder.join("Before.wav"));
    let place = folder.join("Tune.echea");
    t.save_as(place.clone());
    t.quit();
    drop(t);

    // Only the song goes along. The files that it was made from stay behind.
    let other = Folder::new();
    let moved = other.join("Tune.echea");
    fs::rename(&place, &moved).unwrap();
    assert!(used.iter().all(|one| file_of(&moved, one).exists()));
    let mut t = other.start();
    t.open(moved);
    t.wait_for_sounds();
    assert_eq!(t.state(), "");
    assert!(t.level_of_letter() > 0.02);
    assert!(t.exported(other.join("After.wav")) == before);
}

impl Test {
    /// The highest level while a letter is down.
    fn level_of_letter(&mut self) -> f32 {
        if !self.studio.live.shows_keys() {
            self.command_shift_k();
        }
        self.play('a');
        let level = self.listen(4_800);
        self.lift('a');
        self.wait(48_000);
        level
    }
}

#[test]
fn it_is_silent_and_says_loading_until_its_files_are_read() {
    let folder = Folder::new();
    let mut t = folder.start();
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    t.use_recordings();
    assert_eq!(t.state(), "Loading");
    assert_eq!(t.status(), "Reading “Concert grand”…");
    assert_eq!(t.level_of_letter(), 0.0);
    drop(closed);
    t.wait_for_sounds();
    assert_eq!(t.state(), "");
    assert!(t.level_of_letter() > 0.02);
    // The instrument goes, and comes back without reading them again.
    while t
        .studio
        .song()
        .tracks()
        .next()
        .unwrap()
        .1
        .recorded()
        .is_some()
    {
        t.undo();
    }
    t.redo();
    assert!(!t.studio.loader.is_busy());
    assert_eq!(t.state(), "");
    assert!(t.level_of_letter() > 0.02);
}

#[test]
fn an_export_waits_for_the_recordings() {
    let folder = Folder::new();
    let mut t = folder.start();
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    t.use_recordings();
    t.export();
    t.choose_place(Some(folder.join("Early.wav")));
    assert_eq!(t.status(), "Exporting: waiting for the sounds…");
    drop(closed);
    t.wait_for_sounds();
    t.finish();
    let early = fs::read(folder.join("Early.wav")).unwrap();
    assert!(t.exported(folder.join("Late.wav")) == early);
}

#[test]
fn it_says_which_recordings_are_missing_and_plays_the_others() {
    let folder = Folder::new();
    let mut t = folder.start();
    let used = t.use_recordings();
    t.wait_for_sounds();
    let place = folder.join("Tune.echea");
    t.save_as(place.clone());
    t.quit();
    drop(t);

    fs::remove_file(file_of(&place, &used[1])).unwrap();
    let mut t = folder.start();
    t.open(place.clone());
    t.wait_for_sounds();
    assert_eq!(t.state(), "1 recording missing or damaged");
    let why = "1 recording of “Concert grand” cannot be played, so “Track 1” may sound \
               different.";
    assert_eq!(t.status(), why);
    assert!(t.level_of_letter() > 0.02);
    t.quit();
    drop(t);

    for one in [&used[0], &used[2]] {
        fs::remove_file(file_of(&place, one)).unwrap();
    }
    let mut t = folder.start();
    t.open(place);
    t.wait_for_sounds();
    assert_eq!(t.state(), "3 recordings missing or damaged");
    let why = "The recordings of “Concert grand” are missing, so “Track 1” is silent.";
    assert_eq!(t.status(), why);
    assert_eq!(t.level_of_letter(), 0.0);
    t.export_anyway();
    t.export_to(folder.join("Tune.wav"));
    t.finish();
    let why = t.press("There is nothing to export", "OK");
    assert_eq!(
        why,
        "“Concert grand” is missing, so the song makes no sound."
    );
}

#[test]
fn a_recording_much_longer_than_its_song_says_counts_as_damaged() {
    for with_good in [false, true] {
        let folder = Folder::new();
        let mut t = folder.start();
        let good = recordings(&t).remove(0);
        let mut bad = good.clone();
        (bad.sound.frames, bad.repeat) = (1_000, None);
        // The same file with the right length plays, and does not hide the other's fault.
        let good = with_good.then_some(good);
        t.use_instrument(std::iter::once(bad).chain(good).collect());
        t.wait_for_sounds();
        assert!(t.state().ends_with("missing or damaged"), "{}", t.state());
        assert_eq!(t.level_of_letter() > 0.02, with_good);
    }
}
