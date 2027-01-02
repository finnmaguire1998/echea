//! The first launch: a loop that is ready to play, and how it goes away.

use std::fs;

use fq_ui::tree::Modifiers;

use super::{
    file_tests::{Folder, create},
    tests::Test,
    *,
};
use crate::starter;

const NOTE: &str = "This is a starter loop.";

impl Test {
    fn has_note(&self) -> bool {
        let shown = self.status().starts_with(NOTE);
        assert_eq!(self.is_visible(self.studio.ids.start_empty), shown);
        shown
    }
}

fn change_tempo(t: &mut Test) {
    t.focus(t.studio.ids.tempo);
    t.key(Key::Up);
    assert_eq!(t.shown_tempo(), 113.0);
}

#[test]
fn one_press_makes_music_on_the_first_launch() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.nothing_asked();
    assert!(t.has_note());
    assert_eq!(t.title(), ("Untitled".into(), true));
    assert_eq!(*t.studio.song(), starter::song());
    assert_eq!(t.shown_tempo(), 112.0);
    assert!(!t.undo(), "there is nothing to undo");
    t.key(Key::Space);
    t.listen(24_000);
    assert!(t.listen(4_800) > 0.01);
}

#[test]
fn only_listening_asks_nothing_and_keeps_the_loop() {
    let folder = Folder::new();
    for crash in [false, true, false] {
        let mut t = folder.launch();
        t.nothing_asked();
        assert!(t.has_note());
        t.key(Key::Space);
        if !crash {
            t.quit();
        }
    }
}

#[test]
fn only_a_first_launch_has_the_loop() {
    // An empty file, one that cannot be read, and no folder at all.
    let empty = Folder::new();
    let unreadable = Folder::new();
    fs::create_dir_all(unreadable.join("Data/last-song.txt")).unwrap();
    for mut t in [empty.start(), unreadable.launch(), Test::new()] {
        t.nothing_asked();
        assert!(!t.has_note());
        assert_eq!(*t.studio.song(), Song::default());
    }
}

#[test]
fn the_note_never_comes_back() {
    type Change = fn(&mut Test, &Folder);
    let changes: [(&str, Change); 8] = [
        ("a new note", |t, _| t.click(60, 5)),
        ("a deleted note", |t, _| {
            t.click(48, 0);
            t.key(Key::Delete);
        }),
        ("the tempo", |t, _| change_tempo(t)),
        ("the sound", |t, _| {
            t.show_sound_tab();
            t.choose_preset(1);
        }),
        ("New", |t, _| t.command('n', false)),
        ("Start empty", |t, _| t.click_on(t.studio.ids.start_empty)),
        ("saving", |t, folder| t.save_as(folder.join("Tune.echea"))),
        ("opening", |t, folder| t.open(folder.join("Other.echea"))),
    ];
    for (name, change) in changes {
        let folder = Folder::new();
        create(&folder.join("Other.echea"), &Song::default()).unwrap();
        let mut t = folder.launch();
        assert!(t.has_note());
        change(&mut t, &folder);
        t.nothing_asked();
        assert!(!t.has_note(), "{name}");
        t.undo();
        assert!(!t.has_note(), "{name}, undone");
        // Leaves without saving.
        t.command('n', false);
        while t.studio.next_request().is_some() {
            t.reply(Reply::Button(2));
        }
        t.quit();
        drop(t);
        let t = folder.launch();
        assert!(!t.has_note(), "{name}, the next time");
    }
}

#[test]
fn a_message_hides_the_note_for_a_while() {
    let folder = Folder::new();
    let mut t = folder.launch();
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        t.resize(size);
        assert!(t.has_note());
        t.studio.clipboard_error = Some("a message".into());
        t.studio.refresh();
        t.resize(size);
        assert_eq!(t.status(), "a message");
        assert!(!t.is_visible(t.studio.ids.start_empty));
        t.studio.clipboard_error = None;
        t.studio.refresh();
        t.resize(size);
        assert!(t.has_note());
    }
}

#[test]
fn starting_empty_is_one_undo_step() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.key(Key::Space);
    let loop_notes = t.notes();
    t.click_on(t.studio.ids.start_empty);
    assert_eq!(*t.studio.song(), Song::default());
    assert_eq!(t.shown_tempo(), 120.0);
    assert_eq!(t.title(), ("Untitled".into(), true));
    assert!(t.studio.is_playing(), "it carries on");
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.undo();
    assert_eq!(t.notes(), loop_notes);
    assert_eq!(*t.studio.song(), starter::song());
    assert!(!t.undo());
    // Nothing is asked about an empty song, even after a crash.
    t.redo();
    drop(t);
    let mut t = folder.launch();
    t.nothing_asked();
    assert_eq!(t.notes(), []);
    t.quit();
}

#[test]
fn a_changed_loop_is_safe() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.click(60, 5);
    assert_eq!(t.title(), ("Untitled".into(), false));
    let notes = t.notes();
    assert_eq!(notes.len(), 22);
    t.studio.ask_to_quit(&mut t.text);
    t.press("save the changes to “Untitled”", "Cancel");
    folder.crash(t);
    // It is safe even if its own file is damaged.
    let file = folder.join("Data/Unsaved/1/Untitled.echea/project.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, &text[..text.len() / 2]).unwrap();
    let mut t = folder.launch();
    t.press("unsaved song", "Restore");
    t.nothing_asked();
    assert_eq!(t.notes(), notes);
    assert!(!t.has_note());
}

#[test]
fn an_older_unsaved_song_comes_before_the_loop() {
    // Nobody has a `last-song.txt` when they first update.
    for (button, notes) in [("Restore", 1), ("Not Now", 21), ("Discard Song", 21)] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.click(60, 4);
        folder.crash(t);
        fs::remove_file(folder.join("Data/last-song.txt")).unwrap();
        let mut t = folder.launch();
        t.press("unsaved song", button);
        t.nothing_asked();
        assert_eq!(t.notes().len(), notes, "{button}");
        assert_eq!(t.has_note(), notes == 21, "{button}");
    }
}

#[test]
fn the_note_and_its_button_fit_and_work_with_the_keyboard() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.resize(crate::SMALLEST_WINDOW);
    let button = t.studio.ids.start_empty;
    let note = t.status().to_owned();
    let width = t.text.layout(&note, fq_ui::look::SMALL_TEXT, None).width();
    assert!(width <= t.studio.tree.rect(t.studio.ids.status).w);
    assert_eq!(t.studio.tree.rect(button).w, 88.0);
    // The grid has the keyboard, and the buttons below it come next.
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.studio.ids.show_keys));
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(button));
    t.key(Key::Space);
    assert_eq!(*t.studio.song(), Song::default());
    assert!(!t.studio.is_playing());
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
}

#[test]
fn the_hint_about_the_keys_takes_the_place_of_the_note() {
    let folder = Folder::new();
    let mut t = folder.launch();
    for _ in 0..2 {
        assert!(t.has_note());
        t.click_on(t.studio.ids.show_keys);
        assert!(t.status().starts_with("Playing C3 to B4."));
        assert!(!t.has_note());
        t.click_on(t.studio.ids.show_keys);
    }
    assert_eq!(*t.studio.song(), starter::song());
}

#[test]
fn only_a_recorded_note_ends_the_loop() {
    let folder = Folder::new();
    let mut t = folder.launch();
    for letters in ["", "d"] {
        assert!(t.has_note());
        t.click_on(t.studio.ids.record);
        t.wait(4_096);
        assert!(t.status().starts_with("Recording"));
        t.click_on(t.studio.ids.show_keys);
        letters.chars().for_each(|letter| t.tap(letter));
        t.click_on(t.studio.ids.show_keys);
        t.click_on(t.studio.ids.record);
        t.leave();
        t.wait(4_096);
    }
    assert_eq!(t.notes().len(), 22);
    assert!(!t.has_note());
    t.undo();
    assert_eq!(*t.studio.song(), starter::song());
    assert!(!t.has_note());
}

#[test]
fn choosing_and_copying_do_not_change_the_loop() {
    let folder = Folder::new();
    let mut t = folder.launch();
    // The button has the keyboard, and hides while there is a message.
    t.focus(t.studio.ids.start_empty);
    t.shortcut('a');
    t.shortcut('c');
    assert_eq!(t.studio.roll().chosen().len(), 21);
    assert!(t.has_note());
    assert_eq!(*t.studio.song(), starter::song());
    assert!(!t.undo());
    // A copy after it makes the part longer, and the loop with it, as it is the only part.
    let length = t.studio.song().loop_length();
    t.shortcut('d');
    assert_eq!(t.studio.song().loop_length(), 2 * length);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), starter::song());
}

#[test]
fn the_loop_can_be_copied_into_an_empty_song() {
    let folder = Folder::new();
    let mut t = folder.launch();
    let loop_notes = t.notes();
    t.shortcut('a');
    t.shortcut('c');
    t.click_on(t.studio.ids.start_empty);
    assert_eq!(t.studio.roll().chosen(), []);
    t.shortcut('v');
    assert_eq!(t.notes(), loop_notes);
    assert_eq!(t.studio.roll().chosen().len(), 21);
    assert!(!t.has_note());
    // First the paste, then the empty song.
    assert!(t.undo());
    assert_eq!(*t.studio.song(), Song::default());
    assert!(t.undo());
    assert_eq!(*t.studio.song(), starter::song());
    assert_eq!(t.studio.roll().chosen(), []);
    assert!(!t.undo());
}

#[test]
fn the_first_bar_of_the_loop_can_be_repeated() {
    let folder = Folder::new();
    let mut t = folder.launch();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    // High enough for all of its notes.
    t.resize((1000.0, 724.0));
    // A box around the second bar, from under its lowest note.
    let (from, to) = (t.point(48, 16, 0.5), t.point(71, 31, 0.9));
    t.drag_with(from, to, shift);
    t.key(Key::Delete);
    let first = t.notes();
    assert_eq!(first.len(), 11);
    t.shortcut('a');
    t.shortcut('d');
    let mut both = first.clone();
    both.extend(
        first
            .iter()
            .map(|(pitch, step, steps)| (*pitch, step + 16, *steps)),
    );
    both.sort();
    let mut notes = t.notes();
    notes.sort();
    assert_eq!(notes, both);
    // One step each.
    assert!(t.undo() && t.undo());
    assert_eq!(*t.studio.song(), starter::song());
}
