use std::collections::BTreeSet;

use fq_model::Note;
use fq_time::TICKS_PER_QUARTER;

use super::*;
use crate::reshape::{Outcome, Tool, ToolKind, tests::*};

const KICK: u8 = 36;
const HAT: u8 = 42;

/// Two bars with a kick on every beat and a hat on every eighth.
fn beat() -> Vec<Note> {
    let kicks = (0..8).map(|beat| note(KICK, beat * 4 * S, beat * 4 * S + S));
    let hats = (0..16).map(|eighth| note(HAT, eighth * 2 * S, eighth * 2 * S + S));
    kicks.chain(hats).collect()
}

fn fill(length: Length) -> Tool {
    Tool::DrumFill(DrumFill { length })
}

fn given() -> Given {
    Given::new(&beat()).drums().none_picked()
}

#[test]
fn the_last_beat_or_bar_gets_busier_and_nothing_before_it_changes() {
    for (length, from) in [(Length::Beat, END - 4 * S), (Length::Bar, END - 16 * S)] {
        for seed in 0..50 {
            let mut given = given();
            given.seed = seed;
            let outcome = given.outcome(fill(length));
            assert!(outcome.changed.is_empty() && outcome.removed.is_empty());
            assert!(!outcome.added.is_empty(), "{length:?} {seed}");
            let late = |note: &Note| note.start >= from && note.end() <= END;
            assert!(outcome.added.iter().all(late), "{length:?} {seed}");
        }
    }
}

#[test]
fn the_same_dice_number_gives_the_same_fill_and_another_gives_another() {
    let fills: Vec<_> = (0..8)
        .map(|seed| {
            let mut given = given();
            given.seed = seed;
            let outcome = given.outcome(fill(Length::Bar));
            assert_eq!(outcome, given.outcome(fill(Length::Bar)));
            outcome.added
        })
        .collect();
    assert!(fills.windows(2).any(|pair| pair[0] != pair[1]));
}

#[test]
fn rows_that_are_not_chosen_stay_as_they_are() {
    // The kicks are the first eight.
    let given = Given::new(&beat()).drums().only(&[0, 1]);
    let outcome = given.outcome(fill(Length::Bar));
    assert!(!outcome.added.is_empty());
    assert!(outcome.added.iter().all(|note| note.pitch == KICK));
    assert!(outcome.changed.is_empty() && outcome.removed.is_empty());
}

#[test]
fn new_hits_take_free_places_and_grow_louder() {
    let mut loudness = [0_u32; 2];
    for seed in 0..50 {
        let mut given = given();
        given.seed = seed;
        let added = given.outcome(fill(Length::Bar)).added;
        let mut taken: BTreeSet<_> = beat().iter().map(|n| (n.pitch, n.start)).collect();
        for hit in &added {
            assert!(taken.insert((hit.pitch, hit.start)), "{hit:?}");
            assert!((1..=100).contains(&hit.velocity));
            let half = usize::from(hit.start >= END - 8 * S);
            loudness[half] = loudness[half].max(u32::from(hit.velocity));
        }
    }
    assert!(loudness[0] < loudness[1], "{loudness:?}");
}

#[test]
fn a_longer_note_that_reaches_into_the_fill_is_left_whole() {
    // One long hit that covers the whole part.
    let given = Given::new(&[note(KICK, 0, END)]).drums().none_picked();
    let outcome = given.outcome(fill(Length::Beat));
    assert!(outcome.added.is_empty() && outcome.changed.is_empty());
    assert_eq!(
        outcome.message().as_deref(),
        Some("There is no room for more hits.")
    );
}

#[test]
fn a_part_shorter_than_a_bar_is_filled_from_its_start() {
    assert_eq!(from(Length::Bar, 3 * TICKS_PER_QUARTER), 0);
    assert_eq!(from(Length::Beat, END), END - TICKS_PER_QUARTER);
}

#[test]
fn only_drums_have_fills() {
    let given = Given::new(&[note(60, 0, S)]);
    assert_eq!(given.outcome(fill(Length::Beat)), Outcome::default());
    let refusal = ToolKind::DrumFill.refusal(&[note(60, 0, S)], false);
    assert_eq!(refusal, Some("Only drum tracks have fills."));
}
