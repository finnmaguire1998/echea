//! Keeps what was played freely in an empty song.

use fq_time::bar_start;

use super::{tests::Test, *};

/// Plays a note at each of these tenths of a millisecond, while the song is stopped.
fn play_at(t: &mut Test, milliseconds: &[u64]) {
    for (index, at) in milliseconds.iter().enumerate() {
        let letter = if index % 2 == 0 { 'a' } else { 's' };
        t.studio.set_input_time((1_000 + at) * 1_000_000);
        t.play(letter);
        t.wait(512);
        t.studio.set_input_time((1_100 + at) * 1_000_000);
        t.lift(letter);
        t.wait(512);
    }
}

/// Eight quarters at 96 beats a minute.
const AT_96: [u64; 8] = [0, 625, 1_250, 1_875, 2_500, 3_125, 3_750, 4_375];

/// When each note of the song starts, in milliseconds from the start of the song.
fn sounds_at(t: &Test) -> Vec<f64> {
    let song = t.studio.song();
    let samples = song.tempo().samples_per_tick(1_000.0);
    let mut starts: Vec<f64> = song
        .tracks()
        .flat_map(|(_, track)| track.clips())
        .flat_map(|(_, clip)| {
            let times = clip.times();
            clip.notes()
                .map(move |(_, note)| (times.start + note.start - times.offset) as f64)
        })
        .map(|tick| tick * samples)
        .collect();
    starts.sort_by(f64::total_cmp);
    starts
}

fn is_as_played(t: &Test) {
    let starts = sounds_at(t);
    assert_eq!(starts.len(), AT_96.len(), "{starts:?}");
    for (start, played) in starts.iter().zip(AT_96) {
        assert!((start - played as f64).abs() <= 5.0, "{starts:?}");
    }
}

#[test]
fn keep_in_an_empty_song_takes_the_tempo_and_undo_gives_the_old_one_back() {
    let mut t = Test::with_keys();
    play_at(&mut t, &AT_96);
    t.click_on(t.studio.ids.keep);
    assert_eq!(t.studio.song().tempo().bpm(), 96.0);
    assert_eq!(t.shown_tempo(), 96.0);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Set the tempo to 96.")
    );
    let loop_range = t.studio.song().loop_range();
    assert_eq!((loop_range.start, loop_range.length), (0, bar_start(2)));
    assert!(loop_range.on);
    is_as_played(&t);
    assert!(t.undo());
    assert_eq!(t.studio.song().tempo().bpm(), 120.0);
    is_as_played(&t);
    assert!(t.undo());
    assert_eq!(t.notes(), []);
}

#[test]
fn a_song_that_has_notes_keeps_its_tempo() {
    let mut t = Test::with_keys();
    t.click(60, 0);
    play_at(&mut t, &AT_96);
    t.click_on(t.studio.ids.keep);
    assert_eq!(t.studio.song().tempo().bpm(), 120.0);
    assert!(t.notes().len() > 1);
}

#[test]
fn a_tempo_that_cannot_be_told_stays_and_the_notes_are_kept() {
    let mut t = Test::with_keys();
    play_at(&mut t, &[0, 800]);
    t.click_on(t.studio.ids.keep);
    assert_eq!(t.studio.song().tempo().bpm(), 120.0);
    assert_eq!(t.notes().len(), 2);
    assert_eq!(t.studio.note_message.as_deref(), Some("Kept 2 notes."));
}

#[test]
fn notes_played_while_the_song_played_leave_the_tempo() {
    let mut t = Test::with_keys();
    t.key(Key::Space);
    play_at(&mut t, &AT_96);
    t.click_on(t.studio.ids.keep);
    assert_eq!(t.studio.song().tempo().bpm(), 120.0);
}
