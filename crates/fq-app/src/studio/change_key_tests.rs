//! "Move notes with the key", as a person would use it.

use std::time::Instant;

use fq_model::{
    ClipId, Command, Key as SongKey, LoopRange, Note, NoteMoveKind, Scale, SoundFile, Zone,
};
use fq_time::TICKS_PER_SIXTEENTH as STEP;

use super::{
    file_tests::Folder,
    tests::{Test, draw_at},
    *,
};
use crate::actions::KeyChoice;

fn c_major() -> SongKey {
    SongKey::new(0, Scale::Major)
}

fn run(t: &mut Test, choice: KeyChoice) {
    t.studio.run(ActionId::Key(choice), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

fn add(t: &mut Test, clip: ClipId, pitch: u8, start: i64, length: i64) {
    let note = Note {
        pitch,
        start: start * STEP,
        length: length * STEP,
        velocity: 100,
    };
    let id = t.studio.song().new_note_id();
    t.studio.apply(Command::AddNote(clip, id, note));
}

fn clip_of(t: &Test, track: usize) -> ClipId {
    let (_, track) = t.studio.song().tracks().nth(track).unwrap();
    track.clips().next().unwrap().0
}

fn pitches(t: &Test) -> Vec<u8> {
    t.studio.song().notes().map(|(_, n)| n.pitch).collect()
}

/// In C major, with these notes one after another, and the tick on.
fn in_c(notes: &[u8]) -> Test {
    let mut t = Test::new();
    let clip = clip_of(&t, 0);
    for (step, pitch) in (0..).zip(notes) {
        add(&mut t, clip, *pitch, step * 2, 2);
    }
    run(&mut t, KeyChoice::Root(0));
    run(&mut t, KeyChoice::Move);
    t
}

#[test]
fn the_tick_is_off_at_first_and_then_only_the_key_changes() {
    let mut t = Test::new();
    assert!(!t.studio.moves_with_key);
    t.click(60, 0);
    run(&mut t, KeyChoice::Root(0));
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(pitches(&t), [60]);
}

#[test]
fn another_note_moves_the_notes_and_the_key_in_one_step() {
    let mut t = in_c(&[60, 64]);
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(pitches(&t), [62, 66]);
    assert_eq!(t.studio.song().key(), Some(SongKey::new(2, Scale::Major)));
    assert_eq!(
        t.status(),
        "Moved 1 clip from C major to D major, 2 semitones up."
    );
    assert!(t.undo());
    assert_eq!(pitches(&t), [60, 64]);
    assert_eq!(t.studio.song().key(), Some(c_major()));
}

#[test]
fn another_scale_moves_each_note_to_its_place() {
    let mut t = in_c(&[64]);
    run(&mut t, KeyChoice::Scale(Scale::Minor));
    assert_eq!(pitches(&t), [63]);
    assert_eq!(t.status(), "Moved 1 clip from C major to C minor.");
}

#[test]
fn the_shorter_way_down_is_said_in_one_semitone() {
    let mut t = in_c(&[60]);
    run(&mut t, KeyChoice::Root(11));
    assert_eq!(pitches(&t), [59]);
    assert!(t.status().ends_with(", 1 semitone down."), "{}", t.status());
}

#[test]
fn without_a_key_or_with_none_chosen_only_the_key_changes_and_it_says_why() {
    let why = "Choose the song's key first. The next change moves the notes.";
    let mut t = Test::new();
    t.click(60, 0);
    run(&mut t, KeyChoice::Move);
    run(&mut t, KeyChoice::Root(2));
    assert_eq!((pitches(&t), t.status()), (vec![60], why));
    run(&mut t, KeyChoice::Root(4));
    assert_eq!(pitches(&t), [62], "the next change moves");
    run(&mut t, KeyChoice::None);
    assert_eq!((pitches(&t), t.status()), (vec![62], why));
    assert_eq!(t.studio.song().key(), None);
}

#[test]
fn only_this_part_moves_when_it_has_its_own_key() {
    let mut t = in_c(&[64]);
    run(&mut t, KeyChoice::Part);
    run(&mut t, KeyChoice::Scale(Scale::Minor));
    assert_eq!(pitches(&t), [63]);
    assert_eq!(t.studio.song().key(), Some(c_major()));
}

#[test]
fn drums_and_a_file_on_one_pitch_stay() {
    let mut t = in_c(&[64]);
    t.add_kit();
    let drums = clip_of(&t, 1);
    add(&mut t, drums, 36, 0, 1);
    // A file that is always played on the same pitch.
    t.studio.run(
        ActionId::AddTrack(fq_model::Track::SYNTH),
        false,
        &mut t.text,
    );
    let track = t.studio.song().tracks().last().unwrap().1;
    let (device, clip) = (track.instrument().0, track.clips().next().unwrap().0);
    let sound = SoundFile {
        file: "0000000000000001.wav".into(),
        name: "Loop.wav".into(),
        sample_rate: 48_000,
        frames: 100,
    };
    let zone = Box::new(Zone::whole(sound));
    t.studio.apply(Command::SetZone(device, Some(zone)));
    add(&mut t, clip, 60, 0, 1);
    add(&mut t, clip, 60, 4, 1);
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(pitches(&t), [66, 36, 60, 60]);
    assert!(t.status().starts_with("Moved 1 clip "), "{}", t.status());
    // With another pitch, it is a tune, and moves.
    add(&mut t, clip, 64, 8, 1);
    run(&mut t, KeyChoice::Root(4));
    assert_eq!(pitches(&t), [68, 36, 62, 62, 66]);
}

#[test]
fn a_note_at_the_top_stops_it_and_names_the_track() {
    let mut t = in_c(&[60, 127]);
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(pitches(&t), [60, 127]);
    assert_eq!(t.studio.song().key(), Some(c_major()));
    assert_eq!(
        t.status(),
        "Nothing changed: a note on “Track 1” would go past the highest or lowest pitch."
    );
}

#[test]
fn while_recording_nothing_changes() {
    let mut t = Test::with_keys();
    run(&mut t, KeyChoice::Root(0));
    run(&mut t, KeyChoice::Move);
    t.shortcut('r');
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(t.studio.song().key(), Some(c_major()));
    assert_eq!(t.status(), "Stop recording first, then change the key.");
    // With the tick off, it works as before.
    run(&mut t, KeyChoice::Move);
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(t.studio.song().key(), Some(SongKey::new(2, Scale::Major)));
}

#[test]
fn a_slide_keeps_its_shape_and_the_song_is_the_same_when_opened_again() {
    let folder = Folder::new();
    let mut t = folder.start();
    let clip = clip_of(&t, 0);
    add(&mut t, clip, 60, 0, 4);
    let id = t.studio.song().notes().next().unwrap().0;
    let slide = vec![(0, 0), (STEP, 200)];
    t.studio.apply(Command::SetNoteMoves(
        id,
        NoteMoveKind::Pitch,
        slide.clone(),
    ));
    run(&mut t, KeyChoice::Root(0));
    run(&mut t, KeyChoice::Move);
    run(&mut t, KeyChoice::Root(2));
    let moves = t.studio.song().note_moves(id).unwrap();
    assert_eq!(moves.points(NoteMoveKind::Pitch), slide);
    t.save_as(folder.join("Tune.echea"));
    let saved = t.studio.song().clone();
    // Closed, so that the file is free.
    drop(t);
    let opened = fq_format::Project::open(&folder.join("Tune.echea")).unwrap();
    assert_eq!(opened.song, saved);
}

#[test]
fn a_change_while_the_song_plays_leaves_no_note_hanging() {
    let mut t = Test::new();
    let clip = clip_of(&t, 0);
    add(&mut t, clip, 60, 0, 8);
    let once = LoopRange {
        start: 0,
        length: t.studio.song().loop_length(),
        on: false,
    };
    t.studio.apply(Command::SetLoop(once));
    run(&mut t, KeyChoice::Root(0));
    run(&mut t, KeyChoice::Move);
    t.studio.run(ActionId::Play, false, &mut t.text);
    assert!(t.listen(12_000) > 0.0, "the note sounds");
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(pitches(&t), [62]);
    // Well past the end of the note.
    t.listen(96_000);
    assert!(t.listen(24_000) < 1e-4, "nothing still sounds");
}

#[test]
fn the_menu_has_it_after_the_rows_and_fits_the_smallest_window() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    t.click_on(t.studio.ids.key);
    let (_, menu) = t.studio.tree.popup().unwrap();
    assert!(menu.x >= 0.0 && menu.y >= 0.0, "{menu:?}");
    assert!(
        menu.x + menu.w <= 640.0 && menu.y + menu.h <= 420.0,
        "{menu:?}"
    );
    // Fourth from the last that can be chosen, by the keys.
    t.key(Key::End);
    for _ in 0..4 {
        t.key(Key::Up);
    }
    t.key(Key::Enter);
    assert!(t.studio.moves_with_key);
    let names: Vec<_> = KeyChoice::all().collect();
    let place = |choice| names.iter().position(|other| *other == choice).unwrap();
    assert_eq!(place(KeyChoice::Move), place(KeyChoice::Only) + 1);
}

/// 16 tracks of 1,000 notes each. Run with
/// `cargo test --release -p fq-app a_key_change_in_a_big_song -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, for a release build"]
fn a_key_change_in_a_big_song() {
    let mut t = Test::new();
    for _ in 1..16 {
        t.studio.run(
            ActionId::AddTrack(fq_model::Track::SYNTH),
            false,
            &mut t.text,
        );
    }
    let mut commands = Vec::new();
    let mut id = t.studio.song().new_note_id().number();
    for (_, track) in t.studio.song().tracks() {
        let clip = track.clips().next().unwrap().0;
        for i in 0..1_000_i64 {
            let note = Note {
                pitch: 36 + (i % 50) as u8,
                start: (i / 50) * STEP,
                length: STEP,
                velocity: 100,
            };
            commands.push(Command::AddNote(clip, fq_model::NoteId::new(id), note));
            id += 1;
        }
    }
    t.studio.history.apply_to(None, &commands).unwrap();
    t.studio.show_song();
    run(&mut t, KeyChoice::Root(0));
    run(&mut t, KeyChoice::Move);
    let mut times: Vec<_> = (0..20)
        .map(|i| {
            let started = Instant::now();
            run(&mut t, KeyChoice::Root(if i % 2 == 0 { 2 } else { 0 }));
            draw_at(&mut t, Instant::now());
            started.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "key change, 16,000 notes: median {:.1} ms, slowest {:.1} ms",
        (times[9] + times[10]) / 2.0,
        times[19]
    );
}
