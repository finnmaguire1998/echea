//! Pasting files that were copied in the Finder.

use std::fs;
use std::path::PathBuf;

use super::drop_tests::write;
use super::file_tests::Folder;
use super::tests::Test;
use super::*;
use crate::track_list::Landing;

const BAR: i64 = 4 * fq_time::TICKS_PER_QUARTER;

fn start() -> (Folder, Test) {
    let folder = Folder::new();
    let t = folder.start();
    (folder, t)
}

/// A quiet tone of a second.
fn tone(folder: &Folder, name: &str) -> PathBuf {
    let samples: Vec<_> = (0..48_000).map(|i| 0.2 * (i as f32 * 0.02).sin()).collect();
    write(&folder.join(name), &samples)
}

impl Test {
    /// Puts the cursor at the start of a bar, with the keyboard on the timeline.
    fn cursor_at(&mut self, bar: i64) {
        self.click_ruler(bar);
        assert_eq!(self.cursor(), bar * BAR);
    }

    fn paste(&mut self) {
        self.shortcut('v');
        self.wait_for_sounds();
    }

    /// Each sound track's name, and where its clips start.
    fn clip_starts_by_name(&self) -> Vec<(String, Vec<i64>)> {
        let song = self.studio.song();
        let tracks = song.tracks().filter(|(_, track)| track.is_sound());
        tracks
            .map(|(_, track)| {
                let starts = track.sound_clips().map(|(_, clip)| clip.times.start);
                (track.info().name.clone(), starts.collect())
            })
            .collect()
    }
}

fn named(expected: &[(&str, &[i64])]) -> Vec<(String, Vec<i64>)> {
    let own = |(name, starts): &(&str, &[i64])| ((*name).to_owned(), starts.to_vec());
    expected.iter().map(own).collect()
}

#[test]
fn a_copied_file_goes_in_at_the_cursor() {
    let (folder, mut t) = start();
    let file = tone(&folder, "Vocal.wav");
    t.pasteboard.copy(&[file]);
    t.cursor_at(4);
    t.paste();
    assert_eq!(t.clip_starts_by_name(), named(&[("Vocal", &[4 * BAR])]));
    assert!(t.undo());
    assert!(t.clip_starts_by_name().is_empty());
    assert!(!t.undo(), "one paste is one step");
}

#[test]
fn a_pasted_file_and_a_dropped_one_give_the_same_song() {
    let (folder, mut dropped) = start();
    let file = tone(&folder, "Vocal.wav");
    dropped.cursor_at(2);
    let list = &dropped.studio.tracks.list;
    let area = list.landing_area(&dropped.studio.tree, Landing::New);
    let [x, _] = dropped.row_point(0, 2 * BAR);
    dropped.drop_at(
        std::slice::from_ref(&file),
        Some([x, area.y + area.h / 2.0]),
    );
    dropped.wait_for_sounds();

    let (_other, mut pasted) = start();
    pasted.pasteboard.copy(&[file]);
    pasted.cursor_at(2);
    pasted.paste();
    assert_eq!(*pasted.studio.song(), *dropped.studio.song());
}

#[test]
fn several_copied_files_get_a_track_each_from_the_cursor() {
    let (folder, mut t) = start();
    let files = [tone(&folder, "B.wav"), tone(&folder, "A.wav")];
    t.pasteboard.copy(&files);
    t.cursor_at(1);
    t.paste();
    let expected = named(&[("A", &[BAR]), ("B", &[BAR])]);
    assert_eq!(t.clip_starts_by_name(), expected);
    assert!(t.undo());
    assert!(t.clip_starts_by_name().is_empty());
}

#[test]
fn a_clip_copied_after_the_file_is_pasted_instead_and_a_newer_file_wins() {
    let (folder, mut t) = start();
    let vocal = tone(&folder, "Vocal.wav");
    t.pasteboard.copy(std::slice::from_ref(&vocal));
    t.cursor_at(0);
    t.paste();
    // The clip is chosen. Copy it.
    assert!(t.shortcut('c'));
    t.cursor_at(2);
    t.paste();
    assert_eq!(
        t.clip_starts_by_name(),
        named(&[("Vocal", &[0, 2 * BAR])]),
        "the clip, not the file on the clipboard"
    );
    let shout = tone(&folder, "Shout.wav");
    t.pasteboard.copy(&[shout]);
    t.cursor_at(4);
    t.paste();
    // On the sound track that is chosen, as when it is dropped there.
    assert_eq!(
        t.clip_starts_by_name(),
        named(&[("Vocal", &[0, 2 * BAR, 4 * BAR])])
    );
    let song = t.studio.song();
    assert!(
        song.all_timeline_files()
            .any(|file| file.name == "Shout.wav")
    );
}

#[test]
fn copied_text_leaves_the_clips_to_be_pasted() {
    let (folder, mut t) = start();
    t.pasteboard.copy(&[tone(&folder, "Vocal.wav")]);
    t.cursor_at(0);
    t.paste();
    assert!(t.shortcut('c'));
    t.pasteboard.copy(&[]);
    t.cursor_at(3);
    t.paste();
    assert_eq!(t.clip_starts_by_name(), named(&[("Vocal", &[0, 3 * BAR])]));
}

#[test]
fn a_copied_file_that_is_not_a_sound_says_what_a_drop_says() {
    let (folder, mut t) = start();
    let file = folder.join("Notes.txt");
    fs::write(&file, b"not a sound").unwrap();
    t.drop_files(std::slice::from_ref(&file));
    t.wait_for_sounds();
    let dropped = t.status().to_owned();
    t.pasteboard.copy(&[file]);
    t.cursor_at(0);
    t.paste();
    assert_eq!(t.status(), dropped);
    assert!(t.clip_starts_by_name().is_empty());
}

#[test]
fn a_copied_folder_is_refused_as_a_dropped_one_is() {
    let (folder, mut t) = start();
    let inner = folder.join("Loops");
    fs::create_dir(&inner).unwrap();
    t.pasteboard.copy(&[inner]);
    t.cursor_at(0);
    t.paste();
    assert_eq!(t.status(), crate::drop::FOLDER);
}

#[test]
fn an_empty_drum_pad_plays_the_pasted_file() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.add_with(1);
    t.show_sound_tab();
    let track = t.studio.tracks.chosen;
    let empty = 37;
    t.pasteboard.copy(&[tone(&folder, "Clap.wav")]);
    t.tap_pad(empty);
    t.paste();
    let song = t.studio.song();
    let pads = song.track(track).unwrap().pads();
    let own: Vec<_> = pads
        .filter(|(_, pad)| pad.zone().is_some())
        .map(|(_, pad)| (pad.info().note, pad.info().name.clone()))
        .collect();
    assert_eq!(own, [(empty, "Clap".to_owned())], "{}", t.status());
    assert!(t.clip_starts_by_name().is_empty());
    assert!(t.undo());
    let song = t.studio.song();
    let pads = song.track(track).unwrap().pads();
    assert_eq!(pads.filter(|(_, pad)| pad.zone().is_some()).count(), 0);
}

#[test]
fn a_text_box_still_pastes_text() {
    let (folder, mut t) = start();
    t.pasteboard.copy(&[tone(&folder, "Vocal.wav")]);
    // A file was copied, and text after it.
    t.pasteboard.copy_text("Lead");
    t.double_click(t.row(0)[0]);
    t.shortcut('a');
    t.paste();
    t.key(Key::Enter);
    assert_eq!(t.infos()[0].name, "Lead");
    assert!(t.clip_starts_by_name().is_empty());
}

#[test]
fn paste_can_be_chosen_when_only_a_file_is_copied() {
    let (folder, mut t) = start();
    t.cursor_at(0);
    let action = ActionId::Note(NoteAction::Paste);
    assert!(t.studio.refusal(action).is_some());
    t.pasteboard.copy(&[tone(&folder, "Vocal.wav")]);
    assert!(t.studio.refusal(action).is_none());
}
