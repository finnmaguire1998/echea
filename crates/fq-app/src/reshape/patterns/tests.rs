use super::*;
use crate::reshape::{Outcome, Tool, tests::*};

/// The places of an order of this many notes, counted from 1.
fn once(order: Order, count: usize) -> Vec<usize> {
    let steps = pass(order, count, &mut Random(1), 1);
    steps.into_iter().flatten().map(|place| place + 1).collect()
}

#[test]
fn every_order_plays_as_its_name_says() {
    use Order as O;
    for (order, four, three, two) in [
        (O::Up, "1234", "123", "12"),
        (O::Down, "4321", "321", "21"),
        (O::UpAndDown, "123432", "1232", "12"),
        (O::DownAndUp, "432123", "3212", "21"),
        (O::UpAndDownTwice, "12344321", "123321", "1221"),
        (O::DownAndUpTwice, "43211234", "321123", "2112"),
        (O::OutsideIn, "1423", "132", "12"),
        (O::InsideOut, "3241", "231", "21"),
        (O::OutsideInAndBack, "142324", "1323", "12"),
        (O::LowestBetweenUp, "121314", "1213", "12"),
        (O::LowestBetweenUpAndDown, "12131413", "1213", "12"),
        (O::HighestBetweenUp, "142434", "1323", "12"),
        (O::HighestBetweenUpAndDown, "14243424", "1323", "12"),
        (O::AsWritten, "1234", "123", "12"),
        (O::AllTogether, "1234", "123", "12"),
    ] {
        let digits = |text: &str| {
            text.chars()
                .map(|c| c.to_digit(10).unwrap() as usize)
                .collect::<Vec<_>>()
        };
        assert_eq!(once(order, 4), digits(four), "{order:?}");
        assert_eq!(once(order, 3), digits(three), "{order:?}");
        assert_eq!(once(order, 2), digits(two), "{order:?}");
    }
    assert_eq!(pass(O::AllTogether, 4, &mut Random(1), 1).len(), 1);
}

#[test]
fn one_note_is_repeated_by_every_order() {
    for order in Order::ALL {
        assert!(once(order, 1).iter().all(|place| *place == 1), "{order:?}");
        assert!(!once(order, 1).is_empty(), "{order:?}");
        assert!(once(order, 0).is_empty(), "{order:?}");
    }
}

#[test]
fn the_random_orders_differ_in_what_they_keep() {
    let mut random = Random(3);
    let mut passes = |order| {
        let one = pass(order, 6, &mut random, 9);
        let two = pass(order, 6, &mut random, 9);
        (one, two)
    };
    let (one, two) = passes(Order::SameRandom);
    assert_eq!(one, two);
    let (one, two) = passes(Order::RandomNoRepeats);
    assert_ne!(one, two);
    for steps in [one, two] {
        let mut places: Vec<_> = steps.into_iter().flatten().collect();
        places.sort_unstable();
        assert_eq!(places, [0, 1, 2, 3, 4, 5]);
    }
    let (one, two) = passes(Order::Random);
    assert_ne!(one, two);
}

#[test]
fn the_random_orders_keep_their_promises_with_small_chords() {
    for count in 1..=4 {
        let mut random = Random(5);
        let mut pass = |order| pass(order, count, &mut random, 9);
        assert_eq!(pass(Order::SameRandom), pass(Order::SameRandom), "{count}");
        for _ in 0..20 {
            let mut places: Vec<_> = pass(Order::RandomNoRepeats).concat();
            places.sort_unstable();
            assert_eq!(places, (0..count).collect::<Vec<_>>());
            let places = pass(Order::Random).concat();
            assert_eq!(places.len(), count);
            assert!(places.iter().all(|place| *place < count));
        }
    }
}

/// A chord of C, E and G, and as long as one bar.
fn chord() -> Vec<Note> {
    [60, 64, 67].map(|pitch| at(pitch, 0, 1600)).into()
}

fn pattern_of(order: Order) -> Pattern {
    Pattern {
        order,
        ..Pattern::default()
    }
}

fn pitches(given: &Given, tool: Pattern) -> Vec<u8> {
    let notes = given.notes(Tool::Pattern(tool));
    notes.iter().map(|note| note.pitch).collect()
}

#[test]
fn a_held_chord_becomes_sixteen_notes_in_every_order() {
    let given = Given::new(&chord());
    let up = given.notes(Tool::Pattern(Pattern::default()));
    assert_eq!(up.len(), 16);
    assert_eq!(up[0], at(60, 0, 100));
    assert_eq!(up[1], at(64, 100, 200));
    assert_eq!(up[15], at(60, 1500, 1600));
    for order in Order::ALL {
        let got = given.notes(Tool::Pattern(pattern_of(order)));
        let count = if order == Order::AllTogether { 48 } else { 16 };
        assert_eq!(got.len(), count, "{order:?}");
    }
}

#[test]
fn climbing_moves_each_time_through_and_then_goes_back() {
    let given = Given::new(&chord());
    let climb = |climb| Pattern {
        climb,
        climbs: 2,
        ..Pattern::default()
    };
    let up = pitches(&given, climb(12));
    assert_eq!(up[..10], [60, 64, 67, 72, 76, 79, 84, 88, 91, 60]);
    let down = pitches(&given, climb(-12));
    assert_eq!(down[..7], [60, 64, 67, 48, 52, 55, 36]);
    // Past the top of the range, a note is left out.
    let high = Given::new(&[at(120, 0, 400)]);
    assert_eq!(pitches(&high, climb(12)), [120, 120]);
}

#[test]
fn a_new_chord_begins_the_order_again_and_a_gap_is_silent() {
    // The second note joins halfway through the third step, and then both stop.
    let given = Given::new(&[at(60, 0, 450), at(64, 250, 450), at(67, 600, 800)]);
    let got = given.notes(Tool::Pattern(Pattern::default()));
    let expected = [
        at(60, 0, 100),
        at(60, 100, 200),
        at(60, 200, 300),
        at(60, 300, 400),
        at(64, 400, 500),
        at(67, 600, 700),
        at(67, 700, 800),
    ];
    assert_eq!(got, expected);
}

#[test]
fn length_is_a_share_of_the_step_and_nothing_overlaps() {
    let given = Given::new(&[at(60, 0, 400)]);
    let of = |length| {
        given.notes(Tool::Pattern(Pattern {
            length,
            ..Pattern::default()
        }))
    };
    assert_eq!(of(50)[1], at(60, 100, 150));
    // Two of one pitch never overlap.
    assert_eq!(of(200)[0], at(60, 0, 100));
    assert_eq!(of(200)[3], at(60, 300, 500));
}

fn split_into(parts: u32) -> Split {
    Split {
        parts,
        ..Split::default()
    }
}

fn split(given: &Given, tool: Split) -> Vec<Note> {
    given.notes(Tool::Split(tool))
}

#[test]
fn a_note_splits_into_parts_that_fill_it_exactly() {
    let given = Given::new(&[note(60, 0, 100_000)]);
    let parts = split(&given, split_into(3));
    assert_eq!(parts.len(), 3);
    assert_eq!(parts.iter().map(|n| n.length).sum::<i64>(), 100_000);
    assert!(parts.windows(2).all(|two| two[0].end() == two[1].start));
    let four = Given::new(&[at(60, 0, 400)]);
    let expected: Vec<_> = (0..4).map(|i| at(60, i * 100, i * 100 + 100)).collect();
    assert_eq!(split(&four, split_into(4)), expected);
}

#[test]
fn boxes_switch_parts_off_and_make_them_long() {
    let given = Given::new(&[at(60, 0, 400)]);
    let every_other = Split {
        on: 0x5555,
        ..Split::default()
    };
    assert_eq!(
        split(&given, every_other),
        [at(60, 0, 100), at(60, 200, 300)]
    );
    // The first part counts twice.
    let long = Split {
        parts: 3,
        long: 1,
        ..Split::default()
    };
    let expected = [at(60, 0, 200), at(60, 200, 300), at(60, 300, 400)];
    assert_eq!(split(&given, long), expected);
    let none = Split {
        on: 0,
        ..Split::default()
    };
    assert_eq!(split(&given, none), []);
    // Past 16 parts the boxes go round again.
    let many = Split {
        on: 1,
        ..split_into(32)
    };
    assert_eq!(split(&given, many).len(), 2);
}

#[test]
fn a_short_note_is_split_into_fewer_parts() {
    let given = Given::new(&[note(60, 0, 1_000)]);
    let outcome = given.outcome(Tool::Split(split_into(8)));
    assert_eq!(
        outcome.message().unwrap(),
        "A short note was split into fewer parts."
    );
    let parts = split(&given, split_into(8));
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|note| note.length >= 315));
}

#[test]
fn a_note_is_cut_where_the_grid_lines_cross_it() {
    let given = Given::new(&[at(60, 50, 320)]);
    let at_lines = Split {
        cuts: Cuts::GridLines,
        ..Split::default()
    };
    let expected = [
        at(60, 50, 100),
        at(60, 100, 200),
        at(60, 200, 300),
        at(60, 300, 320),
    ];
    assert_eq!(split(&given, at_lines), expected);
}

#[test]
fn a_hit_becomes_a_roll_within_its_space() {
    let given = Given::new(&[at(42, 0, 50), at(42, 50, 100), at(36, 25, 125)])
        .drums()
        .only(&[0]);
    // To the next hit of that drum.
    let mut roll = split(&given, split_into(2));
    roll.retain(|note| note.pitch == 42);
    assert_eq!(roll[0], at(42, 0, 25));
    assert_eq!(roll[1], at(42, 25, 50));
    // At most a step.
    let alone = Given::new(&[at(42, 400, 500)]).drums();
    let expected = [
        at(42, 400, 425),
        at(42, 425, 450),
        at(42, 450, 475),
        at(42, 475, 500),
    ];
    assert_eq!(split(&alone, split_into(4)), expected);
}

/// Joins these, and returns every note after that.
fn joined(notes: &[Note], chosen: &[u64]) -> Vec<Note> {
    let mut song = Song::default();
    for note in notes {
        let id = song.new_note_id();
        song.apply(Command::AddNote(CLIP(), id, *note)).unwrap();
    }
    let all: Vec<_> = song.notes().collect();
    let chosen = chosen.iter().map(|id| NoteId::new(*id)).collect();
    for command in join(&all, &chosen) {
        song.apply(command).unwrap();
    }
    let mut notes: Vec<_> = song.notes().map(|(_, note)| note).collect();
    notes.sort_by_key(|note| (note.start, note.pitch));
    notes
}

#[test]
fn join_makes_the_chosen_notes_of_each_pitch_one() {
    let mut first = at(60, 0, 100);
    first.velocity = 30;
    let notes = [first, at(60, 300, 400), at(64, 0, 100), at(64, 200, 250)];
    let got = joined(&notes, &[0, 1, 2, 3]);
    let whole = Note {
        velocity: 30,
        ..at(60, 0, 400)
    };
    assert_eq!(got, [whole, at(64, 0, 250)]);
    // One that is not chosen stops the join, and is never removed.
    let line = [
        at(60, 0, 100),
        at(60, 200, 300),
        at(60, 400, 500),
        at(60, 600, 700),
    ];
    let got = joined(&line, &[0, 2, 3]);
    assert_eq!(got, [line[0], line[1], at(60, 400, 700)]);
}

#[test]
fn random_melodies_and_settings_stay_in_order() {
    let mut random = Random(31);
    for turn in 0..10_000 {
        for kind in 0..2 {
            let mut given = Given::new(&melody(&mut random));
            given.seed = random.next();
            given.drums = kind == 1 && below(&mut random, 4) == 0;
            if below(&mut random, 2) == 0 {
                given.chosen.retain(|_| below(&mut random, 3) > 0);
            }
            let tool = if kind == 0 {
                Tool::Pattern(Pattern {
                    order: Order::ALL[below(&mut random, 18) as usize],
                    each: GridSize::ALL[2 + below(&mut random, 7) as usize],
                    length: 10 + below(&mut random, 191) as u32,
                    climb: below(&mut random, 49) as i32 - 24,
                    climbs: below(&mut random, 9) as u32,
                })
            } else {
                Tool::Split(Split {
                    cuts: Cuts::ALL[below(&mut random, 2) as usize],
                    parts: 2 + below(&mut random, 63) as u32,
                    on: random.next() as u16,
                    long: random.next() as u16,
                    long_lasts: 2 + below(&mut random, 7) as u32,
                    vary: below(&mut random, 101) as u32,
                })
            };
            // `run` fails if the song refuses anything, such as an overlap.
            for (_, note) in given.run(tool) {
                assert!(note.start >= 0 && note.length > 0, "{turn} {tool:?}");
                assert!(note.end() <= END, "{turn} {tool:?} {note:?}");
                assert!((1..=127).contains(&note.velocity), "{turn} {tool:?}");
            }
            assert_eq!(given.outcome(tool), given.outcome(tool));
        }
    }
}

/// Every box on, so that splitting and then joining gives back the same note.
#[test]
fn split_then_join_gives_back_the_note() {
    let mut random = Random(37);
    for _ in 0..10_000 {
        let start = below(&mut random, END / 2);
        let length = 315 + below(&mut random, END / 2 - 315);
        let one = note(60, start, start + length);
        let tool = Split {
            long: random.next() as u16,
            long_lasts: 2 + below(&mut random, 7) as u32,
            vary: below(&mut random, 101) as u32,
            ..split_into(2 + below(&mut random, 63) as u32)
        };
        let mut given = Given::new(&[one]);
        given.seed = random.next();
        let parts = split(&given, tool);
        assert_eq!(parts.iter().map(|n| n.length).sum::<i64>(), length);
        assert!(parts.iter().all(|n| n.length >= 315), "{parts:?}");
        let every: Vec<_> = (0..parts.len() as u64).collect();
        assert_eq!(joined(&parts, &every), [one]);
    }
}

#[test]
fn the_notes_of_a_pattern_replace_the_chord() {
    let given = Given::new(&[at(60, 0, 200), at(64, 0, 200)]);
    let outcome: Outcome = given.outcome(Tool::Pattern(Pattern::default()));
    assert_eq!(outcome.removed.len(), 2);
    assert_eq!(outcome.added.len(), 2);
}
