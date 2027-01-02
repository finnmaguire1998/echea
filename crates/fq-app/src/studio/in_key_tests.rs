//! Playing in key, chords with one key, and finding the key, in the window.

use fq_devices::drum_kit;
use fq_model::{Key as SongKey, Scale};
use fq_platform::midi::{MidiEvent, MidiMessage, MidiSourceId};

use super::tests::Test;
use crate::{
    actions::{ActionId, KeyChoice},
    keys::Letter,
    midi::{Shared, Translator},
    studio::{KeyChange, in_key::PlayMode},
};

fn run(t: &mut Test, choice: KeyChoice) {
    t.studio.run(ActionId::Key(choice), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

fn letter(t: &mut Test, semitones: u8, down: bool) {
    t.studio.key_changed(KeyChange {
        letter: Some(Letter::Note(semitones)),
        down,
        repeat: false,
        modified: false,
    });
}

/// The pitches that sound, as the keys would light them.
fn sounding(t: &Test) -> Vec<u8> {
    let lit = t.studio.live.lit();
    (0..128).filter(|pitch| lit & 1 << pitch != 0).collect()
}

/// With the keys showing, in this key.
fn playing_in(root: u8) -> Test {
    let mut t = Test::new();
    t.studio.run(ActionId::ShowKeys, false, &mut t.text);
    run(&mut t, KeyChoice::Root(root));
    t
}

#[test]
fn a_letter_plays_a_note_of_the_key_or_a_chord_of_it() {
    // The first letter is an octave below middle C.
    let mut t = playing_in(2);
    run(&mut t, KeyChoice::InKey);
    letter(&mut t, 0, true);
    assert_eq!(sounding(&t), [50]);
    letter(&mut t, 0, false);
    run(&mut t, KeyChoice::Chords);
    letter(&mut t, 0, true);
    assert_eq!(sounding(&t).len(), 3);
    letter(&mut t, 0, false);
    assert!(sounding(&t).is_empty());
}

#[test]
fn changing_how_keys_play_while_one_is_held_leaves_no_note_stuck() {
    let mut t = playing_in(0);
    run(&mut t, KeyChoice::Chords);
    letter(&mut t, 0, true);
    run(&mut t, KeyChoice::Size(5));
    run(&mut t, KeyChoice::Root(7));
    run(&mut t, KeyChoice::InKey);
    run(&mut t, KeyChoice::None);
    letter(&mut t, 0, false);
    assert!(sounding(&t).is_empty());
    t.listen(96_000);
    assert!(t.listen(24_000) < 1e-4, "nothing still sounds");
}

#[test]
fn choosing_a_way_to_play_without_a_key_asks_for_one() {
    let mut t = Test::new();
    t.studio.run(ActionId::ShowKeys, false, &mut t.text);
    run(&mut t, KeyChoice::InKey);
    assert_eq!(t.studio.playing.mode, None);
    assert!(t.studio.tree.popup().is_some(), "a menu of keys");
    // The first of the list, as there are no notes to suggest any from.
    t.key(fq_ui::tree::Key::Down);
    t.key(fq_ui::tree::Key::Enter);
    assert_eq!(t.studio.song().key(), Some(SongKey::new(0, Scale::Major)));
    assert_eq!(t.studio.playing.mode, Some(PlayMode::Notes));
}

#[test]
fn the_key_is_found_from_the_notes_and_set_as_one_step() {
    let mut t = Test::new();
    for (step, pitch) in (0..).zip([67, 69, 71, 72, 74, 76, 78, 67]) {
        t.click(pitch, step * 2);
    }
    run(&mut t, KeyChoice::Find);
    assert_eq!(t.studio.song().key(), None, "not until one is chosen");
    assert_eq!(
        t.studio.likely_keys()[0],
        (SongKey::new(7, Scale::Major), 0)
    );
    t.key(fq_ui::tree::Key::Down);
    t.key(fq_ui::tree::Key::Enter);
    assert_eq!(t.studio.song().key(), Some(SongKey::new(7, Scale::Major)));
    assert!(t.undo());
    assert_eq!(t.studio.song().key(), None);
}

#[test]
fn too_few_notes_say_so_and_offer_nothing() {
    let mut t = Test::new();
    t.click(60, 0);
    run(&mut t, KeyChoice::Find);
    assert!(t.studio.tree.popup().is_none());
    assert!(t.status().contains("too few"), "{}", t.status());
}

#[test]
fn a_music_keyboard_plays_chords_and_letting_go_ends_them() {
    let shared = std::sync::Arc::new(Shared::default());
    let chords = Some(fq_model::Play {
        key: SongKey::new(0, Scale::Major),
        chords: Some(fq_model::Chords::default()),
    });
    let mut translator = Translator::new(shared.clone());
    let mut sent = Vec::new();
    let mut send = |message| {
        let event = MidiEvent {
            source: MidiSourceId(1),
            time_nanos: 0,
            message,
        };
        let mut notes = Vec::new();
        translator.translate(event, |note| notes.push(note));
        sent.push(notes);
    };
    let on = MidiMessage::NoteOn {
        channel: 0,
        note: 60,
        velocity: 90,
    };
    let off = MidiMessage::NoteOff {
        channel: 0,
        note: 60,
    };
    shared.plays.store(
        fq_model::Play::pack(chords),
        std::sync::atomic::Ordering::Relaxed,
    );
    send(on);
    // The choice changes while the key is down.
    shared.plays.store(0, std::sync::atomic::Ordering::Relaxed);
    send(off);
    send(on);
    assert_eq!(sent[0].len(), 3);
    assert_eq!(sent[1].len(), 3);
    let keys = |notes: &[fq_engine::player::LiveNote]| {
        notes.iter().map(|note| note.key).collect::<Vec<_>>()
    };
    assert_eq!(keys(&sent[0]), keys(&sent[1]));
    assert_eq!(sent[2].len(), 1, "one note again");
    // The window hears which chord it was, for what comes next.
    assert_eq!(shared.chord.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn pressure_on_a_key_reaches_every_note_of_its_chord() {
    let shared = std::sync::Arc::new(Shared::default());
    let chords = Some(fq_model::Play {
        key: SongKey::new(0, Scale::Major),
        chords: Some(fq_model::Chords::default()),
    });
    shared.plays.store(
        fq_model::Play::pack(chords),
        std::sync::atomic::Ordering::Relaxed,
    );
    let mut translator = Translator::new(shared);
    let mut keys = |message| {
        let event = MidiEvent {
            source: MidiSourceId(1),
            time_nanos: 0,
            message,
        };
        let mut keys = Vec::new();
        translator.translate(event, |note| keys.push(note.key));
        keys
    };
    let started = keys(MidiMessage::NoteOn {
        channel: 0,
        note: 60,
        velocity: 90,
    });
    assert_eq!(started.len(), 3);
    let pressed = keys(MidiMessage::KeyPressure {
        channel: 0,
        note: 60,
        value: 70,
    });
    assert_eq!(pressed, started);
}

#[test]
fn the_keys_name_their_chords_and_mark_what_often_comes_next() {
    let mut t = playing_in(0);
    let shown = |t: &mut Test, pitch| {
        let keys = t.studio.keys();
        keys.chord_shown(pitch)
            .map(|(name, next)| (name.to_owned(), next))
    };
    run(&mut t, KeyChoice::Chords);
    run(&mut t, KeyChoice::Next);
    assert_eq!(shown(&mut t, 50), Some(("Dm".into(), false)));
    // After G, the fifth key, C and Am often come.
    letter(&mut t, 7, true);
    letter(&mut t, 7, false);
    t.studio.refresh();
    assert_eq!(shown(&mut t, 48), Some(("C".into(), true)));
    assert_eq!(shown(&mut t, 57), Some(("Am".into(), true)));
    assert_eq!(shown(&mut t, 50), Some(("Dm".into(), false)));
    run(&mut t, KeyChoice::Chords);
    assert_eq!(shown(&mut t, 48), None);
}

#[test]
fn a_popup_of_keys_fits_the_smallest_window() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    run(&mut t, KeyChoice::InKey);
    let (_, menu) = t.studio.tree.popup().expect("a menu of keys");
    assert!(menu.x >= 0.0 && menu.y >= 0.0, "{menu:?}");
    assert!(
        menu.x + menu.w <= 640.0 && menu.y + menu.h <= 420.0,
        "{menu:?}"
    );
}

#[test]
fn two_keyboards_can_hold_the_same_note() {
    let shared = std::sync::Arc::new(Shared::default());
    let mut translator = Translator::new(shared);
    let mut sent = Vec::new();
    let on = MidiMessage::NoteOn {
        channel: 0,
        note: 60,
        velocity: 90,
    };
    let off = MidiMessage::NoteOff {
        channel: 0,
        note: 60,
    };
    for (source, message) in [(1, on), (2, on), (1, off), (2, off)] {
        let event = MidiEvent {
            source: MidiSourceId(source),
            time_nanos: 0,
            message,
        };
        translator.translate(event, |note| sent.push(note));
    }
    let mut held = std::collections::HashSet::new();
    for note in sent {
        match note.action {
            fq_engine::player::LiveAction::Start { .. } => assert!(held.insert(note.key)),
            _ => {
                held.remove(&note.key);
            }
        }
    }
    assert!(held.is_empty(), "{held:?}");
}

#[test]
fn drum_tracks_do_not_count_towards_the_key() {
    let mut t = Test::new();
    for (step, pitch) in (0..).zip([60, 62, 64, 65, 67]) {
        t.click(pitch, step * 2);
    }
    assert!(!t.studio.likely_keys().is_empty());
    t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let before = t.studio.likely_keys();
    // Hits on pitches that are not in C major.
    for (step, pitch) in (0..).zip([42, 46, 49]) {
        t.click(pitch, step);
    }
    assert!(!t.notes().is_empty());
    assert_eq!(t.studio.likely_keys(), before);
}

#[test]
fn a_recorded_chord_is_the_notes_that_were_heard() {
    let mut t = playing_in(0);
    run(&mut t, KeyChoice::Chords);
    t.studio.run(ActionId::Record, false, &mut t.text);
    letter(&mut t, 0, true);
    let heard = sounding(&t);
    assert_eq!(heard.len(), 3);
    t.listen(9_600);
    letter(&mut t, 0, false);
    t.listen(4_800);
    t.studio.update();
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let mut pitches: Vec<_> = t.notes().iter().map(|n| n.0).collect();
    pitches.sort_unstable();
    assert_eq!(pitches, heard);
}

#[test]
fn a_note_two_chords_share_is_recorded_for_as_long_as_it_sounds() {
    let mut t = playing_in(0);
    run(&mut t, KeyChoice::Chords);
    t.studio.run(ActionId::Record, false, &mut t.text);
    let wait = |t: &mut Test| {
        t.listen(24_000);
        t.studio.update();
    };
    // C major, then E minor over it. Both have E and G.
    letter(&mut t, 0, true);
    let heard = sounding(&t);
    wait(&mut t);
    letter(&mut t, 4, true);
    wait(&mut t);
    letter(&mut t, 4, false);
    wait(&mut t);
    letter(&mut t, 0, false);
    wait(&mut t);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    // Each is (pitch, start, length).
    let notes = t.notes();
    let end_of = |pitch| {
        let of = notes.iter().filter(|n| n.0 == pitch);
        of.map(|n| n.1 + n.2).max().expect("it was played")
    };
    // The lowest is C, which only the chord that was held longest has.
    for &pitch in &heard[1..] {
        assert_eq!(end_of(pitch), end_of(heard[0]), "{notes:?}");
    }
}

#[test]
fn a_key_on_the_screen_plays_a_note_of_the_key_or_its_chord() {
    // In D major, the first white key plays D.
    let mut t = playing_in(2);
    for (choice, count) in [(KeyChoice::InKey, 1), (KeyChoice::Chords, 3)] {
        run(&mut t, choice);
        let keys = t.studio.tree.rect(t.studio.ids.keys);
        let first = keys.x + 28.0 + (keys.w - 56.0) * 0.5 / 14.0;
        let point = [first, keys.y + keys.h - 5.0];
        t.down(point);
        let heard = sounding(&t);
        assert_eq!(heard.len(), count, "{choice:?} {heard:?}");
        assert_eq!(heard[0] % 12, 2, "{choice:?} {heard:?}");
        t.send(fq_ui::tree::Event::PointerUp { point });
        assert!(sounding(&t).is_empty());
    }
}

#[test]
fn a_music_keyboard_plays_one_note_of_the_key() {
    let shared = std::sync::Arc::new(Shared::default());
    let play = Some(fq_model::Play {
        key: SongKey::new(2, Scale::Major),
        chords: None,
    });
    shared.plays.store(
        fq_model::Play::pack(play),
        std::sync::atomic::Ordering::Relaxed,
    );
    let mut translator = Translator::new(shared);
    let event = MidiEvent {
        source: MidiSourceId(1),
        time_nanos: 0,
        message: MidiMessage::NoteOn {
            channel: 0,
            note: 60,
            velocity: 90,
        },
    };
    let mut pitches = Vec::new();
    translator.translate(event, |note| {
        if let fq_engine::player::LiveAction::Start { pitch, .. } = note.action {
            pitches.push(pitch % 12);
        }
    });
    assert_eq!(pitches, [2]);
}

#[test]
fn choosing_a_way_to_play_without_a_key_suggests_keys_from_the_song() {
    let mut t = Test::new();
    for (step, pitch) in (0..).zip([67, 69, 71, 72, 74, 76, 78, 67]) {
        t.click(pitch, step * 2);
    }
    t.studio.run(ActionId::ShowKeys, false, &mut t.text);
    run(&mut t, KeyChoice::InKey);
    t.key(fq_ui::tree::Key::Down);
    t.key(fq_ui::tree::Key::Enter);
    assert_eq!(t.studio.song().key(), Some(SongKey::new(7, Scale::Major)));
}
