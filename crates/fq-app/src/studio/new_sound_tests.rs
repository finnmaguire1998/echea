//! Choosing the sound that new synth tracks start with.

use std::fs;

use fq_devices::{drum_kit, presets::KITS};
use fq_model::Track;
use fq_ui::tree::{Key, Modifiers};

use super::{context_tests::names, file_tests::Folder, tests::Test, *};
use crate::{new_sound_file, new_sound_file::NewSound};

const BASS: &str = "Deep Water";
const USE: &str = "Use for new tracks";
const USUAL: &str = "Use the usual sound again";

impl Test {
    fn on_menu_of(&mut self, sound: &str, item: &str) {
        let point = self.sound_at(sound, 0);
        self.secondary(point);
        self.choose_context(item);
    }

    fn add_synth_track(&mut self) {
        self.studio
            .run(ActionId::AddTrack(Track::SYNTH), false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn marked(&self) -> Option<&str> {
        self.studio.instruments.marked_new(&self.studio.tree)
    }

    fn ticked_items(&self) -> Vec<String> {
        let ticked = self.context().into_iter().filter(|item| item.is_ticked());
        ticked.map(|item| item.label().to_owned()).collect()
    }
}

#[test]
fn the_menu_of_a_synth_sound_chooses_it_and_a_tick_marks_it() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    let point = t.sound_at(BASS, 0);
    t.secondary(point);
    assert!(names(&t).contains(&USE.to_owned()));
    assert!(t.ticked_items().is_empty());
    t.choose_context(USE);
    assert_eq!(*t.studio.song(), before, "no track changes");
    assert_eq!(t.marked(), Some(BASS));
    t.secondary(point);
    assert_eq!(t.ticked_items(), [USE]);
    assert!(names(&t).contains(&USUAL.to_owned()));
}

#[test]
fn a_drum_kit_cannot_be_chosen() {
    let mut t = Test::wide();
    let point = t.sound_at(KITS[0].name, 0);
    t.secondary(point);
    assert!(!names(&t).iter().any(|name| name == USE));
}

#[test]
fn a_new_synth_track_has_the_chosen_sound_until_the_usual_one_is_back() {
    let mut t = Test::wide();
    let usual = t.sound_of_chosen();
    t.on_menu_of(BASS, USE);
    t.add_synth_track();
    assert_eq!(t.sound_of_chosen(), BASS);
    t.add_synth_track();
    assert_eq!(t.sound_of_chosen(), BASS);
    assert!(t.undo());
    assert_eq!(t.studio.song().tracks().count(), 2, "one step");
    t.on_menu_of(BASS, USUAL);
    assert_eq!(t.marked(), None);
    t.add_synth_track();
    assert_eq!(t.sound_of_chosen(), usual);
}

#[test]
fn a_new_drum_track_is_not_changed_by_the_choice() {
    let mut chosen = Test::wide();
    chosen.on_menu_of(BASS, USE);
    let mut plain = Test::wide();
    for t in [&mut chosen, &mut plain] {
        t.studio
            .run(ActionId::AddTrack(drum_kit::ID), false, &mut t.text);
    }
    assert_eq!(chosen.studio.song(), plain.studio.song());
}

#[test]
fn the_choice_is_still_there_after_closing_the_app() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.on_menu_of(BASS, USE);
    drop(t);
    let mut t = folder.launch();
    t.resize((1280.0, 800.0));
    assert_eq!(t.marked(), Some(BASS));
    t.add_synth_track();
    assert_eq!(t.sound_of_chosen(), BASS);
}

#[test]
fn a_sound_that_has_gone_means_the_usual_one_and_a_message() {
    let folder = Folder::new();
    drop(folder.start());
    let gone = NewSound {
        id: fq_devices::presets::PresetId(u32::MAX - 7),
        name: "Flute, plain".into(),
    };
    new_sound_file::save(Some(&folder.join("Data")), Some(&gone));
    let mut t = folder.launch();
    let usual = t.sound_of_chosen();
    t.add_synth_track();
    assert_eq!(t.studio.song().tracks().count(), 2);
    assert_eq!(t.sound_of_chosen(), usual);
    assert_eq!(
        t.status(),
        "“Flute, plain” is not here any more, so the new track has the usual sound."
    );
    // It may come back, such as when its pack is added again.
    assert_eq!(new_sound_file::load(Some(&folder.join("Data"))), Some(gone));
    fs::remove_dir_all(folder.join("Data")).unwrap();
}

#[test]
fn shift_and_enter_opens_the_menu_of_a_sound_by_keyboard() {
    let mut t = Test::wide();
    t.pick_sound(BASS);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    t.choose_context(USE);
    assert_eq!(t.marked(), Some(BASS));
    assert_eq!(
        t.studio.tree.focused(),
        Some(t.studio.instruments.sound_list()),
        "the keyboard is back where it was"
    );
}

fn midi_file(folder: &Folder, parts: &[(&str, bool)]) -> std::path::PathBuf {
    let note = fq_model::Note {
        pitch: 36,
        start: 0,
        length: fq_time::TICKS_PER_QUARTER,
        velocity: 90,
    };
    let parts = parts
        .iter()
        .map(|(name, drums)| fq_format::midi_file::Part {
            name: (*name).into(),
            drums: *drums,
            notes: vec![note],
        });
    let midi = fq_format::midi_file::Midi {
        tempo: None,
        parts: parts.collect(),
    };
    let path = folder.join("Tune.mid");
    fs::write(&path, fq_format::midi_file::write(&midi).unwrap()).unwrap();
    path
}

#[test]
fn tracks_from_a_midi_file_have_the_chosen_sound() {
    for dropped in [false, true] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.resize((1280.0, 800.0));
        let before = t.studio.song().clone();
        t.on_menu_of(BASS, USE);
        let chosen = {
            t.add_synth_track();
            let sound = t.sound_of_chosen();
            t.undo();
            sound
        };
        let path = midi_file(&folder, &[("Lead", false), ("Beat", true), ("Pad", false)]);
        if dropped {
            t.drop_files(&[path]);
        } else {
            t.studio.import_midi(&path, None);
        }
        let tracks: Vec<_> = t.studio.song().tracks().map(|(_, track)| track).collect();
        assert_eq!(tracks.len(), 3);
        for track in [tracks[0], tracks[2]] {
            assert_eq!(crate::sound_panel::sound_name(track), chosen);
        }
        assert_eq!(tracks[1].kind(), Track::RACK, "the drum part stays drums");
        assert!(t.undo(), "one step");
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn a_chosen_sound_that_has_gone_is_said_and_midi_tracks_have_the_usual_one() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.add_synth_track();
    let usual = t.sound_of_chosen();
    t.undo();
    t.studio.new_sound = Some(NewSound {
        id: fq_devices::presets::PresetId(9_999),
        name: "Flute, plain".into(),
    });
    let path = midi_file(&folder, &[("Lead", false)]);
    t.studio.import_midi(&path, None);
    t.studio.refresh();
    assert_eq!(t.studio.song().tracks().count(), 1);
    assert_eq!(t.sound_of_chosen(), usual);
    assert_eq!(
        t.status(),
        "“Flute, plain” is not here any more, so the new track has the usual sound."
    );
}
