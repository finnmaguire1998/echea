//! The status line names what is played live.

use std::time::Duration;

use fq_model::{Command, Key as SongKey, Scale};

use super::{file_tests::Folder, tests::Test, *};

const NAMED: &str = "C major (C)";

impl Test {
    /// As if this much time had gone by.
    fn later(&mut self, millis: u64) {
        let later = Instant::now() + Duration::from_millis(millis);
        self.studio.follow_played_name(later);
        self.studio.refresh();
    }

    /// Holds these letters down together.
    fn chord(&mut self, letters: &str) {
        for letter in letters.chars() {
            self.play(letter);
        }
        self.later(100);
    }
}

#[test]
fn three_held_keys_are_named_and_two_by_their_distance() {
    let mut t = Test::with_keys();
    t.play('a');
    assert_ne!(t.status(), NAMED);
    t.play('d');
    t.later(100);
    assert_eq!(t.status(), "Major third");
    t.play('g');
    t.later(200);
    assert_eq!(t.status(), NAMED);
}

#[test]
fn the_name_stays_for_two_seconds_and_then_goes() {
    let mut t = Test::with_keys();
    t.chord("adg");
    // One after another, as fingers do.
    for letter in ['a', 'd', 'g'] {
        t.lift(letter);
    }
    t.later(1_900);
    assert_eq!(t.status(), NAMED);
    t.later(2_100);
    assert_ne!(t.status(), NAMED);
}

#[test]
fn the_name_changes_at_most_once_in_fifty_milliseconds() {
    let mut t = Test::with_keys();
    t.play('a');
    t.play('d');
    assert_eq!(t.status(), "Major third");
    t.play('g');
    assert_eq!(t.status(), "Major third");
    assert!(matches!(t.studio.wake(), Wake::After(wait) if wait <= Duration::from_millis(50)));
    t.later(60);
    assert_eq!(t.status(), NAMED);
}

#[test]
fn a_message_is_not_covered() {
    let mut t = Test::with_keys();
    t.chord("adg");
    t.studio.note_message = Some("Stop recording first.".into());
    t.studio.refresh();
    assert_eq!(t.status(), "Stop recording first.");
}

#[test]
fn a_song_with_a_key_names_sharps_and_flats_as_in_it() {
    let mut t = Test::with_keys();
    t.studio
        .apply(Command::SetKey(Some(SongKey::new(3, Scale::Major))));
    // E, G and U are D♯, G and A♯.
    t.chord("egu");
    assert_eq!(t.status(), "E flat major (E♭)");
}

#[test]
fn drums_are_not_named() {
    let mut t = Test::with_drums();
    t.command_shift_k();
    t.chord("adg");
    assert!(!t.status().contains("major"), "{}", t.status());
}

#[test]
fn naming_is_switched_off_in_find_and_remembered() {
    let folder = Folder::new();
    let mut t = Test::with_folder(Some(&folder.join("Data")));
    t.command_shift_k();
    t.chord("adg");
    t.studio.run(ActionId::NameChords, false, &mut t.text);
    t.studio.refresh();
    assert_ne!(t.status(), NAMED);
    t.chord("adg");
    assert_ne!(t.status(), NAMED);

    let mut t = Test::with_folder(Some(&folder.join("Data")));
    t.command_shift_k();
    t.chord("adg");
    assert_ne!(t.status(), NAMED);
    t.studio.run(ActionId::NameChords, false, &mut t.text);
    t.chord("adg");
    assert_eq!(t.status(), NAMED);
}

#[test]
fn no_name_is_cut_off_in_the_smallest_window() {
    let mut t = Test::with_keys();
    t.resize((640.0, 420.0));
    t.chord("adg");
    assert_eq!(t.status(), NAMED);
    let status = t.studio.tree.rect(t.studio.ids.status);
    // Every set of the twelve notes, above each bass and with sharps or flats.
    let flats = SongKey::new(5, Scale::Major);
    for (set, bass) in (1..4_096_u16).flat_map(|set| (48..60_u8).map(move |bass| (set, bass))) {
        let notes = (0..12).filter(|note| set & (1 << note) != 0);
        let pitches = [bass].into_iter().chain(notes.map(|note| 60 + note));
        for key in [None, Some(flats)] {
            let name = fq_model::played_name(pitches.clone(), key).unwrap_or_default();
            let width = t.text.layout(&name, fq_ui::look::SMALL_TEXT, None).width();
            // The speaker button is to its right.
            assert!(status.x + width <= 600.0, "{name}: {width}");
        }
    }
}
