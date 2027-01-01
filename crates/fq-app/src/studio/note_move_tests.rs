//! Notes that bend by themselves keep doing so, whatever is done to them in the piano roll.

use fq_model::{ClipId, Note, NoteId, NoteMoveKind, NoteMoves};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::{piano_roll::FULL_OF_MOVES, reshape::ToolKind};

/// A bend that ends this high, after 100 ticks.
fn bend(high: i16) -> NoteMoves {
    NoteMoves::default().with(NoteMoveKind::Pitch, vec![(0, 0), (100, high)])
}

fn with_song(song: Song) -> Test {
    let mut t = Test::new();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t
}

/// Two notes that bend, and one between them that does not.
fn bent() -> Test {
    let mut song = Song::default();
    for (i, pitch) in (0..3).zip([60, 62, 64]) {
        let note = Note {
            pitch,
            start: i * STEP,
            length: STEP,
            velocity: 80,
        };
        let moves = match i {
            1 => NoteMoves::default(),
            _ => bend(100 * (i as i16 + 1)),
        };
        let id = song.new_note_id();
        let add = Command::AddMovingNote(ClipId::new(0), id, note, Box::new(moves));
        song.apply(add).unwrap();
    }
    with_song(song)
}

/// Every note as pitch, start in steps, and how high it bends, from left to right.
fn heights(t: &Test) -> Vec<(u8, i64, i16)> {
    let song = t.studio.song();
    let notes = song.notes().map(|(id, note)| {
        let moves = song.note_moves(id);
        let last = moves.and_then(|moves| moves.points(NoteMoveKind::Pitch).last());
        (note.pitch, note.start / STEP, last.map_or(0, |last| last.1))
    });
    let mut notes: Vec<_> = notes.collect();
    notes.sort_unstable_by_key(|(pitch, start, _)| (*start, *pitch));
    notes
}

const BEFORE: [(u8, i64, i16); 3] = [(60, 0, 100), (62, 1, 0), (64, 2, 300)];

#[test]
fn moved_notes_keep_their_movements() {
    let mut t = bent();
    assert_eq!(heights(&t), BEFORE);
    t.shortcut('a');
    t.key(Key::Up);
    assert_eq!(heights(&t), [(61, 0, 100), (63, 1, 0), (65, 2, 300)]);
    assert!(t.undo());
    assert_eq!(heights(&t), BEFORE);
    // The pointer moves only the first, by four steps.
    let (from, to) = (t.cell(60, 0), t.cell(60, 4));
    let middle = |cell: Rect| [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0];
    t.key(Key::Escape);
    t.drag_with(middle(from), middle(to), Default::default());
    assert_eq!(heights(&t), [(62, 1, 0), (64, 2, 300), (60, 4, 100)]);
    assert!(t.undo());
    assert_eq!(heights(&t), BEFORE);
}

#[test]
fn copies_move_as_the_notes_they_are_copies_of() {
    let later = |steps| BEFORE.map(|(pitch, start, high)| (pitch, start + steps, high));
    let mut t = bent();
    t.shortcut('a');
    t.shortcut('d');
    assert_eq!(heights(&t), [BEFORE, later(4)].concat());
    assert!(t.undo());
    assert_eq!(heights(&t), BEFORE);

    // What was cut is not in the song any more when it is pasted.
    t.shortcut('a');
    t.shortcut('x');
    assert_eq!(heights(&t), []);
    t.key(Key::Home);
    (0..8).for_each(|_| t.key(Key::Right));
    t.shortcut('v');
    assert_eq!(heights(&t), later(8));
    assert!(t.undo() && t.undo());
    assert_eq!(heights(&t), BEFORE);
}

#[test]
fn a_copy_made_with_the_pointer_moves_too() {
    let mut t = bent();
    let middle = |cell: Rect| [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0];
    let (from, to) = (middle(t.cell(64, 2)), middle(t.cell(64, 6)));
    let option = Modifiers {
        word: true,
        ..Default::default()
    };
    t.drag_with(from, to, option);
    let copied = [BEFORE.to_vec(), vec![(64, 6, 300)]].concat();
    assert_eq!(heights(&t), copied);
    assert!(t.undo());
    assert_eq!(heights(&t), BEFORE);
}

#[test]
fn the_parts_of_a_note_that_is_cut_move_as_it_did_there() {
    let mut song = Song::default();
    let long = Note {
        pitch: 60,
        start: 0,
        length: 4 * STEP,
        velocity: 80,
    };
    let points = vec![(0, 0), (4 * STEP, 400)];
    let moves = NoteMoves::default().with(NoteMoveKind::Pitch, points.clone());
    let id = song.new_note_id();
    let add = Command::AddMovingNote(ClipId::new(0), id, long, Box::new(moves));
    song.apply(add).unwrap();
    let mut t = with_song(song);
    t.studio.choose_tool(ToolKind::Split);
    let song = t.studio.song();
    let parts: Vec<_> = song.notes().collect();
    assert!(parts.len() > 1);
    for (id, note) in parts {
        // Straight on from one part to the next.
        let height = |tick| 400.0 * tick as f64 / (4 * STEP) as f64;
        let moves = song.note_moves(id).unwrap();
        for at in [0, note.length / 2, note.length] {
            let off = moves.at(NoteMoveKind::Pitch, at) - height(note.start + at);
            assert!(off.abs() <= 1.0, "{off} cents off at {at} in {note:?}");
        }
    }
    // Another tool starts again from the note as it was.
    t.studio.cancel_reshape();
    let song = t.studio.song();
    assert_eq!(
        song.note_moves(id).unwrap().points(NoteMoveKind::Pitch),
        points
    );
}

#[test]
fn copies_that_are_too_much_for_the_song_are_refused_with_a_reason() {
    let mut song = bent().studio.song().clone();
    let most = |ids: std::ops::Range<u64>, song: &mut Song| {
        for (i, id) in ids.enumerate() {
            let note = Note {
                pitch: 10 + i as u8,
                start: 8 * STEP,
                length: STEP,
                velocity: 80,
            };
            let points = (0..NoteMoves::MOST as i64).map(|i| (i, i as i16 % 2));
            let moves = NoteMoves::default().with(NoteMoveKind::Pitch, points.collect());
            let id = NoteId::new(id);
            let add = Command::AddMovingNote(ClipId::new(0), id, note, Box::new(moves));
            song.apply(add).unwrap();
        }
    };
    let whole = (Song::MOST_NOTE_MOVES / NoteMoves::MOST - 1) as u64;
    most(100..100 + whole, &mut song);
    // Pasted later, this one starts after the end.
    let last = Note {
        pitch: 90,
        start: 11 * STEP,
        length: STEP,
        velocity: 80,
    };
    let add = Command::AddNote(ClipId::new(0), song.new_note_id(), last);
    song.apply(add).unwrap();
    let mut t = with_song(song);
    let before = heights(&t);
    t.shortcut('a');
    t.shortcut('d');
    assert_eq!(heights(&t), before);
    assert_eq!(t.status(), FULL_OF_MOVES);
    // So are those that would only partly fit, and the keyboard stays where it was.
    t.shortcut('c');
    t.key(Key::Home);
    (0..22).for_each(|_| t.key(Key::Right));
    let place = t.described();
    t.shortcut('v');
    assert_eq!(heights(&t), before);
    assert_eq!(t.status(), FULL_OF_MOVES);
    assert_eq!(t.described(), place);
}
