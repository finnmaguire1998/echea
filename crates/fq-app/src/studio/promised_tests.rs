//! Recordings that are dragged as a promise, as from Voice Memos.

use std::fs;
use std::path::PathBuf;

use super::drop_tests::wav;
use super::file_tests::Folder;
use super::tests::Test;
use super::*;

const NAME: &str = "New Recording 12";
const FETCHING: &str = "Fetching “New Recording 12”…";

fn start() -> (Folder, Test) {
    let folder = Folder::new();
    let t = folder.start();
    (folder, t)
}

fn tone() -> Vec<u8> {
    let samples: Vec<_> = (0..48_000).map(|i| 0.2 * (i as f32 * 0.02).sin()).collect();
    wav(48_000, &samples)
}

/// The folder that macOS is told to put the files in.
fn into(folder: &Folder, name: &str) -> PathBuf {
    let into = folder.join(name);
    fs::create_dir_all(&into).unwrap();
    into
}

/// As macOS does: writes a file, and then says that it is there.
fn arrive(t: &mut Test, id: u64, into: &std::path::Path, name: &str, bytes: &[u8]) {
    let file = into.join(name);
    fs::write(&file, bytes).unwrap();
    t.studio.promise_fetched(id, Some(file));
    t.studio.layout(t.size, &mut t.text);
    t.wait_for_sounds();
}

impl Test {
    /// Lets go of promised recordings with these names on the timeline, below the tracks.
    fn drop_promise(&mut self, id: u64, names: &[&str], into: &std::path::Path) {
        let [x, _] = self.row_point(0, 0);
        let [_, y] = self.below_tracks();
        let point = [x, y];
        self.drop_promise_at(id, names, into, point);
    }

    fn drop_promise_at(&mut self, id: u64, names: &[&str], into: &std::path::Path, at: [f32; 2]) {
        let names: Vec<_> = names.iter().map(|name| name.to_string()).collect();
        self.studio
            .hover_promise(names.iter().map(PathBuf::from).collect());
        self.studio.move_files(Some(at));
        self.studio.layout(self.size, &mut self.text);
        self.studio
            .drop_promise(id, names, into.to_owned(), Some(at));
        self.studio.layout(self.size, &mut self.text);
    }

    fn sound_tracks(&self) -> Vec<String> {
        let tracks = self.studio.song().tracks();
        let tracks = tracks.filter(|(_, track)| track.is_sound());
        tracks.map(|(_, track)| track.info().name.clone()).collect()
    }
}

#[test]
fn a_promised_recording_shows_its_name_while_it_is_held() {
    let (_folder, mut t) = start();
    let point = t.below_tracks();
    t.studio.hover_promise(vec![PathBuf::from(NAME)]);
    t.studio.move_files(Some(point));
    t.studio.layout(t.size, &mut t.text);
    let label = t.studio.sign().expect("files are over it").label.clone();
    assert!(label.contains(NAME), "{label}");
    assert!(!label.contains("Reading"), "{label}");
    assert!(t.studio.leave_files());
}

#[test]
fn a_recording_is_fetched_and_then_put_in_the_song_and_its_folder_emptied() {
    let (folder, mut t) = start();
    let into = into(&folder, "one");
    t.drop_promise(1, &[NAME], &into);
    assert_eq!(t.status(), FETCHING);
    assert!(t.sound_tracks().is_empty());
    arrive(&mut t, 1, &into, "New Recording 12.m4a.wav", &tone());
    assert_eq!(t.sound_tracks().len(), 1, "{}", t.status());
    assert!(!into.exists(), "the temporary folder is gone");
    assert_ne!(t.status(), FETCHING);
}

#[test]
fn several_get_a_track_each_once_all_have_arrived() {
    let (folder, mut t) = start();
    let into = into(&folder, "two");
    t.drop_promise(2, &["B", "A"], &into);
    arrive(&mut t, 2, &into, "B.wav", &tone());
    assert!(t.sound_tracks().is_empty(), "one is still to come");
    arrive(&mut t, 2, &into, "A.wav", &tone());
    assert_eq!(t.sound_tracks(), ["A", "B"]);
    assert!(t.undo());
    assert!(t.sound_tracks().is_empty(), "one drop is one step");
}

#[test]
fn a_file_that_arrives_before_the_drop_is_heard_of_is_not_lost() {
    let (folder, mut t) = start();
    let into = into(&folder, "early");
    arrive(&mut t, 3, &into, "A.wav", &tone());
    t.drop_promise(3, &["A"], &into);
    t.wait_for_sounds();
    assert_eq!(t.sound_tracks(), ["A"]);
}

#[test]
fn one_that_cannot_be_fetched_says_so() {
    let (folder, mut t) = start();
    let into = into(&folder, "three");
    t.drop_promise(4, &[NAME], &into);
    t.studio.promise_fetched(4, None);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(
        t.status(),
        "“New Recording 12” could not be fetched. Open it in Voice Memos first."
    );
    assert!(!into.exists());
    assert!(t.sound_tracks().is_empty());
}

#[test]
fn escape_stops_the_wait_and_a_late_file_is_thrown_away() {
    let (folder, mut t) = start();
    let into = into(&folder, "four");
    t.drop_promise(5, &[NAME], &into);
    t.key(Key::Escape);
    assert_ne!(t.status(), FETCHING);
    arrive(&mut t, 5, &into, "New Recording 12.wav", &tone());
    assert!(t.sound_tracks().is_empty());
    assert!(!into.exists());
}

#[test]
fn one_that_is_no_sound_is_refused_like_any_other() {
    let (folder, mut t) = start();
    let into = into(&folder, "five");
    t.drop_promise(6, &[NAME], &into);
    arrive(&mut t, 6, &into, "New Recording 12.txt", b"not a sound");
    assert!(t.status().contains("cannot read"), "{}", t.status());
    assert!(t.sound_tracks().is_empty());
    assert!(!into.exists());
}

#[test]
fn a_recording_dropped_on_an_empty_drum_pad_plays_from_it() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.add_with(1);
    t.show_sound_tab();
    let into = into(&folder, "six");
    let at = t.middle(t.pad(37));
    t.drop_promise_at(7, &["Clap"], &into, at);
    arrive(&mut t, 7, &into, "Clap.wav", &tone());
    let track = t.studio.tracks.chosen;
    let pads = t.studio.song().track(track).unwrap().pads();
    let own: Vec<_> = pads
        .filter(|(_, pad)| pad.zone().is_some())
        .map(|(_, pad)| pad.info().note)
        .collect();
    assert_eq!(own, [37], "{}", t.status());
}

#[test]
fn closing_the_app_empties_the_folder() {
    let (folder, mut t) = start();
    let into = into(&folder, "seven");
    t.drop_promise(8, &[NAME], &into);
    t.studio.close(&mut t.text);
    assert!(!into.exists());
}
