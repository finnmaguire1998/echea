use fq_model::{Key, Note, Scale, Song};
use fq_time::grid::GridSize;

use super::{LENGTHS, Melody};
use crate::reshape::{Tool, ToolKind, tests::*};

fn c_major() -> Key {
    Key::new(0, Scale::Major)
}

fn with(melody: Melody) -> Tool {
    Tool::Melody(melody)
}

fn plain() -> Melody {
    Melody::default()
}

/// A melody written over an empty part.
fn written(melody: Melody, seed: u64) -> Vec<Note> {
    let mut given = Given::new(&[]).in_key(c_major()).none_picked();
    given.seed = seed;
    given.notes(with(melody))
}

fn assert_one_at_a_time(notes: &[Note]) {
    for pair in notes.windows(2) {
        assert!(pair[0].end() <= pair[1].start, "{pair:?}");
    }
}

#[test]
fn it_starts_with_the_values_of_the_ticket() {
    assert_eq!(ToolKind::NewMelody.starting(), with(plain()));
    let m = plain();
    assert_eq!((m.lowest, m.highest), (48, 72));
    assert_eq!(
        (m.shortest, m.longest),
        (GridSize::Sixteenth, GridSize::Quarter)
    );
    assert_eq!((m.softest, m.loudest, m.full), (70, 110, 50));
}

#[test]
fn an_empty_part_gets_notes_in_the_key_one_at_a_time() {
    let notes = written(plain(), 1);
    assert!(!notes.is_empty());
    assert_one_at_a_time(&notes);
    for note in notes {
        assert!(c_major().contains(note.pitch), "{note:?}");
        assert!((48..=72).contains(&note.pitch), "{note:?}");
        assert!((70..=110).contains(&note.velocity), "{note:?}");
        assert!((S..=4 * S).contains(&note.length), "{note:?}");
        assert!(note.start >= 0 && note.end() <= END, "{note:?}");
    }
}

#[test]
fn the_same_dice_and_controls_give_the_same_notes() {
    assert_eq!(written(plain(), 5), written(plain(), 5));
    assert_ne!(written(plain(), 5), written(plain(), 6));
    assert!(with(plain()).has_chance());
}

#[test]
fn each_control_works_at_both_ends() {
    for pitch in [0, 127] {
        let melody = Melody {
            lowest: pitch,
            highest: pitch,
            ..plain()
        };
        let notes = written(melody, 1);
        // Both are notes of C major.
        assert!(!notes.is_empty());
        assert!(notes.iter().all(|note| note.pitch == pitch), "{notes:?}");
    }
    for size in [GridSize::ThirtySecond, GridSize::Bar] {
        let melody = Melody {
            shortest: size,
            longest: size,
            full: 100,
            ..plain()
        };
        let notes = written(melody, 1);
        assert!(notes.iter().all(|note| note.length == size.ticks()));
        assert_eq!(notes.len() as i64, END / size.ticks());
    }
    for loudness in [1, 127] {
        let melody = Melody {
            softest: loudness,
            loudest: loudness,
            ..plain()
        };
        let notes = written(melody, 1);
        assert!(notes.iter().all(|note| note.velocity == loudness));
    }
    assert!(written(Melody { full: 0, ..plain() }, 1).is_empty());
    let full = written(
        Melody {
            full: 100,
            ..plain()
        },
        1,
    );
    assert_eq!(full.iter().map(|note| note.length).sum::<i64>(), END);
    assert_one_at_a_time(&full);
}

#[test]
fn only_the_time_of_the_chosen_notes_is_replaced() {
    let before = [
        // Reaches into the chosen time, so it stops there.
        note(40, 0, 10 * S),
        note(60, 8 * S, 12 * S),
        // Not chosen, but in the chosen time.
        note(90, 13 * S, 14 * S),
        note(62, 16 * S, 24 * S),
        // After it.
        note(41, 24 * S, 28 * S),
    ];
    let given = Given::new(&before).in_key(c_major()).only(&[1, 3]);
    let after = given.notes(with(Melody {
        full: 100,
        ..plain()
    }));
    assert_eq!(after[0], note(40, 0, 8 * S));
    assert_eq!(*after.last().unwrap(), before[4]);
    let made = &after[1..after.len() - 1];
    assert_eq!(made.first().unwrap().start, 8 * S);
    assert_eq!(made.last().unwrap().end(), 24 * S);
    assert!(made.iter().all(|note| (48..=72).contains(&note.pitch)));
    assert_one_at_a_time(&after);
}

#[test]
fn with_none_chosen_the_whole_part_is_replaced() {
    let before = [note(90, 8 * S, 12 * S), note(91, 31 * S, 32 * S)];
    let given = Given::new(&before).in_key(c_major()).none_picked();
    let after = given.notes(with(Melody {
        full: 100,
        ..plain()
    }));
    assert_eq!((after[0].start, after.last().unwrap().end()), (0, END));
    assert!(after.iter().all(|note| note.pitch <= 72));
}

#[test]
fn what_cannot_be_written_changes_nothing_and_says_why() {
    // No note of C major is only C sharp.
    let melody = Melody {
        lowest: 61,
        highest: 61,
        ..plain()
    };
    let before = [note(90, 0, S)];
    let given = Given::new(&before).in_key(c_major());
    let outcome = given.outcome(with(melody));
    assert!(outcome.added.is_empty() && outcome.removed.is_empty());
    assert_eq!(
        outcome.message().unwrap(),
        "No note of the key is that low and that high."
    );
    // A chosen time that is shorter than the shortest note.
    let before = [note(90, 0, S / 2)];
    let given = Given::new(&before).in_key(c_major());
    let outcome = given.outcome(with(plain()));
    assert!(outcome.added.is_empty() && outcome.removed.is_empty());
    assert_eq!(
        outcome.message().unwrap(),
        "The chosen time is too short for a note."
    );
}

#[test]
fn without_a_key_or_on_drums_it_writes_nothing() {
    assert!(
        Given::new(&[])
            .none_picked()
            .notes(with(plain()))
            .is_empty()
    );
    let given = Given::new(&[]).in_key(c_major()).drums();
    assert!(given.notes(with(plain())).is_empty());
    assert!(!ToolKind::NewMelody.works_on_drums());
}

#[test]
fn ten_thousand_random_settings_stay_in_the_key_the_range_and_the_time() {
    let mut random = Chance(3);
    for turn in 0..10_000 {
        let key = Key::new(random.below(12) as u8, Scale::ALL[random.below(8) as usize]);
        let pitch = |random: &mut Chance| random.below(128) as u8;
        let size = |random: &mut Chance| LENGTHS[random.below(6) as usize];
        let loud = |random: &mut Chance| 1 + random.below(127) as u8;
        // The ends of each pair can be either way round.
        let melody = Melody {
            lowest: pitch(&mut random),
            highest: pitch(&mut random),
            shortest: size(&mut random),
            longest: size(&mut random),
            softest: loud(&mut random),
            loudest: loud(&mut random),
            full: random.below(101) as u32,
        };
        let mut before = Vec::new();
        for place in 0..random.below(6) as i64 {
            let start = place * 5 * S + random.below(S as u64) as i64;
            let length = 1 + random.below(4 * S as u64) as i64;
            before.push(note(random.below(128) as u8, start, start + length));
        }
        let picked = !before.is_empty() && random.below(2) == 0;
        let mut given = Given::new(&before).in_key(key);
        if picked {
            let ids: Vec<_> = (0..before.len() as u64)
                .filter(|_| random.below(2) == 0)
                .collect();
            given = given.only(&ids);
        } else {
            given = given.none_picked();
        }
        let chosen: Vec<_> = (0..before.len())
            .filter(|i| given.chosen.contains(&fq_model::NoteId::new(*i as u64)))
            .map(|i| before[i])
            .collect();
        let (from, to) = if picked && !chosen.is_empty() {
            let from = chosen.iter().map(|note| note.start).min().unwrap();
            let to = chosen.iter().map(|note| note.end()).max().unwrap();
            (from, to.min(END))
        } else {
            (0, END)
        };
        given.seed = turn;
        let outcome = given.outcome(with(melody));
        let (low, high) = (
            melody.lowest.min(melody.highest),
            melody.lowest.max(melody.highest),
        );
        let (soft, loud) = (
            melody.softest.min(melody.loudest),
            melody.softest.max(melody.loudest),
        );
        for note in &outcome.added {
            assert!(key.contains(note.pitch), "{turn} {note:?}");
            assert!((low..=high).contains(&note.pitch), "{turn} {note:?}");
            assert!((soft..=loud).contains(&note.velocity), "{turn} {note:?}");
            assert!(note.start >= from && note.end() <= to, "{turn} {note:?}");
            let ticks = [melody.shortest.ticks(), melody.longest.ticks()];
            let range = ticks[0].min(ticks[1])..=ticks[0].max(ticks[1]);
            assert!(range.contains(&note.length), "{turn} {note:?}");
        }
        assert_one_at_a_time(&outcome.added);
        // `run` fails if the song refuses anything, such as an overlap of one pitch.
        let after = given.run(with(melody));
        assert!(after.len() <= Song::MOST_NOTES);
    }
}

/// Numbers that look like chance, for the settings.
struct Chance(u64);

impl Chance {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % limit
    }
}
