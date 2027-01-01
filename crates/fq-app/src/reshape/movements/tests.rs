use fq_model::{Command, NoteMoves, Song};

use super::*;
use crate::reshape::{
    Outcome, Tool, ToolKind,
    tests::{Given, S, at, note},
};

/// 5 ms at 120 beats a minute, which is 1/100 of a beat.
const CLICK: i64 = fq_time::TICKS_PER_QUARTER / 100;

fn slide_tool(begins: u32, curve: i32) -> Tool {
    Tool::Slide(Slide { begins, curve })
}

fn plain() -> Wobble {
    Wobble {
        fade_in: 0,
        ..Wobble::default()
    }
}

/// The points of one note and kind, or nothing if it is left as it was.
fn points(outcome: &Outcome, id: u64, kind: Moving) -> Option<Vec<(i64, i16)>> {
    let found = outcome
        .moves
        .iter()
        .find(|(note, k, _)| *note == NoteId::new(id) && *k == kind);
    found.map(|(.., points)| points.clone())
}

fn slid(outcome: &Outcome, id: u64) -> Option<Vec<(i64, i16)>> {
    points(outcome, id, Moving::Pitch)
}

fn value_at(outcome: &Outcome, id: u64, kind: Moving, tick: i64) -> f64 {
    let points = points(outcome, id, kind).expect("this note moves");
    NoteMoves::default().with(kind, points).at(kind, tick)
}

#[test]
fn slide_starts_late_and_arrives_on_the_next_note() {
    let given = Given::new(&[at(60, 0, 400), at(67, 400, 800)]);
    let outcome = given.outcome(slide_tool(75, 0));
    assert_eq!(slid(&outcome, 0), Some(vec![(3 * S, 0), (4 * S, 700)]));
    // The last one does not slide.
    assert_eq!(slid(&outcome, 1), None);
    assert!(outcome.changed.is_empty() && outcome.added.is_empty());
}

#[test]
fn a_run_slides_note_by_note_even_over_a_silence() {
    let given = Given::new(&[at(60, 0, 200), at(64, 400, 800), at(55, 800, 900)]);
    let outcome = given.outcome(slide_tool(0, 0));
    assert_eq!(slid(&outcome, 0), Some(vec![(0, 0), (2 * S, 400)]));
    assert_eq!(slid(&outcome, 1), Some(vec![(0, 0), (4 * S, -900)]));
    assert_eq!(slid(&outcome, 2), None);
}

#[test]
fn chords_slide_from_the_top_down() {
    let given = Given::new(&[
        at(60, 0, 400),
        at(64, 0, 400),
        at(67, 0, 400),
        at(65, 400, 800),
        at(69, 400, 800),
        at(72, 400, 800),
    ]);
    let outcome = given.outcome(slide_tool(50, 0));
    for (id, cents) in [(0, 500), (1, 500), (2, 500)] {
        assert_eq!(slid(&outcome, id), Some(vec![(2 * S, 0), (4 * S, cents)]));
    }
    // A bigger chord leaves its lowest note still.
    let given = Given::new(&[
        at(48, 0, 400),
        at(60, 0, 400),
        at(67, 0, 400),
        at(69, 400, 800),
    ]);
    let outcome = given.outcome(slide_tool(50, 0));
    assert_eq!(slid(&outcome, 2), Some(vec![(2 * S, 0), (4 * S, 200)]));
    assert_eq!(slid(&outcome, 1), None);
    assert_eq!(slid(&outcome, 0), None);
}

#[test]
fn a_slide_is_never_more_than_48_semitones() {
    let given = Given::new(&[at(30, 0, 400), at(100, 400, 800)]);
    let outcome = given.outcome(slide_tool(0, 0));
    assert_eq!(slid(&outcome, 0), Some(vec![(0, 0), (4 * S, 4800)]));
}

#[test]
fn a_note_after_itself_holds_still() {
    let given = Given::new(&[at(60, 0, 400), at(60, 400, 800)]);
    let outcome = given.outcome(slide_tool(75, 0));
    assert_eq!(slid(&outcome, 0), Some(Vec::new()));
}

#[test]
fn a_curve_moves_late_or_early() {
    let given = Given::new(&[at(60, 0, 400), at(72, 400, 800)]);
    for (curve, half) in [
        (50, 0.25),
        (-50, std::f64::consts::FRAC_1_SQRT_2),
        (100, 0.0625),
    ] {
        let outcome = given.outcome(slide_tool(0, curve));
        let found = value_at(&outcome, 0, Moving::Pitch, 2 * S);
        assert!((found - 1200.0 * half).abs() <= 1.0, "{curve}: {found}");
        assert_eq!(value_at(&outcome, 0, Moving::Pitch, 4 * S), 1200.0);
        let bend = 4.0_f64.powf(f64::from(curve) / 100.0);
        for tick in 0..=4 * S {
            let true_value = 1200.0 * (tick as f64 / (4 * S) as f64).powf(bend);
            let found = value_at(&outcome, 0, Moving::Pitch, tick);
            assert!((found - true_value).abs() <= 1.0, "{curve} at {tick}");
        }
    }
}

#[test]
fn a_slide_at_the_very_end_takes_5_milliseconds() {
    let given = Given::new(&[at(60, 0, 400), at(62, 400, 800)]);
    let outcome = given.outcome(slide_tool(100, 0));
    assert_eq!(
        slid(&outcome, 0),
        Some(vec![(4 * S - CLICK, 0), (4 * S, 200)])
    );
}

#[test]
fn slide_needs_notes_that_start_one_after_another() {
    let chord = [at(60, 0, 400), at(64, 0, 400)];
    assert!(!has_next(&chord));
    assert!(has_next(&[chord[0], at(62, 400, 800)]));
    assert!(ToolKind::Slide.refusal(&chord, false).is_some());
    assert!(ToolKind::Slide.refusal(&chord, true).is_some());
    assert!(ToolKind::Wobble.refusal(&chord, false).is_none());
    assert!(ToolKind::Wobble.refusal(&chord, true).is_some());
}

/// What a wobble should be, worked out on its own.
fn true_value(wobble: Wobble, length: i64, tick: i64) -> f64 {
    let per_bar = f64::from(1_u32 << wobble.speed) * if wobble.triplet { 1.5 } else { 1.0 };
    let wave = 4.0 * fq_time::TICKS_PER_QUARTER as f64 / per_bar;
    let phase = tick as f64 / wave + f64::from(wobble.shift) / 100.0;
    let part = phase - phase.floor();
    let triangle = if part < 0.25 {
        4.0 * part
    } else if part < 0.75 {
        2.0 - 4.0 * part
    } else {
        4.0 * part - 4.0
    };
    let edge = (CLICK as f64 / wave).min(0.25);
    let shape = match wobble.shape {
        Waveform::Sine => (std::f64::consts::TAU * part).sin(),
        Waveform::Triangle => triangle,
        Waveform::Square => (triangle / (2.0 * edge)).clamp(-1.0, 1.0),
        Waveform::Random => unreachable!("it has no formula of its own"),
    };
    let ramp = |from_edge: i64, share: u32| {
        let over = length as f64 * f64::from(share) / 100.0;
        if over > 0.0 {
            (from_edge as f64 / over).min(1.0)
        } else {
            1.0
        }
    };
    let fades = ramp(tick, wobble.fade_in) * ramp(length - tick, wobble.fade_out);
    let range = wobble.what.values();
    let value = f64::from(wobble.centre) + f64::from(wobble.amount) * shape * fades;
    value.clamp(f64::from(*range.start()), f64::from(*range.end()))
}

/// The furthest that the stored line gets from the true one, over one note.
fn furthest(wobble: Wobble, length: i64) -> f64 {
    let given = Given::new(&[note(60, 0, length)]);
    let outcome = given.outcome(Tool::Wobble(wobble));
    let line = points(&outcome, 0, wobble.what).expect("it wobbles");
    let line = NoteMoves::default().with(wobble.what, line);
    let each = (0..=length).step_by(97).chain([length]);
    let off =
        each.map(|tick| (line.at(wobble.what, tick) - true_value(wobble, length, tick)).abs());
    off.fold(0.0, f64::max)
}

#[test]
fn every_shape_stays_within_1_of_the_true_one() {
    for shape in [Waveform::Sine, Waveform::Triangle, Waveform::Square] {
        for (amount, centre, fade_in, fade_out, shift) in [
            (30, 0, 25, 0, 0),
            (400, -100, 0, 40, 37),
            (1200, 20, 60, 40, -80),
        ] {
            let wobble = Wobble {
                shape,
                amount,
                centre,
                fade_in,
                fade_out,
                shift,
                ..Wobble::default()
            };
            let off = furthest(wobble, 8 * S);
            assert!(off <= 1.0, "{wobble:?}: {off}");
        }
    }
    // Held at the ends of its range.
    let wobble = Wobble {
        what: Moving::Loudness,
        amount: 100,
        centre: 50,
        ..plain()
    };
    assert!(furthest(wobble, 8 * S) <= 1.0);
}

#[test]
fn speed_1_1_is_one_wobble_in_a_bar() {
    let given = Given::new(&[note(60, 0, 16 * S)]);
    let wobble = Wobble {
        speed: 0,
        shape: Waveform::Triangle,
        amount: 100,
        ..plain()
    };
    let outcome = given.outcome(Tool::Wobble(wobble));
    let line = points(&outcome, 0, Moving::Pitch).unwrap();
    assert_eq!(line, [(0, 0), (4 * S, 100), (12 * S, -100), (16 * S, 0)]);
}

#[test]
fn equal_notes_wobble_alike_wherever_they_start() {
    for shape in [Waveform::Sine, Waveform::Random] {
        let given = Given::new(&[at(60, 0, 400), at(67, 1300, 1700)]);
        let outcome = given.outcome(Tool::Wobble(Wobble { shape, ..plain() }));
        assert_eq!(
            points(&outcome, 0, Moving::Pitch),
            points(&outcome, 1, Moving::Pitch)
        );
    }
}

#[test]
fn random_holds_a_level_for_each_wobble_and_dice_picks_others() {
    let mut given = Given::new(&[note(60, 0, 8 * S)]);
    let tool = Tool::Wobble(Wobble {
        shape: Waveform::Random,
        amount: 1000,
        ..plain()
    });
    assert!(tool.has_chance());
    assert!(!Tool::Wobble(plain()).has_chance());
    let first = given.outcome(tool);
    // A wobble of 1/16 is one step. It holds until just before the next.
    let level = |outcome: &Outcome, k: i64| value_at(outcome, 0, Moving::Pitch, k * S + S / 2);
    for k in 0..8 {
        let held = value_at(&first, 0, Moving::Pitch, k * S + CLICK);
        assert!((held - level(&first, k)).abs() <= 1.0);
    }
    assert!((1..8).any(|k| level(&first, k) != level(&first, 0)));
    assert!((0..8).all(|k| level(&first, k).abs() <= 1000.0));
    given.seed = 2;
    assert_ne!(first.moves, given.outcome(tool).moves);
}

#[test]
fn it_replaces_one_kind_and_leaves_the_others() {
    let given = Given::new(&[at(60, 0, 400)]);
    let wobble = Wobble {
        what: Moving::Loudness,
        ..plain()
    };
    let outcome = given.outcome(Tool::Wobble(wobble));
    assert_eq!(outcome.moves.len(), 1);
    assert_eq!(outcome.moves[0].1, Moving::Loudness);
}

#[test]
fn nothing_at_all_is_no_points() {
    let given = Given::new(&[at(60, 0, 400)]);
    let wobble = Wobble {
        amount: 0,
        ..plain()
    };
    let outcome = given.outcome(Tool::Wobble(wobble));
    assert_eq!(points(&outcome, 0, Moving::Pitch), Some(Vec::new()));
}

#[test]
fn a_note_that_would_need_too_many_points_is_left_as_it_was() {
    let given = Given::new(&[note(60, 0, 32 * S), note(62, 0, S)]);
    let wobble = Wobble {
        speed: 6,
        amount: 1200,
        ..plain()
    };
    let outcome = given.outcome(Tool::Wobble(wobble));
    assert_eq!(points(&outcome, 0, Moving::Pitch), None);
    assert!(points(&outcome, 1, Moving::Pitch).is_some());
    assert_eq!(outcome.message().as_deref(), Some(TOO_FAST));
}

#[test]
fn a_song_takes_what_is_made() {
    let given = Given::new(&[at(60, 0, 400), at(64, 400, 800)]);
    for tool in [slide_tool(75, 0), Tool::Wobble(plain())] {
        assert_eq!(given.run(tool), given.all);
    }
}

#[test]
fn random_notes_and_settings_stay_within_the_rules() {
    let mut random = crate::reshape::Random(7);
    let mut pick = |from: i64, to: i64| from + random.below((to - from + 1) as u64) as i64;
    for round in 0..20_000 {
        let mut notes = Vec::new();
        let mut start = 0;
        for _ in 0..pick(1, 4) {
            start += pick(0, 2) * pick(1, 2 * S);
            let pitch = pick(0, 127) as u8;
            notes.push(note(pitch, start, start + pick(1, 4 * S)));
        }
        let given = Given::new(&notes);
        let what = Moving::ALL[pick(0, 2) as usize];
        let (lowest, highest) = (*what.values().start(), *what.values().end());
        let fade_in = pick(0, 100) as u32;
        let tool = if round % 2 == 0 {
            slide_tool(pick(0, 100) as u32, pick(-100, 100) as i32)
        } else {
            let shapes = [
                Waveform::Sine,
                Waveform::Triangle,
                Waveform::Square,
                Waveform::Random,
            ];
            Tool::Wobble(Wobble {
                what,
                shape: shapes[pick(0, 3) as usize],
                speed: pick(0, 6) as u32,
                triplet: pick(0, 1) == 1,
                amount: pick(0, highest.into()) as u32 / if pick(0, 9) == 0 { 1 } else { 40 },
                centre: pick(lowest.into(), highest.into()) as i32,
                fade_in,
                fade_out: pick(0, 100 - i64::from(fade_in)) as u32,
                shift: pick(-100, 100) as i32,
            })
        };
        let outcome = given.outcome(tool);
        for (id, kind, line) in &outcome.moves {
            let note = notes[id.number() as usize];
            let fits = |(tick, value): &(i64, i16)| {
                (0..=note.length).contains(tick) && kind.values().contains(value)
            };
            assert!(line.iter().all(fits), "{tool:?} {note:?}");
            assert!(line.is_sorted_by(|a, b| a.0 < b.0), "{tool:?} {line:?}");
            assert!(line.len() <= NoteMoves::MOST);
            assert!((0..Song::LONGEST).contains(&note.length));
        }
    }
}

/// The pitch of what is heard just after a note has ended, in hertz. A synth holds the pitch
/// that a note ended with while it fades.
fn heard_after_the_end(note: Note, moves: Option<Vec<(i64, i16)>>) -> f64 {
    let mut song = Song::default();
    let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
    let id = song.new_note_id();
    song.apply(Command::AddNote(clip, id, note)).unwrap();
    if let Some(points) = moves {
        song.apply(Command::SetNoteMoves(id, Moving::Pitch, points))
            .unwrap();
    }
    let device = song.tracks().next().unwrap().1.instrument().0;
    let release = fq_devices::controls::VOLUME_RELEASE;
    song.apply(Command::SetControl(
        device,
        fq_model::ControlId(release.0),
        Some(2_000.0),
    ))
    .unwrap();
    let synth = |_, _: &_| Box::new(fq_devices::synth::Synth::new()) as _;
    let sounds = fq_compiler::Sounds::default();
    let (left, _) =
        fq_compiler::render_offline(&song, &sounds, 0, synth, 48_000, 256, 60_000).unwrap();
    // The note lasts for 24,000 samples at 120 beats a minute.
    let heard = &left[24_100..32_292];
    // How well the sound matches itself this many samples later.
    let alike = |lag: usize| {
        let pairs = heard.iter().zip(&heard[lag..]);
        let (mut both, mut first, mut second) = (0.0, 0.0, 0.0);
        for (a, b) in pairs {
            let (a, b) = (f64::from(*a), f64::from(*b));
            both += a * b;
            first += a * a;
            second += b * b;
        }
        both / (first * second).sqrt()
    };
    // Ten waves of G are about 1,224 samples. Over ten, a cent is most of a sample.
    let best = (1_160..1_290).max_by(|a, b| alike(*a).total_cmp(&alike(*b)));
    let best = best.unwrap();
    let [before, at, after] = [best - 1, best, best + 1].map(alike);
    let between = 0.5 * (before - after) / (before - 2.0 * at + after);
    48_000.0 * 10.0 / (best as f64 + between)
}

#[test]
fn a_slide_from_c_to_g_is_heard_to_arrive_within_1_cent() {
    let c = note(60, 0, 4 * S);
    let given = Given::new(&[c, note(67, 4 * S, 8 * S)]);
    let points = slid(&given.outcome(slide_tool(50, 0)), 0).unwrap();
    let slid = heard_after_the_end(c, Some(points));
    let g = heard_after_the_end(note(67, 0, 4 * S), None);
    let cents = 1_200.0 * (slid / g).log2();
    println!("{cents} cents from G at {g} hertz");
    assert!(cents.abs() <= 1.0, "{cents}");
}
