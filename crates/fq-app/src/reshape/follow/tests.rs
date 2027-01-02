use fq_model::{Key, Note, Scale};
use fq_time::grid::GridSize;

use super::{Follow, Outline};
use crate::reshape::{Tool, ToolKind, curves::Points, tests::*};

fn c_major() -> Key {
    Key::new(0, Scale::Major)
}

/// With nothing left to chance.
fn plain(outline: Outline) -> Follow {
    Follow {
        outline,
        join: 0,
        stray: 0,
        ..Follow::default()
    }
}

/// Written over an empty part of two bars.
fn written(follow: Follow, seed: u64) -> Vec<Note> {
    let mut given = Given::new(&[]).in_key(c_major()).none_picked();
    given.seed = seed;
    given.notes(Tool::Follow(follow))
}

fn pitches(notes: &[Note]) -> Vec<u8> {
    notes.iter().map(|note| note.pitch).collect()
}

#[test]
fn it_starts_with_the_values_of_the_ticket() {
    let Tool::Follow(f) = ToolKind::FollowShape.starting() else {
        panic!("the tool has its own settings");
    };
    assert_eq!((f.outline, f.lowest, f.highest), (Outline::Rise, 48, 72));
    assert_eq!((f.each, f.join, f.full, f.stray), (None, 25, 100, 10));
    assert!(!ToolKind::FollowShape.works_on_drums());
}

#[test]
fn each_note_is_the_keys_nearest_to_the_shape() {
    for outline in Outline::ALL {
        let follow = plain(outline);
        let notes = written(follow, 1);
        assert_eq!(notes.len(), 32, "one for each step of the grid");
        for (i, note) in notes.iter().enumerate() {
            let along = match outline {
                Outline::Own => (i as f64 + 0.5) / 32.0,
                _ => i as f64 / 31.0,
            };
            let target = 48.0 + follow.height(along) * 24.0;
            let away = (f64::from(note.pitch) - target).abs();
            let nearest = (48..=72)
                .filter(|p| c_major().contains(*p))
                .map(|p| (f64::from(p) - target).abs())
                .fold(f64::MAX, f64::min);
            assert!(away <= nearest + 1e-9, "{outline:?} {i}: {note:?} {target}");
            assert_eq!((note.start, note.length), (i as i64 * S, S));
        }
    }
}

#[test]
fn the_shapes_go_their_ways() {
    let ends = |outline| {
        let pitches = pitches(&written(plain(outline), 1));
        (pitches[0], pitches[16], pitches[31])
    };
    assert_eq!(ends(Outline::Rise).0, 48);
    assert_eq!(ends(Outline::Rise).2, 72);
    assert_eq!((ends(Outline::Fall).0, ends(Outline::Fall).2), (72, 48));
    let arch = ends(Outline::Arch);
    assert!(arch.0 == 48 && arch.1 == 72 && arch.2 == 48, "{arch:?}");
    let dip = ends(Outline::Dip);
    assert!(dip.0 == 72 && dip.1 == 48 && dip.2 == 72, "{dip:?}");
    let wave = pitches(&written(plain(Outline::Wave), 1));
    assert!(wave[8] == 72 && wave[23] == 48, "{wave:?}");
}

#[test]
fn the_same_dice_number_gives_the_same_notes() {
    let chancy = Follow {
        stray: 60,
        full: 60,
        join: 50,
        ..Follow::default()
    };
    assert_eq!(written(chancy, 3), written(chancy, 3));
    assert_ne!(written(chancy, 3), written(chancy, 4));
}

#[test]
fn join_makes_longer_notes_of_neighbours_of_one_pitch() {
    let joined = Follow {
        join: 100,
        ..plain(Outline::Arch)
    };
    let notes = written(joined, 1);
    assert!(notes.len() < 32);
    assert!(notes.windows(2).all(|pair| pair[0].pitch != pair[1].pitch));
    // It still sounds all the way.
    assert_eq!(notes.iter().map(|note| note.length).sum::<i64>(), END);
}

#[test]
fn how_full_and_each_note_change_how_many_there_are() {
    let half = Follow {
        full: 50,
        ..plain(Outline::Rise)
    };
    let count = written(half, 1).len();
    assert!((8..=24).contains(&count), "{count}");
    assert!(written(Follow { full: 0, ..half }, 1).is_empty());
    let quarters = Follow {
        each: Some(GridSize::Quarter),
        ..plain(Outline::Rise)
    };
    assert_eq!(written(quarters, 1).len(), 8);
}

#[test]
fn stray_moves_some_notes_but_keeps_to_the_key_and_the_ends() {
    let strays = Follow {
        stray: 100,
        ..plain(Outline::Rise)
    };
    let (straight, strayed) = (written(plain(Outline::Rise), 1), written(strays, 1));
    assert_ne!(pitches(&straight), pitches(&strayed));
    for note in strayed {
        assert!(c_major().contains(note.pitch) && (48..=72).contains(&note.pitch));
    }
}

#[test]
fn only_the_time_of_the_chosen_notes_is_replaced() {
    let given = Given::new(&[at(80, 0, 100), at(80, 400, 800), at(80, 1600, 1700)])
        .only(&[1])
        .in_key(c_major());
    let notes = given.notes(Tool::Follow(plain(Outline::Rise)));
    assert_eq!(notes.len(), 2 + 4);
    assert_eq!(notes[0], at(80, 0, 100));
    assert_eq!(notes[5], at(80, 1600, 1700));
}

#[test]
fn a_drawing_becomes_a_shape_that_the_notes_follow() {
    // Up from C3 to G4 by the middle, and level after.
    let path: Vec<_> = (0..=200)
        .map(|i| {
            let tick = END * i / 200;
            let pitch = 48.0 + f64::from(i.min(100) as u16) * 0.19;
            (tick, pitch)
        })
        .collect();
    let drawn = plain(Outline::Rise).drawn_as(&path, 0, END);
    assert_eq!(
        (drawn.outline, drawn.lowest, drawn.highest),
        (Outline::Own, 48, 67)
    );
    assert_eq!(
        drawn.drawn,
        Points::new(&[[0, 0], [500, 1000], [1000, 1000]])
    );
    let notes = written(drawn, 1);
    assert_eq!(notes[0].pitch, 48);
    assert!(notes[17..].iter().all(|note| note.pitch == 67));
}

#[test]
fn without_a_key_nothing_is_written() {
    let given = Given::new(&[at(60, 0, 100)]);
    assert!(
        given
            .outcome(Tool::Follow(Follow::default()))
            .added
            .is_empty()
    );
}
