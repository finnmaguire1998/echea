//! Checks how the synth sounds against its limits. To see the measurements:
//!
//! ```bash
//! cargo test --release -p fq-devices --test synth -- --nocapture --test-threads 1
//! ```

#[path = "../../fq-dsp/tests/common/mod.rs"]
mod common;

use std::f64::consts::TAU;

use common::{N, decibels, spectrum, warped};
use fq_devices::controls::*;
use fq_devices::presets::{PRESETS, Preset};
use fq_devices::synth::{NoteNow, Synth, heard};
use fq_dsp::filter::{Filter, FilterMode};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteControl, NoteKey, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::engine::Engine;
use fq_engine::plan::{GraphSpec, Node, NodeId, StereoMut, compile};
use fq_engine::player::{Pattern, PatternNote, Player, Sounding};
use fq_engine::scope::{KEPT_AT_FIRST, Scope};

type Values = Vec<(ParameterId, f32)>;

const RATE: f64 = 48_000.0;
const SINE: f32 = 0.0;
const SAW: f32 = 2.0;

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

fn set(frame: usize, id: ParameterId, value: f32) -> TimedEvent {
    let event = DeviceEvent::SetParameter { id, value };
    TimedEvent { frame, event }
}

fn bend(frame: usize, amount: f32) -> TimedEvent {
    let event = DeviceEvent::Bend { amount };
    TimedEvent { frame, event }
}

fn wheel(frame: usize, amount: f32) -> TimedEvent {
    let event = DeviceEvent::Wheel { amount };
    TimedEvent { frame, event }
}

/// Moves one note along a line of this many samples.
fn slide(
    frame: usize,
    key: u32,
    control: NoteControl,
    line: (f32, f32),
    samples: f32,
) -> TimedEvent {
    let event = DeviceEvent::MoveNote {
        key: NoteKey(key),
        control,
        from: line.0,
        to: line.1,
        samples,
    };
    TimedEvent { frame, event }
}

/// One control after the others. The last value for each control wins.
fn with(values: &[(ParameterId, f32)], more: &[(ParameterId, f32)]) -> Values {
    [values, more].concat()
}

fn ready(values: &[(ParameterId, f32)], rate: f64, block: usize) -> Synth {
    let mut synth = Synth::with_values(values);
    synth.prepare(&ProcessConfig {
        sample_rate: rate,
        max_frames: block,
    });
    synth
}

fn process(synth: &mut Synth, left: &mut [f32], right: &mut [f32], events: &[TimedEvent]) {
    // Old sound, which must be replaced.
    left.fill(9.0);
    right.fill(9.0);
    synth.process(ProcessContext {
        inputs: &[],
        output: StereoMut { left, right },
        events,
        sent: &mut EventBuffer::new(16),
        transport: Transport {
            playing: false,
            bpm: 120.0,
            position: 0.0,
        },
    });
}

/// Plays a new synth. Event frames count from the start of the sound.
/// If every key is up at the end, it also checks that the sound stops.
fn play(
    values: &[(ParameterId, f32)],
    rate: f64,
    block: usize,
    frames: usize,
    events: &[TimedEvent],
) -> (Vec<f32>, Vec<f32>) {
    assert!(events.iter().all(|e| e.frame < frames));
    let mut synth = ready(values, rate, block);
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    let mut start = 0;
    for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
        let end = start + left.len();
        let due = events.iter().filter(|e| (start..end).contains(&e.frame));
        let due: Vec<_> = due
            .map(|e| TimedEvent {
                frame: e.frame - start,
                ..*e
            })
            .collect();
        process(&mut synth, left, right, &due);
        start = end;
    }
    let count = |f: fn(&DeviceEvent) -> bool| events.iter().filter(|e| f(&e.event)).count();
    if count(|e| matches!(e, DeviceEvent::NoteOn { .. }))
        == count(|e| matches!(e, DeviceEvent::NoteOff { .. }))
    {
        assert_silent_after_tail(&mut synth);
    }
    (left, right)
}

fn assert_silent_after_tail(synth: &mut Synth) {
    let Tail::Samples(tail) = synth.tail() else {
        panic!("the sound never ends");
    };
    let (mut left, mut right) = ([0.0; 1_000], [0.0; 1_000]);
    for start in (0..tail as usize).step_by(1_000) {
        let frames = (tail as usize - start).min(1_000);
        process(synth, &mut left[..frames], &mut right[..frames], &[]);
    }
    process(synth, &mut left, &mut right, &[]);
    assert!(left.iter().chain(&right).all(|s| *s == 0.0), "it sticks");
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

fn power(sound: &[f32]) -> f64 {
    let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
    sum / sound.len() as f64
}

/// The loudest sound above 5 kHz, compared with the loudest of all. On a low sine,
/// only a click reaches that high.
fn click(sound: &[f32]) -> f64 {
    assert!(peak(sound) > 0.001, "there is nothing to hear");
    let mut filters = [Filter::new(48_000.0), Filter::new(48_000.0)];
    for filter in &mut filters {
        filter.set_mode(FilterMode::HighPass);
        filter.set(5_000.0, 0.707);
    }
    let high = |s: &f32| filters.iter_mut().fold(*s, |s, f| f.process(s));
    let high: Vec<f32> = sound.iter().map(high).collect();
    decibels(f64::from(peak(&high)) / f64::from(peak(sound)))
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

    /// Any control, and any value for it. Times and frequencies are spread evenly
    /// over octaves, so short times are as likely as long ones.
    fn control(&mut self) -> (ParameterId, f32) {
        let parameters = &Synth::new().descriptor().parameters;
        let parameter = &parameters[self.below(parameters.len())];
        (parameter.id, self.value(&parameter.kind))
    }

    fn value(&mut self, kind: &ParameterKind) -> f32 {
        match kind {
            ParameterKind::Number {
                min,
                max,
                curve: fq_engine::device::Curve::Exponential,
                ..
            } => min * (max / min).powf(self.between(0.0, 1.0)),
            ParameterKind::Number { min, max, .. } => self.between(*min, *max),
            ParameterKind::Switch { .. } => self.below(2) as f32,
            ParameterKind::Choice { names, .. } => self.below(names.len()) as f32,
        }
    }
}

/// Two waves that stay as they are, with nothing moving and an open filter.
fn plain(wave: f32) -> Values {
    vec![
        (WAVE_1, wave),
        (WAVE_2, wave),
        (CUTOFF, 20_000.0),
        (SHAPE_AMOUNT, 0.0),
        (FOLLOW_PITCH, 0.0),
        (VOLUME_SUSTAIN, 100.0),
        (TOUCH_BRIGHTNESS, 0.0),
    ]
}

/// The same with only the first tone.
fn one_tone(wave: f32) -> Values {
    with(&plain(wave), &[(LEVEL_2, -60.0)])
}

#[test]
fn the_block_size_changes_nothing() {
    let mut random = Random(1);
    for preset in PRESETS {
        let mut events = Vec::new();
        let mut down = Vec::new();
        for i in 0..150 {
            let frame = i * 300 + random.below(300);
            for _ in 0..random.below(4) {
                match random.below(7) {
                    0 if !down.is_empty() => {
                        events.push(off(frame, down.swap_remove(random.below(down.len()))));
                    }
                    5 | 6 if !down.is_empty() => {
                        let key = down[random.below(down.len())];
                        let control = NoteControl::ALL[random.below(3)];
                        let end = *control.values().end();
                        let mut value = || end * (random.below(201) as f32 / 100.0 - 1.0);
                        let line = (value(), value());
                        let samples = random.below(20_000) as f32 / 10.0;
                        events.push(slide(frame, key, control, line, samples));
                    }
                    3 => events.push(bend(frame, random.below(201) as f32 / 100.0 - 1.0)),
                    4 => events.push(wheel(frame, random.below(128) as f32 / 127.0)),
                    1 => {
                        let (id, value) = random.control();
                        events.push(set(frame, id, value));
                    }
                    _ => {
                        let key = events.len() as u32;
                        let velocity = random.below(128) as u8;
                        events.push(on(frame, key, 30 + random.below(60) as u8, velocity));
                        down.push(key);
                    }
                }
            }
        }
        events.extend(down.into_iter().map(|key| off(45_299, key)));
        let whole = play(preset.values, RATE, 45_300, 45_300, &events);
        // The random controls can turn the sound down, so listen without them.
        let notes = events.iter().copied();
        let notes = notes.filter(|e| {
            matches!(
                e.event,
                DeviceEvent::NoteOn { .. } | DeviceEvent::NoteOff { .. }
            )
        });
        let notes: Vec<_> = notes.collect();
        let plain = play(preset.values, RATE, 45_300, 45_300, &notes);
        assert!(peak(&plain.0) > 0.01, "{} is silent", preset.name);
        for block in [1, 7, 64, 1_000] {
            let parts = play(preset.values, RATE, block, 45_300, &events);
            assert!(parts == whole, "{}: blocks of {block}", preset.name);
        }
    }
}

#[test]
fn notes_do_not_click() {
    let sine = |i: usize| (TAU * 110.0 * i as f64 / RATE).sin();
    // A quarter of the way through a cycle, where the sine is at its peak.
    let end = 24_109;
    let fade_in = |i: usize| (i as f64 / 4_800.0).min(1.0);
    let cut: Vec<f32> = (0..48_000)
        .map(|i| {
            if i < end {
                (sine(i) * fade_in(i)) as f32
            } else {
                0.0
            }
        })
        .collect();
    println!("a sine cut off at its peak: {:.1} dB", click(&cut));
    assert!(click(&cut) > -20.0, "the measure works");

    let shortest = with(&plain(SINE), &[(VOLUME_ATTACK, 1.0), (VOLUME_RELEASE, 5.0)]);
    // 110 Hz repeats every 436.4 samples.
    let worst = (0..50).map(|place| {
        let end = 9_600 + place * 437 / 50;
        let events = [on(place * 16 / 50, 0, 45, 127), off(end, 0)];
        click(&play(&shortest, RATE, 128, 14_400, &events).0)
    });
    let worst = worst.fold(f64::MIN, f64::max);
    println!("notes starting and ending: {worst:.1} dB");
    assert!(worst <= -40.0, "{worst}");

    for notes in 17..=24 {
        let mut events: Vec<_> = (0..notes)
            .map(|i| on(i * 1_003, i as u32, 33 + i as u8, 127))
            .collect();
        events.extend((0..notes).map(|i| off(40_000 + i * 101, i as u32)));
        let click = click(&play(&shortest, RATE, 128, 48_000, &events).0);
        println!("{notes} notes: {click:.1} dB");
        assert!(click <= -40.0, "{notes} notes: {click}");
    }
}

#[test]
fn controls_do_not_click() {
    let sines = [(WAVE_1, SINE), (WAVE_2, SINE), (CUTOFF, 20_000.0)];
    let mut worst = (f64::MIN, String::new());
    for parameter in &Synth::new().descriptor().parameters {
        let (low, high) = match &parameter.kind {
            ParameterKind::Number { min, max, .. } => (*min, *max),
            ParameterKind::Switch { .. } => (0.0, 1.0),
            // Sine and triangle. The others are bright themselves.
            ParameterKind::Choice { .. } => (0.0, 1.0),
        };
        let id = parameter.id;
        let events = [
            on(0, 0, 45, 100),
            set(14_405, id, high),
            set(28_811, id, low),
            off(43_000, 0),
        ];
        // Waves 3 and 4 are there only for their own controls.
        let added = [
            (WAVE_3, SINE),
            (WAVE_3_STATE, WAVE_ON),
            (WAVE_4, SINE),
            (WAVE_4_STATE, WAVE_ON),
        ];
        let added = if id.0 >= 100 { &added[..] } else { &[] };
        let start = with(&with(&sines, added), &[(id, low)]);
        let (left, right) = play(&start, RATE, 128, 48_000, &events);
        let click = click(&left).max(click(&right));
        let name = format!("{}: {}", parameter.group, parameter.name);
        println!("{name}: {click:.1} dB");
        if click > worst.0 {
            worst = (click, name);
        }
    }
    assert!(worst.0 <= -40.0, "{worst:?}");
}

/// These only matter while something moves, or while several notes are held.
#[test]
fn movement_and_switches_do_not_click() {
    let sines = [(WAVE_1, SINE), (WAVE_2, SINE), (CUTOFF, 20_000.0)];
    let check = |name: &str, more: &[(ParameterId, f32)], events: &[TimedEvent]| {
        let (left, _) = play(&with(&sines, more), RATE, 128, 48_000, events);
        let click = click(&left);
        println!("{name}: {click:.1} dB");
        assert!(click <= -40.0, "{name}: {click}");
    };
    let note = [on(0, 0, 45, 100), off(47_000, 0)];
    for (wave, name) in ["Sine", "Triangle", "Falling", "Square"].iter().enumerate() {
        for speed in [5.0, 20.0] {
            for (what, id, most) in [("vibrato", VIBRATO, 200.0), ("wobble", WOBBLE, 4.0)] {
                let values = [(LFO_WAVE, wave as f32), (LFO_SPEED, speed), (id, most)];
                check(&format!("{name} {what} at {speed} Hz"), &values, &note);
            }
        }
    }
    // Low enough that no note of the chord is above 5 kHz.
    let mut chord: Vec<_> = (0..4).map(|i| on(0, i, 45 + 4 * i as u8, 100)).collect();
    chord.extend([set(14_405, ONE_NOTE, 1.0), set(28_811, ONE_NOTE, 0.0)]);
    chord.extend((0..4).map(|i| off(43_000 + i as usize, i)));
    check("One note at a time, with a chord", &[], &chord);
}

#[test]
fn the_tail_is_long_enough_when_keys_have_just_come_up() {
    let mut random = Random(3);
    for _ in 0..60 {
        let mut values = PRESETS[random.below(PRESETS.len())].values.to_vec();
        values.push((VOLUME_RELEASE, random.between(5.0, 400.0)));
        values.push((ONE_NOTE, random.below(2) as f32));
        let mut events: Vec<_> = (0..5)
            .map(|i| on(i * 700, i as u32, 40 + 7 * i as u8, 100))
            .collect();
        // Both change how long the notes last, just before they end.
        events.push(set(9_580, LENGTH, random.between(-100.0, 100.0)));
        events.push(set(9_585, VOLUME_RELEASE, random.between(5.0, 400.0)));
        events.extend((0..5).map(|i| off(9_590 + i, i as u32)));
        // `play` checks the tail.
        play(&values, RATE, 128, 9_600, &events);
    }
}

#[test]
fn a_note_that_faded_to_a_sustain_of_0_never_comes_back() {
    let values = with(
        &one_tone(SINE),
        &[
            (VOLUME_SUSTAIN, 0.0),
            (VOLUME_DECAY, 20.0),
            (VOLUME_RELEASE, 5.0),
        ],
    );
    // The lowest note is protected, so the one at 1,000 Hz is not.
    let mut events = vec![on(0, 0, 33, 127), on(0, 1, 83, 127)];
    events.extend((0..16).map(|i| on(4_800 + i * 100, 10 + i as u32, 60 + i as u8, 127)));
    events.extend((0..16).map(|i| off(9_600, 10 + i)));
    events.push(set(14_400, VOLUME_SUSTAIN, 100.0));
    let frames = 24_001 + N;
    events.extend([off(frames - 1, 0), off(frames - 1, 1)]);
    let (left, _) = play(&values, RATE, 128, frames, &events);
    assert_eq!(peak(&left[13_000..14_400]), 0.0);
    let spectrum = spectrum(&left[24_000..24_000 + N]);
    let around = |hertz: f64| {
        let place = (hertz * N as f64 / RATE) as usize;
        spectrum[place - 40..place + 40]
            .iter()
            .fold(0.0_f64, |a, b| a.max(*b))
    };
    assert!(around(55.0) > 100.0, "the lower note comes back");
    let stuck = decibels(around(987.8) / around(55.0));
    assert!(stuck < -60.0, "{stuck}");
}

/// A sample rate near `near` at which a note repeats an odd number of times in `N`
/// samples, so that its harmonics each land in exactly one place.
fn repeating(hertz: f64, near: f64) -> (f64, usize) {
    let times = hertz * N as f64 / near;
    let times = 2 * ((times - 1.0) / 2.0).round() as usize + 1;
    (hertz * N as f64 / times as f64, times)
}

/// The strongest place from 20 Hz to 20 kHz that is not a multiple of the note,
/// compared with the note.
fn false_tones(wave: f32, pitch: u8, near: f64) -> f64 {
    let hertz = 440.0 * 2_f64.powf((f64::from(pitch) - 69.0) / 12.0);
    let (rate, times) = repeating(hertz, near);
    let start = rate as usize / 2;
    let events = [on(0, 0, pitch, 127), off(start + N, 0)];
    let (left, _) = play(&one_tone(wave), rate, 512, start + N + 1, &events);
    let spectrum = spectrum(&left[start..start + N]);
    let place = |hertz: f64| (hertz * N as f64 / rate) as usize;
    let strongest = (place(20.0) + 1..=place(20_000.0))
        .filter(|b| b % times != 0)
        .fold(0.0_f64, |strongest, b| strongest.max(spectrum[b]));
    decibels(strongest / spectrum[times])
}

#[test]
fn there_are_no_false_tones_or_stray_noise() {
    for (name, wave, limit) in [("saw", SAW, -60.0), ("sine", SINE, -80.0)] {
        for rate in [48_000.0, 96_000.0] {
            for pitch in [33, 45, 57, 69, 81, 93] {
                let level = false_tones(wave, pitch, rate);
                println!("{name}, pitch {pitch}, {rate} Hz: {level:.1} dB");
                assert!(level <= limit, "{name}, {pitch}, {rate} Hz: {level}");
            }
        }
    }
}

#[test]
fn the_filter_follows_the_ideal_curve() {
    let (rate, times) = repeating(110.0, RATE);
    let start = rate as usize / 2;
    let harmonics = |cutoff: f32, resonance: f32| {
        let values = with(&one_tone(SAW), &[(CUTOFF, cutoff), (RESONANCE, resonance)]);
        let (left, _) = play(
            &values,
            rate,
            512,
            start + N + 1,
            &[on(0, 0, 45, 127), off(start + N, 0)],
        );
        spectrum(&left[start..start + N])
    };
    let ideal = |hertz: f64, cutoff: f64, q: f64| {
        let x = warped(hertz, rate) / warped(cutoff, rate);
        1.0 / (1.0 - x * x).hypot(x / q)
    };
    for resonance in [0.0_f32, 12.0] {
        let q = 0.707 * 10_f64.powf(f64::from(resonance) / 20.0);
        let open = harmonics(20_000.0, resonance);
        assert!(open[times] > 100.0, "there is nothing to hear");
        for cutoff in [200.0_f32, 1_000.0, 5_000.0] {
            let sound = harmonics(cutoff, resonance);
            let mut worst = 0.0_f64;
            for harmonic in 1..=90 {
                let hertz = 110.0 * f64::from(harmonic);
                let place = harmonic as usize * times;
                let expected = ideal(hertz, f64::from(cutoff), q) / ideal(hertz, 20_000.0, q);
                let found = sound[place] / open[place];
                worst = worst.max(decibels(found / expected).abs());
            }
            println!("{cutoff} Hz, resonance {resonance} dB: within {worst:.3} dB");
            assert!(worst <= 1.0, "{cutoff} Hz, {resonance} dB: {worst}");
        }
    }
}

#[test]
fn random_playing_stays_in_range() {
    const BLOCK: usize = 256;
    let mut random = Random(7);
    let mut synth = ready(&[], RATE, BLOCK);
    let mut down = Vec::new();
    let mut loudest = 0.0_f32;
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    for key in 0..10_000 {
        let mut events = Vec::new();
        for _ in 0..4 {
            let (id, value) = random.control();
            events.push(set(0, id, value));
        }
        let frame = random.below(BLOCK);
        events.push(on(
            frame,
            key,
            random.below(128) as u8,
            random.below(128) as u8,
        ));
        down.push(key);
        while down.len() > random.below(30) {
            events.push(off(frame, down.swap_remove(random.below(down.len()))));
        }
        process(&mut synth, &mut left, &mut right, &events);
        assert!(left.iter().chain(&right).all(|s| s.is_finite()));
        loudest = loudest.max(peak(&left)).max(peak(&right));
    }
    println!("loudest: {loudest}");
    assert!((0.1..=1.0).contains(&loudest));
    let events: Vec<_> = down.into_iter().map(|key| off(0, key)).collect();
    process(&mut synth, &mut left, &mut right, &events);
    assert_silent_after_tail(&mut synth);
}

#[test]
fn the_ceiling_holds_when_everything_is_loud() {
    let values = [
        (LEVEL_2, 0.0),
        (WAVE_1, 3.0),
        (WAVE_2, 3.0),
        (RESONANCE, 24.0),
        (VOLUME_SUSTAIN, 100.0),
        (OUTPUT_LEVEL, 6.0),
    ];
    let events: Vec<_> = (0..16).map(|i| on(0, i, 40 + i as u8, 127)).collect();
    let (left, right) = play(&values, RATE, 128, 48_000, &events);
    let loudest = peak(&left).max(peak(&right));
    println!("loudest: {loudest}");
    assert!((0.5..=1.0).contains(&loudest), "{loudest}");
}

/// Both tones silent, or one, with every dial at either end.
#[test]
fn nothing_divides_by_zero() {
    let dials = [BRIGHTNESS, SOFTNESS, LENGTH, MOVEMENT, THICKNESS, WIDTH];
    for ends in 0..1 << dials.len() {
        for (first, second) in [(-60.0, -60.0), (-60.0, 0.0), (0.0, -60.0)] {
            let mut values = vec![(LEVEL_1, first), (LEVEL_2, second)];
            for (i, dial) in dials.iter().enumerate() {
                let end = if ends >> i & 1 == 1 { 100.0 } else { -100.0 };
                values.push((*dial, end));
            }
            let events = [on(0, 0, 57, 100), off(1_000, 0)];
            let mut synth = ready(&values, RATE, 2_000);
            let (mut left, mut right) = ([0.0; 2_000], [0.0; 2_000]);
            process(&mut synth, &mut left, &mut right, &events);
            assert!(left.iter().chain(&right).all(|s| s.abs() <= 1.0));
            if first == 0.0 {
                assert!(peak(&left) > 0.0);
            }
        }
    }
}

#[test]
fn notes_start_at_once() {
    assert_eq!(Synth::new().latency_samples(), 0);
    for start in [0, 1, 15, 16, 1_000] {
        let events = [on(start, 0, 69, 127)];
        let (left, _) = play(&plain(SINE), RATE, 128, 2_000, &events);
        let first = left.iter().position(|s| *s != 0.0).expect("it plays");
        assert!((start..=start + 2).contains(&first), "{start}: {first}");
    }
}

#[test]
fn the_sound_stays_in_the_middle() {
    for level in [0.0, -6.0, -12.0] {
        let values = with(&plain(SAW), &[(SPREAD, 100.0), (LEVEL_2, level)]);
        let (left, right) = play(
            &values,
            RATE,
            128,
            96_000,
            &[on(0, 0, 69, 127), off(95_999, 0)],
        );
        let lean = 10.0 * (power(&left) / power(&right)).log10();
        println!("second tone at {level} dB: left is {lean:.2} dB louder");
        assert!(lean.abs() <= 1.0, "{level}: {lean}");
    }
}

/// The left and then the right, to compare both sides.
fn both(sound: (Vec<f32>, Vec<f32>)) -> Vec<f32> {
    [sound.0, sound.1].concat()
}

/// A3 for 1 second, in 2.5 seconds.
fn held(values: &[(ParameterId, f32)]) -> (Vec<f32>, Vec<f32>) {
    let events = [on(0, 0, 57, 100), off(48_000, 0)];
    play(values, RATE, 128, 120_000, &events)
}

/// The power in each third of an octave from 100 Hz to 16 kHz, in 50 ms pieces.
fn pieces(sound: &[f32]) -> Vec<f64> {
    const SIZE: usize = 4_096;
    let mut powers = Vec::new();
    for piece in sound.chunks(2_400) {
        let window = |i: usize| 0.5 - 0.5 * (TAU * i as f64 / piece.len() as f64).cos();
        let mut wave = vec![(0.0, 0.0); SIZE];
        for (i, s) in piece.iter().enumerate() {
            wave[i].0 = f64::from(*s) * window(i);
        }
        let wave = transform(&wave);
        for band in 0..=22 {
            let middle = 100.0 * 2_f64.powf(f64::from(band) / 3.0);
            let place = |hertz: f64| (hertz * SIZE as f64 / RATE).round() as usize;
            let band = place(middle / 2_f64.powf(1.0 / 6.0))..place(middle * 2_f64.powf(1.0 / 6.0));
            powers.push(wave[band].iter().map(|(r, i)| r * r + i * i).sum());
        }
    }
    powers
}

/// `spectrum` for shorter sounds, whose length is a power of two.
fn transform(wave: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let size = wave.len();
    let turns: Vec<(f64, f64)> = (0..size / 2)
        .map(|i| (-TAU * i as f64 / size as f64).sin_cos())
        .collect();
    // Each round joins pairs of shorter results, until there is only one.
    let (mut from, mut to) = (wave.to_vec(), vec![(0.0, 0.0); size]);
    let mut groups = size / 2;
    while groups > 0 {
        for i in 0..size / 2 {
            let (group, place) = (i % groups, i - i % groups);
            let (sin, cos) = turns[place];
            let (even, odd) = (from[2 * place + group], from[2 * place + group + groups]);
            let turned = (odd.0 * cos - odd.1 * sin, odd.0 * sin + odd.1 * cos);
            to[i] = (even.0 + turned.0, even.1 + turned.1);
            to[i + size / 2] = (even.0 - turned.0, even.1 - turned.1);
        }
        std::mem::swap(&mut from, &mut to);
        groups /= 2;
    }
    from
}

#[test]
fn the_shorter_transform_is_right() {
    let wave: Vec<(f64, f64)> = (0..64).map(|i| (f64::from(i * i % 23), 0.0)).collect();
    for (b, found) in transform(&wave).iter().enumerate() {
        let turn = |i: usize| (-TAU * (b * i) as f64 / 64.0).sin_cos();
        let sum = |part: fn((f64, f64)) -> f64| -> f64 {
            wave.iter()
                .enumerate()
                .map(|(i, w)| w.0 * part(turn(i)))
                .sum()
        };
        let (re, im) = (sum(|(_, cos)| cos), sum(|(sin, _)| sin));
        assert!((found.0 - re).abs() < 1e-9 && (found.1 - im).abs() < 1e-9);
    }
}

/// How different two sounds are, in dB. Anything 60 dB below the loudest counts as
/// silence.
fn difference(a: &[f32], b: &[f32]) -> f64 {
    let (a, b) = (pieces(a), pieces(b));
    let loudest = a.iter().chain(&b).fold(0.0_f64, |l, p| l.max(*p));
    let silence = loudest * 1e-6;
    let heard = a.iter().zip(&b).filter(|(a, b)| a.max(**b) > silence);
    let sizes: Vec<f64> = heard
        .map(|(a, b)| 10.0 * (a.max(silence) / b.max(silence)).log10().abs())
        .collect();
    sizes.iter().sum::<f64>() / sizes.len() as f64
}

#[test]
fn every_dial_can_be_heard() {
    let check = |preset: &Preset| {
        for (name, dial) in [
            ("Brightness", BRIGHTNESS),
            ("Softness", SOFTNESS),
            ("Length", LENGTH),
            ("Movement", MOVEMENT),
            ("Thickness", THICKNESS),
        ] {
            // Without the filter there is nothing for the first to turn, and only a slight
            // waver of the pitch for the other. Neither has a widget.
            if [BRIGHTNESS, MOVEMENT].contains(&dial)
                && preset.values.contains(&(FILTER_PANEL, PANEL_REMOVED))
            {
                continue;
            }
            let end = |value| both(held(&with(preset.values, &[(dial, value)])));
            let difference = difference(&end(-100.0), &end(100.0));
            println!("{}, {name}: {difference:.2} dB", preset.name);
            assert!(difference >= 2.0, "{}, {name}: {difference}", preset.name);
        }
    };
    // Side by side, because this is the slowest test.
    std::thread::scope(|scope| {
        for preset in PRESETS {
            scope.spawn(move || check(preset));
        }
    });
}

#[test]
fn the_width_dial_spreads_the_sound() {
    for preset in PRESETS {
        let at = |value| held(&with(preset.values, &[(WIDTH, value)]));
        let (left, right) = at(-100.0);
        assert!(left == right, "{} is not in the middle", preset.name);
        let (left, right) = at(100.0);
        let mix = |sign: f32| {
            let mix = left.iter().zip(&right).map(|(l, r)| l + sign * r);
            power(&mix.collect::<Vec<_>>())
        };
        let side = 10.0 * (mix(-1.0) / mix(1.0)).log10();
        println!("{}: sides at {side:.1} dB", preset.name);
        assert!(side >= -20.0, "{}: {side}", preset.name);
    }
}

/// How often a sine rises through 0 each second, from the first time to the last.
fn pitch_of(sound: &[f32]) -> f64 {
    let rises: Vec<f64> = (1..sound.len())
        .filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0)
        .map(|i| i as f64 - f64::from(sound[i] / (sound[i] - sound[i - 1])))
        .collect();
    RATE * (rises.len() - 1) as f64 / (rises[rises.len() - 1] - rises[0])
}

#[test]
fn one_note_at_a_time_glides_in_the_set_time() {
    let values = with(&one_tone(SINE), &[(ONE_NOTE, 1.0), (GLIDE, 500.0)]);
    for (from, to) in [(57, 69), (57, 81), (69, 57)] {
        let hertz = |pitch: f64| 440.0 * 2_f64.powf((pitch - 69.0) / 12.0);
        let events = [on(0, 0, from, 127), on(24_000, 1, to, 127)];
        let (left, _) = play(&values, RATE, 128, 72_000, &events);
        let middle = hertz(f64::from(from + to) / 2.0);
        for (frames, expected) in [
            (12_000..22_000, hertz(f64::from(from))),
            // Halfway, in a straight line in semitones.
            (35_000..37_000, middle),
            (48_100..58_000, hertz(f64::from(to))),
        ] {
            let found = pitch_of(&left[frames]);
            assert!((found / expected - 1.0).abs() < 0.01, "{found} {expected}");
        }
    }
    // It does not glide in the ordinary mode.
    let events = [on(0, 0, 57, 127), off(1_000, 0), on(24_000, 1, 69, 127)];
    let poly = with(&one_tone(SINE), &[(ALWAYS_GLIDE, 1.0), (GLIDE, 500.0)]);
    let (left, _) = play(&poly, RATE, 128, 48_000, &events);
    assert!((pitch_of(&left[24_100..30_000]) / 440.0 - 1.0).abs() < 0.001);
}

#[test]
fn a_glide_continues_when_a_key_comes_up() {
    let values = with(&one_tone(SINE), &[(ONE_NOTE, 1.0), (GLIDE, 0.0)]);
    let events = [
        on(0, 0, 57, 127),
        on(12_000, 1, 69, 20),
        off(24_000, 1),
        off(36_000, 0),
    ];
    let (left, _) = play(&values, RATE, 128, 48_000, &events);
    assert!((pitch_of(&left[13_000..23_000]) - 440.0).abs() < 1.0);
    assert!((pitch_of(&left[25_000..35_000]) - 220.0).abs() < 1.0);
    // The quiet second note changed the pitch, but not the loudness.
    let change = peak(&left[13_000..23_000]) / peak(&left[6_000..11_000]);
    assert!((change - 1.0).abs() < 0.02, "{change}");
}

#[test]
fn a_note_sounds_the_same_every_time_even_after_a_reset() {
    let mut synth = ready(PRESETS[2].values, RATE, 16_000);
    let mut sound = || {
        let (mut left, mut right) = (vec![0.0; 16_000], vec![0.0; 16_000]);
        process(&mut synth, &mut left, &mut right, &[on(0, 0, 57, 100)]);
        synth.reset();
        // A whole number of steps, so that the next note starts at the same place in one.
        let (mut after, mut other) = ([0.0; 160], [0.0; 160]);
        process(&mut synth, &mut after, &mut other, &[]);
        assert!(after == [0.0; 160] && other == [0.0; 160]);
        (left, right)
    };
    let first = sound();
    assert!(peak(&first.0) > 0.01);
    assert!(first == sound());
}

#[test]
fn a_control_changed_in_silence_does_not_slide() {
    let changed = [(LEVEL_1, -20.0), (CUTOFF, 300.0), (WAVE_1, SINE)];
    let from_start = play(&changed, RATE, 128, 9_600, &[on(4_800, 0, 57, 100)]);
    assert!(peak(&from_start.0) > 0.001);
    let mut events: Vec<_> = changed.iter().map(|(id, v)| set(4_790, *id, *v)).collect();
    events.push(on(4_800, 0, 57, 100));
    assert!(play(&[], RATE, 128, 9_600, &events) == from_start);
}

#[test]
fn touch_makes_soft_notes_quieter() {
    let level = |velocity| {
        let events = [on(0, 0, 57, velocity)];
        f64::from(peak(&play(&one_tone(SINE), RATE, 128, 9_600, &events).0))
    };
    assert_eq!(level(0), 0.0);
    // The default is 18 dB from the softest to the loudest.
    let half = decibels(level(64) / level(127));
    assert!((half + 18.0 * 63.0 / 127.0).abs() < 0.1, "{half}");
}

#[test]
fn bad_values_are_limited_or_ignored() {
    let good = [(CUTOFF, 20_000.0), (WAVE_1, 3.0)];
    let bad = [
        (CUTOFF, 1e9),
        (WAVE_1, 77.0),
        (LEVEL_1, f32::NAN),
        (ParameterId(7), 5.0),
        (ParameterId(u32::MAX), 5.0),
    ];
    let events = [on(0, 0, 57, 100)];
    let good = play(&good, RATE, 128, 4_800, &events);
    assert!(peak(&good.0) > 0.001);
    assert!(good == play(&bad, RATE, 128, 4_800, &events));
}

/// Through the engine, as the app plays it.
#[test]
fn every_control_can_be_changed_while_a_melody_plays() {
    let (mut engine, mut controller) = Engine::new(256);
    let (node, mut player) = Player::new(RATE, 256, Box::new(Synth::new()));
    let id = NodeId(1);
    let spec = GraphSpec {
        nodes: vec![(id, vec![])],
        output: id,
    };
    let plan = compile(&spec, 256).expect("one node is a valid graph");
    let nodes: Vec<(NodeId, Box<dyn Node>)> = vec![(id, Box::new(node))];
    assert!(controller.submit(plan, nodes).is_ok());
    let note = |i: i64| PatternNote {
        start: i * 10,
        length: 10,
        pitch: 50 + 5 * i as u8,
        velocity: 100,
    };
    let pattern =
        Pattern::new(&[0, 1, 2, 3].map(note), 40, Some(0..40), 300.0, 40).expect("it is valid");
    assert!(
        player.set_pattern(pattern).is_ok() && player.play_from(0, Sounding::default()).is_ok()
    );
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    for parameter in &Synth::new().descriptor().parameters {
        let (low, high) = match &parameter.kind {
            ParameterKind::Number { min, max, .. } => (*min, *max),
            ParameterKind::Switch { .. } => (0.0, 1.0),
            ParameterKind::Choice { names, .. } => (0.0, names.len() as f32 - 1.0),
        };
        let mut loudest = 0.0_f32;
        for value in [low, high, parameter.default_value()] {
            assert!(player.set_parameter(parameter.id, value).is_ok());
            loudest = 0.0;
            for _ in 0..60 {
                engine.render(&mut left, &mut right);
                loudest = loudest.max(peak(&left)).max(peak(&right));
            }
            assert!(loudest <= 1.0);
        }
        assert!(loudest > 0.01, "silent after {}", parameter.name);
    }
}

#[test]
fn what_is_drawn_follows_the_controls_and_the_dials() {
    let with = |set: &[(ParameterId, f32)]| {
        heard(|id| set.iter().find(|(other, _)| *other == id).map(|(_, v)| *v))
    };
    let plain = with(&[]);
    assert!((plain.cutoff_hertz - 2_500.0).abs() < 1.0);
    assert!((plain.volume.release - 0.15).abs() < 1e-6);
    let bright = with(&[(BRIGHTNESS, 50.0)]);
    assert!((bright.cutoff_hertz / plain.cutoff_hertz - 4.0).abs() < 0.01);
    let most = with(&[(BRIGHTNESS, 100.0)]);
    assert_eq!(most.cutoff_hertz, 20_000.0, "it is limited");
    let soft = with(&[(SOFTNESS, 100.0)]);
    assert!((soft.volume.attack - 0.255).abs() < 1e-6);
    assert!((with(&[(CUTOFF, f32::NAN)]).cutoff_hertz - 2_500.0).abs() < 1.0);
    assert!((with(&[(CUTOFF, 1.0)]).cutoff_hertz - 20.0).abs() < 0.01);
}

#[test]
fn the_drawn_filter_is_the_one_that_is_heard() {
    const RATE: f32 = 96_000.0;
    for (cutoff, resonance) in [(200.0, 0.0), (1_000.0, 12.0), (4_000.0, 24.0)] {
        let drawn = heard(|id| match id {
            CUTOFF => Some(cutoff),
            RESONANCE => Some(resonance),
            _ => None,
        });
        for hertz in [60.0, 150.0, 400.0, 1_000.0, 2_500.0, 6_000.0_f32] {
            let mut filter = Filter::new(RATE);
            filter.set(drawn.cutoff_hertz, drawn.q);
            let mut peak = 0.0_f32;
            for i in 0..RATE as usize {
                let turns = f64::from(hertz) * i as f64 / f64::from(RATE);
                let out = filter.process((turns * TAU).sin() as f32);
                if i > RATE as usize / 2 {
                    peak = peak.max(out.abs());
                }
            }
            let measured = 20.0 * peak.log10();
            let expected = drawn.filter_db(hertz);
            assert!(
                (measured - expected).abs() < 0.5,
                "{measured} and {expected} dB at {hertz} Hz, cutoff {cutoff}"
            );
        }
    }
}

fn cents(hertz: f64, from: f64) -> f64 {
    1_200.0 * (hertz / from).log2()
}

#[test]
fn the_pitch_wheel_bends_by_the_chosen_range() {
    for (range, most) in [
        (None, 2.0),
        (Some(24.0), 24.0),
        (Some(6.6), 7.0),
        (Some(0.0), 0.0),
    ] {
        let mut values = one_tone(SINE);
        values.extend(range.map(|range| (BEND_RANGE, range)));
        for amount in [-1.0, 1.0] {
            let events = [on(0, 0, 69, 127), bend(9_600, amount), bend(57_600, 0.0)];
            let (left, _) = play(&values, RATE, 128, 105_600, &events);
            let expected = f64::from(amount) * most * 100.0;
            let bent = cents(pitch_of(&left[10_600..57_600]), 440.0);
            let back = cents(pitch_of(&left[58_600..]), 440.0);
            println!("{range:?} semitones: {bent:.3} cents at one end, {back:.3} after it");
            assert!((bent - expected).abs() < 1.0, "{range:?} {bent}");
            assert!(back.abs() < 1.0, "{range:?} {back}");
        }
    }
}

#[test]
fn a_bend_in_silence_is_there_at_once_and_moves_the_filter_too() {
    // With both, only a filter that follows the bend gives the same sound.
    let values = with(&one_tone(SAW), &[(FOLLOW_PITCH, 100.0), (CUTOFF, 500.0)]);
    let higher = play(&values, RATE, 128, 9_600, &[on(4_800, 0, 59, 100)]);
    for early in [0, 4_799, 4_800] {
        let events = [bend(early, 1.0), on(4_800, 0, 57, 100)];
        assert!(
            play(&values, RATE, 128, 9_600, &events) == higher,
            "{early}"
        );
    }
}

#[test]
fn a_note_that_is_fading_out_bends_too() {
    let values = with(&one_tone(SINE), &[(VOLUME_RELEASE, 5_000.0)]);
    let events = [on(0, 0, 69, 127), off(4_800, 0), bend(9_600, 1.0)];
    let (left, _) = play(&values, RATE, 128, 19_200, &events);
    let bent = cents(pitch_of(&left[10_600..19_200]), 440.0);
    assert!((bent - 200.0).abs() < 1.0, "{bent}");
}

/// The LFO goes round once in 9,600 samples.
#[test]
fn the_modulation_wheel_adds_up_to_50_cents_of_vibrato() {
    for (vibrato, amount, most) in [(0.0, 1.0, 50.0), (0.0, 0.5, 25.0), (30.0, 1.0, 80.0)] {
        let values = with(&one_tone(SINE), &[(VIBRATO, vibrato), (LFO_SPEED, 0.5)]);
        let (left, _) = play(
            &values,
            RATE,
            128,
            96_000,
            &[on(0, 0, 81, 127), wheel(100, amount)],
        );
        // Around the top and the bottom of the wave.
        for (from, sign) in [(23_000, 1.0), (71_000, -1.0)] {
            let found = cents(pitch_of(&left[from..from + 2_000]), 880.0);
            assert!(
                (found - sign * most).abs() < 1.0,
                "{vibrato} {amount}: {found}"
            );
        }
    }
    // Back at rest, it changes nothing.
    let note = on(0, 0, 57, 100);
    let still = play(&[], RATE, 128, 9_600, &[note]);
    let events = [note, wheel(0, 1.0), wheel(0, 0.0), bend(0, 0.0)];
    assert!(play(&[], RATE, 128, 9_600, &events) == still);
}

#[test]
fn both_wheels_do_not_click() {
    let mut events = vec![on(0, 0, 45, 127)];
    for i in 0..20 {
        events.push(bend(9_600 + i * 1_500, [1.0, -1.0, 0.0][i % 3]));
        events.push(wheel(9_700 + i * 1_500, [1.0, 0.0][i % 2]));
    }
    let (left, _) = play(&one_tone(SINE), RATE, 128, 48_000, &events);
    let loudest = click(&left);
    println!("the loudest click of both wheels: {loudest:.1} dB");
    assert!(loudest <= -40.0, "{loudest:.1} dB");
}

const PITCH: NoteControl = NoteControl::Pitch;
const BRIGHTER: NoteControl = NoteControl::Brightness;
const LOUDNESS: NoteControl = NoteControl::Loudness;

#[test]
fn a_note_of_a_chord_bends_two_semitones_by_itself() {
    let values = one_tone(SINE);
    let line = slide(9_600, 0, PITCH, (0.0, 2.0), 24_000.0);
    let (left, _) = play(&values, RATE, 128, 96_000, &[on(0, 0, 69, 100), line]);
    let end = cents(pitch_of(&left[34_000..]), 440.0) - 200.0;
    println!("two semitones higher: {end:.4} cents away");
    assert!(end.abs() < 1.0, "{end}");
    // In the middle of the line.
    let middle = cents(pitch_of(&left[21_100..22_100]), 440.0) - 100.0;
    assert!(middle.abs() < 1.0, "{middle}");
}

/// While one note moves in every way, but cannot be heard, the others are exactly as they are
/// alone. The ceiling joins all of the notes, so this only shows if that one is silent.
#[test]
fn other_notes_are_exactly_as_they_are_alone() {
    for preset in PRESETS {
        if preset.values.contains(&(ONE_NOTE, 1.0)) {
            continue;
        }
        let others = [on(0, 1, 60, 100), on(5, 2, 67, 90), off(20_000, 2)];
        let alone = play(preset.values, RATE, 128, 30_000, &others);
        let mut events = vec![
            on(0, 0, 64, 100),
            slide(0, 0, LOUDNESS, (-1.0, -1.0), 0.0),
            slide(0, 0, PITCH, (0.0, 2.0), 9_000.0),
            slide(700, 0, BRIGHTER, (0.0, 1.0), 300.0),
            slide(800, 0, NoteControl::Pressure, (0.0, 1.0), 300.0),
        ];
        events.extend(others);
        events.sort_by_key(|event| event.frame);
        let together = play(preset.values, RATE, 128, 30_000, &events);
        assert!(together == alone, "{}", preset.name);
    }
}

#[test]
fn loudness_goes_from_silent_to_twice_as_loud() {
    let peak_at = |value: f32| {
        let events = [
            on(0, 0, 69, 100),
            slide(4_800, 0, LOUDNESS, (0.0, value), 4_800.0),
        ];
        let (left, _) = play(&one_tone(SINE), RATE, 128, 24_000, &events);
        peak(&left[12_000..])
    };
    let usual = peak_at(0.0);
    assert_eq!(peak_at(-1.0), 0.0);
    for (value, gain) in [(1.0, 2.0), (0.5, 1.5), (-0.5, 0.5)] {
        let found = peak_at(value) / usual;
        assert!((found - gain).abs() < 0.001, "{value}: {found}");
    }
}

#[test]
fn brightness_moves_the_filter_as_the_dial_does() {
    let values = with(&one_tone(SAW), &[(CUTOFF, 1_000.0)]);
    let higher = with(&values, &[(CUTOFF, 4_000.0)]);
    let events = [on(0, 0, 45, 100), slide(0, 0, BRIGHTER, (0.5, 0.5), 0.0)];
    let dial = play(&higher, RATE, 128, 9_600, &events[..1]);
    let own = play(&values, RATE, 128, 9_600, &events);
    let most = difference(&own.0, &dial.0);
    println!("two octaves brighter, by a line and by the dial: {most:.1} dB apart");
    assert!(most < 0.01, "{most}");
}

#[test]
fn a_note_that_starts_in_the_middle_of_a_line_is_there_at_once() {
    let values = with(&one_tone(SAW), &[(FOLLOW_PITCH, 100.0), (CUTOFF, 500.0)]);
    let higher = play(&values, RATE, 128, 9_600, &[on(4_807, 0, 59, 100)]);
    let bent = [
        on(4_807, 0, 57, 100),
        slide(4_807, 0, PITCH, (2.0, 2.0), 0.0),
    ];
    let bent = play(&values, RATE, 128, 9_600, &bent);
    let apart = difference(&bent.0, &higher.0);
    assert!(apart < 0.01, "{apart}");
}

#[test]
fn a_released_note_stays_where_it_was() {
    let values = with(&one_tone(SINE), &[(VOLUME_RELEASE, 5_000.0)]);
    let events = [
        on(0, 0, 69, 127),
        slide(0, 0, PITCH, (0.0, 4.0), 9_600.0),
        off(4_800, 0),
        // Too late.
        slide(9_600, 0, PITCH, (9.0, 9.0), 0.0),
    ];
    let (left, _) = play(&values, RATE, 128, 19_200, &events);
    let bent = cents(pitch_of(&left[4_900..19_200]), 440.0);
    assert!((bent - 200.0).abs() < 1.0, "{bent}");
}

#[test]
fn with_one_note_at_a_time_each_key_keeps_its_own_bend() {
    let values = with(&one_tone(SINE), &[(ONE_NOTE, 1.0)]);
    let events = [
        on(0, 0, 57, 127),
        slide(0, 0, PITCH, (0.0, 2.0), 24_000.0),
        on(12_000, 1, 69, 127),
        off(24_000, 1),
    ];
    for glide in [0.0, 50.0] {
        let values = with(&values, &[(GLIDE, glide)]);
        let (left, _) = play(&values, RATE, 128, 48_000, &events);
        let second = cents(pitch_of(&left[15_000..23_900]), 440.0);
        let first = cents(pitch_of(&left[28_000..]), 220.0);
        assert!(second.abs() < 1.0, "{glide}: {second}");
        assert!((first - 200.0).abs() < 1.0, "{glide}: {first}");
    }
}

#[test]
fn notes_that_move_by_themselves_do_not_click() {
    // The pitch of a low sine stays low, so that only a click is high. Jumps of the pitch by
    // more than an octave at once are louder: 36 dB down for two octaves.
    let ends = |control| match control {
        PITCH => (-12.0, 12.0),
        _ => (-1.0, 1.0),
    };
    let mut worst = f64::MIN;
    let filtered = with(&one_tone(SINE), &[(CUTOFF, 300.0), (FOLLOW_PITCH, 100.0)]);
    for (sound, values) in [("open", one_tone(SINE)), ("filtered", filtered)] {
        for control in NoteControl::ALL {
            for samples in [0.0, 0.4, 3.0, 50.0, 700.0] {
                let (low, high) = ends(control);
                let mut events = vec![on(0, 0, 45, 127)];
                for i in 0..20 {
                    let line = [(0.0, high), (high, low), (low, 0.0)][i % 3];
                    events.push(slide(9_600 + i * 1_507, 0, control, line, samples));
                }
                let (left, _) = play(&values, RATE, 128, 48_000, &events);
                let click = click(&left);
                println!("{control:?} in {samples} samples, {sound}: {click:.1} dB");
                worst = worst.max(click);
            }
        }
    }
    assert!(worst <= -40.0, "{worst:.1} dB");
}

/// Presses the whole keyboard this hard.
fn press(frame: usize, amount: f32) -> TimedEvent {
    let event = DeviceEvent::Pressure { amount };
    TimedEvent { frame, event }
}

/// Presses only the key of note 0.
fn press_key(frame: usize, amount: f32) -> TimedEvent {
    slide(frame, 0, NoteControl::Pressure, (amount, amount), 0.0)
}

const PRESSES: [fn(usize, f32) -> TimedEvent; 2] = [press, press_key];

/// The LFO goes round once in 9,600 samples.
#[test]
fn pressing_harder_wobbles_as_the_modulation_wheel_does() {
    let note = on(0, 0, 81, 127);
    for press in PRESSES {
        for (amount, pressure, most) in [
            (None, 1.0, 50.0),
            (None, 0.5, 25.0),
            (Some(100.0), 1.0, 100.0),
            (Some(0.0), 1.0, 0.0),
        ] {
            let mut values = with(&one_tone(SINE), &[(VIBRATO, 0.0), (LFO_SPEED, 0.5)]);
            values.extend(amount.map(|amount| (PRESSURE_AMOUNT, amount)));
            let (left, _) = play(&values, RATE, 128, 96_000, &[note, press(100, pressure)]);
            // Around the top and the bottom of the wave.
            for (from, sign) in [(23_000, 1.0), (71_000, -1.0)] {
                let found = cents(pitch_of(&left[from..from + 2_000]), 880.0);
                let context = format!("{amount:?} {pressure}: {found}");
                assert!((found - sign * most).abs() < 1.0, "{context}");
            }
        }
    }
}

#[test]
fn pressing_harder_opens_the_filter_as_the_dial_does() {
    let choice = (PRESSURE_CHANGES, PRESSURE_BRIGHTNESS);
    let values = with(&one_tone(SAW), &[(CUTOFF, 1_000.0), choice]);
    let higher = with(&values, &[(CUTOFF, 4_000.0)]);
    let note = on(0, 0, 45, 100);
    let dial = play(&higher, RATE, 128, 9_600, &[note]);
    for press in PRESSES {
        // The key was pressed before anything was heard, so it is there at once.
        let pressed = play(&values, RATE, 128, 9_600, &[note, press(0, 1.0)]);
        assert!(difference(&pressed.0, &dial.0) < 0.01);
    }
}

#[test]
fn pressing_harder_makes_a_note_louder_over_20_ms() {
    let choice = (PRESSURE_CHANGES, PRESSURE_LOUDNESS);
    let values = with(&one_tone(SINE), &[choice, (PRESSURE_AMOUNT, 100.0)]);
    let note = on(0, 0, 69, 60);
    let soft = play(&values, RATE, 128, 9_600, &[note]).0;
    for press in PRESSES {
        let events = [note, press(4_800, 1.0), press(7_200, 0.0)];
        let heard = play(&values, RATE, 128, 9_600, &events).0;
        for (i, (heard, soft)) in heard.iter().zip(&soft).enumerate() {
            if soft.abs() < 0.05 {
                continue;
            }
            let part = |start: usize| (i.saturating_sub(start) as f32 / 960.0).min(1.0);
            let expected = 1.0 + part(4_800) - part(7_200);
            // It moves in steps of 16 samples.
            let gain = heard / soft;
            assert!((gain - expected).abs() < 0.04, "{i}: {gain} {expected}");
        }
    }
}

/// So a song without any sounds exactly as it did, and so does one that asks for none of it.
#[test]
fn without_pressure_every_sound_is_exactly_as_it_was() {
    for preset in PRESETS {
        let notes = [on(0, 0, 60, 100), on(900, 1, 64, 30), off(6_000, 0)];
        let still = play(preset.values, RATE, 128, 9_600, &notes);
        let mut events = notes.to_vec();
        events.extend(PRESSES.map(|press| press(300, 0.0)));
        events.sort_by_key(|event| event.frame);
        for choice in [
            PRESSURE_WOBBLE,
            PRESSURE_BRIGHTNESS,
            PRESSURE_LOUDNESS,
            PRESSURE_NOTHING,
        ] {
            if choice == PRESSURE_NOTHING {
                events.insert(1, press(200, 1.0));
            }
            let values = with(preset.values, &[(PRESSURE_CHANGES, choice)]);
            let heard = play(&values, RATE, 128, 9_600, &events);
            assert!(heard == still, "{} {choice}", preset.name);
        }
    }
}

#[test]
fn a_note_that_fades_out_keeps_the_pressure_it_had() {
    let more = [
        (VOLUME_RELEASE, 2_000.0),
        (PRESSURE_CHANGES, PRESSURE_LOUDNESS),
    ];
    let values = with(&one_tone(SINE), &more);
    let note = [on(0, 0, 69, 127), press(100, 1.0), off(4_800, 0)];
    let kept = play(&values, RATE, 128, 9_600, &note);
    for press in PRESSES {
        let events = [note[0], note[1], note[2], press(4_800, 0.0)];
        assert!(play(&values, RATE, 128, 9_600, &events) == kept);
    }
}

#[test]
fn pressure_does_not_click() {
    let mut worst = f64::MIN;
    for choice in [PRESSURE_WOBBLE, PRESSURE_BRIGHTNESS, PRESSURE_LOUDNESS] {
        let more = [(PRESSURE_CHANGES, choice), (PRESSURE_AMOUNT, 100.0)];
        let filter = [(CUTOFF, 300.0), (FOLLOW_PITCH, 100.0)];
        for values in [one_tone(SINE), with(&one_tone(SINE), &filter)] {
            let values = with(&values, &more);
            for press in PRESSES {
                for gap in [50, 700, 1_507] {
                    let mut events = vec![on(0, 0, 45, 127)];
                    let places = (9_600..47_000).step_by(gap).enumerate();
                    events.extend(places.map(|(i, at)| press(at, [1.0, 0.0, 0.5][i % 3])));
                    let (left, _) = play(&values, RATE, 128, 48_000, &events);
                    let click = click(&left);
                    println!("pressure on {choice}, each {gap} samples: {click:.1} dB");
                    worst = worst.max(click);
                }
            }
        }
    }
    assert!(worst <= -40.0, "{worst:.1} dB");
}

const NEW: [(ParameterId, f32); 19] = [
    (WAVE_3, SINE),
    (TUNING_3, -12.0),
    (FINE_3, 0.0),
    (LEVEL_3, -6.0),
    (WAVE_3_STATE, WAVE_NOT_ADDED),
    (WAVE_4, SAW),
    (TUNING_4, 12.0),
    (FINE_4, 0.0),
    (LEVEL_4, -12.0),
    (WAVE_4_STATE, WAVE_NOT_ADDED),
    (FILTER_WAVES, EVERY_WAVE),
    (MOVEMENT_WAVES, EVERY_WAVE),
    (WAVE_2_ON, 1.0),
    (FILTER_PANEL, PANEL_AS_CONTROLS),
    (MOVEMENT_PANEL, PANEL_AS_CONTROLS),
    (SPREAD_PANEL, PANEL_AS_CONTROLS),
    (SLIDE_PANEL, PANEL_AS_CONTROLS),
    (SWEEP_WAVE, 0.0),
    (SWEEP_SPEED, 5.0),
];

/// Two notes that overlap, with both wheels.
fn phrase(values: &[(ParameterId, f32)]) -> (Vec<f32>, Vec<f32>) {
    let events = [
        wheel(0, 0.3),
        on(0, 0, 50, 100),
        on(5_000, 1, 62, 60),
        bend(8_000, 0.4),
        off(14_000, 0),
        off(16_000, 1),
    ];
    play(values, RATE, 512, 20_000, &events)
}

#[test]
fn a_panel_that_is_on_changes_no_sound() {
    for preset in PRESETS.iter().filter(|p| p.name != "Plain waves") {
        let before = phrase(preset.values);
        // A few sounds use some of them.
        let is_used = |id| preset.values.iter().any(|(other, _)| *other == id);
        let mut unused = NEW.to_vec();
        unused.retain(|(id, _)| !is_used(*id));
        assert!(
            phrase(&with(preset.values, &unused)) == before,
            "{}",
            preset.name
        );
        let on = [FILTER_PANEL, MOVEMENT_PANEL, SPREAD_PANEL, SLIDE_PANEL].map(|id| (id, PANEL_ON));
        assert!(
            phrase(&with(preset.values, &on)) == before,
            "{}",
            preset.name
        );
    }
}

#[test]
fn a_panel_that_is_off_or_removed_is_as_if_it_were_not_there() {
    let loud = [
        (VIBRATO, 80.0),
        (MOVEMENT, 40.0),
        (WOBBLE, 1.0),
        (THICKNESS, 60.0),
        (WIDTH, 50.0),
        (SPREAD, 70.0),
        (ONE_NOTE, 1.0),
        (GLIDE, 90.0),
    ];
    // The Movement dial also moves the filter, which goes on.
    let sweep = heard(|id| loud.iter().find(|(other, _)| *other == id).map(|(_, v)| *v)).sweep;
    for (panel, nothing) in [
        (
            MOVEMENT_PANEL,
            vec![(VIBRATO, 0.0), (MOVEMENT, 0.0), (WOBBLE, sweep)],
        ),
        (
            SPREAD_PANEL,
            vec![(THICKNESS, 0.0), (WIDTH, 0.0), (SPREAD, 0.0)],
        ),
        (SLIDE_PANEL, vec![(ONE_NOTE, 0.0)]),
    ] {
        let expected = phrase(&with(&loud, &nothing));
        assert!(expected != phrase(&loud), "{panel:?}");
        for choice in [PANEL_OFF, PANEL_REMOVED] {
            assert!(
                phrase(&with(&loud, &[(panel, choice)])) == expected,
                "{panel:?}"
            );
        }
    }
}

#[test]
fn without_the_filter_the_waves_are_as_they_are() {
    let off = with(&plain(SAW), &[(FILTER_PANEL, PANEL_OFF)]);
    let open = with(
        &off,
        &[
            (FILTER_PANEL, PANEL_ON),
            (CUTOFF, 20_000.0),
            (RESONANCE, 0.0),
        ],
    );
    let sound = phrase(&off);
    for (id, value) in [
        (CUTOFF, 100.0),
        (RESONANCE, 24.0),
        (SHAPE_AMOUNT, -5.0),
        (WOBBLE, 3.0),
        (BRIGHTNESS, -80.0),
        (TOUCH_BRIGHTNESS, 4.0),
        (FILTER_PANEL, PANEL_REMOVED),
    ] {
        assert!(phrase(&with(&off, &[(id, value)])) == sound, "{id:?}");
    }
    // An open filter leaves the waves nearly as loud.
    let (a, b) = (power(&sound.0), power(&phrase(&open).0));
    assert!(decibels((a / b).sqrt()).abs() < 0.5, "{a} and {b}");
}

#[test]
fn wave_2_can_go_without_a_change_to_wave_1() {
    for thickness in [0.0, 70.0] {
        let values = [
            (THICKNESS, thickness),
            (SPREAD, 80.0),
            (TUNING_2, 7.0),
            (WAVE_1, SINE),
            (WAVE_2, SINE),
            (FILTER_PANEL, PANEL_REMOVED),
        ];
        let off = with(&values, &[(WAVE_2_ON, 0.0)]);
        let (left, right) = held(&off);
        assert!(left == right, "Wave 1 is in the middle");
        let loud = |values: &Values| {
            let find = |id| values.iter().rev().find(|(other, _)| *other == id);
            heard(|id| find(id).map(|(_, value)| *value)).waves
        };
        let ([before, ..], [after, silent, ..]) = (loud(&values.to_vec()), loud(&off));
        assert!((before - after).abs() < 1e-6, "{before} to {after}");
        assert_eq!(silent, 0.0);
    }
}

#[test]
fn the_filter_can_have_a_sweep_of_its_own() {
    let follows = [
        (WOBBLE, 1.5),
        (LFO_SPEED, 3.0),
        (LFO_WAVE, 2.0),
        (VIBRATO, 30.0),
    ];
    let own = with(&follows, &[(SWEEP_WAVE, 3.0), (SWEEP_SPEED, 3.0)]);
    assert!(
        phrase(&follows) == phrase(&own),
        "taking over changes nothing"
    );
    let faster = with(&own, &[(SWEEP_SPEED, 9.0)]);
    assert!(phrase(&faster) != phrase(&own));
    // The speed waits until the sweep has a wave.
    assert!(phrase(&with(&follows, &[(SWEEP_SPEED, 9.0)])) == phrase(&follows));
    // It can be taken over while a note sounds.
    let note = on(0, 0, 50, 100);
    let sound = play(&follows, RATE, 512, 20_000, &[note]);
    let taken = [
        note,
        set(9_000, SWEEP_WAVE, 3.0),
        set(9_000, SWEEP_SPEED, 3.0),
    ];
    let ready = with(&follows, &[(SWEEP_SPEED, 3.0)]);
    assert!(play(&ready, RATE, 512, 20_000, &taken) == sound);
}

#[test]
fn turning_a_panel_or_wave_2_on_and_off_does_not_click() {
    let sines = [
        (WAVE_1, SINE),
        (WAVE_2, SINE),
        (CUTOFF, 400.0),
        (RESONANCE, 9.0),
        (VIBRATO, 20.0),
        (SPREAD, 60.0),
        (SHAPE_AMOUNT, 0.0),
        (WAVE_4, SINE),
    ];
    let chord = [on(0, 0, 45, 100), on(0, 1, 52, 100)];
    for (id, off) in [
        (WAVE_2_ON, 0.0),
        (FILTER_PANEL, PANEL_OFF),
        (MOVEMENT_PANEL, PANEL_OFF),
        (SPREAD_PANEL, PANEL_OFF),
        (SLIDE_PANEL, PANEL_OFF),
        (SWEEP_WAVE, 4.0),
        (FILTER_WAVES, ONLY_WAVE_1),
        (FILTER_WAVES, ONLY_WAVE_2),
        (MOVEMENT_WAVES, ONLY_WAVE_1),
        (MOVEMENT_WAVES, ONLY_WAVE_2),
        (WAVE_3_STATE, WAVE_ON),
        (WAVE_4_STATE, WAVE_ON),
    ] {
        let first = if id == WAVE_2_ON {
            1.0
        } else {
            PANEL_AS_CONTROLS
        };
        let turns = [set(24_000, id, off), set(36_007, id, first)];
        let (sound, _) = play(&sines, RATE, 512, 48_000, &[&chord[..], &turns].concat());
        let change = click(&sound);
        println!("{id:?}: {change:.1} dB");
        assert!(change < -40.0, "{id:?}: {change}");
    }
}

const CHOICES: [f32; 3] = [EVERY_WAVE, ONLY_WAVE_1, ONLY_WAVE_2];

/// Two different waves that can be told apart, with a filter and vibrato that are easy to hear.
fn two_waves() -> Values {
    vec![
        (WAVE_1, SAW),
        (WAVE_2, 3.0),
        (TUNING_2, 7.0),
        (LEVEL_2, -3.0),
        (CUTOFF, 500.0),
        (RESONANCE, 9.0),
        (SPREAD, 0.0),
        // Quiet, so that the ceiling leaves the sum alone.
        (OUTPUT_LEVEL, -12.0),
    ]
}

/// The loudest sample of the first sound less the sum of the others, in dBFS.
fn apart(whole: &(Vec<f32>, Vec<f32>), parts: &[(Vec<f32>, Vec<f32>)]) -> f64 {
    let mut rest = whole.clone();
    for (left, right) in parts {
        for (rest, part) in [(&mut rest.0, left), (&mut rest.1, right)] {
            for (rest, part) in rest.iter_mut().zip(part) {
                *rest -= part;
            }
        }
    }
    decibels(f64::from(peak(&rest.0).max(peak(&rest.1))).max(1e-12))
}

#[test]
fn each_wave_goes_its_own_way() {
    let sweeps = [(WOBBLE, 1.5), (SWEEP_WAVE, 2.0), (SWEEP_SPEED, 7.0)];
    for more in [&[][..], &sweeps] {
        for vibrato in [0.0, 60.0] {
            let values = with(&with(&two_waves(), more), &[(VIBRATO, vibrato)]);
            for filter in CHOICES {
                for movement in CHOICES {
                    let choices = [(FILTER_WAVES, filter), (MOVEMENT_WAVES, movement)];
                    let whole = phrase(&with(&values, &choices));
                    assert!(peak(&whole.0) > 0.01);
                    // One wave by itself, with the panels that it goes through.
                    let alone = |silent, other_only| {
                        let mut one = with(&values, &[(silent, -60.0)]);
                        if filter == other_only {
                            one.push((FILTER_PANEL, PANEL_OFF));
                        }
                        if movement == other_only {
                            one.push((MOVEMENT_PANEL, PANEL_OFF));
                        }
                        phrase(&one)
                    };
                    let first = alone(LEVEL_2, ONLY_WAVE_2);
                    let second = alone(LEVEL_1, ONLY_WAVE_1);
                    let most = apart(&whole, &[first, second]);
                    println!("filter {filter}, movement {movement}: {most:.1} dBFS");
                    assert!(most < -100.0, "{filter} {movement}: {most}");
                    if filter != EVERY_WAVE {
                        assert!(whole != phrase(&values), "it is heard");
                    }
                }
            }
        }
    }
}

#[test]
fn the_choices_wait_while_wave_2_is_off() {
    for values in [
        vec![(WAVE_2_ON, 0.0)],
        vec![(WAVE_2_ON, 0.0), (VIBRATO, 50.0)],
    ] {
        let values = with(&two_waves(), &values);
        let both = phrase(&values);
        for choice in CHOICES {
            for id in [FILTER_WAVES, MOVEMENT_WAVES] {
                assert!(phrase(&with(&values, &[(id, choice)])) == both, "{id:?}");
            }
        }
    }
    // Turned on again during a note, the choice is back.
    let values = with(&two_waves(), &[(FILTER_WAVES, ONLY_WAVE_1)]);
    let note = on(0, 0, 50, 100);
    let turns = [note, set(4_800, WAVE_2_ON, 0.0), set(9_600, WAVE_2_ON, 1.0)];
    let (stays, _) = play(&values, RATE, 512, 48_000, &[note]);
    let (back, _) = play(&values, RATE, 512, 48_000, &turns);
    let rest: Vec<_> = (stays.iter().zip(&back)).map(|(a, b)| a - b).collect();
    assert!(peak(&rest[4_800..9_600]) > 1e-3);
    assert!(peak(&rest[40_000..]) < 1e-4, "{}", peak(&rest[40_000..]));
}

/// The wheel is the player's own, whichever wave Movement has.
#[test]
fn the_modulation_wheel_bends_both_waves() {
    let values = [(SHAPE_AMOUNT, 0.0), (WAVE_1, SINE), (WAVE_2, SINE)];
    let events = [wheel(0, 1.0), on(0, 0, 57, 100)];
    let sound = |choice| {
        let values = with(&values, &[(MOVEMENT_WAVES, choice)]);
        play(&values, RATE, 512, 20_000, &events)
    };
    for choice in [ONLY_WAVE_1, ONLY_WAVE_2] {
        assert!(sound(choice) == sound(EVERY_WAVE));
    }
}

#[test]
fn changing_the_choices_during_a_chord_makes_no_jump() {
    let sines = [
        (WAVE_1, SINE),
        (WAVE_2, SINE),
        (TUNING_2, 7.0),
        (CUTOFF, 400.0),
        (RESONANCE, 9.0),
        (VIBRATO, 20.0),
        (SPREAD, 60.0),
        (SHAPE_AMOUNT, 0.0),
        (OUTPUT_LEVEL, -6.0),
        (WAVE_4, SINE),
        (TUNING_4, 5.0),
    ];
    let mut random = Random(5);
    let mut events = vec![on(0, 0, 45, 100), on(0, 1, 52, 100), on(0, 2, 57, 100)];
    let ids = [FILTER_WAVES, MOVEMENT_WAVES, WAVE_3_STATE, WAVE_4_STATE];
    for i in 1..40 {
        let id = ids[random.below(4)];
        let many = if id.0 > 100 { 3 } else { 16 };
        // Some follow before the last change is over.
        let frame = i * 1_100 + random.below(1_100);
        events.push(set(frame, id, random.below(many) as f32));
        if random.below(3) == 0 {
            events.push(set(frame + 60, id, random.below(many) as f32));
        }
    }
    events.sort_by_key(|event| event.frame);
    let whole = play(&sines, RATE, 48_000, 48_000, &events);
    let change = click(&whole.0).max(click(&whole.1));
    println!("{change:.1} dB");
    assert!(change < -40.0, "{change}");
    for block in [1, 7, 64, 1_000] {
        let parts = play(&sines, RATE, block, 48_000, &events);
        assert!(parts == whole, "blocks of {block}");
    }
}

/// Each with a level and a tuning of its own.
fn four_waves() -> Values {
    with(
        &two_waves(),
        &[
            (WAVE_3, SINE),
            (WAVE_3_STATE, WAVE_ON),
            (WAVE_4, 1.0),
            (TUNING_4, 19.0),
            (FINE_4, -8.0),
            (WAVE_4_STATE, WAVE_ON),
        ],
    )
}

const LEVELS: [ParameterId; MOST_WAVES] = [LEVEL_1, LEVEL_2, LEVEL_3, LEVEL_4];

/// Each of the four waves by itself. Those outside a set do not go through that panel.
fn each_alone(values: &Values, filter: u32, movement: u32) -> Vec<(Vec<f32>, Vec<f32>)> {
    let waves = 0..MOST_WAVES;
    let alone = waves.map(|wave| {
        let others = LEVELS.iter().enumerate().filter(|(i, _)| *i != wave);
        let silent: Vec<_> = others.map(|(_, id)| (*id, -60.0)).collect();
        let mut one = with(values, &silent);
        for (set, panel) in [(filter, FILTER_PANEL), (movement, MOVEMENT_PANEL)] {
            if set & (1 << wave) == 0 {
                one.push((panel, PANEL_OFF));
            }
        }
        phrase(&one)
    });
    alone.collect()
}

#[test]
fn four_waves_are_the_sum_of_each_alone() {
    let none = [(FILTER_PANEL, PANEL_OFF), (MOVEMENT_PANEL, PANEL_OFF)];
    let values = with(&four_waves(), &none);
    let most = apart(&phrase(&values), &each_alone(&values, 0, 0));
    println!("without panels: {most:.1} dBFS");
    assert!(most < -100.0, "{most}");
}

#[test]
fn a_panel_changes_any_set_of_waves() {
    let values = with(&four_waves(), &[(VIBRATO, 60.0), (WOBBLE, 1.0)]);
    let every = phrase(&values);
    for filter in 1..16 {
        // Every set comes up for Movement too.
        let movement = filter * 7 % 16;
        let sets = [
            (FILTER_WAVES, filter as f32),
            (MOVEMENT_WAVES, movement as f32),
        ];
        let whole = phrase(&with(&values, &sets));
        let most = apart(&whole, &each_alone(&values, filter, movement));
        println!("filter {filter}, movement {movement}: {most:.1} dBFS");
        assert!(most < -100.0, "{filter} {movement}: {most}");
        assert_eq!(whole == every, filter == 15 && movement == 15, "{filter}");
    }
    let all = [(FILTER_WAVES, 15.0), (MOVEMENT_WAVES, 15.0)];
    assert!(phrase(&with(&values, &all)) == every);
}

#[test]
fn a_wave_that_is_off_or_not_added_makes_no_sound() {
    for (state, level) in [(WAVE_3_STATE, LEVEL_3), (WAVE_4_STATE, LEVEL_4)] {
        let silent = phrase(&with(&four_waves(), &[(level, -60.0)]));
        assert!(silent != phrase(&four_waves()));
        for choice in [WAVE_NOT_ADDED, WAVE_OFF] {
            assert!(phrase(&with(&four_waves(), &[(state, choice)])) == silent);
        }
    }
    // Back after a while, it is as loud as it was.
    let note = on(0, 0, 50, 100);
    let quiet = with(&four_waves(), &[(LEVEL_1, -60.0), (LEVEL_2, -60.0)]);
    let turns = [
        note,
        set(4_800, WAVE_3_STATE, WAVE_OFF),
        set(4_800, WAVE_4_STATE, WAVE_OFF),
        set(9_601, WAVE_3_STATE, WAVE_ON),
        set(9_601, WAVE_4_STATE, WAVE_ON),
    ];
    let (stays, _) = play(&quiet, RATE, 512, 96_000, &[note]);
    let (back, _) = play(&quiet, RATE, 512, 96_000, &turns);
    // The filter rings on for a moment.
    assert!(peak(&back[7_200..9_600]) < 1e-6);
    let change = decibels((power(&back[48_000..]) / power(&stays[48_000..])).sqrt());
    assert!(change.abs() < 0.1, "{change}");
}

#[test]
fn with_more_waves_a_panel_changes_exactly_its_own() {
    let values = with(&four_waves(), &[(WAVE_4_STATE, WAVE_NOT_ADDED)]);
    // Wave 2 is off, and the filter still has only that one.
    let off = with(&values, &[(WAVE_2_ON, 0.0)]);
    let none = phrase(&with(&off, &[(FILTER_PANEL, PANEL_OFF)]));
    let only = phrase(&with(&off, &[(FILTER_WAVES, ONLY_WAVE_2)]));
    assert!(apart(&only, &[none]) < -100.0);
    // Without any that is there, it has them all, as a song from elsewhere may ask for.
    let every = phrase(&values);
    assert!(phrase(&with(&values, &[(FILTER_WAVES, 8.0)])) == every);
    assert!(phrase(&with(&two_waves(), &[(FILTER_WAVES, 12.0)])) == phrase(&two_waves()));
    // One that is not there makes no difference.
    let choice = |sum| phrase(&with(&values, &[(FILTER_WAVES, sum)]));
    assert!(choice(4.0) == choice(12.0));
}

#[test]
fn waves_3_and_4_spread_the_other_way_round() {
    let power = |values: &Values| {
        let (left, right) = held(values);
        [power(&left), power(&right)]
    };
    let same = [
        (WAVE_3, SAW),
        (TUNING_3, 0.0),
        (LEVEL_3, 0.0),
        (WAVE_3_STATE, WAVE_ON),
        (WAVE_4, SAW),
        (TUNING_4, 0.0),
        (LEVEL_4, -6.0),
        (WAVE_4_STATE, WAVE_ON),
        (FINE_2, 0.0),
        (SPREAD, 100.0),
        (FILTER_PANEL, PANEL_REMOVED),
        (OUTPUT_LEVEL, -12.0),
    ];
    let alone = |more: &[(ParameterId, f32)]| power(&with(&same, more));
    let no_first = [(LEVEL_1, -60.0), (LEVEL_2, -60.0)];
    let no_second = [(WAVE_3_STATE, WAVE_OFF), (WAVE_4_STATE, WAVE_OFF)];
    let ([a, b], [c, d]) = (alone(&no_second), alone(&no_first));
    println!("waves 1 and 2: {a:.6} {b:.6}, waves 3 and 4: {c:.6} {d:.6}");
    assert!(((a / d) - 1.0).abs() < 1e-3 && ((b / c) - 1.0).abs() < 1e-3);
    assert!((a / b - 1.0).abs() > 0.01, "they can be told apart");
    // Without its partner, each stays in the middle.
    for state in [WAVE_3_STATE, WAVE_4_STATE] {
        for choice in [WAVE_NOT_ADDED, WAVE_OFF] {
            let (left, right) = held(&with(&with(&same, &no_first), &[(state, choice)]));
            assert!(left == right && peak(&left) > 0.001, "{state:?}");
        }
    }
}

/// Plays these blocks of 480 samples, and gives what the synth says after each.
fn watch(synth: &mut Synth, scope: &Scope, blocks: &[&[TimedEvent]]) -> Vec<Option<NoteNow>> {
    let (mut left, mut right) = ([0.0; 480], [0.0; 480]);
    let each = blocks.iter().map(|events| {
        process(synth, &mut left, &mut right, events);
        NoteNow::read(scope)
    });
    each.collect()
}

/// For the picture of its sound.
#[test]
fn watching_never_changes_the_sound() {
    for preset in PRESETS {
        let play = |watched: bool| {
            let mut synth = ready(preset.values, RATE, 1_000);
            synth.scope().unwrap().watch(watched);
            let (mut left, mut right) = (vec![0.0; 24_000], vec![0.0; 24_000]);
            let blocks = left.chunks_mut(1_000).zip(right.chunks_mut(1_000));
            for (block, (left, right)) in blocks.enumerate() {
                let events: &[TimedEvent] = match block {
                    0 => &[on(3, 1, 48, 100), on(700, 2, 55, 60)],
                    9 => &[off(501, 1), on(501, 3, 64, 120)],
                    15 => &[off(0, 2), off(9, 3)],
                    _ => &[],
                };
                process(&mut synth, left, right, events);
            }
            (left, right)
        };
        let unwatched = play(false);
        assert!(unwatched.0.iter().any(|sample| *sample != 0.0));
        assert!(play(true) == unwatched, "{}", preset.name);
    }
}

#[test]
fn someone_who_watches_gets_the_sound_before_and_after_the_filters() {
    // Without the filter, one wave in the middle is the same before and after, and the same
    // as what is played.
    let plain = [
        (WAVE_2_ON, 0.0),
        (SPREAD, 0.0),
        (WIDTH, 0.0),
        (THICKNESS, 0.0),
    ];
    let hear = |values: &[(ParameterId, f32)]| {
        let mut synth = ready(&with(&plain, values), RATE, 1_000);
        let scope = synth.scope().unwrap();
        scope.watch(true);
        let mut out = vec![0.0; 24_000];
        let mut other = vec![0.0; 1_000];
        for (block, out) in out.chunks_mut(1_000).enumerate() {
            let note = [on(0, 1, 45, 100), on(0, 2, 52, 100)];
            process(
                &mut synth,
                out,
                &mut other,
                if block == 0 { &note } else { &[] },
            );
        }
        let (mut before, mut after) = (vec![0.0; KEPT_AT_FIRST], vec![0.0; KEPT_AT_FIRST]);
        assert_eq!(scope.read(&mut before, &mut after), 24_000);
        (before, after, out[24_000 - KEPT_AT_FIRST..].to_vec())
    };
    let size = |sound: &[f32]| sound.iter().map(|s| s * s).sum::<f32>().sqrt();
    let apart = |a: &[f32], b: &[f32]| {
        let apart: Vec<_> = a.iter().zip(b).map(|(a, b)| a - b).collect();
        size(&apart) / size(a)
    };
    // With the filter off, all that is played should be what goes into it.
    let whole = hear(&[(FILTER_PANEL, PANEL_OFF)]).2;
    assert!(size(&whole) > 1.0);
    let still = [(RESONANCE, 0.0), (SHAPE_AMOUNT, 0.0), (WOBBLE, 0.0)];
    let on = with(&still, &[(FILTER_PANEL, PANEL_ON), (FOLLOW_PITCH, 0.0)]);
    for (cutoff, most) in [(20_000.0, 1.0), (100.0, 0.7)] {
        let (before, after, out) = hear(&with(&on, &[(CUTOFF, cutoff)]));
        assert!(apart(&out, &after) < 1e-3, "{}", apart(&out, &after));
        assert!(apart(&whole, &before) < 1e-3, "{}", apart(&whole, &before));
        assert!(size(&after) < most * size(&before));
    }
    // A wave that the filter is not for is in neither.
    let (before, after, out) = hear(&[
        (FILTER_PANEL, PANEL_ON),
        (FILTER_WAVES, ONLY_WAVE_2),
        (WAVE_2_ON, 1.0),
        (LEVEL_2, -1_000.0),
    ]);
    assert!(size(&out) > 1.0);
    assert!(size(&before).max(size(&after)) < 1e-3);
}

/// The thin line and the two dots on its pictures are drawn from this.
#[test]
fn the_newest_note_says_where_its_filter_is() {
    let values = [
        (FILTER_PANEL, PANEL_ON),
        (CUTOFF, 500.0),
        (FOLLOW_PITCH, 0.0),
        (TOUCH_BRIGHTNESS, 0.0),
        (SHAPE_AMOUNT, 2.0),
        (WOBBLE, 0.0),
        (FILTER_ATTACK, 100.0),
        (FILTER_DECAY, 100.0),
        (FILTER_SUSTAIN, 50.0),
        (FILTER_RELEASE, 200.0),
        (VOLUME_RELEASE, 300.0),
        (SWEEP_SPEED, 5.0),
    ];
    let mut synth = ready(&values, RATE, 480);
    let scope = synth.scope().unwrap();
    scope.watch(true);
    let quiet: &[TimedEvent] = &[];
    assert_eq!(watch(&mut synth, &scope, &[quiet]), [None]);

    // Each block is 10 ms.
    let start = [on(0, 1, 48, 100)];
    let mut blocks = vec![quiet; 40];
    blocks[0] = &start;
    let heard: Vec<_> = watch(&mut synth, &scope, &blocks);
    let heard: Vec<_> = heard.into_iter().map(Option::unwrap).collect();
    assert!((heard[4].filter_place - 0.5).abs() < 0.03, "{heard:?}");
    assert!((heard[14].filter_place - 1.5).abs() < 0.03, "{heard:?}");
    assert_eq!(heard[39].filter_place, 2.0);
    assert!((heard[39].filter_level - 0.5).abs() < 0.01);
    for now in &heard {
        // It opens by two octaves.
        let expected = 500.0 * (2.0 * now.filter_level).exp2();
        assert!((now.cutoff_hertz / expected - 1.0).abs() < 0.01, "{now:?}");
        assert!(now.sweep.abs() <= 1.0 && now.q > 0.5, "{now:?}");
    }
    // Five turns in a second, so two in 0.4 seconds.
    assert!((heard[39].sweep_turns - 2.0).abs() < 0.02, "{heard:?}");

    // A newer note takes over, and the old one goes on without being shown.
    let newer = [on(0, 2, 60, 100)];
    let now = watch(&mut synth, &scope, &[&newer])[0].unwrap();
    assert!(now.filter_place < 0.2 && now.sweep_turns < 0.1, "{now:?}");

    // Let go, it closes, and then there is no note.
    let up = [off(0, 1), off(0, 2)];
    let mut blocks = vec![quiet; 200];
    blocks[0] = &up;
    let heard = watch(&mut synth, &scope, &blocks);
    assert!((heard[9].unwrap().filter_place - 3.5).abs() < 0.03);
    assert_eq!(heard[199], None);
}

#[test]
fn the_newest_note_says_how_loud_and_how_bent_it_is() {
    let values = with(
        &two_waves(),
        &[
            (MOVEMENT_PANEL, PANEL_ON),
            (VIBRATO, 50.0),
            (LFO_SPEED, 4.0),
            (MOVEMENT_WAVES, ONLY_WAVE_2),
            (TUNING_1, 0.0),
            (TUNING_2, 12.0),
            (BEND_RANGE, 2.0),
            (VOLUME_ATTACK, 100.0),
            (VOLUME_DECAY, 100.0),
            (VOLUME_SUSTAIN, 50.0),
            (VOLUME_RELEASE, 200.0),
        ],
    );
    let mut synth = ready(&values, RATE, 480);
    let scope = synth.scope().unwrap();
    scope.watch(true);
    let quiet: &[TimedEvent] = &[];
    let start = [on(0, 1, 69, 100)];
    let mut blocks = vec![quiet; 60];
    blocks[0] = &start;
    let heard = watch(&mut synth, &scope, &blocks);
    let heard: Vec<_> = heard.into_iter().map(Option::unwrap).collect();
    assert!((heard[4].volume_place - 0.5).abs() < 0.01, "{heard:?}");
    assert!((heard[14].volume_place - 1.5).abs() < 0.01, "{heard:?}");
    assert_eq!(heard[59].volume_place, 2.0);
    assert!((heard[59].volume_level - 0.5).abs() < 0.001);

    // Vibrato is for Wave 2 only, so Wave 1 and the pitch of the whole stay.
    let most = |f: fn(&NoteNow) -> f32| heard.iter().map(f).fold(0.0, f32::max);
    let least = |f: fn(&NoteNow) -> f32| heard.iter().map(f).fold(0.0, f32::min);
    for end in [most(|n| n.vibrato[1]), -least(|n| n.vibrato[1])] {
        assert!((end - 0.5).abs() < 0.02, "{end}");
    }
    assert_eq!(
        (most(|n| n.vibrato[0]), least(|n| n.vibrato[0])),
        (0.0, 0.0)
    );
    assert!(heard.iter().all(|n| (n.hertz - 440.0).abs() < 0.01));
    assert!(
        heard
            .iter()
            .all(|n| n.bend == 0.0 && n.note == heard[0].note)
    );

    // The pitch wheel, and then a note that bends by itself as well.
    let up = [bend(0, 1.0)];
    let mut blocks = vec![quiet; 30];
    blocks[0] = &up;
    let now = watch(&mut synth, &scope, &blocks)[29].unwrap();
    assert!((now.bend - 2.0).abs() < 0.001, "{now:?}");
    let line = [slide(0, 1, NoteControl::Pitch, (0.0, 3.0), 4_800.0)];
    let mut blocks = vec![quiet; 20];
    blocks[0] = &line;
    let heard = watch(&mut synth, &scope, &blocks);
    assert!((heard[4].unwrap().bend - 3.5).abs() < 0.01, "{heard:?}");
    let now = heard[19].unwrap();
    assert!((now.bend - 5.0).abs() < 0.001, "{now:?}");
    assert!((now.hertz / 440.0 - (5.0_f32 / 12.0).exp2()).abs() < 1e-3);

    let newer = [on(0, 2, 60, 100)];
    let next = watch(&mut synth, &scope, &[&newer])[0].unwrap();
    assert_ne!(next.note, now.note);
}

#[test]
fn someone_who_watches_gets_the_whole_sound() {
    // Wave 2 goes past the filter.
    let values = with(&two_waves(), &[(FILTER_WAVES, ONLY_WAVE_1)]);
    let mut synth = ready(&values, RATE, 480);
    let scope = synth.scope().unwrap();
    scope.watch(true);
    let (mut left, mut right) = (vec![0.0; 4_800], vec![0.0; 4_800]);
    let blocks = left.chunks_mut(480).zip(right.chunks_mut(480));
    for (i, (left, right)) in blocks.enumerate() {
        let note = [on(37, 1, 60, 100)];
        process(&mut synth, left, right, if i == 0 { &note } else { &[] });
    }
    let mut whole = vec![0.0; 4_800];
    scope.read_whole(&mut whole);
    let middle: Vec<_> = left
        .iter()
        .zip(&right)
        .map(|(l, r)| 0.5 * (l + r))
        .collect();
    assert!(peak(&middle) > 0.01);
    for (sent, real) in whole.iter().zip(middle) {
        assert!((sent - real).abs() <= real.abs() / 4_096.0, "{sent} {real}");
    }
}

#[test]
fn when_the_newest_note_has_ended_the_one_before_is_shown() {
    let mut synth = ready(&with(&two_waves(), &[(VOLUME_RELEASE, 20.0)]), RATE, 480);
    let scope = synth.scope().unwrap();
    scope.watch(true);
    let quiet: &[TimedEvent] = &[];
    let chord = [on(0, 1, 48, 100), on(0, 2, 52, 100), on(0, 3, 64, 100)];
    let first = watch(&mut synth, &scope, &[&chord])[0].unwrap();
    let up = [off(0, 3)];
    let mut blocks = vec![quiet; 40];
    blocks[0] = &up;
    let next = watch(&mut synth, &scope, &blocks)[39].expect("two notes are still held");
    assert_ne!(next.note, first.note);
    assert!((first.hertz / next.hertz - 2.0).abs() < 0.001);
    assert!(next.hertz > 160.0, "the second of the two: {next:?}");
    blocks[0] = quiet;
    let same = watch(&mut synth, &scope, &blocks)[39].unwrap();
    assert_eq!(same.note, next.note);
}
