//! The window of the sounds in the song.

use std::time::{Duration, Instant};

use fq_model::{SoundFile, Zone};
use fq_ui::{look, tree::Key};

use super::{drop_tests::write, file_tests::Folder, menu_tests::Board, tests::Test, *};

/// A song with a new track that plays a file, and the window open on it.
fn open(folder: &Folder) -> Test {
    let mut t = with_a_sound(folder);
    t.open_sounds();
    t
}

fn with_a_sound(folder: &Folder) -> Test {
    let mut t = folder.start();
    let file = write(&folder.join("Kick 04.wav"), &[0.5; 24_000]);
    t.drop_files(&[file]);
    t.wait_for_sounds();
    assert_eq!(t.studio.song().sound_files().count(), 1);
    t
}

impl Test {
    fn open_sounds(&mut self) {
        self.studio.run(ActionId::SongSounds, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    /// Puts this in the source box of the first sound, as typing does.
    fn type_source(&mut self, text: &str) {
        let (_, boxes) = self.studio.sounds_window.entry(0);
        self.click_on(boxes.expect("it is a file of the user's own")[0]);
        for letter in text.chars() {
            self.send(Event::Text(letter.to_string()));
        }
    }

    fn source(&self) -> Option<String> {
        let sound = self.studio.song().sound_files().next().unwrap();
        let note = self.studio.song().sound_note(&sound.file);
        note.map(|note| note.source.clone())
    }

    fn copied_list(&mut self) -> String {
        self.studio.clipboard = Box::new(Board::default());
        let [copy, _] = self.studio.sounds_window.buttons();
        self.click_on(copy);
        self.studio.clipboard.read().unwrap().unwrap()
    }
}

#[test]
fn it_lists_each_file_once_with_everyone_who_plays_it() {
    let folder = Folder::new();
    let mut t = open(&folder);
    assert_eq!(t.studio.sounds_window.len(), 1);
    let text = t.copied_list();
    assert!(text.starts_with("Kick 04.wav, 0.5 s. Used by "), "{text}");
    assert!(
        text.ends_with("Source: Not known. Licence: Not known."),
        "{text}"
    );
    assert_eq!(text.lines().count(), 1);
    assert!(!text.contains(std::path::MAIN_SEPARATOR), "{text}");
}

#[test]
fn what_is_typed_is_one_step_to_undo_and_survives_saving_and_opening() {
    let folder = Folder::new();
    let mut t = open(&folder);
    t.type_source("My kitchen");
    assert_eq!(t.source().as_deref(), Some("My kitchen"));
    assert!(t.copied_list().contains("Source: My kitchen."));
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_sounds_open());
    t.undo();
    assert_eq!(t.source(), None);
    t.redo();
    let song = t.studio.song().clone();
    let path = folder.join("Saved.echea");
    super::file_tests::create(&path, &song).unwrap();
    let opened = fq_format::Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song.sound_notes().count(), 1);
}

#[test]
fn keys_typed_in_a_box_do_nothing_behind_the_window() {
    let folder = Folder::new();
    let mut t = open(&folder);
    let song = t.studio.song().clone();
    t.type_source("a ");
    t.command_z(false);
    assert_eq!(t.source().as_deref(), Some("a "));
    assert_eq!(t.studio.song().tracks().count(), song.tracks().count());
    assert!(!t.studio.is_playing());
}

#[test]
fn a_duplicated_track_is_listed_with_the_first_and_keeps_what_was_typed() {
    let folder = Folder::new();
    let mut t = open(&folder);
    t.type_source("A friend");
    t.key(Key::Escape);
    let sound: SoundFile = t.studio.song().sound_files().next().unwrap().clone();
    let first = t.studio.tracks.chosen;
    let copy = t.studio.song().track(first).unwrap().clone();
    let id = t.studio.song().new_track_id();
    let device = t.studio.song().new_device_id();
    let info = copy.info().clone();
    let track = Track::new(info, device)
        .with_kind(copy.kind())
        .with_zone(Some(Zone::whole(sound)));
    t.studio
        .apply(Command::AddTrack(id, usize::MAX, Box::new(track)));
    t.open_sounds();
    assert_eq!(t.studio.sounds_window.len(), 1);
    assert!(t.copied_list().contains("Source: A friend."));
}

#[test]
fn a_click_or_enter_on_a_sound_shows_the_track_that_plays_it() {
    let folder = Folder::new();
    for by_mouse in [true, false] {
        let mut t = with_a_sound(&folder);
        let plays = t.studio.tracks.chosen;
        let first = t.studio.song().tracks().next().unwrap().0;
        t.studio.set_chosen(first);
        t.open_sounds();
        if by_mouse {
            let (words, _) = t.studio.sounds_window.entry(0);
            t.click_on(words);
        } else {
            // The keyboard starts on the first sound.
            t.key(Key::Enter);
        }
        assert!(!t.studio.shell().is_sounds_open());
        assert_eq!(t.studio.tracks.chosen, plays);
    }
}

#[test]
fn a_song_without_sounds_opens_and_closes() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.open_sounds();
    assert_eq!(t.studio.sounds_window.len(), 0);
    let [_, close] = t.studio.sounds_window.buttons();
    t.click_on(close);
    assert!(!t.studio.shell().is_sounds_open());
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let folder = Folder::new();
    let mut t = with_a_sound(&folder);
    let (width, height) = crate::SMALLEST_WINDOW;
    t.size = Size::new(width, height);
    t.studio.layout(t.size, &mut t.text);
    t.open_sounds();
    let (words, boxes) = t.studio.sounds_window.entry(0);
    let [copy, close] = t.studio.sounds_window.buttons();
    for id in boxes.unwrap() {
        // Its name above, and the whole box below that.
        let area = t.studio.tree.rect(id);
        assert!(area.h > look::CONTROL_HEIGHT, "{area:?}");
    }
    for id in [words, copy, close].into_iter().chain(boxes.unwrap()) {
        let area = t.studio.tree.rect(id);
        assert!(area.x >= 0.0 && area.x + area.w <= width, "{area:?}");
        assert!(area.y >= 0.0 && area.y + area.h <= height, "{area:?}");
    }
}

/// The limit is for the app that people get, so it only holds there.
#[test]
fn a_song_with_128_files_opens_the_window_in_time() {
    let folder = Folder::new();
    let mut t = folder.start();
    for i in 0..Song::MOST_SOUND_FILES {
        let sound = SoundFile {
            file: format!("{i:016x}.wav"),
            name: format!("A sound with a fairly long name, number {i}.wav"),
            sample_rate: 48_000,
            frames: 48_000,
        };
        let id = t.studio.song().new_track_id();
        let info = t.studio.song().new_track_info();
        let device = t.studio.song().new_device_id();
        // Sixteen tracks at most, so the rest are on pads.
        let track = if i < 8 {
            Track::new(info, device)
                .with_kind(fq_devices::sampler::ID)
                .with_zone(Some(Zone::whole(sound)))
        } else {
            let rack = (i - 8) % 64;
            if rack == 0 {
                let track = Track::new(info, device).with_kind(Track::RACK);
                t.studio
                    .apply(Command::AddTrack(id, usize::MAX, Box::new(track)));
            }
            let track = t.studio.song().tracks().last().unwrap().0;
            let pad = t.studio.song().new_pad_id();
            let info = fq_model::PadInfo {
                note: 36 + rack as u8,
                name: format!("Pad {i}"),
                color: 0,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                cut_by: Default::default(),
            };
            let new = fq_model::Pad::new(info, t.studio.song().new_device_id())
                .with_kind(fq_devices::sampler::ID)
                .with_zone(Some(Zone::whole(sound)));
            t.studio.apply(Command::AddPad(track, pad, Box::new(new)));
            continue;
        };
        t.studio
            .apply(Command::AddTrack(id, usize::MAX, Box::new(track)));
    }
    assert_eq!(t.studio.song().sound_files().count(), 128);
    t.studio.layout(t.size, &mut t.text);
    let start = Instant::now();
    t.open_sounds();
    let took = start.elapsed();
    assert_eq!(t.studio.sounds_window.len(), 128);
    println!("128 files: the window opened in {took:?}");
    if !cfg!(debug_assertions) {
        assert!(took < Duration::from_millis(100), "{took:?}");
    }
}

#[test]
fn tab_stays_in_the_window_and_goes_free_again_after_it() {
    let folder = Folder::new();
    let mut t = open(&folder);
    let (words, boxes) = t.studio.sounds_window.entry(0);
    let [source, licence] = boxes.unwrap();
    let [copy, close] = t.studio.sounds_window.buttons();
    let round = [words, source, licence, copy, close];
    for i in 1..=2 * round.len() {
        t.key(Key::Tab);
        assert_eq!(t.studio.tree.focused(), Some(round[i % round.len()]), "{i}");
    }
    t.key(Key::Escape);
    let mut left = std::collections::BTreeSet::new();
    for _ in 0..12 {
        t.key(Key::Tab);
        left.insert(t.studio.tree.focused().map(|id| id.0));
    }
    assert!(left.len() > round.len(), "{left:?}");
}

#[test]
fn a_click_on_a_sound_of_a_pad_shows_that_pad() {
    let folder = Folder::new();
    let mut t = with_a_sound(&folder);
    // Of its own, so that the pad is the only thing that plays it.
    let mut sound = t.studio.song().sound_files().next().unwrap().clone();
    sound.file = format!("{:016x}.wav", 1);
    let rack = Track::new(
        t.studio.song().new_track_info(),
        t.studio.song().new_device_id(),
    )
    .with_kind(Track::RACK);
    let id = t.studio.song().new_track_id();
    t.studio
        .apply(Command::AddTrack(id, usize::MAX, Box::new(rack)));
    // The second, because a rack shows its first pad by itself.
    let mut pad = t.studio.song().new_pad_id();
    for (note, name, zone) in [(36, "Empty", None), (90, "Boom", Some(Zone::whole(sound)))] {
        pad = t.studio.song().new_pad_id();
        let info = fq_model::PadInfo {
            note,
            name: name.into(),
            color: 0,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: Default::default(),
        };
        let mut new = fq_model::Pad::new(info, t.studio.song().new_device_id());
        if zone.is_some() {
            new = new.with_kind(fq_devices::sampler::ID).with_zone(zone);
        }
        t.studio.apply(Command::AddPad(id, pad, Box::new(new)));
    }
    t.open_sounds();
    let (words, _) = t.studio.sounds_window.entry(0);
    t.click_on(words);
    assert_eq!(t.studio.tracks.chosen, id);
    assert_eq!(t.studio.sound_panel.pad(), Some(pad));
    // It is among the sixteen that show.
    assert_eq!(t.studio.sound_panel.bank(), crate::rack::bank_of(90));
}
