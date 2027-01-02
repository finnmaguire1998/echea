use std::f32::consts::TAU;

use fq_compiler::{Sounds, render_offline};
use fq_devices::sound_track;
use fq_engine::sample::Side;
use fq_model::{LoopRange, Note, PadId, SoundClip, SoundFile, SoundTimes};
use fq_time::Tempo;

use super::*;
use crate::sound::instrument;

const RATE: u32 = 48_000;

fn file(name: &str, rate: u32, frames: u64) -> SoundFile {
    SoundFile {
        file: "0000000000000001.wav".into(),
        name: name.into(),
        sample_rate: rate,
        frames,
    }
}

fn whole(name: &str, rate: u32, frames: u64) -> Loop {
    Loop {
        sound: file(name, rate, frames),
        region: 0..frames,
    }
}

const LEVELS: Levels = Levels {
    volume_db: 0.0,
    pan: 0.0,
    sampler_db: 0.0,
    tune: 0.0,
    fine_tune: 0.0,
    fade_in: 0.0,
    fade_out: 0.0,
    effects: Vec::new(),
};

/// Tones and clicks that never repeat, so that a sample in the wrong place shows.
fn material(frames: usize, rate: u32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f32 / rate as f32;
            let tone = (TAU * 131.0 * t).sin() * 0.3 + (TAU * 3_517.0 * t).sin() * 0.2;
            let hit = (-((i % 11_000) as f32) / 900.0).exp();
            tone + hit * (TAU * 911.0 * t + t * t * 40.0).sin() * 0.4
        })
        .collect()
}

fn sounds(samples: Vec<f32>, rate: u32) -> Sounds {
    let mut sounds = Sounds::default();
    let data = sampler::prepare(rate, samples, None).expect("the sound is not empty");
    sounds.insert("0000000000000001.wav".into(), data);
    sounds
}

/// A song with nothing to hear in it, at this tempo.
fn song(bpm: f64) -> Song {
    let mut song = Song::default();
    let range = song.loop_range();
    let off = LoopRange { on: false, ..range };
    let tempo = Tempo::new(bpm).expect("a good tempo");
    for command in [Command::SetTempo(tempo), Command::SetLoop(off)] {
        song.apply(command).expect("a good edit");
    }
    song
}

fn apply(song: &mut Song, edits: Vec<Command>) {
    for command in edits {
        song.apply(command).expect("a good edit");
    }
}

/// The loop played by one note of one sampler.
fn as_it_was(bpm: f64, source: &Loop, at: i64) -> Song {
    let mut song = song(bpm);
    let (id, clip) = (song.new_track_id(), song.new_clip_id());
    let mut sound = Sound::default();
    sound
        .set_control(OWN_PITCH, Some(48.0))
        .expect("one control");
    let mut zone = Zone::whole(source.sound.clone());
    (zone.start, zone.end) = (source.region.start, source.region.end);
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(sampler::ID)
        .with_sound(sound)
        .with_zone(Some(zone))
        .with_clip(clip, Clip::new(ClipTimes::new(at, bar_start(8))));
    apply(&mut song, vec![Command::AddTrack(id, 0, Box::new(track))]);
    let note = Note {
        pitch: 48,
        start: 0,
        length: bar_start(4),
        velocity: 127,
    };
    let note_id = song.new_note_id();
    apply(&mut song, vec![Command::AddNote(clip, note_id, note)]);
    song
}

fn heard(song: &Song, sounds: &Sounds, out: u32, frames: usize) -> Vec<f32> {
    let (left, _) = render_offline(song, sounds, 0, instrument, out, 256, frames)
        .expect("the song can be rendered");
    left
}

/// How far below the sound the difference between the two is, in dB.
fn below(a: &[f32], b: &[f32]) -> f64 {
    let power = |samples: &mut dyn Iterator<Item = f64>| samples.map(|s| s * s).sum::<f64>();
    let sound = power(&mut a.iter().map(|&s| f64::from(s)));
    let difference = power(&mut a.iter().zip(b).map(|(&a, &b)| f64::from(a - b)));
    assert!(sound > 0.0, "the sound is silent");
    10.0 * (sound / difference.max(1e-30)).log10()
}

/// Renders the loop as it was and as pieces, and returns how far below it they differ.
fn difference(
    (bpm, rate, out): (f64, u32, u32),
    name: &str,
    seconds: f64,
    method: Method,
    region_from: u64,
) -> f64 {
    let frames = (seconds * f64::from(rate)) as u64;
    let source = Loop {
        sound: file(name, rate, region_from + frames + u64::from(rate)),
        region: region_from..region_from + frames,
    };
    let all = sounds(material(source.sound.frames as usize, rate), rate);
    let at = bar_start(1);
    let cuts = source.cuts(method, bpm);
    assert!(!cuts.is_empty());
    let mut sliced = song(bpm);
    let (edits, ..) = rack(&sliced, (&source, &cuts, false), at, &LEVELS).expect("it fits");
    apply(&mut sliced, edits);
    let length = (8.0 * f64::from(out)) as usize;
    let before = heard(&as_it_was(bpm, &source, at), &all, out, length);
    below(&before, &heard(&sliced, &all, out, length))
}

/// The limit: the difference is at least this far below the loop.
const LIMIT_DB: f64 = 60.0;

#[test]
fn straight_after_slicing_the_pieces_sound_as_the_loop_did() {
    let mut worst = f64::INFINITY;
    for (bpm, rate, out) in [
        (120.0, RATE, RATE),
        (93.7, RATE, RATE),
        (174.0, 44_100, RATE),
        (120.0, RATE, 44_100),
        (101.0, 44_100, 44_100),
        (128.0, 96_000, RATE),
    ] {
        for method in [Method::Beat, Method::QuarterBeat, Method::Equal(8)] {
            let difference = difference((bpm, rate, out), "Loop.wav", 4.0, method, 0);
            println!("{bpm} bpm, {rate} to {out}, {method:?}: {difference:.1} dB below");
            worst = worst.min(difference);
        }
    }
    assert!(worst >= LIMIT_DB, "only {worst:.1} dB below");
}

#[test]
fn part_of_a_file_is_sliced_as_it_sounds() {
    // The first piece fades in over its first 2 ms, as the whole part does.
    let difference = difference((120.0, RATE, RATE), "Loop.wav", 2.0, Method::Beat, 12_345);
    println!("part of a file: {difference:.1} dB below");
    assert!(difference >= LIMIT_DB, "only {difference:.1} dB below");
}

#[test]
fn the_name_of_a_loop_says_how_long_its_beats_are() {
    let named = whole("Break 90 bpm.wav", RATE, 128_000);
    assert_eq!(named.beat_frames(120.0), 32_000.0);
    // Without a tempo in the name, it is a whole number of bars, near the song's tempo.
    let plain = whole("Break.wav", RATE, 192_000);
    assert_eq!(plain.beat_frames(120.0), 24_000.0);
    assert_eq!(plain.beat_frames(70.0), 48_000.0);
    assert_eq!(plain.beat_frames(110.0), 24_000.0);
}

#[test]
fn cuts_are_at_each_beat_half_quarter_or_equal_part() {
    let one_bar = whole("Loop.wav", RATE, 96_000);
    assert_eq!(one_bar.cuts(Method::Beat, 120.0), [24_000, 48_000, 72_000]);
    assert_eq!(one_bar.cuts(Method::HalfBeat, 120.0).len(), 7);
    assert_eq!(one_bar.cuts(Method::QuarterBeat, 120.0).len(), 15);
    assert_eq!(
        one_bar.cuts(Method::Equal(4), 77.0),
        [24_000, 48_000, 72_000]
    );
    assert!(one_bar.cuts(Method::Hits, 120.0).is_empty());
    assert_eq!(one_bar.pieces(&[48_000]), [0..48_000, 48_000..96_000]);
}

#[test]
fn a_piece_starts_on_a_whole_sample_at_the_usual_rates() {
    let source = Loop {
        sound: file("Loop.wav", 44_100, 200_000),
        region: 1_000..180_000,
    };
    for cut in source.cuts(Method::Equal(16), 120.0) {
        assert_eq!((cut - 1_000) % 147, 0);
    }
}

#[test]
fn places_too_near_each_other_or_the_ends_are_dropped() {
    let source = whole("Loop.wav", RATE, 48_000);
    let places = [0, 100, 9_600, 10_000, 20_000, 47_900, 48_000, 90_000];
    assert_eq!(source.tidy(places), [9_600, 20_000]);
    // Out of order, and twice.
    assert_eq!(source.tidy([20_000, 9_600, 9_600]), [9_600, 20_000]);
}

#[test]
fn a_piece_stops_at_its_own_end_or_plays_on() {
    let source = whole("Loop.wav", RATE, 96_000);
    let own = source.zones(&[48_000], false, 1.0);
    // It goes 2 ms into the next piece, where it fades out.
    assert_eq!((own[0].start, own[0].end), (0, 48_096));
    assert_eq!((own[1].start, own[1].end), (48_000, 96_000));
    let on = source.zones(&[48_000], true, 1.0);
    assert_eq!((on[0].start, on[0].end), (0, 96_000));
    assert_eq!(other_end(&own[0]), Some(96_000));
    assert_eq!(other_end(&on[0]), Some(48_096));
    // The last piece has nothing to play on to.
    assert_eq!(other_end(&own[1]), None);
    // Nor is a whole sound a piece.
    assert_eq!(
        other_end(&Zone::whole(file("Loop.wav", RATE, 96_000))),
        None
    );
}

#[test]
fn a_rack_has_a_pad_and_a_note_for_each_piece_and_no_pad_cuts_another() {
    let source = whole("Break.wav", RATE, 96_000);
    let mut sliced = song(120.0);
    let cuts = source.cuts(Method::Beat, 120.0);
    let before = sliced.clone();
    let (edits, id, clip) =
        rack(&sliced, (&source, &cuts, false), 0, &LEVELS).expect("four pieces fit");
    apply(&mut sliced, edits);
    assert_eq!(before.tracks().count() + 1, sliced.tracks().count());
    let track = sliced.track(id).expect("the new track");
    assert_eq!(track.info().name, "Break");
    let names: Vec<_> = track.pads().map(|(_, p)| p.info().name.clone()).collect();
    assert_eq!(names, ["Break 1", "Break 2", "Break 3", "Break 4"]);
    assert!(track.pads().all(|(_, pad)| pad.info().cut_by.is_empty()));
    let ids: Vec<PadId> = track.pads().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 4);
    let clip = sliced.clip(clip).expect("the new clip");
    assert_eq!(clip.times(), ClipTimes::new(0, bar_start(1)));
    let beat = bar_start(1) / 4;
    let notes: Vec<_> = clip.notes().map(|(_, n)| (n.pitch, n.start)).collect();
    assert_eq!(notes, [(36, 0), (37, beat), (38, 2 * beat), (39, 3 * beat)]);
}

#[test]
fn more_pieces_than_pads_are_refused() {
    let source = whole("Loop.wav", RATE, 10 * 48_000);
    let cuts = source.cuts(Method::QuarterBeat, 200.0);
    assert!(cuts.len() >= MOST);
    let refused = rack(&song(200.0), (&source, &cuts, false), 0, &LEVELS);
    assert_eq!(refused.err(), Some(EditError::TooManyPads));
}

#[test]
fn cuts_placed_by_hand_stay_when_the_others_change() {
    let source = whole("Loop.wav", RATE, 96_000);
    let mut marks = Marks::default();
    marks.add(&source, 32_000);
    assert_eq!(
        marks.cuts(&source, &[24_000, 48_000]),
        [24_000, 32_000, 48_000]
    );
    assert_eq!(marks.cuts(&source, &[72_000]), [32_000, 72_000]);
    // One beside a hand-placed cut gives way to it.
    assert_eq!(marks.cuts(&source, &[32_800]), [32_000]);
    assert_eq!(marks.cuts(&source, &[]), [32_000]);
}

#[test]
fn a_cut_can_be_taken_away_or_moved() {
    let source = whole("Loop.wav", RATE, 96_000);
    let auto = [24_000, 48_000];
    let mut marks = Marks::default();
    marks.remove(24_000);
    assert_eq!(marks.cuts(&source, &auto), [48_000]);
    // It does not come back when it is found a little elsewhere.
    assert_eq!(marks.cuts(&source, &[24_480, 48_000]), [48_000]);
    marks.shift(&source, 48_000, 64_000);
    assert_eq!(marks.cuts(&source, &auto), [64_000]);
    marks.shift(&source, 64_000, 72_000);
    assert_eq!(marks.cuts(&source, &auto), [72_000]);
    marks.remove(72_000);
    assert!(marks.cuts(&source, &auto).is_empty());
    marks.forget_removed();
    assert_eq!(marks.cuts(&source, &auto), auto);
}

/// How far below the loop the pieces differ, with the loop's sampler set like this and the
/// pieces told to play on or not.
fn differs(levels: &Levels, play_on: bool) -> f64 {
    let source = whole("Loop.wav", RATE, 4 * u64::from(RATE));
    let all = sounds(material(source.sound.frames as usize, RATE), RATE);
    let at = bar_start(1);
    let cuts = source.cuts(Method::Beat, 120.0);
    let mut before = as_it_was(120.0, &source, at);
    let (_, track) = before.tracks().next().expect("the sampler's track");
    let device = track.instrument().0;
    let controls = [(2, levels.tune), (5, levels.fine_tune), (3, levels.fade_in)];
    let set = controls
        .map(|(control, value)| Command::SetControl(device, ControlId(control), Some(value)));
    apply(&mut before, set.to_vec());
    let mut sliced = song(120.0);
    let (edits, ..) = rack(&sliced, (&source, &cuts, play_on), at, levels).expect("it fits");
    apply(&mut sliced, edits);
    let length = 8 * RATE as usize;
    below(
        &heard(&before, &all, RATE, length),
        &heard(&sliced, &all, RATE, length),
    )
}

#[test]
fn a_tuned_and_faded_loop_sounds_the_same_in_pieces() {
    // An octave up, each piece still starts on a whole sample of the file.
    let octave = Levels {
        tune: 12.0,
        fade_in: 0.1,
        ..LEVELS
    };
    let difference = differs(&octave, false);
    println!("an octave up, faded in: {difference:.1} dB below");
    assert!(difference >= LIMIT_DB, "only {difference:.1} dB below");
    // Tuned by other amounts, a piece can start up to half a sample from where the whole
    // loop was, which shows in this sum but cannot be heard. Without the tuning on the
    // pads, the difference would be about as loud as the loop.
    let odd = Levels {
        tune: 3.0,
        fine_tune: 20.0,
        ..LEVELS
    };
    let difference = differs(&odd, false);
    println!("3.2 semitones up: {difference:.1} dB below");
    assert!(difference >= 15.0, "only {difference:.1} dB below");
}

#[test]
fn pieces_that_play_on_are_not_heard_on_top_of_each_other() {
    let difference = differs(&LEVELS, true);
    println!("playing on: {difference:.1} dB below");
    assert!(difference >= 20.0, "only {difference:.1} dB below");
}

/// How far below a clip of sound on the timeline its pieces differ.
fn differs_from_a_clip(bpm: f64, rate: u32, out: u32, from: u64) -> (f64, f64) {
    let frames = 2 * u64::from(rate);
    let source = Loop {
        sound: file("Loop.wav", rate, from + frames + u64::from(rate)),
        region: from..from + frames,
    };
    let samples = material(source.sound.frames as usize, rate);
    let mut all = sounds(samples.clone(), rate);
    let side = Side::Decimal(samples.into());
    let long = sound_track::prepare(rate, side, None).expect("the sound is not empty");
    all.insert_long(source.sound.file.clone(), long);
    let at = bar_start(1);

    let mut before = song(bpm);
    let (id, clip) = (before.new_track_id(), before.new_clip_id());
    let track = Track::new(before.new_track_info(), before.new_device_id()).with_kind(Track::SOUND);
    let new = SoundClip {
        sound: source.sound.clone(),
        times: SoundTimes {
            start: at,
            from,
            length: frames,
        },
    };
    apply(
        &mut before,
        vec![
            Command::AddTrack(id, 0, Box::new(track)),
            Command::AddSoundClip(id, clip, Box::new(new)),
        ],
    );

    let mut sliced = song(bpm);
    let cuts = source.cuts(Method::Beat, bpm);
    let (edits, ..) = rack(&sliced, (&source, &cuts, false), at, &LEVELS).expect("it fits");
    apply(&mut sliced, edits);
    let length = (6.0 * f64::from(out)) as usize;
    let (before, after) = (
        heard(&before, &all, out, length),
        heard(&sliced, &all, out, length),
    );
    // Without the first and last 5 ms. The timeline softens the two ends of a clip over
    // 3 ms, and the pads do so only where the loop is a part of its file, over 2 ms.
    let (bar, edge) = (2 * out as usize, out as usize / 200);
    let inside = bar + edge..bar + 2 * out as usize - edge;
    (
        below(&before, &after),
        below(&before[inside.clone()], &after[inside]),
    )
}

#[test]
fn the_pieces_of_a_clip_of_sound_sound_as_the_clip_did() {
    for (rate, out, from) in [
        (RATE, RATE, 0),
        (RATE, RATE, 12_345),
        (44_100, RATE, 0),
        (44_100, RATE, 12_345),
    ] {
        let (whole, inside) = differs_from_a_clip(120.0, rate, out, from);
        println!("clip, {rate} to {out}, from {from}: {whole:.1} dB, inside {inside:.1} dB");
        assert!(inside >= LIMIT_DB, "only {inside:.1} dB below");
    }
}
