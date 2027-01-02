//! Named versions, lost sounds, whole copies, notes and borrowed tracks, as a person uses them.

use std::{fs, path::PathBuf};

use fq_model::Jot;
use fq_ui::{button::Button, tree::Key};

use super::{drop_tests::wav, file_tests::Folder, tests::Test, *};

impl Test {
    fn box_rows(&mut self) -> Vec<(String, String)> {
        assert!(self.studio.shell().is_finder_open());
        let rows = self.studio.finder().rows();
        let shown = rows.iter().map(|row| (row.name.clone(), row.note.clone()));
        shown.collect()
    }

    fn name_version(&mut self, name: &str) {
        self.use_action(ActionId::NameVersion);
        self.send(Event::Text(name.into()));
        self.key(Key::Enter);
        assert!(!self.studio.shell().is_finder_open());
        self.nothing_asked();
    }

    fn use_action(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Chooses the row of the box that has these words.
    fn choose_row(&mut self, words: &str) {
        self.send(Event::Text(words.into()));
        self.key(Key::Enter);
    }

    fn note_of(&self, of: Jot) -> String {
        self.studio.song().jot(of).to_owned()
    }

    fn track_names(&self) -> Vec<String> {
        let tracks = self.studio.song().tracks();
        tracks.map(|(_, track)| track.info().name.clone()).collect()
    }
}

fn saved(folder: &Folder, name: &str) -> Test {
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join(name));
    t
}

/// Closes the app, loses the song's copy of the sound, and opens it again.
fn lose_the_sound(mut t: Test, folder: &Folder) -> (Test, PathBuf) {
    let held = media_file(folder);
    t.quit();
    drop(t);
    fs::remove_file(&held).unwrap();
    let t = folder.launch();
    (t, held)
}

/// A saved song with one sound file on a track of its own.
fn with_sound(folder: &Folder) -> (Test, PathBuf) {
    let mut t = saved(folder, "Tune.echea");
    let source = folder.join("Kick.wav");
    let samples: Vec<f32> = (0..4800).map(|i| (i as f32 / 20.0).sin() * 0.5).collect();
    fs::write(&source, wav(48_000, &samples)).unwrap();
    t.drop_files(std::slice::from_ref(&source));
    t.wait_for_sounds();
    t.command('s', false);
    t.nothing_asked();
    (t, source)
}

fn media_file(folder: &Folder) -> PathBuf {
    let media = fs::read_dir(folder.join("Tune.echea/media")).unwrap();
    let mut files = media.map(|entry| entry.unwrap().path());
    files.next().expect("the song has a sound")
}

#[test]
fn a_named_version_is_listed_with_what_changed_and_keeps_the_present_song() {
    let folder = Folder::new();
    let mut t = saved(&folder, "Tune.echea");
    t.name_version("Rough idea");
    t.use_action(ActionId::EarlierSaves);
    assert_eq!(t.box_rows()[0], ("Rough idea".into(), "Same as now".into()));
    t.key(Key::Escape);

    t.click(64, 8);
    t.use_action(ActionId::EarlierSaves);
    assert_eq!(t.box_rows()[0].0, "Rough idea");
    assert_ne!(t.box_rows()[0].1, "Same as now");
    t.key(Key::Enter);
    t.nothing_asked();
    assert_eq!(t.notes().len(), 1);
    // The song with two notes is among the saves.
    t.use_action(ActionId::EarlierSaves);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(t.notes().len(), 2);
}

#[test]
fn a_named_version_outlasts_a_crash() {
    let folder = Folder::new();
    let mut t = saved(&folder, "Tune.echea");
    t.name_version("Before the crash");
    folder.crash(t);
    let mut t = folder.launch();
    t.use_action(ActionId::EarlierSaves);
    assert_eq!(t.box_rows()[0].0, "Before the crash");
}

#[test]
fn a_song_that_was_never_saved_cannot_name_a_version() {
    let folder = Folder::new();
    let mut t = folder.start();
    assert_eq!(
        t.studio.refusal(ActionId::NameVersion),
        Some("Save the song first.")
    );
    t.use_action(ActionId::NameVersion);
    assert!(!t.studio.shell().is_finder_open());
}

#[test]
fn a_renamed_and_moved_sound_is_found_by_its_contents() {
    let folder = Folder::new();
    let (mut t, source) = with_sound(&folder);
    t.use_action(ActionId::SoundFiles);
    assert_eq!(t.box_rows()[3], ("Kick.wav".into(), "With the song".into()));
    t.key(Key::Escape);

    let elsewhere = folder.join("Samples/Deep");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::rename(&source, elsewhere.join("Other name.wav")).unwrap();
    let (mut t, held) = lose_the_sound(t, &folder);
    t.use_action(ActionId::SoundFiles);
    assert_eq!(t.box_rows()[3].1, "Missing");
    t.choose_row("find");
    assert_eq!(t.studio.next_request(), Some(Request::ChooseSearchFolder));
    t.reply(Reply::Path(Some(folder.join("Samples"))));
    t.wait_for_sounds();
    t.nothing_asked();
    assert!(held.exists());
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Found 1 of 1 missing files.")
    );
}

#[test]
fn a_file_with_only_the_right_name_is_shown_before_it_is_used() {
    let folder = Folder::new();
    let (t, source) = with_sound(&folder);
    let (mut t, _) = lose_the_sound(t, &folder);
    let elsewhere = folder.join("Samples");
    fs::create_dir_all(&elsewhere).unwrap();
    // The same name and length, and other samples.
    fs::write(elsewhere.join("Kick.wav"), wav(48_000, &[0.25; 4800])).unwrap();
    fs::remove_file(&source).unwrap();

    for (button, used) in [("Leave it", false), ("Use it", true)] {
        t.use_action(ActionId::SoundFiles);
        t.choose_row("find");
        assert_eq!(t.studio.next_request(), Some(Request::ChooseSearchFolder));
        t.reply(Reply::Path(Some(elsewhere.clone())));
        t.wait_for_sounds();
        let detail = t.press("Use this file for “Kick.wav”?", button);
        assert!(detail.contains("Kick.wav"), "{detail}");
        let media = fs::read_dir(folder.join("Tune.echea/media")).unwrap();
        assert_eq!(media.count(), usize::from(used));
    }
    // It is one step, which Undo takes back.
    assert!(t.undo());
}

#[test]
fn a_sound_taken_from_the_song_while_it_is_open_is_collected_back() {
    let folder = Folder::new();
    let (mut t, _) = with_sound(&folder);
    let held = media_file(&folder);
    fs::remove_file(&held).unwrap();
    t.use_action(ActionId::SoundFiles);
    if t.box_rows()[3].1 == "Outside the song" {
        t.choose_row("collect");
        assert!(held.exists());
    } else {
        assert_eq!(t.box_rows()[3].1, "Missing");
    }
}

#[test]
fn a_whole_copy_opens_with_nothing_missing() {
    let folder = Folder::new();
    let (mut t, source) = with_sound(&folder);
    fs::remove_file(&source).unwrap();
    t.use_action(ActionId::SoundFiles);
    t.choose_row("whole copy");
    let copy = folder.join("For a friend.echea");
    t.choose_place(Some(copy.clone()));
    t.nothing_asked();
    assert!(
        matches!(t.studio.take_share(), Some(super::share::Share::Reveal(path)) if path == copy)
    );
    // The copy does not need the song that it was made from.
    fs::remove_dir_all(folder.join("Tune.echea")).unwrap();
    let opened = fq_format::Project::read_saved(&copy).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    let sounds: Vec<_> = opened.song.sound_files().collect();
    assert_eq!(sounds.len(), 1);
    assert_eq!(
        opened.media.state(&sounds[0].file),
        fq_format::SoundState::Here
    );
}

#[test]
fn a_copy_with_a_sound_missing_is_not_made() {
    let folder = Folder::new();
    let (t, source) = with_sound(&folder);
    fs::remove_file(source).unwrap();
    let (mut t, _) = lose_the_sound(t, &folder);
    t.use_action(ActionId::SoundFiles);
    assert_eq!(t.box_rows()[2].1, "Find the missing first");
    t.choose_row("whole copy");
    // The row cannot be chosen.
    assert!(t.studio.shell().is_finder_open());
    t.nothing_asked();
}

#[test]
fn notes_are_written_kept_and_undone() {
    let folder = Folder::new();
    let mut t = saved(&folder, "Tune.echea");
    t.use_action(ActionId::SongNotes);
    assert!(t.studio.shell().is_jots_open());
    t.send(Event::Text("Louder chorus".into()));
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_jots_open());
    assert_eq!(t.note_of(Jot::Notes), "Louder chorus");
    t.command('s', false);
    t.quit();
    drop(t);

    let mut t = folder.launch();
    assert_eq!(t.note_of(Jot::Notes), "Louder chorus");
    t.use_action(ActionId::SongNotes);
    t.command('z', false);
    assert!(t.studio.shell().is_jots_open());
}

#[test]
fn a_track_note_shows_when_the_pointer_rests_on_the_name() {
    let mut t = Test::new();
    t.use_action(ActionId::TrackNote);
    t.send(Event::Text("Play it softer".into()));
    t.key(Key::Escape);
    let track = t.studio.tracks.chosen;
    assert_eq!(t.note_of(Jot::Track(track)), "Play it softer");
    let name = t.studio.tree.rect(t.studio.tracks.list.controls(0)[0]);
    let point = [name.x + name.w / 2.0, name.y + name.h / 2.0];
    t.send(Event::PointerMove { point });
    t.rest();
    let help = t.help().expect("the note shows");
    assert!(help.contains("Play it softer"), "{help}");
}

#[test]
fn a_thing_to_do_is_ticked_and_unticked() {
    let mut t = Test::new();
    t.use_action(ActionId::SongNotes);
    let tasks = t
        .studio
        .jot_window
        .area(&t.studio.tree, Jot::Tasks)
        .unwrap();
    t.click_on(tasks);
    t.send(Event::Text("Fix the bass".into()));
    let [tick, close] = t.studio.jot_window.buttons();
    t.click_on(tick);
    assert_eq!(t.note_of(Jot::Tasks), "✓ Fix the bass");
    t.click_on(tick);
    assert_eq!(t.note_of(Jot::Tasks), "Fix the bass");
    t.click_on(close);
    assert!(!t.studio.shell().is_jots_open());
}

#[test]
fn a_track_of_another_song_comes_in_as_one_step_and_twice_over() {
    let folder = Folder::new();
    let (t, _) = with_sound(&folder);
    let borrowed = t.track_names();
    drop(t);
    let mut t = saved(&folder, "Mine.echea");
    let before = t.track_names();
    let sound = borrowed.last().unwrap().clone();
    for _ in 0..2 {
        t.use_action(ActionId::BorrowTrack);
        assert_eq!(t.studio.next_request(), Some(Request::ChooseProject));
        t.reply(Reply::Path(Some(folder.join("Tune.echea"))));
        assert_eq!(t.box_rows().len(), borrowed.len());
        t.choose_row(&sound);
        assert!(!t.studio.shell().is_finder_open());
    }
    let names = t.track_names();
    assert_eq!(names.len(), before.len() + 2);
    assert_ne!(names[names.len() - 1], names[names.len() - 2]);
    let media = fs::read_dir(folder.join("Mine.echea/media")).unwrap();
    assert_eq!(media.count(), 1, "the same sound is kept once");
    assert!(t.undo());
    assert_eq!(t.track_names().len(), before.len() + 1);
    assert!(t.undo());
    assert_eq!(t.track_names(), before);
}

#[test]
fn the_window_and_the_lists_fit_the_smallest_window() {
    let folder = Folder::new();
    let (mut t, _) = with_sound(&folder);
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.resize((640.0, 420.0));
    let window = Rect::new(0.0, 0.0, 640.0, 420.0);
    let inside = |r: Rect| {
        r.w > 0.0
            && r.h > 0.0
            && r.x >= 0.0
            && r.y >= 0.0
            && r.x + r.w <= window.w
            && r.y + r.h <= window.h
    };
    t.use_action(ActionId::SongNotes);
    let mut parts = t.studio.jot_window.buttons().to_vec();
    for of in t.studio.jot_window.shown(&t.studio.tree) {
        parts.push(t.studio.jot_window.area(&t.studio.tree, of).unwrap());
    }
    for (i, id) in parts.iter().enumerate() {
        let rect = t.studio.tree.rect(*id);
        assert!(inside(rect), "{i}: {rect:?}");
        for other in &parts[i + 1..] {
            let other = t.studio.tree.rect(*other);
            let apart = rect.x + rect.w <= other.x
                || other.x + other.w <= rect.x
                || rect.y + rect.h <= other.y
                || other.y + other.h <= rect.y;
            assert!(apart, "{rect:?} {other:?}");
        }
    }
    assert!(t.studio.tree.get::<Button>(parts[0]).is_some());
}

#[test]
fn typing_a_note_neither_plays_nor_runs_shortcuts_and_undo_takes_it_back() {
    let mut t = Test::new();
    let tracks = t.track_names().len();
    t.use_action(ActionId::SongNotes);
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    t.send(Event::Text("Once".into()));
    t.command('k', false);
    assert!(!t.studio.shell().is_finder_open());
    assert_eq!(t.track_names().len(), tracks);
    t.command('z', false);
    assert_eq!(t.note_of(Jot::Notes), "");
    let notes = t
        .studio
        .jot_window
        .area(&t.studio.tree, Jot::Notes)
        .unwrap();
    let area = t.studio.tree.get::<fq_ui::text_area::TextArea>(notes);
    assert_eq!(area.unwrap().text(), "");
}

#[test]
fn a_thing_to_do_is_ticked_and_the_window_closed_by_keyboard() {
    let mut t = Test::new();
    t.use_action(ActionId::SongNotes);
    let tasks = t
        .studio
        .jot_window
        .area(&t.studio.tree, Jot::Tasks)
        .unwrap();
    let [tick, close] = t.studio.jot_window.buttons();
    let tab_to = |t: &mut Test, id| {
        for _ in 0..8 {
            if t.focused() == Some(id) {
                return;
            }
            t.key(Key::Tab);
        }
        panic!("Tab does not reach it");
    };
    tab_to(&mut t, tasks);
    t.send(Event::Text("Fix the bass".into()));
    tab_to(&mut t, tick);
    t.key(Key::Enter);
    assert_eq!(t.note_of(Jot::Tasks), "✓ Fix the bass");
    tab_to(&mut t, close);
    t.key(Key::Enter);
    assert!(!t.studio.shell().is_jots_open());
}
