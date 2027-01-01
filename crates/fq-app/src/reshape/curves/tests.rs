use super::*;
use crate::reshape::{Outcome, Tool, ToolKind, tests::*};

fn strum_by(low: i32, high: i32, curve: i32) -> Tool {
    Tool::Strum(Strum { low, high, curve })
}

/// A chord of this many notes on a beat, and as long as one.
fn chord(count: u8) -> Vec<Note> {
    (0..count).map(|i| at(60 + i, 400, 800)).collect()
}

fn starts(given: &Given, tool: Tool) -> Vec<i64> {
    let mut notes = given.notes(tool);
    notes.sort_by_key(|note| note.pitch);
    notes.iter().map(|note| note.start * 100 / S).collect()
}

#[test]
fn strum_plays_a_chord_upwards_or_downwards() {
    let two = Given::new(&chord(2));
    assert_eq!(starts(&two, strum_by(0, 100, 0)), [400, 500]);
    assert_eq!(starts(&two, strum_by(100, 0, 0)), [500, 400]);
    let three = Given::new(&chord(3));
    assert_eq!(starts(&three, strum_by(0, 100, 0)), [400, 450, 500]);
    // Early instead of late.
    assert_eq!(starts(&three, strum_by(0, -100, 0)), [400, 350, 300]);
    assert_eq!(starts(&three, strum_by(-100, 0, 0)), [300, 350, 400]);
    let six = Given::new(&chord(6));
    assert_eq!(
        starts(&six, strum_by(0, 100, 0)),
        [400, 420, 440, 460, 480, 500]
    );
    // The ends stay, so the chord still stops together.
    assert!(
        six.notes(strum_by(0, 100, 0))
            .iter()
            .all(|n| n.end() == 8 * S)
    );
    assert_eq!(three.outcome(strum_by(0, 0, 50)), Outcome::default());
}

#[test]
fn the_curve_bends_the_places() {
    let three = Given::new(&chord(3));
    // The middle place, 0.5, becomes 0.5 to the power of 4, or of 1/4.
    assert_eq!(starts(&three, strum_by(0, 100, 100)), [400, 406, 500]);
    assert_eq!(starts(&three, strum_by(0, 100, -100)), [400, 484, 500]);
}

#[test]
fn a_chord_on_the_first_beat_loses_nothing() {
    let given = Given::new(&[at(60, 0, 400), at(64, 0, 400), at(67, 0, 400)]);
    for tool in [
        strum_by(-100, 0, 0),
        strum_by(0, -100, 0),
        strum_by(-100, 100, 0),
    ] {
        let notes = given.notes(tool);
        assert_eq!(notes.len(), 3);
        assert!(
            notes
                .iter()
                .all(|note| note.start >= 0 && note.end() == 4 * S)
        );
    }
    // A short note keeps 1/128.
    let short = Given::new(&[at(60, 0, 20), at(64, 0, 20)]);
    let notes = short.notes(strum_by(0, 100, 0));
    assert_eq!(notes[1].length, S / 8);
}

#[test]
fn only_notes_that_start_together_are_a_chord() {
    let near = [note(60, 0, S), note(64, 5_040, S)];
    let far = [note(60, 0, S), note(64, 5_041, S)];
    assert!(has_chord(&near));
    assert!(!has_chord(&far));
    let given = Given::new(&far);
    assert_eq!(given.outcome(strum_by(0, 100, 0)), Outcome::default());
    assert!(ToolKind::Strum.refusal(&far, false).is_some());
    assert!(ToolKind::Strum.refusal(&near, false).is_none());
    assert!(ToolKind::Strum.refusal(&near, true).is_some());
    // Each chord by itself.
    let two = Given::new(&[
        at(60, 0, 200),
        at(64, 0, 200),
        at(62, 400, 600),
        at(65, 400, 600),
    ]);
    assert_eq!(starts(&two, strum_by(0, 100, 0)), [0, 400, 100, 500]);
}

fn bend_by(points: &[Place]) -> Bend {
    Bend {
        points: Points::new(points),
        ..Bend::default()
    }
}

/// Sixteen notes of 1/16.
fn run() -> Vec<Note> {
    (0..16).map(|i| at(60, i * 100, i * 100 + 100)).collect()
}

#[test]
fn a_level_line_at_1_times_changes_nothing() {
    let given = Given::new(&[
        note(60, 7, 1_234),
        note(62, 5_000, 9_999),
        note(64, 30_001, 40_000),
    ]);
    let level = Tool::Bend(bend_by(&[[0, 500], [1000, 500]]));
    assert_eq!(given.outcome(level), Outcome::default());
    let free = Tool::Bend(Bend {
        fit: false,
        ..bend_by(&[[300, 500]])
    });
    assert_eq!(given.outcome(free), Outcome::default());
}

#[test]
fn a_run_speeds_up_and_still_takes_the_same_time() {
    let given = Given::new(&run());
    let notes = given.notes(Tool::Bend(Bend::default()));
    assert_eq!(notes.len(), 16);
    assert_eq!((notes[0].start, notes[15].end()), (0, 16 * S));
    // Each is shorter than the one before, and they still touch.
    for two in notes.windows(2) {
        assert!(two[1].length < two[0].length, "{two:?}");
        assert!((two[0].end() - two[1].start).abs() <= 1, "{two:?}");
    }
}

#[test]
fn without_fit_the_speed_is_as_it_says() {
    let given = Given::new(&run());
    let twice = Bend {
        fit: false,
        ..bend_by(&[[0, 750]])
    };
    let notes = given.notes(Tool::Bend(twice));
    assert_eq!(notes[15], at(60, 750, 800));
    // At half speed the second half of this does not fit in two bars.
    let slow: Vec<_> = (0..32).map(|i| at(60, i * 100, i * 100 + 100)).collect();
    let half = Bend {
        fit: false,
        ..bend_by(&[[0, 250]])
    };
    let outcome = Given::new(&slow).outcome(Tool::Bend(half));
    assert_eq!(outcome.left_out, 16);
}

#[test]
fn lengths_and_the_grid_can_be_left_alone() {
    let given = Given::new(&run());
    let kept = Bend {
        lengths: false,
        fit: false,
        ..bend_by(&[[0, 750]])
    };
    let notes = given.notes(Tool::Bend(kept));
    // Each gives way to the next, which starts half a step later.
    assert_eq!(notes[15], at(60, 750, 850));
    let grid = Bend {
        to_grid: true,
        ..Bend::default()
    };
    let notes = given.notes(Tool::Bend(grid));
    assert!(notes.iter().all(|note| note.start % S == 0));
}

#[test]
fn one_to_three_points_keep_the_order() {
    let given = Given::new(&run());
    for points in [
        &[[500, 1000]][..],
        &[[200, 0], [800, 1000]],
        &[[0, 500], [500, 900], [1000, 100]],
    ] {
        let notes = given.run(Tool::Bend(bend_by(points)));
        let starts: Vec<_> = notes.iter().map(|(_, note)| note.start).collect();
        assert!(starts.windows(2).all(|two| two[0] < two[1]), "{points:?}");
        assert_eq!(notes[0].1.start, 0);
        assert_eq!(notes[15].1.end(), 16 * S);
    }
}

/// Notes of one loudness on every beat of two bars.
fn beats() -> Vec<Note> {
    (0..8).map(|i| at(60, i * 400, i * 400 + 100)).collect()
}

fn loudness(given: &Given, shape: Shape) -> Vec<u8> {
    given
        .notes(Tool::Shape(shape))
        .iter()
        .map(|n| n.velocity)
        .collect()
}

#[test]
fn a_fade_in_goes_from_softest_to_loudest() {
    let given = Given::new(&beats());
    assert_eq!(
        loudness(&given, Shape::default()),
        [40, 50, 60, 70, 80, 90, 100, 110]
    );
    // Turned over.
    let over = Shape {
        softest: 110,
        loudest: 40,
        ..Shape::default()
    };
    assert_eq!(loudness(&given, over), [110, 100, 90, 80, 70, 60, 50, 40]);
    // Half of the way from 100.
    let half = Shape {
        amount: 50,
        ..Shape::default()
    };
    assert_eq!(loudness(&given, half), [70, 75, 80, 85, 90, 95, 100, 105]);
    let none = Shape {
        amount: 0,
        ..Shape::default()
    };
    assert_eq!(
        Given::new(&beats()).outcome(Tool::Shape(none)),
        Outcome::default()
    );
}

#[test]
fn each_repeat_stays_with_the_bar_lines() {
    let given = Given::new(&beats());
    let every = |repeats| {
        loudness(
            &given,
            Shape {
                repeats,
                softest: 0,
                loudest: 80,
                ..Shape::default()
            },
        )
    };
    assert_eq!(every(Repeats::TwoBars), [1, 10, 20, 30, 40, 50, 60, 70]);
    assert_eq!(every(Repeats::Bar), [1, 20, 40, 60, 1, 20, 40, 60]);
    assert_eq!(every(Repeats::Half), [1, 40, 1, 40, 1, 40, 1, 40]);
    assert_eq!(every(Repeats::Quarter), [1; 8]);
    assert_eq!(every(Repeats::Eighth), [1; 8]);
}

#[test]
fn moving_along_brings_round_what_leaves() {
    let given = Given::new(&beats());
    let moved = Shape {
        repeats: Repeats::Bar,
        softest: 0,
        loudest: 80,
        shift: 4,
        ..Shape::default()
    };
    assert_eq!(loudness(&given, moved), [60, 1, 20, 40, 60, 1, 20, 40]);
}

#[test]
fn vary_moves_each_by_up_to_32() {
    let notes: Vec<_> = (0..32).map(|i| at(40 + i, 0, 100)).collect();
    let given = Given::new(&notes);
    let varied = Shape {
        points: Points::new(&[[0, 500], [1000, 500]]),
        softest: 60,
        loudest: 60,
        vary: 100,
        ..Shape::default()
    };
    let got = loudness(&given, varied);
    assert!(got.iter().all(|v| (28..=92).contains(v)), "{got:?}");
    assert!(got.iter().any(|v| *v != 60));
}

fn any_points(random: &mut Random, fewest: i64, most: i64) -> Points {
    let count = fewest + below(random, most - fewest + 1);
    let places: Vec<_> = (0..count)
        .map(|_| [below(random, 1001) as u16, below(random, 1001) as u16])
        .collect();
    Points::new(&places)
}

#[test]
fn random_melodies_and_settings_stay_in_order() {
    let mut random = Random(23);
    for turn in 0..10_000 {
        for kind in 0..3 {
            let mut given = Given::new(&melody(&mut random));
            given.seed = random.next();
            if below(&mut random, 2) == 0 {
                given.chosen.retain(|_| below(&mut random, 3) > 0);
            }
            let percent = |random: &mut Random| below(random, 201) as i32 - 100;
            let tool = match kind {
                0 => strum_by(
                    percent(&mut random),
                    percent(&mut random),
                    percent(&mut random),
                ),
                1 => Tool::Bend(Bend {
                    points: any_points(&mut random, 1, 3),
                    fit: below(&mut random, 2) == 0,
                    to_grid: below(&mut random, 2) == 0,
                    lengths: below(&mut random, 2) == 0,
                }),
                _ => Tool::Shape(Shape {
                    points: any_points(&mut random, 2, 8),
                    softest: 1 + below(&mut random, 127) as u8,
                    loudest: 1 + below(&mut random, 127) as u8,
                    repeats: Repeats::ALL[below(&mut random, 6) as usize],
                    shift: below(&mut random, 33) as i32 - 16,
                    amount: below(&mut random, 101) as u32,
                    vary: below(&mut random, 101) as u32,
                }),
            };
            // `run` fails if the song refuses anything, such as an overlap.
            let after = given.run(tool);
            for (_, note) in &after {
                assert!(note.start >= 0 && note.length > 0, "{turn} {tool:?}");
                assert!(note.end() <= END, "{turn} {tool:?} {note:?}");
                assert!((1..=127).contains(&note.velocity), "{turn} {tool:?}");
            }
            if let Tool::Bend(bend) = tool {
                in_order(&given, &after, bend, turn);
            }
        }
    }
}

/// No two notes of a bend change order, and with Fit the two ends stay.
fn in_order(given: &Given, after: &[(NoteId, Note)], bend: Bend, turn: usize) {
    let now: std::collections::BTreeMap<_, _> = after.iter().copied().collect();
    let chosen = given.all.iter().filter(|(id, _)| given.chosen.contains(id));
    let mut old: Vec<_> = chosen.copied().collect();
    old.sort_by_key(|(_, note)| note.start);
    let starts: Vec<_> = old
        .iter()
        .filter_map(|(id, _)| Some(now.get(id)?.start))
        .collect();
    assert!(starts.windows(2).all(|two| two[0] <= two[1]), "{turn}");
    let outcome = given.outcome(Tool::Bend(bend));
    if bend.fit && !bend.to_grid && bend.lengths && outcome.met.0 == 0 && !old.is_empty() {
        let first = old[0].1.start;
        let last = old.iter().map(|(_, note)| note.end()).max().unwrap();
        let new = old.iter().filter_map(|(id, _)| now.get(id));
        assert_eq!(new.clone().map(|n| n.start).min(), Some(first), "{turn}");
        // A note can be shortened by the next of its pitch, but the last end cannot.
        assert_eq!(new.map(Note::end).max(), Some(last), "{turn}");
    }
}
