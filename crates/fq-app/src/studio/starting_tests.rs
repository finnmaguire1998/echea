//! What new tracks sound like: a little wide, with room left for the bass.

use std::collections::BTreeSet;

use fq_devices::{
    drum_kit,
    effect_presets::effect_presets,
    presets::{Category, KITS, PRESETS, STARTING},
    tone,
};
use fq_model::{
    Chain, Clip, ClipId, ClipTimes, Command, ControlId, Effect, Note, NoteId, PresetId, Song,
    Track, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start};

use super::{instrument::first_sound, tests::Test, *};
use crate::{rack, sound::instrument};

const RATE: u32 = 48_000;

/// A pitch, a start and a length in sixteenths, and a velocity.
type Notes = Vec<(u8, i64, i64, u8)>;

const ROOTS: [u8; 4] = [33, 29, 36, 31];
const CHORDS: [[u8; 4]; 4] = [
    [57, 60, 64, 69],
    [53, 57, 60, 65],
    [55, 60, 64, 67],
    [55, 59, 62, 67],
];

fn drums() -> Notes {
    let mut notes = Vec::new();
    for bar in 0..4 {
        let at = bar * 16;
        notes.extend([0, 6, 10].map(|s| (36, at + s, 1, 115)));
        notes.extend([4, 12].map(|s| (38, at + s, 1, 110)));
        notes.extend((0..14).step_by(2).map(|s| (42, at + s, 1, 90)));
        notes.push((46, at + 14, 1, 95));
    }
    notes
}

fn bass() -> Notes {
    let steps = [(0, 3, 0), (4, 2, 0), (6, 2, 12), (10, 3, 0), (14, 2, 7)];
    let bars = ROOTS.iter().enumerate();
    bars.flat_map(|(bar, root)| {
        steps.map(|(s, length, up)| (root + up, bar as i64 * 16 + s, length, 100))
    })
    .collect()
}

fn chords(stabs: bool) -> Notes {
    let mut notes = Vec::new();
    for (bar, chord) in CHORDS.iter().enumerate() {
        let at = bar as i64 * 16;
        for pitch in *chord {
            if stabs {
                notes.extend([0, 3, 6, 11].map(|s| (pitch, at + s, 2, 90)));
            } else {
                notes.push((pitch, at, 16, 85));
            }
        }
    }
    notes
}

fn lead() -> Notes {
    vec![
        (76, 0, 4, 95),
        (72, 4, 2, 85),
        (74, 6, 6, 100),
        (69, 13, 2, 80),
        (72, 16, 6, 95),
        (69, 22, 2, 80),
        (67, 24, 7, 90),
        (67, 32, 3, 90),
        (72, 35, 3, 95),
        (76, 38, 6, 110),
        (79, 45, 3, 95),
        (74, 48, 8, 100),
        (71, 58, 6, 85),
    ]
}

/// The four made-up songs on which the muddiness was first measured: the drums, bass, chords,
/// pad and tune of each.
const SONGS: [(f64, [&str; 5]); 4] = [
    (
        108.0,
        [
            "Plain Oak",
            "Rubber Step",
            "Clear Morning",
            "Long Shadow",
            "Paper Kite",
        ],
    ),
    (
        84.0,
        [
            "Slow Tide",
            "Deep Water",
            "Lamplight",
            "Turning Season",
            "Two Swallows",
        ],
    ),
    (
        124.0,
        [
            "Quick Step",
            "Paddle Boat",
            "Village Hall",
            "High Cloud",
            "Signal Flare",
        ],
    ),
    (
        108.0,
        [
            "Plain Oak",
            "Clear Morning",
            "Clear Morning",
            "Clear Morning",
            "Clear Morning",
        ],
    ),
];

/// Adds a track that plays these notes with this sound: as it was before, or as a new track
/// has it now.
fn add(song: &mut Song, sound: &str, notes: Notes, now: bool) -> TrackId {
    let clip = ClipId::new(song.new_clip_id().number());
    let first = song.new_note_id().number();
    let times = ClipTimes::new(0, bar_start(4));
    let notes = notes
        .into_iter()
        .map(|(pitch, start, length, velocity)| Note {
            pitch,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
            velocity,
        });
    let notes = (first..).map(NoteId::new).zip(notes);
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_clip(clip, Clip::new(times).with_notes(notes));
    let track = match KITS.iter().find(|kit| kit.name == sound) {
        Some(kit) if now => rack::new_rack(song, track, Some(kit.id)),
        Some(kit) => track
            .with_kind(drum_kit::ID)
            .with_sound(first_sound(drum_kit::ID, Some(kit.id))),
        None => {
            let preset = PRESETS.iter().find(|preset| preset.name == sound).unwrap();
            let id = match preset.name {
                "Clear Morning" if now => STARTING,
                _ => preset.id,
            };
            track.with_sound(first_sound(Track::SYNTH, Some(id)))
        }
    };
    let id = song.new_track_id();
    let add = Command::AddTrack(id, song.tracks().count(), Box::new(track));
    song.apply(add).unwrap();
    id
}

fn leave_room(song: &mut Song, track: TrackId) {
    let setting = effect_presets(tone::ID)
        .iter()
        .find(|setting| setting.name == "Leave room for the bass")
        .expect("Tone has this setting");
    let device = song.new_device_id();
    let effect = Box::new(Effect::new(tone::ID));
    song.apply(Command::AddEffect(Chain::Track(track), device, 0, effect))
        .unwrap();
    for (control, value) in setting.values {
        let set = Command::SetControl(device, ControlId(control.0), Some(*value));
        song.apply(set).unwrap();
    }
}

/// With `now`, with the sounds of new tracks. With `tone` too, with the new Tone setting on
/// the chords and the pad, which the app leaves to the user to add.
fn test_song(bpm: f64, sounds: [&str; 5], now: bool, tone: bool) -> Song {
    let mut song = Song::default();
    song.apply(Command::SetTempo(Tempo::new(bpm).unwrap()))
        .unwrap();
    let [kit, low, stabs, pad, tune] = sounds;
    add(&mut song, kit, drums(), now);
    add(&mut song, low, bass(), now);
    let stabs = add(&mut song, stabs, chords(true), now);
    let pad = add(&mut song, pad, chords(false), now);
    add(&mut song, tune, lead(), now);
    song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
    if tone {
        leave_room(&mut song, stabs);
        leave_room(&mut song, pad);
    }
    song
}

fn render(song: &Song) -> [Vec<f32>; 2] {
    let sound = fq_compiler::render_to_end(
        song,
        &fq_compiler::Sounds::default(),
        instrument,
        RATE,
        &mut |_| true,
    );
    let (left, right) = sound.unwrap().expect("nothing cancels it");
    [left, right]
}

/// A second-order filter, as in the audio equaliser cookbook.
fn filtered(input: &[f32], hertz: f64, low_pass: bool) -> Vec<f32> {
    let angle = std::f64::consts::TAU * hertz / f64::from(RATE);
    let (sin, cos) = angle.sin_cos();
    let alpha = sin * std::f64::consts::FRAC_1_SQRT_2;
    let side = if low_pass { 1.0 - cos } else { 1.0 + cos } / 2.0;
    let middle = if low_pass { 2.0 } else { -2.0 } * side;
    let [b0, b1, b2, a1, a2] =
        [side, middle, side, -2.0 * cos, 1.0 - alpha].map(|value| value / (1.0 + alpha));
    let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
    let output = input.iter().map(|sample| {
        let x = f64::from(*sample);
        let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        (x2, x1, y2, y1) = (x1, x, y1, y);
        y as f32
    });
    output.collect()
}

fn energy(side: &[f32]) -> f64 {
    side.iter().map(|sample| f64::from(*sample).powi(2)).sum()
}

fn db(ratio: f64) -> f64 {
    10.0 * ratio.log10()
}

/// How much level is lost when both speakers are added into one.
fn lost_in_mono([left, right]: &[Vec<f32>; 2]) -> f64 {
    let mono: Vec<_> = left.iter().zip(right).map(|(l, r)| (l + r) / 2.0).collect();
    db((energy(left) + energy(right)) / 2.0 / energy(&mono))
}

fn between_120_and_500([left, right]: &[Vec<f32>; 2]) -> f64 {
    let band = |side: &[f32]| {
        let high = filtered(&filtered(side, 120.0, false), 120.0, false);
        energy(&filtered(&filtered(&high, 500.0, true), 500.0, true))
    };
    band(left) + band(right)
}

/// How far the two speakers differ below 120 Hz, against what is there, in decibels.
fn apart_below_120([left, right]: &[Vec<f32>; 2]) -> f64 {
    let low = |side: Vec<f32>| filtered(&filtered(&side, 120.0, true), 120.0, true);
    let sum = low(left.iter().zip(right).map(|(l, r)| (l + r) / 2.0).collect());
    let apart = low(left.iter().zip(right).map(|(l, r)| (l - r) / 2.0).collect());
    db(energy(&apart) / energy(&sum))
}

#[test]
fn a_new_synth_track_starts_with_the_wide_sound() {
    let mut t = Test::wide();
    t.studio
        .run(ActionId::AddTrack(Track::SYNTH), false, &mut t.text);
    let (_, track) = t.studio.song().tracks().nth(1).unwrap();
    assert_eq!(track.instrument().1.preset(), Some(PresetId(STARTING.0)));
}

#[test]
fn a_new_song_starts_with_the_wide_sound_and_has_nothing_to_lose() {
    let song = crate::starter::blank();
    let (_, track) = song.tracks().next().unwrap();
    assert_eq!(track.instrument().1.preset(), Some(PresetId(STARTING.0)));
}

#[test]
fn a_new_drum_track_has_the_kick_and_snare_in_the_middle() {
    let mut t = Test::wide();
    t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut t.text);
    let (_, track) = t.studio.song().tracks().nth(1).unwrap();
    let places: Vec<_> = track
        .pads()
        .map(|(_, pad)| (pad.info().name.as_str(), pad.info().pan))
        .collect();
    let middle: BTreeSet<_> = places
        .iter()
        .filter(|(_, pan)| *pan == 0.0)
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(middle, BTreeSet::from(["Kick", "Snare"]), "{places:?}");
    assert!(places.iter().all(|(_, pan)| pan.abs() <= 0.5), "{places:?}");
}

#[test]
fn the_starting_sounds_are_wide_and_lose_little_in_mono() {
    let mut song = Song::default();
    add(&mut song, "Clear Morning", chords(false), true);
    add(&mut song, "Plain Oak", drums(), true);
    song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
    let sound = render(&song);
    let [left, right] = &sound;
    assert_ne!(left, right);
    let lost = lost_in_mono(&sound);
    println!("lost in mono: {lost:.2} dB");
    assert!(lost < 1.0, "{lost:.2} dB");
    // Wide enough to hear: what differs between the speakers is not lost in what is the same.
    assert!(lost > 0.08, "{lost:.2} dB");
}

#[test]
fn the_kick_stays_in_the_middle_below_120_hertz() {
    let mut song = Song::default();
    let kicks = (0..8).map(|beat| (36, beat * 4, 1, 115)).collect();
    add(&mut song, "Plain Oak", kicks, true);
    add(&mut song, "Rubber Step", bass(), true);
    song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
    let apart = apart_below_120(&render(&song));
    println!("below 120 Hz, the speakers differ by {apart:.1} dB");
    assert!(apart < -60.0, "{apart:.1} dB");
}

#[test]
fn the_four_test_songs_have_less_between_120_and_500_hertz() {
    for (number, (bpm, sounds)) in SONGS.into_iter().enumerate() {
        let [before, bare, after] = [(false, false), (true, false), (true, true)]
            .map(|(now, tone)| render(&test_song(bpm, sounds, now, tone)));
        let [was, alone, is] = [&before, &bare, &after].map(between_120_and_500);
        println!(
            "song {}, without the Tone setting: {:+.2} dB",
            number + 1,
            db(alone / was)
        );
        let share = |sound: &[Vec<f32>; 2], band: f64| {
            100.0 * band / (energy(&sound[0]) + energy(&sound[1]))
        };
        println!(
            "song {}: {:+.2} dB between 120 and 500 Hz; share {:.0}% to {:.0}%; in mono {:.2} dB",
            number + 1,
            db(is / was),
            share(&before, was),
            share(&after, is),
            lost_in_mono(&after),
        );
        assert!(is < was, "song {}", number + 1);
    }
}

/// At the same notes, as loud as each sound is. As a share of all that a sound is, the
/// starting sound's low end is near that of the middle bass sound on low notes, which is
/// printed too.
#[test]
fn the_starting_sound_has_less_low_end_than_the_bass_sounds() {
    // The energy below 120 Hz, and its share of all.
    let low_end = |name: &str, up: u8| {
        let mut song = Song::default();
        let (first, _) = song.tracks().next().unwrap();
        let notes = bass().into_iter();
        let notes = notes.map(|(pitch, at, length, hard)| (pitch + up, at, length, hard));
        add(&mut song, name, notes.collect(), false);
        song.apply(Command::RemoveTrack(first)).unwrap();
        let [left, right] = render(&song);
        let low = |side: &[f32]| energy(&filtered(&filtered(side, 120.0, true), 120.0, true));
        let low = low(&left) + low(&right);
        (low, low / (energy(&left) + energy(&right)))
    };
    let starting = PRESETS.iter().find(|preset| preset.id == STARTING).unwrap();
    // The bass's own notes, and one and two octaves up, where chords are.
    for up in [0, 12, 24] {
        let (low, share) = low_end(starting.name, up);
        let basses = PRESETS
            .iter()
            .filter(|preset| preset.category == Category::Bass)
            .map(|preset| low_end(preset.name, up));
        let (mut lows, mut shares): (Vec<_>, Vec<_>) = basses.unzip();
        lows.sort_by(f64::total_cmp);
        shares.sort_by(f64::total_cmp);
        let middle = lows.len() / 2;
        println!(
            "{up} semitones up: {:+.1} dB below 120 Hz against the middle bass sound; \
             share {:.0}%, bass {:.0}%",
            db(low / lows[middle]),
            100.0 * share,
            100.0 * shares[middle],
        );
        assert!(low < lows[middle], "{up} semitones up");
    }
}
