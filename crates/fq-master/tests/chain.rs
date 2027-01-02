//! Checks the chain as it plays live: that it sounds like an export, never clicks, and cannot
//! harm the audio thread.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::TAU;

use common::{RATE, Random, Sound, bits, mixes, sides, song, turned};
use fq_devices::{compressor, create, equaliser, limiter, utility};
use fq_engine::device::ParameterKind;
use fq_master::{
    Aim, COMPRESSOR, Chain, EFFECTS, EQUALISER, Finished, LIMITER, Song, UTILITY, finish, render,
};

/// Counts how often each thread uses the heap.
struct CountingAllocator;

thread_local! {
    static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
}

fn count_heap_call() {
    // Fails only while a thread is closing, when no test is counting.
    let _ = HEAP_CALLS.try_with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: every call goes to `System` unchanged, and counting does not allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_heap_call();
        // SAFETY: the caller keeps the promises that `alloc` asks for.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_heap_call();
        // SAFETY: `ptr` came from `System` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Plays it in blocks of these sizes, in turn. Before each block, `change` can turn a control.
fn play(
    chain: &mut Chain,
    mix: &Sound,
    sizes: &[usize],
    mut change: impl FnMut(&mut Chain, usize),
) -> Sound {
    let [mut left, mut right] = mix.clone();
    let mut at = 0;
    for size in sizes.iter().cycle() {
        if at == left.len() {
            break;
        }
        let end = (at + size).min(left.len());
        change(chain, at);
        chain.process(&mut left[at..end], &mut right[at..end]);
        at = end;
    }
    [left, right]
}

fn part(mix: &Sound, length: usize) -> Sound {
    mix.each_ref().map(|side| side[..length].to_vec())
}

/// With every effect doing something.
fn busy() -> Song {
    let mut song = song();
    for (place, control, value) in [
        (EQUALISER, equaliser::gain(0), 4.0),
        (EQUALISER, equaliser::gain(2), -3.0),
        (COMPRESSOR, compressor::STARTS_AT, -30.0),
        (UTILITY, utility::WIDTH, 130.0),
        (UTILITY, utility::BASS_IN_MIDDLE, 1.0),
    ] {
        song.effects[place].values.insert(control.0, value);
    }
    song
}

#[test]
fn it_sounds_like_the_export_at_any_block_size() {
    let mix = &part(&mixes()[0], 150_000);
    let song = busy();
    let finished = finish(&song, Aim::Loud, sides(mix), RATE, &mut |_| true).unwrap();
    let export = render(&song, &finished, sides(mix), RATE, &mut |_| true).unwrap();
    for (most, sizes) in [
        (1, &[1][..]),
        (37, &[37]),
        (256, &[256]),
        (4_096, &[4_096]),
        (512, &[0, 1, 512, 3, 64, 500]),
        // Longer than it was told.
        (100, &[1_000]),
    ] {
        let Finished {
            trim_db, louder_db, ..
        } = finished;
        let mut chain = Chain::new(&song, trim_db, louder_db, RATE, most);
        let late = chain.latency_samples();
        assert!(late > 0);
        let sound = play(&mut chain, mix, sizes, |_, _| {});
        for (live, export) in sound.iter().zip(&export) {
            assert!(live[late..] == export[..export.len() - late], "{sizes:?}");
        }
    }
}

#[test]
fn a_control_that_is_set_sounds_like_one_that_started_there() {
    let mix = &part(&turned(&mixes()[1], 6.0), 200_000);
    let values = [
        (EQUALISER, equaliser::gain(1).0, 9.0),
        (COMPRESSOR, compressor::STARTS_AT.0, -36.0),
        (UTILITY, utility::WIDTH.0, 40.0),
        (LIMITER, limiter::CEILING.0, -8.0),
        (LIMITER, limiter::LOUDER.0, 10.0),
    ];
    for (place, control, value) in values {
        let mut stored = song();
        stored.effects[place].values.insert(control, value);
        // The chain is told what Louder is, and does not take it from the song.
        let louder = if control == limiter::LOUDER.0 {
            value
        } else {
            0.0
        };
        let mut expected = Chain::new(&stored, 0.0, louder, RATE, 256);
        let mut chain = Chain::new(&song(), 0.0, 0.0, RATE, 256);
        let expected = play(&mut expected, mix, &[256], |_, _| {});
        let sound = play(&mut chain, mix, &[256], |chain, at| {
            if at == 0 {
                chain.set(place, control, value);
            }
        });
        // Long after, all that is left is how far each was still turned down.
        let from = 150_000;
        let most = |away: f32, (a, b): (&f32, &f32)| away.max((a - b).abs());
        let away = sound[0][from..].iter().zip(&expected[0][from..]);
        let away = away.fold(0.0, most);
        assert!(away < 0.002, "{place} {control}: {away}");
        let before = Chain::new(&song(), 0.0, 0.0, RATE, 256);
        let before = play(&mut { before }, mix, &[256], |_, _| {});
        let changed = sound[0].iter().zip(&before[0]).fold(0.0, most);
        assert!(changed > 0.02, "{place} {control}: {changed}");
    }
}

#[test]
fn louder_in_the_song_is_ignored() {
    let mix = &part(&mixes()[0], 50_000);
    let mut stored = song();
    stored.effects[LIMITER]
        .values
        .insert(limiter::LOUDER.0, 20.0);
    let sound = |song| {
        play(
            &mut Chain::new(song, 0.0, 3.0, RATE, 256),
            mix,
            &[256],
            |_, _| {},
        )
    };
    assert!(sound(&stored) == sound(&song()));
}

/// Turns a control one way or the other.
type Change = fn(&mut Chain, bool);

/// A sine cannot move further than this from one sample to the next. What the controls add
/// over their 20 ms is small beside it.
#[test]
fn nothing_clicks_when_a_control_moves() {
    let hertz = 60.0;
    let side: Vec<f32> = (0..96_000)
        .map(|i| (0.25 * (TAU * hertz * f64::from(i) / f64::from(RATE)).sin()) as f32)
        .collect();
    let mix = [side.clone(), side];
    let changes: [(&str, Change); 6] = [
        ("equaliser", |chain, up| {
            chain.set(EQUALISER, equaliser::gain(0).0, if up { 6.0 } else { 0.0 });
        }),
        ("another type", |chain, up| {
            chain.set(EQUALISER, equaliser::shape(0).0, if up { 3.0 } else { 1.0 });
        }),
        ("compressor", |chain, up| {
            chain.set(
                COMPRESSOR,
                compressor::STARTS_AT.0,
                if up { -40.0 } else { 0.0 },
            );
        }),
        ("louder", |chain, up| {
            chain.set(LIMITER, limiter::LOUDER.0, if up { 6.0 } else { 0.0 });
        }),
        ("trim", |chain, up| {
            chain.set_trim(if up { -12.0 } else { 0.0 });
        }),
        ("ceiling", |chain, up| {
            chain.set(LIMITER, limiter::CEILING.0, if up { -12.0 } else { -1.0 });
        }),
    ];
    for (what, change) in changes {
        let mut chain = Chain::new(&song(), 0.0, 0.0, RATE, 256);
        let sound = play(&mut chain, &mix, &[256], |chain, at| {
            // Each comes at another place in the wave.
            let (turn, rest) = (at / 256 / 37, at / 256 % 37);
            if turn > 0 && rest == 0 {
                change(chain, turn % 2 == 1);
            }
        });
        let steps = sound[0].windows(2).map(|pair| (pair[1] - pair[0]).abs());
        let step = steps.fold(0.0, f32::max);
        // Twice as loud, and a glide from nothing to all of that in 20 ms.
        let most = 2.0 * 0.25 * (TAU * hertz / f64::from(RATE) + 1.0 / 960.0);
        println!("{what}: {step:.5}, at most {most:.5}");
        assert!(f64::from(step) < most, "{what}: {step}");
        assert!(
            sound
                != play(
                    &mut Chain::new(&song(), 0.0, 0.0, RATE, 256),
                    &mix,
                    &[256],
                    |_, _| {}
                )
        );
    }
}

#[test]
fn a_point_at_0_db_can_be_heard_alone() {
    let mix = &part(&mixes()[0], 50_000);
    let mut chain = Chain::new(&song(), 0.0, 0.0, RATE, 256);
    let plain = play(&mut chain, mix, &[256], |_, _| {});
    chain.reset();
    chain.set(EQUALISER, equaliser::LISTEN.0, 2.0);
    let alone = play(&mut chain, mix, &[256], |_, _| {});
    let energy = |sound: &Sound| sound[0][20_000..].iter().map(|s| s * s).sum::<f32>();
    assert!(energy(&alone) < 0.5 * energy(&plain));
}

#[test]
fn after_a_reset_it_plays_as_if_new() {
    let mix = &part(&mixes()[2], 50_000);
    let song = busy();
    let new = || Chain::new(&song, -1.0, 2.0, RATE, 256);
    let mut chain = new();
    let first = play(&mut chain, mix, &[256], |_, _| {});
    chain.reset();
    assert!(bits(&play(&mut chain, mix, &[256], |_, _| {})) == bits(&first));
    // A change on the way counts at once.
    chain.set_trim(-4.0);
    chain.set(LIMITER, limiter::LOUDER.0, 5.0);
    chain.reset();
    let expected = play(
        &mut Chain::new(&song, -4.0, 5.0, RATE, 256),
        mix,
        &[256],
        |_, _| {},
    );
    assert!(bits(&play(&mut chain, mix, &[256], |_, _| {})) == bits(&expected));
}

#[test]
fn it_says_what_the_effects_do() {
    let mix = &part(&turned(&mixes()[0], 6.0), 100_000);
    let mut chain = Chain::new(&busy(), 0.0, 12.0, RATE, 256);
    assert!(chain.readings(EQUALISER).is_none() && chain.readings(9).is_none());
    let readings = [COMPRESSOR, LIMITER].map(|place| chain.readings(place).unwrap());
    for reading in &readings {
        reading.watch(true);
    }
    play(&mut chain, mix, &[256], |_, _| {});
    for reading in &readings {
        assert!(reading.take().down_db > 1.0);
    }
}

#[test]
fn an_effect_from_a_newer_version_is_passed_by() {
    let mix = &part(&mixes()[0], 50_000);
    let sound = |song: &Song| {
        let mut chain = Chain::new(song, 0.0, 6.0, RATE, 256);
        (
            play(&mut chain, mix, &[256], |_, _| {}),
            chain.latency_samples(),
        )
    };
    for place in 0..4 {
        // One that is there, but not in this place, is no different.
        for kind in ["freequency.from-the-future", EFFECTS[(place + 1) % 4], ""] {
            let (mut newer, mut without) = (busy(), busy());
            newer.effects[place].kind = kind.into();
            without.effects[place].on = false;
            assert!(sound(&newer) == sound(&without), "{place} {kind}");
        }
    }
}

#[test]
fn it_is_safe_on_the_audio_thread() {
    let mut random = Random(3);
    let controls: Vec<_> = EFFECTS
        .iter()
        .enumerate()
        .flat_map(|(place, kind)| {
            let descriptor = create(kind).unwrap().descriptor();
            let numbers = descriptor.parameters.iter().map(|parameter| {
                let (low, high) = match &parameter.kind {
                    ParameterKind::Number { min, max, .. } => (*min, *max),
                    ParameterKind::Switch { .. } => (0.0, 1.0),
                    ParameterKind::Choice { names, .. } => (0.0, names.len() as f32 - 1.0),
                };
                (place, parameter.id.0, low, high)
            });
            numbers.collect::<Vec<_>>()
        })
        .collect();
    let odd = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        0.0,
    ];
    let mut chain = Chain::new(&busy(), -2.0, 6.0, RATE, 256);
    let (mut left, mut right) = ([0.0; 600], [0.0; 600]);
    for block in 0..2_000 {
        for sample in left.iter_mut().chain(&mut right) {
            *sample = random.sample();
        }
        let choice = random.next() as usize;
        if block % 5 == 0 {
            left[choice % 600] = odd[choice % odd.len()];
        }
        let (place, control, low, high) = controls[choice % controls.len()];
        let value = low + (high - low) * (0.5 + 0.5 * random.sample());
        // 600 is longer than it was told.
        let length = [0, 1, 255, 256, 600][choice % 5];
        let before = HEAP_CALLS.get();
        chain.set(place, control, value);
        chain.set(choice % 7, random.next() % 100, odd[choice % odd.len()]);
        if block % 9 == 0 {
            chain.set_trim(-value.abs());
            chain.set_trim(odd[choice % odd.len()]);
        }
        chain.process(&mut left[..length], &mut right[..length]);
        if block % 50 == 0 {
            chain.reset();
        }
        assert_eq!(HEAP_CALLS.get() - before, 0);
        let all = left[..length].iter().chain(&right[..length]);
        assert!(
            all.clone().all(|sample| sample.is_finite()),
            "block {block}"
        );
    }
}
