//! What files say about themselves, and fitting loops to the song's key.

use std::{fs, path::PathBuf};

use fq_model::{Command, ControlId, Key, Scale};

use super::{
    browser_tests::{Sounds, WIDE},
    drop_tests::{wav, write},
    tests::Test,
    *,
};
use crate::file_strip::{FIRST_KEY, FIT_KEY, IN_TIME};

const TUNE: ControlId = ControlId(2);
const OWN_PITCH: ControlId = ControlId(6);
const PLAY: ControlId = ControlId(7);
const LOOP: ControlId = ControlId(8);

/// Two seconds, which are 4 beats at 120.
fn two_seconds() -> Vec<f32> {
    vec![0.5; 96_000]
}

/// A WAV with a sampler's part: recorded at this note, with a loop from `start` to `last`.
fn with_sampler_part(note: u32, start: u32, last: u32) -> Vec<u8> {
    let mut file = wav(48_000, &two_seconds());
    let part = [0, 0, 0, note, 0, 0, 0, 1, 0, 0, 0, start, last, 0, 0];
    file.extend(b"smpl");
    file.extend(60_u32.to_le_bytes());
    file.extend(part.iter().flat_map(|number| number.to_le_bytes()));
    let size = file.len() as u32 - 8;
    file[4..8].copy_from_slice(&size.to_le_bytes());
    file
}

const NAMES: [&str; 4] = [
    "Pad Am 120.wav",
    "Pad Fm 120.wav",
    "Pad 120.wav",
    "Drum Am 120.wav",
];

fn loops() -> (Sounds, Test) {
    let sounds = Sounds::new();
    fs::create_dir_all(sounds.path("Samples/Loops")).unwrap();
    for name in NAMES {
        write(
            &sounds.path(&format!("Samples/Loops/{name}")),
            &two_seconds(),
        );
    }
    let path = sounds.path("Samples/Loops/Points.wav");
    fs::write(path, with_sampler_part(60, 1_000, 49_999)).unwrap();
    let mut t = sounds.with_folder();
    t.click_name("Loops");
    (sounds, t)
}

fn file(sounds: &Sounds, name: &str) -> PathBuf {
    sounds.path(&format!("Samples/Loops/{name}"))
}

impl Test {
    fn set_song_key(&mut self, key: Option<Key>) {
        self.studio.apply(Command::SetKey(key));
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn key_words(&self) -> String {
        self.studio.instruments.heard_words(&self.studio.tree).key
    }

    /// Drops a file below the tracks, as a new one.
    fn add_file(&mut self, path: PathBuf) {
        self.studio.drop_files(vec![path], None);
        self.finish_dropping();
    }

    fn control(&self, id: ControlId) -> Option<f32> {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        track.unwrap().instrument().1.control(id)
    }

    fn fit_button(&self) -> Option<fq_ui::tree::WidgetId> {
        self.studio.sound_panel.fit_button(&self.studio.tree)
    }
}

fn a_minor() -> Key {
    Key::new(9, Scale::Minor)
}

#[test]
fn a_files_loop_points_and_note_are_used_on_a_track() {
    let (sounds, mut t) = loops();
    let before = t.studio.song().clone();
    t.add_file(file(&sounds, "Points.wav"));
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let zone = track.zone().unwrap();
    assert_eq!((zone.loop_start, zone.loop_end), (1_000, 50_000));
    assert_eq!(t.control(PLAY), Some(1.0));
    assert_eq!(t.control(LOOP), Some(1.0));
    assert_eq!(t.control(OWN_PITCH), Some(60.0));
    t.undo();
    assert_eq!(*t.studio.song(), before);
}

impl Test {
    /// Drops a file on the Sound tab, where it takes the place of the track's sound.
    fn replace_with(&mut self, path: PathBuf) {
        self.studio.show_panel(SOUND, false);
        self.studio.layout(self.size, &mut self.text);
        let over = self.studio.tree.rect(self.studio.ids.sound.id);
        let tracks = self.studio.song().tracks().count();
        let point = [over.x + over.w / 2.0, over.y + 20.0];
        self.studio.drop_files(vec![path], Some(point));
        self.finish_dropping();
        assert_eq!(self.studio.song().tracks().count(), tracks, "replaced");
    }
}

#[test]
fn a_file_that_replaces_a_sound_brings_its_loop_too() {
    let (sounds, mut t) = loops();
    t.add_file(file(&sounds, "Pad 120.wav"));
    let before = t.studio.song().clone();
    t.replace_with(file(&sounds, "Points.wav"));
    assert_eq!(t.control(LOOP), Some(1.0));
    assert_eq!(t.control(OWN_PITCH), Some(60.0));
    t.undo();
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn what_one_file_set_does_not_stay_for_the_next() {
    let (sounds, mut t) = loops();
    t.set_song_key(Some(a_minor()));
    t.hear_name("Pad Fm 120.wav");
    t.choose_in_menu(FIT_KEY);
    t.add_file(file(&sounds, "Pad Fm 120.wav"));
    t.replace_with(file(&sounds, "Pad Am 120.wav"));
    assert_eq!(t.control(TUNE), None, "it fits as it is");
    t.replace_with(file(&sounds, "Points.wav"));
    t.replace_with(file(&sounds, "Pad 120.wav"));
    for id in [PLAY, LOOP, OWN_PITCH] {
        assert_eq!(t.control(id), None, "{id:?}");
    }
}

#[test]
fn a_loop_in_a_folder_of_drums_is_never_offered_a_move() {
    let (sounds, mut t) = loops();
    let folder = sounds.path("Samples/Drums");
    fs::create_dir_all(&folder).unwrap();
    let path = write(&folder.join("Groove Am 120.wav"), &two_seconds());
    t.set_song_key(Some(Key::new(11, Scale::Minor)));
    t.add_file(path);
    t.studio.show_panel(SOUND, false);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.fit_button(), None);
}

#[test]
fn the_strip_says_the_key_of_a_loop_and_how_it_fits() {
    let (_sounds, mut t) = loops();
    t.hear_name("Pad 120.wav");
    assert_eq!(t.key_words(), "Key not known", "the song has no key");
    t.hear_name("Pad Fm 120.wav");
    assert_eq!(t.key_words(), "120 · F minor");
    t.set_song_key(Some(a_minor()));
    assert_eq!(
        t.key_words(),
        "F minor. 4 semitones up fits your song, 21% shorter."
    );
    t.hear_name("Pad Am 120.wav");
    assert_eq!(t.key_words(), "A minor. Fits your song.");
    t.hear_name("Pad 120.wav");
    assert_eq!(t.key_words(), "Key not known");
    t.hear_name("Drum Am 120.wav");
    assert_eq!(t.key_words(), "");
    t.click_name("Kicks");
    t.hear_name("Kick 2.wav");
    assert_eq!(t.key_words(), "");
}

#[test]
fn a_loop_is_moved_to_the_key_only_while_the_choice_is_ticked() {
    let (sounds, mut t) = loops();
    t.set_song_key(Some(a_minor()));
    t.add_file(file(&sounds, "Pad Fm 120.wav"));
    assert_eq!(t.control(TUNE), None);
    t.undo();
    t.hear_name("Pad Fm 120.wav");
    t.choose_in_menu(FIT_KEY);
    // In time, the tempo decides its pitch.
    assert!(
        t.strip_says().tempo.ends_with("not in key"),
        "{}",
        t.strip_says().tempo
    );
    let before = t.studio.song().clone();
    t.add_file(file(&sounds, "Pad Fm 120.wav"));
    assert_eq!(t.control(TUNE), Some(4.0));
    t.undo();
    assert_eq!(*t.studio.song(), before);
    drop(t);
    let t = sounds.0.launch();
    assert!(t.studio.browser.fit_key);
}

#[test]
fn a_loop_is_heard_moved_when_it_does_not_follow_the_tempo() {
    let (_sounds, mut t) = loops();
    t.set_song_key(Some(a_minor()));
    t.studio.run(ActionId::MuteTrack, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.hear_name("Pad Fm 120.wav");
    t.choose_in_menu(IN_TIME);
    // Two seconds last about 1.6 when they are 4 semitones higher.
    let still_heard = |t: &mut Test| {
        t.hear_name("Pad Am 120.wav");
        t.hear_name("Pad Fm 120.wav");
        t.studio.update();
        t.device.record(80_000);
        let (left, _) = t.device.record(512);
        left.iter().any(|sample| sample.abs() > 0.01)
    };
    assert!(still_heard(&mut t));
    t.choose_in_menu(FIT_KEY);
    assert!(!still_heard(&mut t));
}

#[test]
fn a_change_of_key_moves_nothing_until_the_button_is_pressed() {
    let (sounds, mut t) = loops();
    t.set_song_key(Some(a_minor()));
    t.add_file(file(&sounds, "Pad Am 120.wav"));
    assert_eq!(t.fit_button(), None);
    t.set_song_key(Some(Key::new(11, Scale::Minor)));
    assert_eq!(t.control(TUNE), None, "nothing moves by itself");
    t.studio.show_panel(SOUND, false);
    t.studio.layout(t.size, &mut t.text);
    let button = t.fit_button().expect("it no longer fits");
    let before = t.studio.song().clone();
    t.click_on(button);
    assert_eq!(t.control(TUNE), Some(2.0));
    assert_eq!(t.fit_button(), None);
    t.undo();
    assert_eq!(*t.studio.song(), before);
    assert!(t.fit_button().is_some());
}

#[test]
fn a_key_can_be_chosen_for_a_loop_that_does_not_say_one() {
    let (sounds, mut t) = loops();
    t.set_song_key(Some(a_minor()));
    t.hear_name("Pad 120.wav");
    // C major, the first of them, fits A minor.
    t.choose_in_menu(FIRST_KEY);
    assert_eq!(t.key_words(), "C major. Fits your song.");
    t.add_file(file(&sounds, "Pad 120.wav"));
    t.set_song_key(Some(Key::new(11, Scale::Minor)));
    assert!(t.fit_button().is_some(), "the song's copy has the key too");
    drop(t);
    let mut t = sounds.0.launch();
    t.resize(WIDE);
    t.click_tab(crate::instruments::FILES_TAB);
    t.wait_for_files();
    t.click_name("Samples");
    t.click_name("Loops");
    t.set_song_key(Some(a_minor()));
    t.hear_name("Pad 120.wav");
    assert_eq!(t.key_words(), "C major. Fits your song.");
}

#[test]
fn the_longest_key_words_fit_the_narrowest_panel() {
    let (_sounds, mut t) = loops();
    // From F to B is the farthest, and both have the longest of names.
    t.set_song_key(Some(Key::new(11, Scale::Minor)));
    for (size, width) in [
        ((960.0, 800.0), crate::instruments::LEAST_WIDTH),
        ((640.0, 420.0), crate::instruments::LEAST_WIDTH),
        (WIDE, crate::instruments::MOST_WIDTH),
    ] {
        t.studio.shell().set_instruments_width(width);
        t.resize(size);
        t.hear_name("Pad Fm 120.wav");
        let panel = &t.studio.instruments;
        assert!(panel.strip.words_fit(&t.studio.tree), "{size:?} {width}");
        let list = t.studio.tree.rect(panel.files());
        let strip = t.studio.tree.rect(panel.strip.id());
        assert!(
            list.h >= 24.0 && list.y + list.h <= strip.y,
            "{size:?}: {list:?}"
        );
    }
}
