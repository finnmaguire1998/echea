use super::*;
use crate::reshape::{Outcome, Tool, tests::*};

fn graces(count: u32, pitch: Beside, place: i32) -> Tool {
    Tool::Grace(Grace {
        count,
        pitch,
        place,
        loudness: 60,
    })
}

fn quiet(pitch: u8, start: i64, end: i64) -> Note {
    Note {
        velocity: 60,
        ..at(pitch, start, end)
    }
}

#[test]
fn a_flam_on_a_snare() {
    let given = Given::new(&[at(38, 400, 500)]).drums();
    let flam = given.notes(Tool::Grace(Grace::default()));
    assert_eq!(flam, [quiet(38, 375, 400), at(38, 400, 500)]);
    // After the start of the note, which then starts later.
    let late = given.notes(graces(1, Beside::Same, 25));
    assert_eq!(late, [quiet(38, 400, 425), at(38, 425, 525)]);
}

#[test]
fn a_trill_takes_turns_and_ends_on_the_other_pitch() {
    let given = Given::new(&[at(60, 400, 800)]);
    let trill = given.notes(graces(4, Beside::Above, 100));
    let expected = [
        quiet(60, 400, 425),
        quiet(61, 425, 450),
        quiet(60, 450, 475),
        quiet(61, 475, 500),
        at(60, 500, 800),
    ];
    assert_eq!(trill, expected);
    let below = given.notes(graces(1, Beside::Below, -100));
    assert_eq!(below, [quiet(59, 300, 400), at(60, 400, 800)]);
}

#[test]
fn each_share_of_where_and_the_first_beat() {
    let given = Given::new(&[at(60, 400, 800)]);
    for place in [-100, -50, -25] {
        let notes = given.notes(graces(1, Beside::Same, place));
        assert_eq!(notes[0].start * 100 / S, 400 + i64::from(place));
    }
    for place in [25, 50, 100] {
        let notes = given.notes(graces(1, Beside::Same, place));
        assert_eq!(notes[1].start * 100 / S, 400 + i64::from(place));
        assert_eq!(notes[1].end(), 8 * S);
    }
    assert_eq!(
        given.outcome(graces(3, Beside::Same, 0)),
        Outcome::default()
    );
    let first = Given::new(&[at(60, 0, 100)]);
    let outcome = first.outcome(graces(1, Beside::Same, -25));
    assert_eq!(
        outcome.message().unwrap(),
        "No room before a note for grace notes."
    );
    assert!(outcome.added.is_empty());
    // Some room is better than none.
    let near = Given::new(&[at(60, 10, 100)]);
    let notes = near.notes(graces(1, Beside::Same, -100));
    assert_eq!(notes[0], quiet(60, 0, 10));
}

#[test]
fn a_melody_stays_clean_but_a_chord_that_is_not_chosen_is_kept() {
    let notes = [at(62, 0, 400), at(48, 0, 800), at(60, 400, 800)];
    let given = Given::new(&notes).only(&[0, 2]);
    let got = given.notes(graces(1, Beside::Same, -100));
    let expected = [
        at(48, 0, 800),
        at(62, 0, 300),
        quiet(60, 300, 400),
        at(60, 400, 800),
    ];
    // The first note cannot have one, and the second shortens the chosen note before it.
    assert_eq!(got, expected);
}

#[test]
fn using_it_again_replaces_what_is_in_the_way() {
    let given = Given::new(&[at(38, 400, 500)]).drums();
    let once = given.notes(Tool::Grace(Grace::default()));
    let again = Given::new(&once).drums().only(&[1]);
    assert_eq!(again.notes(Tool::Grace(Grace::default())), once);
}

fn filled(full: u32, hold: u32) -> Tool {
    Tool::Fill(Fill {
        full,
        wander: 0,
        hold,
        ..Fill::default()
    })
}

#[test]
fn a_gap_is_filled_by_as_much_as_asked() {
    let given = Given::new(&[at(60, 0, 100), at(68, 800, 900)]);
    assert_eq!(given.outcome(filled(0, 0)), Outcome::default());
    assert_eq!(given.outcome(filled(50, 0)).added.len(), 4);
    let all = given.notes(filled(100, 0));
    assert_eq!(all.len(), 9);
    // On a straight line from the note before to the note after.
    assert!(
        all.iter()
            .all(|n| u8::try_from(n.start / S).unwrap() + 60 == n.pitch)
    );
    assert!(all.iter().all(|n| n.length == S));
    // Shorter than a step, and before and after the notes, there is no gap to fill.
    let short = Given::new(&[at(60, 100, 200), at(68, 250, 300)]);
    assert_eq!(short.outcome(filled(100, 0)), Outcome::default());
}

#[test]
fn a_held_note_lasts_until_the_next() {
    let given = Given::new(&[at(60, 0, 100), at(60, 800, 900)]);
    let outcome = given.outcome(filled(50, 100));
    let mut notes = outcome.added.clone();
    notes.sort_by_key(|note| note.start);
    assert!(notes.windows(2).all(|two| two[0].end() == two[1].start));
    assert_eq!(notes.last().unwrap().end(), 8 * S);
    assert!(outcome.changed.is_empty());
}

#[test]
fn chords_use_their_highest_notes_and_drums_the_drum_before() {
    let given = Given::new(&[
        at(60, 0, 100),
        at(72, 0, 100),
        at(50, 300, 400),
        at(76, 300, 400),
    ]);
    let notes = given.outcome(filled(100, 0)).added;
    assert_eq!(notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [73, 75]);
    let beat = Given::new(&[at(38, 0, 100), at(36, 300, 400)]).drums();
    let hits = beat.outcome(filled(100, 0)).added;
    assert!(hits.iter().all(|n| n.pitch == 38));
    assert_eq!(hits.len(), 2);
}

fn swap_of(what: Swapped) -> Swap {
    Swap {
        what,
        shuffle: false,
        ..Swap::default()
    }
}

fn four() -> Vec<Note> {
    let mut notes = vec![
        at(60, 0, 50),
        at(62, 100, 200),
        at(64, 200, 350),
        at(65, 400, 420),
    ];
    for (note, velocity) in notes.iter_mut().zip([10, 20, 30, 40]) {
        note.velocity = velocity;
    }
    notes
}

fn swapped(swap: Swap) -> Vec<Note> {
    Given::new(&four()).notes(Tool::Swap(swap))
}

#[test]
fn mirror_and_turn_move_one_thing_at_a_time() {
    let pitches = |notes: &[Note]| notes.iter().map(|n| n.pitch).collect::<Vec<_>>();
    let mirror = Swap {
        mirror: true,
        ..swap_of(Swapped::Pitches)
    };
    assert_eq!(pitches(&swapped(mirror)), [65, 64, 62, 60]);
    let turned = Swap {
        turn: 1,
        ..swap_of(Swapped::Pitches)
    };
    assert_eq!(pitches(&swapped(turned)), [65, 60, 62, 64]);
    let lengths = swapped(Swap {
        mirror: true,
        ..swap_of(Swapped::Lengths)
    });
    assert_eq!(lengths[0].length, 20 * S / 100);
    let loud = swapped(Swap {
        turn: -1,
        ..swap_of(Swapped::Loudness)
    });
    assert_eq!(
        loud.iter().map(|n| n.velocity).collect::<Vec<_>>(),
        [20, 30, 40, 10]
    );
    let places = swapped(Swap {
        mirror: true,
        ..swap_of(Swapped::Places)
    });
    assert_eq!(
        places[0],
        Note {
            start: 0,
            ..four()[3]
        }
    );
}

#[test]
fn places_keep_chords_together_and_turn_by_grid_steps() {
    let notes = [at(60, 0, 100), at(64, 0, 100), at(62, 200, 300)];
    let given = Given::new(&notes);
    let mirror = Swap {
        mirror: true,
        ..swap_of(Swapped::Places)
    };
    let got = given.notes(Tool::Swap(mirror));
    assert_eq!(got, [at(62, 0, 100), at(60, 200, 300), at(64, 200, 300)]);
    let by_grid = Swap {
        turn: 1,
        by_grid: true,
        ..swap_of(Swapped::Places)
    };
    let got = given.notes(Tool::Swap(by_grid));
    assert_eq!(got, [at(62, 0, 100), at(60, 100, 200), at(64, 100, 200)]);
}

#[test]
fn nothing_on_changes_nothing() {
    for what in Swapped::ALL {
        let given = Given::new(&four());
        assert_eq!(given.outcome(Tool::Swap(swap_of(what))), Outcome::default());
    }
    assert!(Swapped::ALL.iter().all(|what| {
        let all = Swap {
            what: *what,
            shuffle: true,
            mirror: true,
            turn: 1,
            ..Swap::default()
        };
        Given::new(&four()).run(Tool::Swap(all)).len() == 4
    }));
}

#[test]
fn a_shuffle_keeps_the_same_pitches() {
    for seed in 0..100 {
        let mut given = Given::new(&four());
        given.seed = seed;
        let notes = given.notes(Tool::Swap(Swap::default()));
        let mut pitches: Vec<_> = notes.iter().map(|n| n.pitch).collect();
        pitches.sort_unstable();
        assert_eq!(pitches, [60, 62, 64, 65]);
    }
}

fn any_tool(random: &mut Random) -> Tool {
    let coin = |random: &mut Random| below(random, 2) == 0;
    match below(random, 3) {
        0 => graces(
            1 + below(random, 8) as u32,
            Beside::ALL[below(random, 3) as usize],
            below(random, 201) as i32 - 100,
        ),
        1 => Tool::Fill(Fill {
            each: GridSize::ALL[2 + below(random, 7) as usize],
            full: below(random, 101) as u32,
            wander: below(random, 25) as u32,
            hold: below(random, 101) as u32,
        }),
        _ => Tool::Swap(Swap {
            what: Swapped::ALL[below(random, 4) as usize],
            shuffle: coin(random),
            mirror: coin(random),
            turn: below(random, 17) as i32 - 8,
            chords: coin(random),
            by_grid: coin(random),
        }),
    }
}

#[test]
fn random_melodies_and_settings_stay_in_order() {
    let mut random = Random(41);
    for turn in 0..30_000 {
        let mut given = Given::new(&melody(&mut random));
        given.seed = random.next();
        given.drums = below(&mut random, 4) == 0;
        if below(&mut random, 2) == 0 {
            given.chosen.retain(|_| below(&mut random, 3) > 0);
        }
        let tool = any_tool(&mut random);
        // `run` fails if the song refuses anything, such as an overlap.
        for (_, note) in given.run(tool) {
            assert!(note.start >= 0 && note.length > 0, "{turn} {tool:?}");
            assert!(note.end() <= END, "{turn} {tool:?} {note:?}");
            assert!((1..=127).contains(&note.velocity), "{turn} {tool:?}");
        }
        let outcome = given.outcome(tool);
        if matches!(tool, Tool::Fill(_)) {
            // No chosen note changes.
            let changed = outcome.changed.iter().map(|(id, _)| id);
            assert!(changed.chain(&outcome.removed).count() == 0, "{turn}");
        }
    }
}

#[test]
fn twice_and_back_give_the_same() {
    let mut random = Random(43);
    for _ in 0..10_000 {
        // One pitch each and no two at once, so that none meet.
        let notes: Vec<_> = (0..8)
            .map(|i| {
                let start = i64::from(i) * 400 + below(&mut random, 200);
                at(60 + i, start, start + 100)
            })
            .collect();
        for what in [Swapped::Pitches, Swapped::Places, Swapped::Loudness] {
            let mirror = Tool::Swap(Swap {
                mirror: true,
                ..swap_of(what)
            });
            let once = Given::new(&notes).notes(mirror);
            assert_eq!(
                Given::new(&once).notes(mirror),
                Given::new(&notes).notes_as_they_are(),
                "{what:?}"
            );
            let turn = below(&mut random, 17) as i32 - 8;
            let by = |turn| {
                Tool::Swap(Swap {
                    turn,
                    ..swap_of(what)
                })
            };
            let turned = Given::new(&notes).notes(by(turn));
            let back = Given::new(&turned).notes(by(-turn));
            assert_eq!(back, Given::new(&notes).notes_as_they_are(), "{what:?}");
        }
        // A swap of loudness or lengths never changes pitches or places.
        for what in [Swapped::Loudness, Swapped::Lengths] {
            let swap = Tool::Swap(Swap {
                what,
                ..Swap::default()
            });
            let after = Given::new(&notes).notes(swap);
            let where_ =
                |notes: &[Note]| notes.iter().map(|n| (n.pitch, n.start)).collect::<Vec<_>>();
            assert_eq!(where_(&after), where_(&notes));
        }
    }
}
