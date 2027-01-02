//! Checks that finished songs are as loud as their aim, stay under their ceiling and keep
//! everything else as it was.
//!
//! To see the measurements:
//!
//! ```bash
//! cargo test -p fq-master --test finish -- --nocapture
//! ```

mod common;

use std::time::{Duration, Instant};

use common::{RATE, Random, Sound, bits, mixes, sides, song, turned};
use fq_devices::{compressor, equaliser, limiter, utility};
use fq_dsp::loudness::{Loudness, PeakFinder};
use fq_master::{
    Aim, COMPRESSOR, EQUALISER, Finished, LIMITER, Song, UTILITY, finish, finish_from, render,
};

/// How far a finished song may be from its aim, in LU.
const CLOSE: f32 = 0.2;

/// Turns a song neither up nor down.
const NOTHING: Finished = Finished {
    trim_db: 0.0,
    louder_db: 0.0,
    loudness: None,
    peak_db: 0.0,
    held_db: 0.0,
    reached: false,
    shaped_loudness: None,
};

fn finished(song: &Song, aim: Aim, mix: &Sound) -> (Finished, Sound) {
    let finished = finish(song, aim, sides(mix), RATE, &mut |_| true).unwrap();
    let sound = render(song, &finished, sides(mix), RATE, &mut |_| true).unwrap();
    (finished, sound)
}

fn loudness(sound: &Sound) -> Option<f32> {
    let mut loudness = Loudness::new(RATE as f32);
    loudness.add(&sound[0], &sound[1]);
    loudness.whole()
}

/// The highest peak, between the samples too, in dB.
fn peak_db(sound: &Sound) -> f32 {
    let mut finder = PeakFinder::new();
    let silence = [0.0; PeakFinder::DELAY];
    let left = sound[0].iter().chain(&silence);
    let right = sound[1].iter().chain(&silence);
    let peaks = left
        .zip(right)
        .map(|(left, right)| finder.next(*left, *right));
    20.0 * peaks.fold(0.0, f32::max).log10()
}

fn off(places: &[usize]) -> Song {
    let mut song = song();
    for &place in places {
        song.effects[place].on = false;
    }
    song
}

/// Left at its settings that change nothing, but on.
fn flat() -> Song {
    let mut song = song();
    song.effects[COMPRESSOR]
        .values
        .insert(compressor::STRENGTH.0, 1.0);
    song
}

fn noise(length: usize) -> Sound {
    let mut random = Random(7);
    [(); 2].map(|()| (0..length).map(|_| 0.1 * random.sample()).collect())
}

#[test]
fn each_song_reaches_each_aim_or_says_that_it_did_not() {
    let mut most_held = 0.0_f32;
    for (number, mix) in mixes().iter().enumerate() {
        for aim in Aim::ALL {
            let (finished, sound) = finished(&song(), aim, mix);
            let really = loudness(&sound).unwrap();
            let peak = peak_db(&sound);
            println!(
                "Song {number}, {aim:?}: {:.2} LUFS to {really:.2}, peak {peak:.2} dB, {finished:?}",
                loudness(mix).unwrap()
            );
            assert!((finished.loudness.unwrap() - really).abs() < 0.001);
            assert!((finished.peak_db - peak).abs() < 0.001, "{peak}");
            let away = (really - aim.loudness()).abs();
            assert_eq!(finished.reached, away <= CLOSE, "{away}");
            // All of these can be reached.
            assert!(finished.reached);
            assert!(peak <= -1.0, "{peak}");
            most_held = most_held.max(finished.held_db);
        }
    }
    assert!(
        most_held > 1.0,
        "the limiter had something to do: {most_held}"
    );
}

#[test]
fn a_song_can_be_quieter_or_louder_than_the_aim() {
    for (beside, expected) in [
        (-6.0, -6.0),
        (-2.5, -2.5),
        (3.0, 3.0),
        (-20.0, -6.0),
        (20.0, 3.0),
        (f32::NAN, 0.0),
    ] {
        let mut song = song();
        song.beside_db = beside;
        let (finished, sound) = finished(&song, Aim::Gentle, &mixes()[1]);
        let away = loudness(&sound).unwrap() - (-16.0 + expected);
        assert!(finished.reached && away.abs() <= CLOSE, "{beside}: {away}");
    }
}

#[test]
fn a_song_that_is_too_loud_is_only_turned_down() {
    let mix = turned(&mixes()[0], 6.0);
    let song = off(&[COMPRESSOR]);
    let own = loudness(&mix).unwrap();
    let mut quieter = song.clone();
    quieter.beside_db = -6.0;
    let (finished, sound) = finished(&quieter, Aim::Gentle, &mix);
    assert!(own > -22.0 && finished.reached, "{own}");
    assert_eq!((finished.louder_db, finished.held_db), (0.0, 0.0));
    assert!((finished.trim_db - (-22.0 - own)).abs() < 0.01);
    let by = 10_f32.powf(finished.trim_db / 20.0);
    for (now, before) in sound.iter().flatten().zip(mix.iter().flatten()) {
        assert!((now - before * by).abs() < 1e-6);
    }
}

#[test]
fn peaks_of_a_song_that_is_turned_down_still_stay_under_the_ceiling() {
    // One short peak, far above a quiet sound.
    let mut mix = noise(3 * RATE as usize);
    mix[0][70_000] = 30.0;
    let (finished, sound) = finished(&off(&[COMPRESSOR]), Aim::Gentle, &mix);
    assert!(finished.held_db > 3.0 && finished.reached, "{finished:?}");
    assert!(peak_db(&sound) <= -1.0);
}

#[test]
fn an_aim_out_of_reach_gets_as_close_as_it_can_and_says_so() {
    // The most that Louder can do.
    let quiet = turned(&mixes()[0], -40.0);
    let (finished, sound) = finished(&song(), Aim::Loud, &quiet);
    assert!(!finished.reached);
    assert_eq!((finished.trim_db, finished.louder_db), (0.0, 24.0));
    assert!((finished.loudness.unwrap() - loudness(&sound).unwrap()).abs() < 0.001);

    // A ceiling that leaves no room for it.
    let mut low = song();
    low.effects[LIMITER]
        .values
        .insert(limiter::CEILING.0, -12.0);
    low.beside_db = 3.0;
    let (finished, sound) = self::finished(&low, Aim::Loud, &mixes()[2]);
    assert!(!finished.reached, "{finished:?}");
    assert!(finished.loudness.unwrap() < -8.0 - CLOSE);
    assert!(peak_db(&sound) <= -12.0);
}

#[test]
fn without_the_limiter_a_song_keeps_its_own_loudness() {
    let mix = &mixes()[1];
    let (finished, sound) = finished(&off(&[LIMITER]), Aim::Loud, mix);
    assert_eq!((finished.trim_db, finished.louder_db), (0.0, 0.0));
    assert_eq!(finished.held_db, 0.0);
    assert!(!finished.reached);
    assert_eq!(finished.loudness, loudness(&sound));
    assert!((finished.peak_db - peak_db(&sound)).abs() < 0.001);
}

#[test]
fn a_silent_song_stays_silent() {
    for length in [0, 1, 1_000, 100_000] {
        let mix = [vec![0.0; length], vec![0.0; length]];
        let (finished, sound) = finished(&song(), Aim::Loud, &mix);
        assert_eq!(bits(&sound), bits(&mix));
        let expected = Finished {
            trim_db: 0.0,
            louder_db: 0.0,
            loudness: None,
            peak_db: f32::NEG_INFINITY,
            held_db: 0.0,
            reached: false,
            shaped_loudness: None,
        };
        assert_eq!(finished, expected, "{length}");
    }
}

#[test]
fn a_sound_too_short_to_measure_stays_as_loud_as_it_was() {
    let mix = noise(5_000);
    let (finished, sound) = finished(&off(&[COMPRESSOR]), Aim::Loud, &mix);
    assert_eq!((finished.loudness, finished.louder_db), (None, 0.0));
    assert_eq!(bits(&sound), bits(&mix));
}

#[test]
fn settings_that_change_nothing_change_no_bit() {
    let mut mix = turned(&mixes()[0], -12.0);
    // Numbers that sums like to change.
    mix[0][100] = -0.0;
    mix[1][200] = f32::from_bits(1);
    mix[1][300] = -1e-30;
    for song in [off(&[0, 1, 2, 3]), flat(), off(&[COMPRESSOR, LIMITER])] {
        let sound = render(&song, &NOTHING, sides(&mix), RATE, &mut |_| true).unwrap();
        assert!(bits(&sound) == bits(&mix));
    }
    // With everything off, whatever the aim is.
    let (_, sound) = finished(&off(&[0, 1, 2, 3]), Aim::Loud, &mix);
    assert!(bits(&sound) == bits(&mix));
}

#[test]
fn a_song_starts_and_ends_on_the_same_samples() {
    // Loud only in its first and last sample, where anything that moved or was cut off shows.
    let length = 20_000;
    let mut mix = [vec![0.0; length], vec![0.0; length]];
    for side in &mut mix {
        side[0] = 0.25;
        side[length - 1] = -0.5;
    }
    let sound = render(&flat(), &NOTHING, sides(&mix), RATE, &mut |_| true).unwrap();
    assert!(bits(&sound) == bits(&mix));
    // A peak at the very end counts too.
    let (finished, _) = self::finished(&off(&[0, 1, 2, 3]), Aim::Balanced, &mix);
    assert!(finished.peak_db > -6.1, "{finished:?}");
    for mix in mixes() {
        let (_, sound) = self::finished(&song(), Aim::Balanced, mix);
        assert_eq!(sound.each_ref().map(Vec::len), mix.each_ref().map(Vec::len));
    }
}

#[test]
fn each_effect_is_heard_unless_it_is_off() {
    let mix = &mixes()[0];
    let changes = [
        (EQUALISER, equaliser::gain(1), 6.0),
        (COMPRESSOR, compressor::STARTS_AT, -40.0),
        (UTILITY, utility::WIDTH, 0.0),
        (LIMITER, limiter::CEILING, -9.0),
    ];
    let sound = |song: &Song| bits(&finished(song, Aim::Balanced, mix).1);
    for (place, control, value) in changes {
        let mut changed = song();
        changed.effects[place].values.insert(control.0, value);
        assert!(sound(&changed) != sound(&song()), "{place} is heard");
        changed.effects[place].on = false;
        assert!(sound(&changed) == sound(&off(&[place])), "{place} is off");
    }
}

#[test]
fn what_is_only_for_listening_is_never_in_a_finished_song() {
    let mix = &mixes()[0];
    let mut listening = song();
    for (place, control) in [
        (EQUALISER, equaliser::LISTEN),
        (COMPRESSOR, compressor::LISTEN),
    ] {
        listening.effects[place].values.insert(control.0, 1.0);
    }
    let sound = |song: &Song| bits(&finished(song, Aim::Balanced, mix).1);
    assert!(sound(&listening) == sound(&song()));
}

#[test]
fn it_stops_soon_when_asked() {
    let long: Sound = mixes()[0].each_ref().map(|side| side.repeat(4));
    let mut longest = Duration::ZERO;
    for share in [0.0, 0.1, 0.3, 0.6] {
        let mut last = Instant::now();
        let mut before = 0.0;
        let mut asked = None;
        let finished = finish(&song(), Aim::Loud, sides(&long), RATE, &mut |done| {
            assert!((0.0..=1.0).contains(&done) && done >= before);
            before = done;
            assert!(asked.is_none(), "it went on after it was asked to stop");
            longest = longest.max(last.elapsed());
            last = Instant::now();
            if done >= share {
                asked = Some(Instant::now());
            }
            asked.is_none()
        });
        // It may need fewer goes than this share stands for.
        if let Some(asked) = asked {
            assert!(finished.is_none());
            longest = longest.max(asked.elapsed());
        }
    }
    println!("The longest time without a chance to stop: {longest:?}");
    assert!(longest < Duration::from_millis(100), "{longest:?}");
    let finished = finish(&song(), Aim::Loud, sides(&long), RATE, &mut |_| true).unwrap();
    let mut calls = 0;
    let sound = render(&song(), &finished, sides(&long), RATE, &mut |_| {
        calls += 1;
        calls < 10
    });
    assert!(sound.is_none() && calls == 10);
}

#[test]
fn it_works_at_other_sample_rates_and_with_sides_of_different_lengths() {
    let mix = &mixes()[2];
    for rate in [8_000, 44_100, 96_000, 192_000] {
        let uneven = [&mix[0][..], &mix[1][..400_000]];
        let finished = finish(&song(), Aim::Balanced, uneven, rate, &mut |_| true).unwrap();
        assert!(finished.reached, "{rate}: {finished:?}");
        let sound = render(&song(), &finished, uneven, rate, &mut |_| true).unwrap();
        assert_eq!(sound.each_ref().map(Vec::len), [400_000; 2]);
        assert!(peak_db(&sound) <= -1.0, "{rate}");
    }
}

/// How many times it looks at whether to carry on, which is how much it works.
fn work(song: &Song, mix: &Sound, last_time: Option<&Finished>) -> (Finished, usize) {
    let mut asked = 0;
    let finished = finish_from(song, Aim::Loud, sides(mix), RATE, last_time, &mut |_| {
        asked += 1;
        true
    });
    (finished.unwrap(), asked)
}

#[test]
fn starting_from_the_last_result_is_less_work_and_as_close() {
    let mix = &mixes()[0];
    let mut song = song();
    let (before, _) = work(&song, mix, None);
    song.beside_db = -0.5;
    let (anew, all) = work(&song, mix, None);
    let (again, less) = work(&song, mix, Some(&before));
    assert!(less < all, "{less} of {all}");
    assert!(anew.reached && again.reached);
    let off = again.loudness.unwrap() - (Aim::Loud.loudness() - 0.5);
    assert!(off.abs() <= CLOSE, "{off}");
}
