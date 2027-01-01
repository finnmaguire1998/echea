//! Every song keeps one ID, whatever happens to its music or its files.

mod common;

use std::{
    collections::HashSet,
    fs,
    process::Command as Process,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use common::Folder;
use fq_format::{Identity, Project};
use fq_model::{Command, Note, NoteId, Song};

const PRINT: &str = "FQ_IDENTITY_TEST_PRINT";

/// A song with two notes.
fn song() -> Song {
    let mut song = Song::default();
    for pitch in [60, 62] {
        let note = Note {
            pitch,
            start: 0,
            length: 100,
            velocity: 100,
        };
        let id = song.new_note_id();
        song.apply(Command::AddNote(common::first_clip(), id, note))
            .unwrap();
    }
    song
}

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

/// Not a test of its own. The next test runs it as another program.
#[test]
fn print_an_id() {
    if std::env::var_os(PRINT).is_some() {
        println!("made {}", Identity::new(at(9)).id);
    }
}

#[test]
fn no_two_songs_get_the_same_id() {
    let mut ids = HashSet::new();
    for _ in 0..2 {
        let output = Process::new(std::env::current_exe().unwrap())
            .args(["print_an_id", "--exact", "--nocapture"])
            .env(PRINT, "yes")
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let (_, id) = text.split_once("made ").unwrap();
        ids.insert(id[..32].to_owned());
    }
    ids.extend((0..10_000).map(|_| Identity::new(at(9)).id.to_string()));
    assert_eq!(ids.len(), 10_002);
    for id in &ids {
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')));
    }
}

#[test]
fn a_copy_remembers_where_it_came_from() {
    let first = Identity::new(at(1_798_571_825));
    assert_eq!(first.created, Some(1_798_571_825));
    assert_eq!(first.made_from, None);
    let copy = first.copy(at(1_900_000_000));
    assert_ne!(copy.id, first.id);
    assert_eq!(copy.created, first.created);
    assert_eq!(copy.made_from, Some(first.id));
    // Such a clock is wrong.
    let early = UNIX_EPOCH - Duration::from_secs(1);
    assert_eq!(Identity::new(early).created, None);
}

#[test]
fn a_song_keeps_its_identity() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let identity = Identity::new(SystemTime::now());
    assert!(identity.created.is_some());
    let mut project = Project::create(&path, &Song::default(), &identity, None).unwrap();
    project.save(&song()).unwrap();
    let remove = Command::RemoveNote(NoteId::new(0));
    project.record(&[remove]).unwrap();
    // Dropping it without closing it is what a crash looks like.
    drop(project);

    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.identity, identity);
    let mut project = opened.project.unwrap();
    project.save(&opened.unsaved.unwrap()).unwrap();
    drop(project);
    assert_eq!(Project::open(&path).unwrap().identity, identity);
}

/// A saved copy, so that `made_from` has something in it. Also returns its text.
fn saved_copy(folder: &Folder) -> (std::path::PathBuf, Identity, String) {
    let path = folder.join("Song.echea");
    let identity = Identity::new(at(1_798_571_825)).copy(at(1_798_571_826));
    let project = Project::create(&path, &song(), &identity, None).unwrap();
    project.close().unwrap();
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    (path, identity, text)
}

#[test]
fn a_damaged_identity_never_stops_a_song() {
    let folder = Folder::new();
    let (path, identity, text) = saved_copy(&folder);
    let file = path.join("project.json");
    let made_from = identity.made_from.unwrap();
    for (name, value) in [
        ("song_id", format!("\"{}\"", identity.id)),
        ("created", "1798571825".into()),
        ("made_from", format!("\"{made_from}\"")),
    ] {
        let line = format!("  \"{name}\": {value},\n");
        assert!(text.contains(&line), "{text}");
        let huge = format!("\"{}\"", "f".repeat(1_000));
        let mut bad: Vec<_> = [
            "5.5",
            "-1",
            "true",
            "[]",
            "{}",
            "\"\"",
            "\"3f9c\"",
            "\"+f9c0a5e71d24b86a90e5cc1f7382d14\"",
            "\"xf9c0a5e71d24b86a90e5cc1f7382d14\"",
            "9007199254740992",
            "1e300",
            &huge,
        ]
        .map(|bad| format!("  \"{name}\": {bad},\n"))
        .into();
        bad.push(String::new());
        for bad in bad {
            fs::write(&file, text.replacen(&line, &bad, 1)).unwrap();
            let opened = Project::open(&path).unwrap();
            assert_eq!(opened.problems, [""; 0], "{bad}");
            assert_eq!(opened.song, song());
            let now = opened.identity;
            match name {
                "song_id" => {
                    assert_ne!(now.id, identity.id, "{bad}");
                    assert_eq!(
                        now,
                        Identity {
                            id: now.id,
                            ..identity
                        }
                    );
                }
                "created" => assert_eq!(
                    now,
                    Identity {
                        created: None,
                        ..identity
                    },
                    "{bad}"
                ),
                _ => assert_eq!(
                    now,
                    Identity {
                        made_from: None,
                        ..identity
                    },
                    "{bad}"
                ),
            }
            // It can be saved in place, and then has a whole identity again.
            opened.project.unwrap().save(&song()).unwrap();
            let again = Project::open(&path).unwrap();
            assert_eq!(again.identity, now);
        }
    }
}

#[test]
fn a_file_cut_short_keeps_what_is_whole_of_its_identity() {
    let folder = Folder::new();
    let (path, identity, text) = saved_copy(&folder);
    let end_of = |name: &str| {
        let from = text.find(name).unwrap();
        from + text[from..].find('\n').unwrap()
    };
    let ends = ["song_id", "created", "made_from"].map(end_of);
    for cut in end_of("\"version\"")..text.len() - 2 {
        fs::write(path.join("project.json"), &text[..cut]).unwrap();
        let found = Project::open(&path).unwrap().identity;
        assert_eq!(found.id == identity.id, cut >= ends[0], "cut at {cut}");
        // Never part of a number.
        let created = identity.created.filter(|_| cut >= ends[1]);
        assert_eq!(found.created, created, "cut at {cut}");
        let made_from = identity.made_from.filter(|_| cut >= ends[2]);
        assert_eq!(found.made_from, made_from, "cut at {cut}");
    }
}
