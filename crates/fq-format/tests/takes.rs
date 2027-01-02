//! Takes and comps, in a project folder.

mod common;

use std::sync::Arc;

use common::{Folder, create, create_from, new_sound_track, open_text, sound, text_of};
use fq_format::Project;
use fq_model::{
    Captured, ClipId, Command, Comp, CompId, Gap, Heard, Song, SoundClip, SoundTimes, Take, TakeId,
    TakeInfo, Takes, TrackId,
};

/// The clip with takes.
fn clip_id() -> ClipId {
    ClipId::new(1)
}

fn track() -> TrackId {
    TrackId::new(1)
}

fn take(file: u64, at: i64) -> Take {
    Take {
        sound: sound(&format!("{file:016x}.wav"), 88_200),
        at,
        from: 100,
        length: 44_100,
        captured: None,
        info: TakeInfo::default(),
    }
}

/// Three takes, of which two share a file, and two comps.
fn takes() -> Takes {
    let mut second = take(1, -100);
    second.captured = Some(Arc::new(Captured {
        place: -40,
        correction: 441,
        gaps: vec![Gap {
            at: 500,
            silent: 64,
            cut: 0,
        }],
        too_loud: vec![700, 9_000],
    }));
    second.info = TakeInfo {
        stars: 4,
        remark: "\"clips\": [{ 7]".into(),
    };
    let takes = Takes::new(44_100, TakeId::new(0), take(1, 0))
        .with_saved(TakeId::new(1), second)
        .with_saved(TakeId::new(4), take(2, 0));
    let comp = Comp::of("Best parts 1", TakeId::new(0));
    let mut comp = comp.with_choice(1_000..9_000, TakeId::new(1), 441);
    (comp.regions[1].gain_db, comp.regions[1].shift) = (-1.3, -20);
    takes
        .with_comp(CompId::new(0), comp)
        .with_comp(CompId::new(3), Comp::of("All of it", TakeId::new(4)))
        .with_heard(Heard::Comp(CompId::new(0)))
}

fn clip(takes: Takes, start: i64) -> SoundClip {
    let times = SoundTimes {
        start,
        from: 100,
        length: 44_100,
    };
    SoundClip::with_takes(takes, times).unwrap()
}

fn song() -> Song {
    let mut song = Song::default();
    let new = new_sound_track(&song);
    for command in [
        Command::AddTrack(track(), 1, Box::new(new)),
        Command::AddSoundClip(track(), clip_id(), Box::new(clip(takes(), 0))),
    ] {
        song.apply(command).unwrap();
    }
    let plain = SoundClip::new(
        sound("0000000000000003.wav", 9_000),
        SoundTimes {
            start: 900_000,
            from: 0,
            length: 9_000,
        },
    );
    let id = song.new_clip_id();
    song.apply(Command::AddSoundClip(track(), id, Box::new(plain)))
        .unwrap();
    song
}

fn read_back(text: &str) -> (Song, Vec<String>) {
    let opened = open_text(text).unwrap();
    (opened.song, opened.problems)
}

/// The takes after the file was changed like this, and what the user reads.
fn repaired(from: &str, to: &str) -> (Takes, Vec<String>) {
    let text = text_of(&song());
    let damaged = text.replacen(from, to, 1);
    assert_ne!(text, damaged, "{from}");
    let (song, problems) = read_back(&damaged);
    assert_eq!(song.track(track()).unwrap().sound_clips().count(), 2);
    let clip = song.sound_clip(clip_id()).unwrap();
    (Takes::clone(clip.takes.as_ref().unwrap()), problems)
}

fn ids(takes: &Takes) -> Vec<u64> {
    takes.all().map(|(id, _)| id.number()).collect()
}

#[test]
fn takes_come_back_exactly() {
    let song = song();
    assert_eq!(read_back(&text_of(&song)), (song.clone(), vec![]));
    for heard in [Heard::Take(TakeId::new(4)), Heard::Comp(CompId::new(3))] {
        let mut song = song.clone();
        song.apply(Command::Hear(clip_id(), heard)).unwrap();
        assert_eq!(read_back(&text_of(&song)), (song, vec![]));
    }
}

#[test]
fn takes_are_written_in_a_form_that_people_can_read() {
    let text = text_of(&song());
    let expected = r#"              "samples": 44100,
              "content_rate": 44100,
              "hears_comp": 0,
              "takes": [
                [0, "0000000000000001.wav", "Kick 04.wav", 44100, 88200, 0, 100, 44100, 0, ""],
                [1, "0000000000000001.wav", "Kick 04.wav", 44100, 88200, -100, 100, 44100, 4, "\"clips\": [{ 7]"],
                [4, "0000000000000002.wav", "Kick 04.wav", 44100, 88200, 0, 100, 44100, 0, ""]
              ],
              "captured": [
                [1, -40, 441, 1, 500, 64, 0, 700, 9000]
              ],
              "comps": [
                [0, "Best parts 1", 0, 0, 0, 0.0, 0, 1000, 1, -20, -1.3, 441, 9000, 0, 0, 0.0, 441],
                [3, "All of it", 0, 4, 0, 0.0, 0]
              ]
"#;
    assert!(text.contains(expected), "{text}");
    // A clip without them looks as it did.
    assert_eq!(text.matches("\"samples\": 9000\n").count(), 1, "{text}");
}

#[test]
fn changes_to_takes_come_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let info = TakeInfo {
        stars: 2,
        remark: "Late".into(),
    };
    let (more, id) = takes().with_new(take(5, 0));
    let more = more.with_heard(Heard::Take(id));
    for edit in [
        Command::ChangeTake(clip_id(), TakeId::new(0), info),
        Command::Hear(clip_id(), Heard::Take(TakeId::new(1))),
        Command::SetComp(clip_id(), CompId::new(0), None),
        Command::SetComp(
            clip_id(),
            CompId::new(7),
            Some(Box::new(Comp::of("New", TakeId::new(1)))),
        ),
        Command::Hear(clip_id(), Heard::Comp(CompId::new(7))),
        Command::SetSoundClip(clip_id(), Box::new(clip(more, 50))),
        Command::AddSoundClip(track(), ClipId::new(9), Box::new(clip(takes(), 700_000))),
    ] {
        song.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
        drop(project);
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, Vec::<String>::new());
        assert_eq!(opened.unsaved.as_ref(), Some(&song));
        project = opened.project.unwrap();
        project.keep_unsaved().unwrap();
    }
}

#[test]
fn a_damaged_take_goes_alone() {
    let first = "[0, \"0000000000000001.wav\"";
    // In a file that is still JSON, and in one that is not.
    for damage in ["[0, 7", "[0, \"0000000000", "[x0, \"0000000000000001.wav\""] {
        let (left, problems) = repaired(first, damage);
        assert_eq!(ids(&left), [1, 4], "{damage}");
        assert!(!problems.is_empty());
        // Its neighbour plays where it did.
        let comps: Vec<_> = left.comps().map(|(_, comp)| comp.regions.len()).collect();
        assert_eq!(comps, [1, 1]);
        assert_eq!(left.heard(), Heard::Comp(CompId::new(0)));
    }
}

#[test]
fn a_damaged_comp_or_detail_leaves_the_takes() {
    for (from, to) in [
        ("[0, \"Best", "[0, 1, \"Best"),
        ("[0, \"Best", "[0, \"\u{1}Best"),
    ] {
        let (left, problems) = repaired(from, to);
        assert_eq!(ids(&left), [0, 1, 4], "{to}");
        assert_eq!(left.heard(), Heard::Take(TakeId::new(4)));
        assert!(!problems.is_empty());
    }
    let (left, problems) = repaired("[1, -40, 441, 1,", "[1, -40, 441, 8,");
    assert_eq!((ids(&left), left.comps().count()), (vec![0, 1, 4], 2));
    assert!(left.all().all(|(_, take)| take.captured.is_none()));
    assert!(!problems.is_empty());
    let (left, problems) = repaired("\"hears_comp\": 0", "\"hears_comp\": 9");
    assert_eq!(left.heard(), Heard::Take(TakeId::new(4)));
    assert!(!problems.is_empty());
}

#[test]
fn the_rest_of_a_damaged_clip_does_not_lose_its_takes() {
    for (line, damage) in [
        ("\"sound_file\": \"0000000000000001.wav\"", "\"\u{1}"),
        ("\"content_rate\": 44100", "\"\u{1}"),
        ("\"samples\": 44100", "\"samples\": 4x100"),
        ("\"first_sample\": 100", "\"first_sample\" 100"),
    ] {
        let (left, problems) = repaired(line, damage);
        assert_eq!(ids(&left), [0, 1, 4], "{line}");
        assert!(!problems.is_empty());
    }
}

#[test]
fn a_file_that_ends_among_the_takes_keeps_those_before() {
    let text = text_of(&song());
    let cut = text.split_once("\"captured\"").unwrap().0;
    let (song, _) = read_back(cut);
    let clip = song.sound_clip(clip_id()).unwrap();
    assert_eq!(ids(clip.takes.as_ref().unwrap()), [0, 1, 4]);
    let cut = text.split_once("0000000000000002.wav").unwrap().0;
    let (song, _) = read_back(cut);
    let clip = song.sound_clip(clip_id()).unwrap();
    assert_eq!(ids(clip.takes.as_ref().unwrap()), [0, 1]);
}

/// Each place where a byte could be damaged.
#[test]
fn no_damage_to_one_byte_loses_more_than_one_take() {
    let mut song = song();
    let info = TakeInfo::default();
    song.apply(Command::ChangeTake(clip_id(), TakeId::new(1), info))
        .unwrap();
    let text = text_of(&song);
    let start = text.find("\"takes\": [").unwrap();
    let end = text.find("\"comps\": [").unwrap();
    for at in (start..end).step_by(3) {
        for byte in *b"\x01\"9 " {
            let mut damaged = text.clone().into_bytes();
            if damaged[at] == b'\n' || damaged[at] == byte {
                continue;
            }
            damaged[at] = byte;
            let damaged = String::from_utf8(damaged).unwrap();
            let (song, _) = read_back(&damaged);
            let clip = song.sound_clip(clip_id());
            let takes = clip.and_then(|clip| clip.takes.as_ref());
            let left = takes.map_or(0, |takes| takes.count());
            let near = &text[at.saturating_sub(20)..at + 5];
            assert!(left >= 2, "{left} takes after {byte} in {near}");
        }
    }
}

#[test]
fn saving_elsewhere_copies_the_files_of_takes_that_nobody_hears() {
    let folder = Folder::new();
    let blank = Song::default();
    let first = create(&folder.join("First.echea"), &blank).unwrap();
    let names = [b"one", b"two"].map(|bytes| first.media().add(bytes, "wav").unwrap());
    let named = |place: usize| {
        let mut take = take(1, 0);
        take.sound.file = names[place].clone();
        take
    };
    let takes = Takes::new(44_100, TakeId::new(0), named(0))
        .with_saved(TakeId::new(1), named(1))
        .with_heard(Heard::Take(TakeId::new(1)));
    let mut song = Song::default();
    let new = new_sound_track(&song);
    for command in [
        Command::AddTrack(track(), 1, Box::new(new)),
        Command::AddSoundClip(track(), clip_id(), Box::new(clip(takes, 0))),
    ] {
        song.apply(command).unwrap();
    }
    let path = folder.join("Second.echea");
    let mut second = create_from(&path, &song, Some(&first)).unwrap();
    for name in &names {
        assert!(second.media().has(name));
    }
    // One that someone deletes comes back with the next save.
    std::fs::remove_file(path.join("media").join(&names[0])).unwrap();
    second.save(&song).unwrap();
    assert!(second.media().has(&names[0]));
}
