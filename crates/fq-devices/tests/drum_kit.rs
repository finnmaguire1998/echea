//! Checks the drum kit against its limits. To see the measurements:
//!
//! ```bash
//! cargo test --release -p fq-devices --test drum_kit -- --nocapture
//! ```

#[path = "../../fq-dsp/tests/common/mod.rs"]
mod common;

use common::{N, decibels, spectrum};
use fq_devices::drum::{Drum, DrumKind, Hit, Shape};
use fq_devices::drum_kit::{DrumKit, ID, PLACES, place_of};
use fq_devices::presets::KITS;
use fq_engine::device::{
    Curve, Device, DeviceEvent, DeviceKind, EventBuffer, NoteKey, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: f64 = 48_000.0;
/// How many samples a drum takes to fade when it is hit again, and when it is cut.
const HIT_FADE: usize = 144;
const CUT_FADE: usize = 240;

const FULL: Hit = Hit {
    velocity: 127,
    level_db: 0.0,
    semitones: 0.0,
    length: 1.0,
    shape: CLEAN,
    force: 0.0,
};

/// Every drum as it is.
const CLEAN: Shape = Shape {
    attack: 0.0,
    tone: 0.0,
    dirt: 0.0,
    own: 0.0,
};

/// The new controls by their last digit, with each end that differs from the default.
const ENDS: [(u32, f32); 7] = [
    (3, -100.0),
    (3, 100.0),
    (4, -100.0),
    (4, 100.0),
    (5, 100.0),
    (6, -100.0),
    (6, 100.0),
];

fn on(frame: usize, key: u32, pitch: u8, velocity: u8) -> TimedEvent {
    let key = NoteKey(key);
    let event = DeviceEvent::NoteOn {
        key,
        pitch,
        velocity,
    };
    TimedEvent { frame, event }
}

fn off(frame: usize, key: u32) -> TimedEvent {
    let event = DeviceEvent::NoteOff { key: NoteKey(key) };
    TimedEvent { frame, event }
}

fn set(frame: usize, id: u32, value: f32) -> TimedEvent {
    let id = ParameterId(id);
    let event = DeviceEvent::SetParameter { id, value };
    TimedEvent { frame, event }
}

/// The first control of a drum. The others follow it.
fn level_of(drum: usize) -> u32 {
    10 * (drum as u32 + 1)
}

fn ready(values: &[(ParameterId, f32)], rate: f64, block: usize) -> DrumKit {
    let mut kit = DrumKit::with_values(values);
    kit.prepare(&ProcessConfig {
        sample_rate: rate,
        max_frames: block,
    });
    kit
}

/// Both sides must be the same, so this returns only one.
fn process(kit: &mut DrumKit, frames: usize, events: &[TimedEvent]) -> Vec<f32> {
    // Old sound, which must be replaced.
    let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
    kit.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events,
        sent: &mut EventBuffer::new(16),
        transport: Transport {
            playing: false,
            bpm: 120.0,
            position: 0.0,
        },
    });
    assert!(left == right);
    left
}

/// Plays on, in blocks. Event frames count from the start of this sound.
fn go_on(kit: &mut DrumKit, block: usize, frames: usize, events: &[TimedEvent]) -> Vec<f32> {
    assert!(events.iter().all(|e| e.frame < frames));
    let mut sound = Vec::with_capacity(frames);
    while sound.len() < frames {
        let start = sound.len();
        let end = (start + block).min(frames);
        let due = events.iter().filter(|e| (start..end).contains(&e.frame));
        let due: Vec<_> = due
            .map(|e| TimedEvent {
                frame: e.frame - start,
                ..*e
            })
            .collect();
        sound.extend(process(kit, end - start, &due));
    }
    sound
}

/// Plays a new kit at 48 kHz.
fn play(
    values: &[(ParameterId, f32)],
    block: usize,
    frames: usize,
    events: &[TimedEvent],
) -> Vec<f32> {
    go_on(&mut ready(values, RATE, block), block, frames, events)
}

/// One drum by itself, for `frames` samples.
fn drum(kind: DrumKind, rate: f32, frames: usize, hit: Hit) -> Vec<f32> {
    let mut drum = Drum::new(kind, rate);
    drum.hit(hit);
    let mut sound = vec![0.0; frames];
    drum.add_to(&mut sound);
    sound
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

fn peak_db(sound: &[f32]) -> f64 {
    decibels(f64::from(peak(sound)))
}

/// How much of the energy is below a frequency, from 0 to 1.
fn energy_below(sound: &[f32], hertz: f64) -> f64 {
    let levels = spectrum(sound);
    let energy = |levels: &[f64]| levels.iter().map(|l| l * l).sum::<f64>();
    let end = (hertz * N as f64 / RATE) as usize;
    energy(&levels[..end]) / energy(&levels)
}

/// Makes the same random choices on every run.
struct Random(u32);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as usize % limit
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.below(10_001) as f32 / 10_000.0
    }

    /// Notes and controls at random times, in order. Most notes are drums.
    fn events(&mut self, count: usize, frames: usize) -> Vec<TimedEvent> {
        let mut times: Vec<_> = (0..count).map(|_| self.below(frames)).collect();
        times.sort_unstable();
        let mut events = Vec::new();
        for (i, frame) in times.into_iter().enumerate() {
            let first = level_of(self.below(6));
            events.push(match self.below(10) {
                0 => set(frame, first, self.between(-60.0, 6.0)),
                1 => set(frame, first + 1, self.between(-12.0, 12.0)),
                2 => set(frame, first + 2, self.between(25.0, 400.0)),
                3 => on(frame, i as u32, self.below(128) as u8, 100),
                4 => off(frame, self.below(i + 1) as u32),
                5 => set(frame, first + 5, self.between(0.0, 100.0)),
                6 => {
                    let control = [3, 4, 6][self.below(3)];
                    set(frame, first + control, self.between(-100.0, 100.0))
                }
                _ => {
                    let pitch = PLACES[self.below(6)].pitch;
                    on(frame, i as u32, pitch, self.below(128) as u8)
                }
            });
        }
        events
    }
}

/// Written out again on purpose. Changing one of these changes saved songs.
#[test]
fn notes_and_controls_are_permanent() {
    assert_eq!(ID, "freequency.drum-kit");
    let expected = [
        (DrumKind::Kick, 36, "Kick", 10, "Drop"),
        (DrumKind::Snare, 38, "Snare", 20, "Wires"),
        (DrumKind::Clap, 39, "Clap", 30, "Spread"),
        (DrumKind::ClosedHat, 42, "Closed hat", 40, "Metal"),
        (DrumKind::OpenHat, 46, "Open hat", 50, "Metal"),
        (DrumKind::Tom, 45, "Tom", 60, "Drop"),
    ];
    let places = PLACES.map(|place| (place.kind, place.pitch, place.name));
    assert_eq!(
        places,
        expected.map(|(kind, pitch, name, ..)| (kind, pitch, name))
    );

    let descriptor = DrumKit::new().descriptor();
    assert_eq!(descriptor.id, ID);
    assert_eq!(descriptor.name, "Drum kit");
    assert_eq!(descriptor.kind, DeviceKind::Instrument);
    let mut parameters = descriptor.parameters.iter();
    let mut check = |id, group: &str, name: &str, main, unit: &str, range, start, expected| {
        let parameter = parameters.next().expect("a control is missing");
        assert_eq!(parameter.id, ParameterId(id));
        assert_eq!((&*parameter.group, &*parameter.name), (group, name));
        assert_eq!(parameter.main, main, "{group} {name}");
        assert!(parameter.help.is_some(), "{group} {name}");
        let ParameterKind::Number {
            unit: found,
            min,
            max,
            default,
            curve,
            smoothing_ms,
        } = &parameter.kind
        else {
            panic!("{group} {name} is not a number");
        };
        assert_eq!((&**found, (*min, *max), *default), (unit, range, start));
        assert_eq!((*curve, *smoothing_ms), (expected, 0.0));
    };
    for (_, _, name, id, _) in expected {
        check(
            id,
            "Levels",
            name,
            true,
            "dB",
            (-60.0, 6.0),
            0.0,
            Curve::Linear,
        );
    }
    for (_, _, name, id, own) in expected {
        let semitones = (-12.0, 12.0);
        check(
            id + 1,
            name,
            "Pitch",
            false,
            "semitones",
            semitones,
            0.0,
            Curve::Linear,
        );
        let percent = (25.0, 400.0);
        check(
            id + 2,
            name,
            "Length",
            false,
            "%",
            percent,
            100.0,
            Curve::Exponential,
        );
        let both = (-100.0, 100.0);
        for (control, title, range) in [
            (3, "Attack", both),
            (4, "Tone", both),
            (5, "Dirt", (0.0, 100.0)),
            (6, own, both),
        ] {
            let id = id + control;
            check(id, name, title, false, "%", range, 0.0, Curve::Linear);
        }
    }
    assert!(parameters.next().is_none());
    assert_eq!(DrumKit::new().latency_samples(), 0);
}

#[test]
fn a_closed_hat_cuts_off_an_open_hat() {
    let (open, closed) = (46, 42);
    let both = play(
        &[],
        128,
        24_000,
        &[on(0, 1, open, 127), on(4_800, 2, closed, 127)],
    );
    let alone = play(&[], 128, 24_000, &[on(4_800, 2, closed, 127)]);
    assert!(both[4_799] != 0.0, "the open hat was still ringing");
    // 5 ms later, only the closed hat is left.
    let faded = 4_800 + CUT_FADE;
    assert!(both[faded..] == alone[faded..]);
    assert!(both[4_800..faded] != alone[4_800..faded]);
}

#[test]
fn a_cut_drum_fades_in_a_straight_line() {
    let whole = drum(DrumKind::OpenHat, 48_000.0, 2_000, FULL);
    let mut cut = vec![0.0; 2_000];
    let mut open = Drum::new(DrumKind::OpenHat, 48_000.0);
    open.hit(FULL);
    open.add_to(&mut cut[..1_000]);
    open.cut();
    assert_eq!(open.remaining(), CUT_FADE as u64);
    // Cutting it again must not start the fade again.
    open.add_to(&mut cut[1_000..1_100]);
    open.cut();
    assert_eq!(open.remaining(), CUT_FADE as u64 - 100);
    open.add_to(&mut cut[1_100..]);
    assert_eq!(open.remaining(), 0);
    for (i, (cut, whole)) in cut.iter().zip(whole).enumerate() {
        let left = CUT_FADE.saturating_sub(i.saturating_sub(1_000));
        assert_eq!(*cut, whole * (left as f32 / CUT_FADE as f32), "{i}");
    }
}

#[test]
fn no_other_drum_cuts_another() {
    for first in PLACES {
        for second in PLACES {
            let hats = (first.kind, second.kind) == (DrumKind::OpenHat, DrumKind::ClosedHat);
            if first.kind == second.kind || hats {
                continue;
            }
            let events = [on(0, 1, first.pitch, 100), on(1_000, 2, second.pitch, 100)];
            let both = play(&[], 128, 24_000, &events);
            let alone = events.map(|event| play(&[], 128, 24_000, &[event]));
            let mut sum = alone[0].iter().zip(&alone[1]).map(|(a, b)| a + b);
            assert!(peak(&both) > 0.01);
            assert!(both.iter().all(|s| Some(*s) == sum.next()));
        }
    }
}

#[test]
fn the_end_of_a_note_changes_nothing() {
    for place in PLACES {
        let short = play(&[], 128, 48_000, &[on(0, 1, place.pitch, 100), off(10, 1)]);
        let held = play(&[], 128, 48_000, &[on(0, 1, place.pitch, 100)]);
        assert!(peak(&short) > 0.01, "{} is silent", place.name);
        assert!(short == held, "{}", place.name);
    }
}

#[test]
fn only_the_six_notes_make_a_sound() {
    for pitch in 0..=u8::MAX {
        let sound = play(&[], 128, 512, &[on(0, 1, pitch, 127)]);
        let is_drum = PLACES.iter().any(|place| place.pitch == pitch);
        assert_eq!(peak(&sound) > 0.0, is_drum, "{pitch}");
    }
}

#[test]
fn controls_change_only_the_next_hit() {
    for (i, place) in PLACES.iter().enumerate() {
        let first = level_of(i);
        let hits = [on(0, 1, place.pitch, 127), on(48_000, 2, place.pitch, 127)];
        let plain = play(&[], 128, 96_000, &hits);
        let old = [(0, -12.0), (1, 5.0), (2, 50.0)];
        for (control, value) in old.into_iter().chain(ENDS) {
            let id = first + control;
            let events = [hits[0], set(500, id, value), hits[1]];
            let changed = play(&[], 128, 96_000, &events);
            assert!(changed[..48_000] == plain[..48_000], "{} {id}", place.name);
            assert!(changed[48_000..] != plain[48_000..], "{} {id}", place.name);
            let from_the_start = play(&[(ParameterId(id), value)], 128, 48_000, &hits[..1]);
            assert!(changed[48_000..] == from_the_start, "{} {id}", place.name);
        }
    }
}

#[test]
fn each_drum_has_its_own_controls() {
    for (i, place) in PLACES.iter().enumerate() {
        let plain = play(&[], 128, 24_000, &[on(0, 1, place.pitch, 127)]);
        let mut others = Vec::new();
        for first in (0..6).filter(|other| *other != i).map(level_of) {
            others.extend([(first, -20.0), (first + 1, 7.0), (first + 2, 30.0)]);
            others.extend([(first + 3, 50.0), (first + 4, -60.0)]);
            others.extend([(first + 5, 70.0), (first + 6, 80.0)]);
        }
        let others: Vec<_> = others
            .iter()
            .map(|(id, v)| (ParameterId(*id), *v))
            .collect();
        assert!(peak(&plain) > 0.01);
        assert!(play(&others, 128, 24_000, &[on(0, 1, place.pitch, 127)]) == plain);
    }
}

#[test]
fn soft_hits_are_quieter() {
    for place in PLACES {
        let full = play(&[], 128, 24_000, &[on(0, 1, place.pitch, 127)]);
        for (velocity, db) in [(80, -8.882), (40, -16.441), (1, -23.811)] {
            let soft = play(&[], 128, 24_000, &[on(0, 1, place.pitch, velocity)]);
            let difference = peak_db(&soft) - peak_db(&full);
            assert!(
                (difference - db).abs() < 0.01,
                "{}: {difference}",
                place.name
            );
        }
        let silent = play(&[], 128, 24_000, &[on(0, 1, place.pitch, 0)]);
        assert!(peak(&full) > 0.01 && peak(&silent) == 0.0);
    }
}

#[test]
fn level_changes_the_volume_and_can_silence_a_drum() {
    for (i, place) in PLACES.iter().enumerate() {
        let hit = [on(0, 1, place.pitch, 80)];
        let at = |db| play(&[(ParameterId(level_of(i)), db)], 128, 24_000, &hit);
        for db in [-59.0, -10.0, 6.0] {
            let difference = peak_db(&at(db)) - peak_db(&at(0.0));
            assert!((difference - f64::from(db)).abs() < 0.01, "{}", place.name);
        }
        assert!(peak(&at(-60.0)) == 0.0);
    }
}

#[test]
fn pitch_moves_the_whole_sound() {
    for place in PLACES {
        // Where half the energy is above, and half below.
        let middle = |semitones| {
            let sound = drum(place.kind, 48_000.0, N, Hit { semitones, ..FULL });
            let levels = spectrum(&sound);
            let half = levels.iter().map(|l| l * l).sum::<f64>() / 2.0;
            let mut sum = 0.0;
            let past = levels.iter().position(|l| {
                sum += l * l;
                sum > half
            });
            past.expect("there is sound") as f64 * RATE / N as f64
        };
        let [low, normal, high] = [-12.0, 0.0, 12.0].map(middle);
        println!("{}: {low:.0}, {normal:.0} and {high:.0} Hz", place.name);
        assert!(low < 0.65 * normal && normal < 0.8 * high, "{}", place.name);
    }
}

#[test]
fn a_hit_sounds_the_same_every_time_even_after_a_reset() {
    for place in PLACES {
        let hit = [on(0, 1, place.pitch, 90)];
        let mut kit = ready(&[], RATE, 128);
        let first = go_on(&mut kit, 128, 48_000, &hit);
        assert!(peak(&first) > 0.01);
        assert!(go_on(&mut kit, 128, 48_000, &hit) == first);
        go_on(&mut kit, 128, 1_000, &hit);
        kit.reset();
        assert!(
            peak(&process(&mut kit, 1_000, &[])) == 0.0,
            "reset silences it"
        );
        assert!(go_on(&mut kit, 128, 48_000, &hit) == first);
    }
}

/// How much of a sound is left, `after` samples into the fade of a second hit.
fn left_after_hit(after: usize) -> f32 {
    HIT_FADE.saturating_sub(after) as f32 / HIT_FADE as f32
}

#[test]
fn hitting_a_ringing_drum_again_fades_the_old_sound() {
    for place in PLACES {
        let hits = [on(0, 1, place.pitch, 127), on(1_000, 2, place.pitch, 60)];
        let both = play(&[], 128, 24_000, &hits);
        let alone = hits.map(|hit| play(&[], 128, 24_000, &[hit]));
        assert!(alone[0][1_000..1_100].iter().any(|s| *s != 0.0));
        for (i, both) in both.iter().enumerate() {
            let old = alone[0][i] * left_after_hit(i.saturating_sub(1_000));
            assert_eq!(*both, old + alone[1][i], "{} {i}", place.name);
        }
    }
}

#[test]
fn a_third_quick_hit_drops_the_oldest() {
    for place in PLACES {
        let times = [500, 550, 620];
        let hits = times.map(|time| on(time, time as u32, place.pitch, 127));
        let all = play(&[], 128, 2_000, &hits);
        let alone = hits.map(|hit| play(&[], 128, 2_000, &[hit]));
        assert!(peak(&all) > 0.01);
        for i in 620..2_000 {
            let old = alone[1][i] * left_after_hit(i - 620);
            assert_eq!(all[i], old + alone[2][i], "{} {i}", place.name);
        }
    }
}

/// Two notes on one sample are one hit, and not twice as loud.
#[test]
fn a_drum_that_has_not_sounded_yet_is_replaced() {
    for place in PLACES {
        let hits = [on(100, 1, place.pitch, 127), on(100, 2, place.pitch, 90)];
        let last = play(&[], 128, 24_000, &hits[1..]);
        assert!(peak(&last) > 0.01);
        assert!(play(&[], 128, 24_000, &hits) == last, "{}", place.name);
    }
}

#[test]
fn every_sound_ends_when_it_says() {
    for rate in [44_100.0, 48_000.0, 192_000.0] {
        for place in PLACES {
            for (length, own) in [
                (0.25, -1.0),
                (0.25, 1.0),
                (1.0, 0.0),
                (1.0, 1.0),
                (4.0, -1.0),
            ] {
                let mut drum = Drum::new(place.kind, rate);
                assert_eq!(drum.remaining(), 0);
                let shape = Shape { own, ..CLEAN };
                drum.hit(Hit {
                    length,
                    shape,
                    ..FULL
                });
                let remaining = drum.remaining() as usize;
                let mut sound = vec![0.0; remaining + 1_000];
                drum.add_to(&mut sound[..100]);
                assert_eq!(drum.remaining() as usize, remaining - 100);
                drum.add_to(&mut sound[100..]);
                assert_eq!(drum.remaining(), 0);
                assert!(peak(&sound[remaining..]) == 0.0, "{}", place.name);
                // And it is not much too long.
                assert!(peak(&sound[remaining - remaining / 50..]) > 0.0);
            }
        }
    }
}

#[test]
fn the_tail_covers_whatever_can_ring() {
    for length in [25.0, 100.0, 400.0] {
        let lengths: Vec<_> = (0..6)
            .map(|drum| (ParameterId(level_of(drum) + 2), length))
            .collect();
        let mut kit = ready(&lengths, RATE, 128);
        let samples = |kit: &DrumKit| match kit.tail() {
            Tail::Samples(tail) => tail as usize,
            Tail::Infinite => panic!("the sound never ends"),
        };
        // Kick and open hat are the longest, at 380 ms.
        let longest = (0.38 * RATE * f64::from(length) / 100.0) as usize;
        assert!(samples(&kit).abs_diff(longest) <= 1);
        let all: Vec<_> = PLACES
            .iter()
            .map(|place| on(0, 1, place.pitch, 127))
            .collect();
        assert!(peak(&process(&mut kit, 100, &all)) > 0.1);
        let tail = samples(&kit);
        go_on(&mut kit, 128, tail, &[]);
        assert!(peak(&process(&mut kit, 1_000, &[])) == 0.0);

        // A ringing drum keeps its length, so the tail must not shrink with the control.
        process(&mut kit, 100, &all);
        let short: Vec<_> = (0..6)
            .map(|drum| set(0, level_of(drum) + 2, 25.0))
            .collect();
        process(&mut kit, 0, &short);
        let tail = samples(&kit);
        assert!(tail >= longest - 101);
        go_on(&mut kit, 128, tail, &[]);
        assert!(peak(&process(&mut kit, 1_000, &[])) == 0.0);
    }
}

#[test]
fn the_block_size_changes_nothing() {
    let mut random = Random(1);
    let events = random.events(400, 96_000);
    let whole = play(&[], 96_000, 96_000, &events);
    assert!(peak(&whole) > 0.1);
    for block in [1, 7, 64, 1_000] {
        assert!(
            play(&[], block, 96_000, &events) == whole,
            "blocks of {block}"
        );
    }
}

#[test]
fn random_playing_stays_in_range() {
    let mut random = Random(2);
    let mut loudest = 0.0_f32;
    for rate in [44_100.0, 48_000.0, 88_200.0, 96_000.0, 192_000.0] {
        for _ in 0..10 {
            let mut kit = ready(&[], rate, 512);
            let frames = rate as usize / 2;
            let sound = go_on(&mut kit, 512, frames, &random.events(300, frames));
            assert!(sound.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
            loudest = loudest.max(peak(&sound));
        }
        // Everything as loud as it goes, again and again.
        let loud: Vec<_> = (0..6)
            .map(|drum| (ParameterId(level_of(drum)), 6.0))
            .collect();
        let mut kit = ready(&loud, rate, 512);
        let hits: Vec<_> = (0..60)
            .map(|i| on(i * 50, i as u32, PLACES[i % 6].pitch, 127))
            .collect();
        let sound = go_on(&mut kit, 512, 24_000, &hits);
        assert!(sound.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        loudest = loudest.max(peak(&sound));
    }
    assert!(loudest > 0.5, "{loudest}");
}

#[test]
fn bad_values_are_limited_or_ignored() {
    let hit = [on(0, 1, 36, 127)];
    let with = |id, value| play(&[(ParameterId(id), value)], 128, 24_000, &hit);
    let plain = play(&[], 128, 24_000, &hit);
    assert!(peak(&plain) > 0.01);
    for id in 10..=16 {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(with(id, value) == plain);
        }
    }
    for (id, wild, limit) in [
        (10, 99.0, 6.0),
        (11, 99.0, 12.0),
        (11, -99.0, -12.0),
        (12, 1e9, 400.0),
        (12, -1.0, 25.0),
        (13, 1e9, 100.0),
        (13, -1e9, -100.0),
        (14, 101.0, 100.0),
        (14, -101.0, -100.0),
        (15, 1e9, 100.0),
        (15, -1.0, 0.0),
        (16, 1e9, 100.0),
        (16, -1e9, -100.0),
    ] {
        assert!(with(id, wild) == with(id, limit), "{id}");
    }
    for id in [0, 1, 9, 17, 19, 63, 70, 1_000, u32::MAX] {
        assert!(with(id, 3.0) == plain, "there is no control {id}");
    }
    // `Drum` will also be used without a kit.
    for wild in [f32::NAN, f32::INFINITY, -1e30, 1e30] {
        let hit = Hit {
            velocity: 255,
            level_db: wild,
            semitones: wild,
            length: wild,
            shape: Shape {
                attack: wild,
                tone: wild,
                dirt: wild,
                own: wild,
            },
            force: 0.0,
        };
        for place in PLACES {
            let sound = drum(place.kind, 48_000.0, 24_000, hit);
            assert!(sound.iter().all(|s| s.is_finite()));
        }
    }
}

/// How many samples of each drum `drums.f32` holds, one drum after another.
const RECORDED: usize = 4_800;

/// The recording is from before the drums had Attack, Tone, Dirt and a control of their
/// own. Songs from then must still sound the same.
#[test]
fn the_drums_sound_as_they_were_recorded() {
    let (recorded, []) = include_bytes!("drums.f32").as_chunks() else {
        panic!("the recording holds whole samples");
    };
    let recorded: Vec<_> = recorded.iter().map(|b| f32::from_le_bytes(*b)).collect();
    assert_eq!(recorded.len(), PLACES.len() * RECORDED);
    for (place, recorded) in PLACES.iter().zip(recorded.chunks(RECORDED)) {
        let sound = play(&[], 128, RECORDED, &[on(0, 1, place.pitch, 127)]);
        assert!(peak(recorded) > 0.05, "{} is too quiet", place.name);
        // 120 dB below the peak. Sines differ very slightly between systems.
        let most = 1e-6 * peak(recorded);
        for (i, (now, then)) in sound.iter().zip(recorded).enumerate() {
            assert!(
                (now - then).abs() <= most,
                "{} {i}: {now} and {then}",
                place.name
            );
        }
    }
}

#[test]
fn each_drum_is_as_loud_as_planned() {
    let planned = [-10.5, -13.5, -15.5, -21.5, -22.5, -13.5];
    let mut wrong = Vec::new();
    for (place, planned) in PLACES.iter().zip(planned) {
        let sound = play(&[], 128, 48_000, &[on(0, 1, place.pitch, 127)]);
        let found = peak_db(&sound);
        println!("{}: peak {found:.2} dBFS, planned {planned}", place.name);
        if (found - planned).abs() > 1.0 {
            wrong.push(place.name);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn all_six_at_once_fit() {
    let all = [0, 1, 2, 3, 4, 5].map(|i| on(0, i as u32, PLACES[i].pitch, 127));
    let found = peak_db(&play(&[], 128, 48_000, &all));
    println!("All six at once: peak {found:.2} dBFS");
    assert!(found < -1.0 && found > -10.0);
}

#[test]
fn the_kick_is_low_and_the_hats_are_high() {
    let below = |kind, hertz| energy_below(&drum(kind, 48_000.0, N, FULL), hertz);
    let kick = below(DrumKind::Kick, 200.0);
    let closed = 1.0 - below(DrumKind::ClosedHat, 5_000.0);
    let open = 1.0 - below(DrumKind::OpenHat, 5_000.0);
    println!("Kick below 200 Hz: {:.1} %", kick * 100.0);
    println!("Closed hat above 5 kHz: {:.1} %", closed * 100.0);
    println!("Open hat above 5 kHz: {:.1} %", open * 100.0);
    assert!(kick >= 0.9 && closed >= 0.9 && open >= 0.9);
}

/// Noise has to be made louder at high sample rates, where more of it is too high to
/// hear. Without that, it would be 6 dB quieter at 192 kHz. The filters differ by up to
/// 1.3 dB, because their slopes near 20 kHz depend on the rate.
#[test]
fn the_sample_rate_does_not_change_the_loudness() {
    for place in PLACES {
        let power = |rate: f32| {
            // Short noise is louder or quieter by chance, so listen to long hits.
            let long = Hit {
                length: 4.0,
                ..FULL
            };
            let sound = drum(place.kind, rate, 2 * rate as usize, long);
            let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
            10.0 * (sum / f64::from(rate)).log10()
        };
        let normal = power(48_000.0);
        for rate in [44_100.0, 96_000.0, 192_000.0] {
            let difference = power(rate) - normal;
            println!("{} at {rate} Hz: {difference:+.2} dB", place.name);
            assert!(difference.abs() < 2.0, "{} at {rate}", place.name);
        }
    }
}

#[test]
fn every_control_belongs_to_one_drum() {
    let descriptor = DrumKit::new().descriptor();
    assert_eq!(descriptor.parameters.len(), 42);
    for parameter in &descriptor.parameters {
        let place = place_of(parameter.id).expect("it has a drum");
        let name = if parameter.main {
            &parameter.name
        } else {
            &parameter.group
        };
        assert_eq!(&**name, place.name);
    }
    let known: Vec<_> = descriptor.parameters.iter().map(|p| p.id).collect();
    for id in (0..200).chain([u32::MAX - 1, u32::MAX]).map(ParameterId) {
        assert_eq!(place_of(id).is_some(), known.contains(&id), "{id:?}");
    }
}

#[test]
fn the_tail_covers_the_widest_clap() {
    let wide = [(ParameterId(36), 100.0)];
    let only_clap: Vec<_> = (0..6)
        .map(|drum| (ParameterId(level_of(drum) + 2), 25.0))
        .chain(wide)
        .collect();
    // The other drums are at their shortest, so the clap may be the longest.
    let kit = ready(&only_clap, RATE, 128);
    let clap = ((0.033 * 2.5 + 0.2 * 0.25) * RATE) as u64;
    let Tail::Samples(tail) = kit.tail() else {
        panic!("the sound never ends");
    };
    assert!(tail.abs_diff(clap) <= 2, "{tail} and {clap}");
}

/// Turning a drum off must not change how another one sounds.
#[test]
fn a_closed_hat_that_is_off_still_cuts_the_open_hat() {
    let [closed, open] = [PLACES[3].pitch, PLACES[4].pitch];
    let off = [(ParameterId(level_of(3)), -60.0)];
    let both = play(
        &off,
        64,
        20_000,
        &[on(0, 1, open, 127), on(4_000, 2, closed, 1)],
    );
    let alone = play(&off, 64, 20_000, &[on(0, 1, open, 127)]);
    assert!(both[..4_000] == alone[..4_000]);
    assert_eq!(peak(&both[4_000 + CUT_FADE..]), 0.0);
    assert!(peak(&alone[4_000 + CUT_FADE..]) > 0.01, "it would ring on");
}

/// The same drum with one part of its shape changed.
fn shaped(kind: DrumKind, shape: Shape) -> Vec<f32> {
    drum(kind, 48_000.0, 48_000, Hit { shape, ..FULL })
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

/// Higher for a sound with more high frequencies in it.
fn brightness(sound: &[f32]) -> f64 {
    let steps: Vec<_> = sound.windows(2).map(|pair| pair[1] - pair[0]).collect();
    energy(&steps) / energy(sound)
}

#[test]
fn attack_makes_the_start_louder_or_softer() {
    for place in PLACES {
        // How much of the energy is in the first 10 ms.
        let start = |attack| {
            let sound = shaped(place.kind, Shape { attack, ..CLEAN });
            energy(&sound[..480]) / energy(&sound)
        };
        let [soft, normal, hard] = [-1.0, 0.0, 1.0].map(start);
        println!("{}: {soft:.3}, {normal:.3}, {hard:.3}", place.name);
        assert!(soft < 0.9 * normal && normal < hard, "{}", place.name);
    }
}

#[test]
fn tone_goes_from_dark_to_bright() {
    for place in PLACES {
        // Most of a kick or tom is one low note, so look at what is above it.
        let from = match place.kind {
            DrumKind::Kick | DrumKind::Tom => 400.0,
            DrumKind::Snare | DrumKind::Clap => 2_000.0,
            DrumKind::ClosedHat | DrumKind::OpenHat => 9_000.0,
            other => unreachable!("{other:?} is not in the kit"),
        };
        let above = |tone| {
            let shape = Shape { tone, ..CLEAN };
            let sound = drum(place.kind, 48_000.0, N, Hit { shape, ..FULL });
            10.0 * (1.0 - energy_below(&sound, from)).log10()
        };
        let steps = [-1.0, -0.5, 0.0, 0.5, 1.0].map(above);
        println!("{} above {from} Hz: {steps:.1?} dB", place.name);
        // Each half of the dial changes that by at least 2 dB.
        let [darkest, _, normal, _, brightest] = steps;
        assert!(steps.is_sorted_by(|a, b| a < b), "{}", place.name);
        assert!(darkest + 2.0 < normal, "{}", place.name);
        assert!(normal + 2.0 < brightest, "{}", place.name);
    }
}

#[test]
fn dirt_makes_a_drum_denser() {
    for place in PLACES {
        // Squashing brings the average closer to the peak.
        let at = |dirt| {
            let sound = shaped(place.kind, Shape { dirt, ..CLEAN });
            energy(&sound) / f64::from(peak(&sound)).powi(2)
        };
        let steps = [0.0, 0.25, 0.5, 0.75, 1.0].map(at);
        println!("{}: {steps:.0?}", place.name);
        assert!(steps.is_sorted_by(|a, b| a < b), "{}", place.name);
    }
}

/// So that no dial jumps when it leaves the middle.
#[test]
fn the_least_change_is_hardly_heard() {
    for place in PLACES {
        let plain = shaped(place.kind, CLEAN);
        for small in [1e-3, -1e-3, 1e-7, 1e-30] {
            for shape in [
                Shape {
                    attack: small,
                    ..CLEAN
                },
                Shape {
                    tone: small,
                    ..CLEAN
                },
                Shape {
                    dirt: small.abs(),
                    ..CLEAN
                },
                Shape {
                    own: small,
                    ..CLEAN
                },
            ] {
                // Spread moves the noise in time, so compare how much there is of it.
                let found = energy(&shaped(place.kind, shape)) / energy(&plain);
                assert!(
                    (0.98..1.02).contains(&found),
                    "{} {shape:?}: {found}",
                    place.name
                );
            }
        }
    }
}

#[test]
fn a_drum_without_drop_keeps_its_pitch() {
    for (kind, hertz) in [(DrumKind::Kick, 48.0), (DrumKind::Tom, 104.0)] {
        // Where it crosses zero upwards, from the end of the noise on.
        let periods = |own| {
            let sound = shaped(kind, Shape { own, ..CLEAN });
            let crossings: Vec<_> = (1_500..9_600)
                .filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0)
                .collect();
            let lengths = crossings.windows(2).map(|pair| pair[1] - pair[0]);
            lengths.collect::<Vec<_>>()
        };
        let own = (RATE / hertz) as usize;
        assert!(
            periods(-1.0).iter().all(|p| p.abs_diff(own) <= 1),
            "{kind:?}"
        );
        assert!(periods(0.0)[0] < own - 10, "{kind:?}");
    }
    let start = |own| brightness(&shaped(DrumKind::Kick, Shape { own, ..CLEAN }));
    assert!(start(1.0) > start(0.0));
}

#[test]
fn wires_go_from_the_drum_to_the_noise() {
    // The drum itself is below 700 Hz, and the noise above.
    let drum = |own| {
        energy_below(
            &drum(
                DrumKind::Snare,
                48_000.0,
                N,
                Hit {
                    shape: Shape { own, ..CLEAN },
                    ..FULL
                },
            ),
            700.0,
        )
    };
    let [most, normal, least] = [-1.0, 0.0, 1.0].map(drum);
    println!("Energy of the drum itself: {most:.3}, {normal:.3} and {least:.3}");
    assert!(most > 0.95 && (0.2..0.95).contains(&normal) && least < 0.1);
}

#[test]
fn spread_moves_the_hands_apart() {
    // The last hand lands 33 ms after the hit, and then falls for 200 ms.
    let lasts = |own| {
        let mut clap = Drum::new(DrumKind::Clap, 48_000.0);
        let shape = Shape { own, ..CLEAN };
        clap.hit(Hit { shape, ..FULL });
        clap.remaining() as f64 / RATE - 0.2
    };
    for (own, expected) in [(-1.0, 0.0132), (0.0, 0.033), (1.0, 0.0825)] {
        assert!(
            (lasts(own) - expected).abs() < 1e-4,
            "{own}: {}",
            lasts(own)
        );
    }
}

#[test]
fn metal_goes_from_noise_to_ringing() {
    for kind in [DrumKind::ClosedHat, DrumKind::OpenHat] {
        // A ring repeats itself exactly one second later, because every one of its notes
        // has a whole number of waves in a second. Noise does not. Neither may be cut
        // off, so this looks at which lines of the spectrum stand out.
        let peaks = |own| {
            let hit = Hit {
                length: 4.0,
                shape: Shape { own, ..CLEAN },
                ..FULL
            };
            let mut levels = spectrum(&drum(kind, 48_000.0, N, hit));
            let all = levels.iter().map(|l| l * l).sum::<f64>();
            levels.sort_by(|a, b| b.total_cmp(a));
            let most = levels.len() / 100;
            levels[..most].iter().map(|l| l * l).sum::<f64>() / all
        };
        let [noise, normal, metal] = [-1.0, 0.0, 1.0].map(peaks);
        println!("{kind:?}: {noise:.3}, {normal:.3}, {metal:.3}");
        assert!(noise < normal && normal < metal, "{kind:?}");
    }
}

#[test]
fn no_new_control_changes_the_loudness_much() {
    let mut wrong = Vec::new();
    for (i, place) in PLACES.iter().enumerate() {
        let hit = [on(0, 1, place.pitch, 127)];
        let plain = play(&[], 128, 48_000, &hit);
        for (control, value) in ENDS {
            let id = ParameterId(level_of(i) + control);
            let sound = play(&[(id, value)], 128, 48_000, &hit);
            let louder = peak_db(&sound) - peak_db(&plain);
            let power = 10.0 * (energy(&sound) / energy(&plain)).log10();
            println!(
                "{} {control} at {value}: peak {louder:+.1} dB, energy {power:+.1} dB",
                place.name
            );
            if louder > 6.0 || power.abs() > 5.0 {
                wrong.push((place.name, control, value));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Every control of one drum at an end or in the middle.
#[test]
fn every_corner_stays_in_range() {
    for rate in [44_100.0, 48_000.0, 192_000.0] {
        for place in PLACES {
            for corner in 0..3_i32.pow(5) {
                let at = |digit| (corner / 3_i32.pow(digit) % 3 - 1) as f32;
                let hit = Hit {
                    semitones: 12.0 * at(4),
                    shape: Shape {
                        attack: at(0),
                        tone: at(1),
                        dirt: (at(2) + 1.0) / 2.0,
                        own: at(3),
                    },
                    ..FULL
                };
                let sound = drum(place.kind, rate, 4_800, hit);
                let found = peak(&sound);
                assert!(
                    sound.iter().all(|s| s.is_finite()),
                    "{} {hit:?}",
                    place.name
                );
                assert!(
                    (0.001..2.0).contains(&found),
                    "{} {hit:?}: {found}",
                    place.name
                );
            }
        }
    }
}

/// Two bars at 120 BPM, with all six drums.
fn kit_beat() -> Vec<TimedEvent> {
    // A sixteenth is 6 000 samples.
    let mut hits = Vec::new();
    for bar in 0..2 {
        let mut add = |place: usize, step: usize, velocity| {
            hits.push((16 * bar + step, place, velocity));
        };
        for step in [0, 6, 10] {
            add(0, step, 118);
        }
        for step in [4, 12] {
            add(1, step, 112);
        }
        add(2, 12, 105);
        for step in (0..14).step_by(2) {
            add(3, step, if step % 4 == 0 { 110 } else { 85 });
        }
        add(4, 14, 100);
        add(5, 15, 110);
    }
    hits.sort_by_key(|hit| hit.0);
    let hits = hits.into_iter().enumerate();
    hits.map(|(i, (step, place, velocity))| {
        on(6_000 * step, i as u32, PLACES[place].pitch, velocity)
    })
    .collect()
}

/// Without what is below 150 Hz, which small speakers do not play. An eighth-order
/// Butterworth filter, so the edge is steep.
fn above_150(sound: &[f32]) -> Vec<f32> {
    let mut sound: Vec<f64> = sound.iter().map(|s| f64::from(*s)).collect();
    let turn = std::f64::consts::TAU * 150.0 / RATE;
    for stage in 0..4 {
        let angle = std::f64::consts::PI * f64::from(2 * stage + 1) / 16.0;
        let alpha = turn.sin() * angle.cos();
        let edge = (1.0 + turn.cos()) / 2.0;
        let (a0, a1, a2) = (1.0 + alpha, -2.0 * turn.cos(), 1.0 - alpha);
        let [mut x1, mut x2, mut y1, mut y2] = [0.0; 4];
        for sample in &mut sound {
            let x = *sample;
            let y = (edge * (x - 2.0 * x1 + x2) - a1 * y1 - a2 * y2) / a0;
            (x1, x2, y1, y2) = (x, x1, y, y1);
            *sample = y;
        }
    }
    sound.into_iter().map(|s| s as f32).collect()
}

#[test]
fn every_kit_fits_and_is_about_as_loud_as_the_first() {
    let beat = kit_beat();
    let measure = |values| {
        let sound = play(values, 256, 4 * 48_000, &beat);
        assert!(sound.iter().all(|s| s.is_finite()));
        (energy(&above_150(&sound)), peak_db(&sound), sound)
    };
    let (plain, ..) = measure(KITS[0].values);
    let mut sounds: Vec<Vec<f32>> = Vec::new();
    for kit in KITS {
        let (loudness, peak, sound) = measure(kit.values);
        let difference = 10.0 * (loudness / plain).log10();
        println!("{}: {difference:+.1} dB, peak {peak:.1} dBFS", kit.name);
        assert!(difference.abs() <= 3.0, "{}: {difference:.2} dB", kit.name);
        assert!(peak < -1.0, "{}: {peak:.2} dBFS", kit.name);
        assert!(!sounds.contains(&sound), "{} is not its own", kit.name);
        sounds.push(sound);
    }
}

#[test]
fn every_kit_ends_when_it_says() {
    for kit in KITS {
        let mut drums = ready(kit.values, RATE, 128);
        let hits: Vec<_> = (0..PLACES.len())
            .map(|i| on(0, i as u32, PLACES[i].pitch, 127))
            .collect();
        go_on(&mut drums, 128, 128, &hits);
        let Tail::Samples(tail) = drums.tail() else {
            panic!("the sound never ends");
        };
        go_on(&mut drums, 128, tail as usize, &[]);
        let after = go_on(&mut drums, 128, 4_800, &[]);
        assert_eq!(peak(&after), 0.0, "{}", kit.name);
    }
}
