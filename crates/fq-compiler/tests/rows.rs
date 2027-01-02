//! Drum rows that repeat after their own length.

use fq_compiler::track_notes;
use fq_model::{ClipId, Command, Note, NoteId, Song, TrackId};
use fq_time::TICKS_PER_SIXTEENTH as STEP;

#[test]
fn a_row_of_7_steps_in_a_part_of_32_is_heard_at_1_8_15_22_and_29() {
    let mut song = Song::default();
    let clip = ClipId::new(0);
    let hit = Note {
        pitch: 42,
        start: 0,
        length: STEP,
        velocity: 100,
    };
    song.apply(Command::AddNote(clip, NoteId::new(0), hit))
        .unwrap();
    song.apply(Command::SetRowLength(clip, 42, Some(7 * STEP)))
        .unwrap();
    let heard: Vec<_> = track_notes(&song, TrackId::new(0))
        .iter()
        .map(|note| note.start / STEP + 1)
        .collect();
    assert_eq!(heard, [1, 8, 15, 22, 29]);
}
