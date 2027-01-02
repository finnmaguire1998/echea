use fq_model::{Key, Scale};

use super::{super::tests::*, *};
use crate::reshape::Tool;
use crate::reshape::{Outcome, ToolKind};

fn tool(distance: i32) -> Tool {
    Tool::AddNotes(AddNotes {
        distance: Some(distance),
        ..AddNotes::default()
    })
}

fn pitches(notes: &[Note]) -> Vec<u8> {
    notes.iter().map(|note| note.pitch).collect()
}

#[test]
fn every_note_gets_one_copy_at_every_distance_and_none_is_changed() {
    let given = [note(60, 0, 2 * S), note(64, 3 * S, 7 * S)];
    for distance in -24..=24 {
        let outcome = Given::new(&given).outcome(tool(distance));
        assert!(outcome.changed.is_empty() && outcome.removed.is_empty());
        if distance == 0 {
            // Both would cover the notes they came from.
            assert_eq!((outcome.added.len(), outcome.left_out), (0, 2));
            continue;
        }
        let expected = given.map(|old| Note {
            pitch: (i32::from(old.pitch) + distance) as u8,
            velocity: 80,
            ..old
        });
        assert_eq!(outcome.added, expected, "{distance}");
        assert_eq!(outcome.left_out, 0);
    }
}

#[test]
fn it_starts_an_octave_up_at_four_fifths_of_the_loudness() {
    let outcome = Given::new(&[note(60, 0, S)]).outcome(ToolKind::AddNotes.starting());
    assert_eq!(pitches(&outcome.added), [72]);
    assert_eq!(outcome.added[0].velocity, 80);
}

#[test]
fn loudness_is_part_of_the_first_notes_and_never_silent() {
    let given = [Note {
        velocity: 5,
        ..note(60, 0, S)
    }];
    for (loudness, velocity) in [(10, 1), (100, 5)] {
        let tool = Tool::AddNotes(AddNotes {
            loudness,
            ..AddNotes::default()
        });
        let outcome = Given::new(&given).outcome(tool);
        assert_eq!(outcome.added[0].velocity, velocity);
    }
}

#[test]
fn in_a_key_the_distance_counts_in_its_steps() {
    let c = Key::new(0, Scale::Major);
    // C and E, a third up in C major.
    let given = Given::new(&[note(60, 0, S), note(64, S, 2 * S)]).in_key(c);
    assert_eq!(pitches(&given.outcome(tool(2)).added), [64, 67]);
    assert_eq!(pitches(&given.outcome(tool(-2)).added), [57, 60]);
    // It starts an octave up, which is seven steps here and five in a pentatonic.
    let starting = ToolKind::AddNotes.starting();
    assert_eq!(pitches(&given.outcome(starting).added), [72, 76]);
    let pentatonic = Key::new(0, Scale::MajorPentatonic);
    let given = Given::new(&[note(60, 0, S)]).in_key(pentatonic);
    assert_eq!(pitches(&given.outcome(starting).added), [72]);
    // A note outside the key still has its own octave.
    let given = Given::new(&[note(61, 0, S)]).in_key(c);
    assert_eq!(pitches(&given.outcome(tool(7)).added), [73]);
    assert_eq!(pitches(&given.outcome(tool(-14)).added), [37]);
}

#[test]
fn a_copy_past_the_pitches_or_over_a_note_is_left_out_and_counted() {
    let given = Given::new(&[note(120, 0, S), note(60, S, 2 * S), note(5, 2 * S, 3 * S)]);
    let up = given.outcome(tool(12));
    assert_eq!(pitches(&up.added), [72, 17]);
    assert_eq!(up.message().as_deref(), Some("1 note did not fit."));
    assert_eq!(pitches(&given.outcome(tool(-12)).added), [108, 48]);
    // A note that was not chosen is in the way of part of the copy.
    let given = Given::new(&[note(60, 0, 4 * S), note(72, 3 * S, 5 * S)]).only(&[0]);
    let outcome = given.outcome(tool(12));
    assert_eq!((outcome.added.len(), outcome.left_out), (0, 1));
    assert!(outcome.changed.is_empty() && outcome.removed.is_empty());
    // One that only touches it is not.
    let given = Given::new(&[note(60, 0, 4 * S), note(72, 4 * S, 5 * S)]).only(&[0]);
    assert_eq!(pitches(&given.outcome(tool(12)).added), [72]);
}

#[test]
fn two_copies_that_would_land_together_give_one() {
    // C and C sharp both step up to D in C major.
    let given = [note(60, 0, S), note(61, 0, S)];
    let given = Given::new(&given).in_key(Key::new(0, Scale::Major));
    let outcome = given.outcome(tool(1));
    assert_eq!(pitches(&outcome.added), [62]);
    assert_eq!(outcome.left_out, 1);
    assert!(outcome.changed.is_empty() && outcome.removed.is_empty());
}

#[test]
fn drums_have_no_intervals() {
    let given = Given::new(&[note(36, 0, S)]).drums();
    assert_eq!(given.outcome(tool(12)), Outcome::default());
    let refusal = ToolKind::AddNotes.refusal(&[note(36, 0, S)], true);
    assert_eq!(refusal, Some("Drums have no intervals."));
}

#[test]
fn distances_have_their_usual_names() {
    for (distance, semitones) in [
        (0, "The same note"),
        (1, "A semitone up"),
        (4, "A major third up"),
        (-7, "A fifth down"),
        (12, "An octave up"),
        (19, "Octave + fifth up"),
        (-22, "Octave + minor 7th down"),
        (-24, "2 octaves down"),
    ] {
        assert_eq!(name(distance, 12), semitones);
    }
    assert_eq!(name(2, 7), "A third up");
    assert_eq!(name(-4, 7), "A fifth down");
    assert_eq!(name(7, 7), "An octave up");
    assert_eq!(name(9, 7), "Octave + third up");
    assert_eq!(name(1, 5), "1 step up");
    assert_eq!(name(7, 5), "Octave + 2 steps up");
}

#[test]
fn in_a_key_it_still_reaches_no_further_than_two_octaves() {
    for (scale, furthest) in [(Scale::Major, 14), (Scale::MajorPentatonic, 10)] {
        let given = Given::new(&[note(60, 0, S)]).in_key(Key::new(0, scale));
        assert_eq!(2 * octave(Some(Key::new(0, scale))), furthest);
        assert_eq!(pitches(&given.outcome(tool(24)).added), [84]);
        assert_eq!(pitches(&given.outcome(tool(-24)).added), [36]);
    }
}
