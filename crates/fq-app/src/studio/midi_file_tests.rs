//! Brings MIDI files in and saves them out, with real files.

use std::{fs, path::Path};

use fq_format::midi_file::{self, Midi, Part};
use fq_model::{Note, Track};
use fq_time::{TICKS_PER_QUARTER as QUARTER, Tempo, bar_start};
use fq_ui::menu::MenuItem;

use super::{file_tests::Folder, tests::Test, *};
use crate::{drop::ADDS_MIDI, files::Request};

fn note(pitch: u8, start: i64, length: i64) -> Note {
    Note {
        pitch,
        start,
        length,
        velocity: 90,
    }
}

fn part(name: &str, drums: bool, notes: &[Note]) -> Part {
    Part {
        name: name.into(),
        drums,
        notes: notes.to_vec(),
    }
}

fn file(path: &Path, tempo: f64, parts: &[Part]) -> PathBuf {
    let midi = Midi {
        tempo: Tempo::new(tempo),
        parts: parts.to_vec(),
    };
    fs::write(path, midi_file::write(&midi).unwrap()).unwrap();
    path.to_owned()
}

/// The name of a track, whether it is a drum track, and its notes: pitch, start and length.
type Heard = (String, bool, Vec<(u8, i64, i64)>);

impl Test {
    fn midi_act(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn import(&mut self, path: &Path) {
        self.midi_act(ActionId::ImportMidi);
        assert_eq!(self.studio.next_request(), Some(Request::ChooseMidi));
        self.reply(Reply::Paths(vec![path.to_owned()]));
    }

    fn song_parts(&self) -> Vec<Heard> {
        let tracks = self.studio.song().tracks().map(|(_, track)| {
            let notes = track.clips().flat_map(|(_, clip)| {
                let start = clip.times().start;
                clip.notes()
                    .map(move |(_, n)| (n.pitch, start + n.start, n.length))
            });
            let mut notes: Vec<_> = notes.collect();
            notes.sort_by_key(|note| (note.1, note.0));
            (
                track.info().name.clone(),
                track.kind() == Track::RACK,
                notes,
            )
        });
        tracks.collect()
    }
}

#[test]
fn a_file_with_one_part_makes_one_clip_and_gives_an_empty_song_its_tempo() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().clone();
    let notes = [note(60, 0, QUARTER), note(64, 5 * QUARTER, QUARTER)];
    let path = file(&folder.join("Tune.mid"), 97.0, &[part("", false, &notes)]);
    t.import(&path);
    let song = t.studio.song();
    assert_eq!(song.tempo(), Tempo::new(97.0).unwrap());
    assert_eq!(song.tracks().count(), 1);
    let (_, track) = song.tracks().next().unwrap();
    assert_eq!(track.clips().count(), 1);
    let (_, clip) = track.clips().next().unwrap();
    assert_eq!(clip.times().length, bar_start(2));
    let expected = vec![(60, 0, QUARTER), (64, 5 * QUARTER, QUARTER)];
    assert_eq!(t.song_parts()[0].2, expected);
    // One undo step.
    t.undo();
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_song_with_notes_keeps_its_tempo_and_a_taken_place_gets_a_new_track() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(72, 0);
    let path = file(
        &folder.join("Bass line.mid"),
        97.0,
        &[part("", false, &[note(40, 0, QUARTER)])],
    );
    t.import(&path);
    assert_eq!(t.studio.song().tempo(), Tempo::new(120.0).unwrap());
    let parts = t.song_parts();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].0, "Bass line");
    assert_eq!(parts[1].2, [(40, 0, QUARTER)]);
}

#[test]
fn several_parts_make_named_tracks_with_drums_on_a_drum_track() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().clone();
    let parts = [
        part("Lead", false, &[note(60, 0, QUARTER)]),
        part("Beat", true, &[note(36, QUARTER, QUARTER)]),
    ];
    t.import(&file(&folder.join("Two.mid"), 100.0, &parts));
    let expected = [
        ("Lead".into(), false, vec![(60, 0, QUARTER)]),
        ("Beat".into(), true, vec![(36, QUARTER, QUARTER)]),
    ];
    assert_eq!(t.song_parts(), expected);
    t.undo();
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_file_dropped_on_the_song_is_brought_in() {
    let folder = Folder::new();
    let mut t = folder.start();
    let parts = [
        part("A", false, &[note(60, 0, QUARTER)]),
        part("B", false, &[note(62, 0, QUARTER)]),
    ];
    let path = file(&folder.join("Loop.MID"), 100.0, &parts);
    t.studio.hover_file(path.clone());
    t.studio.move_files(Some([600.0, 300.0]));
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.sign().unwrap().label, ADDS_MIDI);
    t.studio.leave_files();
    t.drop_files(&[path]);
    assert_eq!(t.studio.song().tracks().count(), 2);
}

#[test]
fn a_file_that_cannot_be_used_leaves_the_song_alone_and_says_why() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().clone();
    let broken = folder.join("Broken.mid");
    fs::write(&broken, "not a tune").unwrap();
    t.import(&broken);
    assert_eq!(
        t.status(),
        "“Broken.mid” could not be used: this is not a MIDI file."
    );
    let many: Vec<_> = (0..17)
        .map(|n| part("p", false, &[note(60 + n, 0, QUARTER)]))
        .collect();
    t.import(&file(&folder.join("Big.mid"), 100.0, &many));
    assert_eq!(
        t.status(),
        "“Big.mid” could not be used: it would need more than 16 tracks."
    );
    let empty = file(&folder.join("Empty.mid"), 100.0, &[]);
    t.import(&empty);
    assert_eq!(
        t.status(),
        "“Empty.mid” could not be used: it has no notes."
    );
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_full_song_of_sixteen_parts_fits_an_untouched_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    let many: Vec<_> = (0..16)
        .map(|n| part("p", false, &[note(60 + n, 0, QUARTER)]))
        .collect();
    t.import(&file(&folder.join("Full.mid"), 100.0, &many));
    assert_eq!(t.studio.song().tracks().count(), 16);
}

#[test]
fn a_clip_saved_and_brought_back_keeps_each_note() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 2);
    t.click(67, 9);
    let notes = t.song_parts()[0].2.clone();
    t.midi_act(ActionId::SaveClipMidi);
    let asked = t.choose_place(Some(folder.join("Part")));
    assert!(asked.ends_with(".mid"), "{asked}");
    assert_eq!(t.status(), "Saved “Part.mid”.");
    let mut u = folder.start();
    u.import(&folder.join("Part.mid"));
    assert_eq!(u.song_parts()[0].2, notes);
}

#[test]
fn a_song_saved_and_brought_back_keeps_each_part_and_repeat() {
    let folder = Folder::new();
    let mut t = folder.start();
    let parts = [
        part("Lead", false, &[note(60, 0, QUARTER)]),
        part("Beat", true, &[note(36, QUARTER, QUARTER)]),
    ];
    t.import(&file(&folder.join("Two.mid"), 111.0, &parts));
    // Repeat the first clip once.
    let (_, track) = t.studio.song().tracks().next().unwrap();
    let (clip, times) = track.clips().next().unwrap();
    let times = times.times();
    let id = t.studio.song().tracks().next().unwrap().0;
    let longer = times.with_edges(0, 2 * times.length).unwrap();
    t.studio.apply(Command::ChangeClip(clip, id, longer));
    t.studio.history.end_step();
    t.midi_act(ActionId::SaveSongMidi);
    t.choose_place(Some(folder.join("Song.mid")));
    let midi = midi_file::read(&fs::read(folder.join("Song.mid")).unwrap()[..]).unwrap();
    assert_eq!(midi.tempo, Tempo::new(111.0));
    let lead = [note(60, 0, QUARTER), note(60, times.length, QUARTER)];
    assert_eq!(midi.parts.len(), 2);
    assert_eq!(midi.parts[0].name, "Lead");
    assert_eq!(midi.parts[0].notes, lead);
    assert!(midi.parts[1].drums);
}

#[test]
fn there_is_nothing_to_save_without_notes() {
    let folder = Folder::new();
    let mut t = folder.start();
    // Whether the two items that save are faint.
    let faint = |t: &mut Test| {
        let items = t.studio.song_menu().menu.items().to_vec();
        ["Save clip as MIDI file…", "Save song as MIDI file…"]
            .map(|name| items.contains(&MenuItem::new(name).disabled()))
    };
    assert_eq!(faint(&mut t), [true, true]);
    t.midi_act(ActionId::SaveClipMidi);
    t.midi_act(ActionId::SaveSongMidi);
    t.nothing_asked();
    t.click(60, 0);
    assert_eq!(faint(&mut t), [false, false]);
}

#[test]
fn an_import_is_kept_from_a_crash_at_once() {
    let folder = Folder::new();
    let mut t = folder.start();
    let path = file(
        &folder.join("Tune.mid"),
        100.0,
        &[part("Lead", false, &[note(60, 0, QUARTER)])],
    );
    // Straight in, with no key or pointer after it.
    t.studio.import_midi(&path, None);
    let imported = t.studio.song().clone();
    drop(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(*t.studio.song(), imported);
}
