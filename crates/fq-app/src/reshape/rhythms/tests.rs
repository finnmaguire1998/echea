use fq_model::Note;

use super::*;
use crate::reshape::{
    Tool, ToolKind,
    tests::{END, Given, S, below, note},
};

const KICK: u8 = 36;
const SNARE: u8 = 38;
const HAT: u8 = 42;

fn hit(pitch: u8, step: i64) -> Note {
    note(pitch, step * S, (step + 1) * S)
}

fn spread_of(row: u8, hits: u32, steps: u32, turn: u32) -> Tool {
    Tool::Spread(Spread {
        row: Some(row),
        hits,
        steps,
        turn,
    })
}

fn vary_by(amount: u32) -> Tool {
    Tool::Vary(Vary { amount })
}

/// The steps that have a hit of this drum.
fn steps_of(notes: &[Note], pitch: u8) -> Vec<i64> {
    let hits = notes.iter().filter(|note| note.pitch == pitch);
    hits.map(|note| note.start / S).collect()
}

#[test]
fn every_hits_and_steps_pair_is_spread_as_evenly_as_it_can_be() {
    for steps in 2..=MOST_STEPS {
        for hits in 1..=MOST_STEPS {
            let places = places(Spread {
                row: None,
                hits,
                steps,
                turn: 0,
            });
            let count = hits.min(steps);
            assert_eq!(places.len(), count as usize, "{hits} in {steps}");
            assert_eq!(places[0], 0, "{hits} in {steps}");
            assert!(places.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(places.iter().all(|place| *place < steps));
            let last = places[places.len() - 1];
            let around = steps - last + places[0];
            let gaps = places.windows(2).map(|pair| pair[1] - pair[0]);
            let gaps: Vec<_> = gaps.chain([around]).collect();
            let shortest = *gaps.iter().min().unwrap();
            let longest = *gaps.iter().max().unwrap();
            assert!(longest - shortest <= 1, "{hits} in {steps}: {gaps:?}");
        }
    }
}

#[test]
fn turn_starts_it_later_and_comes_round() {
    let turned = |turn| {
        places(Spread {
            row: None,
            hits: 3,
            steps: 8,
            turn,
        })
    };
    assert_eq!(turned(0), [0, 2, 5]);
    assert_eq!(turned(1), [1, 3, 6]);
    assert_eq!(turned(3), [0, 3, 5]);
    assert_eq!(turned(8), turned(0));
}

#[test]
fn spread_fills_the_part_and_leaves_the_other_drums() {
    let beat = [hit(KICK, 0), hit(SNARE, 4), hit(HAT, 1), hit(HAT, 2)];
    let given = Given::new(&beat).drums().only(&[]);
    let after = given.notes(spread_of(HAT, 5, 16, 0));
    let steps = [0, 3, 6, 9, 12, 16, 19, 22, 25, 28];
    assert_eq!(steps_of(&after, HAT), steps);
    assert_eq!(steps_of(&after, KICK), [0]);
    assert_eq!(steps_of(&after, SNARE), [4]);
}

#[test]
fn spread_works_on_a_drum_that_has_no_hits_and_on_an_empty_part() {
    for beat in [vec![], vec![hit(KICK, 0)]] {
        let given = Given::new(&beat).drums().none_picked();
        let after = given.notes(spread_of(HAT, 2, 16, 4));
        assert_eq!(steps_of(&after, HAT), [4, 12, 20, 28]);
        assert_eq!(steps_of(&after, KICK).len(), beat.len());
    }
}

#[test]
fn spread_leaves_the_hits_past_the_end_of_the_part() {
    let mut hidden = note(HAT, END + S, END + 2 * S);
    hidden.velocity = 7;
    let given = Given::new(&[hidden]).drums().none_picked().only(&[]);
    let after = given.notes(spread_of(HAT, 4, 16, 0));
    assert!(after.contains(&hidden));
    // Nor does its loudness count.
    assert!(
        after
            .iter()
            .filter(|n| n.start < END)
            .all(|n| n.velocity == 100)
    );
}

#[test]
fn spread_without_a_drum_makes_nothing() {
    let given = Given::new(&[hit(KICK, 0)]).drums();
    let outcome = given.outcome(Tool::Spread(Spread::default()));
    assert_eq!(outcome, Default::default());
}

#[test]
fn neither_tool_takes_a_part_that_is_not_for_drums() {
    let given = Given::new(&[hit(60, 1), hit(60, 2)]);
    for tool in [spread_of(60, 4, 16, 0), vary_by(100)] {
        assert_eq!(given.outcome(tool), Default::default());
        let refused = tool.kind().refusal(&given.notes_as_they_are(), false);
        assert!(refused.is_some());
        assert_eq!(tool.kind().refusal(&given.notes_as_they_are(), true), None);
    }
    assert!(ToolKind::Vary.has_to_have_drums());
}

/// A kick and snare on the beats, and hats and extra kicks between.
fn beat() -> Vec<Note> {
    let mut notes = vec![];
    for bar in [0, 16] {
        notes.extend([hit(KICK, bar), hit(KICK, bar + 8), hit(KICK, bar + 11)]);
        notes.extend([hit(SNARE, bar + 4), hit(SNARE, bar + 12)]);
        notes.extend((0..8).map(|i| hit(HAT, bar + 2 * i)));
    }
    notes
}

fn on_a_beat(note: &Note) -> bool {
    note.start % (4 * S) == 0
}

#[test]
fn vary_at_its_smallest_never_moves_the_hits_on_the_main_beats() {
    for seed in 0..500 {
        let mut given = Given::new(&beat()).drums().none_picked();
        given.seed = seed;
        for amount in [1, 50, 100] {
            let after = given.notes(vary_by(amount));
            for before in beat().iter().filter(|note| on_a_beat(note)) {
                assert!(after.contains(before), "{seed} {amount} {before:?}");
            }
        }
    }
}

#[test]
fn a_hit_a_little_off_a_main_beat_stays_too() {
    let loose = note(KICK, 4 * S + 10, 5 * S);
    for seed in 0..200 {
        let mut given = Given::new(&[loose, hit(HAT, 2)]).drums();
        given.seed = seed;
        assert!(given.notes(vary_by(100)).contains(&loose), "{seed}");
    }
}

#[test]
fn the_same_dice_number_gives_the_same_version_and_others_differ() {
    let mut given = Given::new(&beat()).drums().none_picked();
    let first = given.notes(vary_by(30));
    assert_eq!(given.notes(vary_by(30)), first);
    let versions: Vec<_> = (2..12)
        .map(|seed| {
            given.seed = seed;
            given.notes(vary_by(30))
        })
        .collect();
    assert!(versions.iter().any(|version| *version != first));
}

#[test]
fn vary_always_changes_something_and_more_changes_more() {
    let mut little = 0;
    let mut lot = 0;
    for seed in 0..200 {
        for (amount, total) in [(1, &mut little), (100, &mut lot)] {
            let mut given = Given::new(&beat()).drums().none_picked();
            given.seed = seed;
            let after = given.notes(vary_by(amount));
            let kept = beat().iter().filter(|note| after.contains(note)).count();
            let differ = beat().len() - kept + after.len() - kept;
            assert!(differ > 0, "{seed} {amount}");
            *total += differ;
        }
    }
    assert!(lot > 3 * little, "{little} {lot}");
    // A four to the floor kick has nothing between the beats to move.
    let floor = [hit(KICK, 0), hit(KICK, 4), hit(KICK, 8), hit(KICK, 12)];
    let given = Given::new(&floor).drums().none_picked();
    assert!(given.notes(vary_by(1)).len() > floor.len());
}

#[test]
fn rows_that_are_not_chosen_stay_as_they_are() {
    let hats: Vec<u64> = (0..)
        .zip(beat())
        .filter_map(|(id, note)| (note.pitch == HAT).then_some(id))
        .collect();
    for seed in 0..200 {
        let mut given = Given::new(&beat()).drums().only(&hats);
        given.seed = seed;
        let after = given.notes(vary_by(100));
        for pitch in [KICK, SNARE] {
            assert_eq!(steps_of(&after, pitch), {
                let mut before = steps_of(&beat(), pitch);
                before.sort_unstable();
                before
            });
        }
    }
}

#[test]
fn random_beats_stay_in_order_with_each_amount() {
    let mut random = Random(5);
    for turn in 0..3000 {
        let mut notes: Vec<Note> = Vec::new();
        for _ in 0..below(&mut random, 40) + 1 {
            let pitch = [KICK, SNARE, HAT][below(&mut random, 3) as usize];
            let start = below(&mut random, END);
            let end = (start + 1 + below(&mut random, 2 * S)).min(END);
            let clash = notes
                .iter()
                .any(|n| n.pitch == pitch && n.start < end && start < n.end());
            if !clash {
                notes.push(note(pitch, start, end));
            }
        }
        let mut given = Given::new(&notes).drums().none_picked();
        given.seed = turn;
        given.grid = [
            fq_time::grid::GridSize::Sixteenth,
            fq_time::grid::GridSize::EighthTriplet,
            fq_time::grid::GridSize::Bar,
        ][turn as usize % 3];
        let amount = below(&mut random, 100) as u32 + 1;
        // `run` fails if the song refuses anything, such as an overlap.
        for (_, note) in given.run(vary_by(amount)) {
            assert!(note.start >= 0 && note.length > 0, "{turn}");
            assert!(note.end() <= END, "{turn} {note:?}");
            assert!((1..=127).contains(&note.velocity), "{turn}");
        }
        let hits = below(&mut random, 32) as u32 + 1;
        let steps = below(&mut random, 31) as u32 + 2;
        let spread = spread_of(HAT, hits, steps, below(&mut random, 32) as u32);
        for (_, note) in given.run(spread) {
            assert!(note.start >= 0 && note.end() <= END, "{turn} {spread:?}");
        }
    }
}
