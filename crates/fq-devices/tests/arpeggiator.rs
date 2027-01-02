//! What the arpeggiator sends. Whole songs with it are tested in `fq-compiler`.

use fq_devices::arpeggiator::{
    Arpeggiator, FADE, ID, KEEP_GOING, LENGTH, OCTAVES, ORDER, Order, REPEATS, SPEED, START, STEPS,
};
use fq_engine::device::{
    Device, DeviceEvent, DeviceKind, EventBuffer, NoteKey, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: f64 = 48_000.0;
const MOST: usize = 4_096;
/// A sixteenth at 120 quarter notes a minute.
const STEP: usize = 6_000;

/// Runs one arpeggiator and writes down what it sends.
struct Test {
    device: Arpeggiator,
    bpm: f64,
    /// Where the song is, in samples, while it plays.
    song: Option<usize>,
    /// How many samples have passed.
    done: usize,
    waiting: Vec<TimedEvent>,
    /// The sample, pitch and velocity of each note that began, and its key.
    started: Vec<(usize, u8, u8, NoteKey)>,
    /// The sample at which each note ended.
    ended: Vec<(usize, NoteKey)>,
}

impl Test {
    fn new(song: Option<usize>) -> Self {
        let mut device = Arpeggiator::new();
        device.prepare(&ProcessConfig {
            sample_rate: RATE,
            max_frames: MOST,
        });
        Self {
            device,
            bpm: 120.0,
            song,
            done: 0,
            waiting: Vec::new(),
            started: Vec::new(),
            ended: Vec::new(),
        }
    }

    fn event(&mut self, event: DeviceEvent) {
        self.event_in(0, event);
    }

    /// Something that happens this many samples from now.
    fn event_in(&mut self, samples: usize, event: DeviceEvent) {
        let frame = self.done + samples;
        self.waiting.push(TimedEvent { frame, event });
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        self.event(DeviceEvent::SetParameter { id, value });
    }

    /// The key is the same number as the pitch.
    fn press(&mut self, pitch: u8) {
        self.event(on(pitch));
    }

    fn let_go(&mut self, pitch: u8) {
        self.event(off(pitch));
    }

    fn run(&mut self, frames: usize, block: usize) {
        let mut left = frames;
        while left > 0 {
            let frames = left.min(block);
            self.call(frames);
            left -= frames;
        }
    }

    fn call(&mut self, frames: usize) {
        let end = self.done + frames;
        let now: Vec<_> = (self.waiting.iter())
            .filter(|event| event.frame < end || event.frame == self.done)
            .map(|event| TimedEvent {
                frame: event.frame - self.done,
                ..*event
            })
            .collect();
        self.waiting
            .retain(|event| event.frame >= end && event.frame != self.done);
        let mut sent = EventBuffer::new(256);
        let (mut left, mut right) = ([0.0; MOST], [0.0; MOST]);
        let quarter = RATE * 60.0 / self.bpm;
        self.device.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut left[..frames],
                right: &mut right[..frames],
            },
            events: &now,
            sent: &mut sent,
            transport: Transport {
                playing: self.song.is_some(),
                bpm: self.bpm,
                position: self.song.unwrap_or(0) as f64 / quarter,
            },
        });
        for event in sent.events() {
            assert!(event.frame <= frames);
            let at = self.done + event.frame;
            match event.event {
                DeviceEvent::NoteOn {
                    key,
                    pitch,
                    velocity,
                } => {
                    assert_eq!(self.sounding(), 0, "two notes at once");
                    self.started.push((at, pitch, velocity, key));
                }
                DeviceEvent::NoteOff { key } => self.ended.push((at, key)),
                other => panic!("{other:?} was sent"),
            }
        }
        self.done = end;
        if let Some(song) = &mut self.song {
            *song += frames;
        }
    }

    fn sounding(&self) -> usize {
        for (_, key) in &self.ended {
            assert!(self.started.iter().any(|(.., other)| other == key));
        }
        self.started.len() - self.ended.len()
    }

    fn pitches(&self) -> Vec<u8> {
        self.started.iter().map(|(_, pitch, ..)| *pitch).collect()
    }

    fn starts(&self) -> Vec<usize> {
        self.started.iter().map(|(at, ..)| *at).collect()
    }
}

fn on(pitch: u8) -> DeviceEvent {
    DeviceEvent::NoteOn {
        key: NoteKey(pitch.into()),
        pitch,
        velocity: pitch + 20,
    }
}

fn off(pitch: u8) -> DeviceEvent {
    let key = NoteKey(pitch.into());
    DeviceEvent::NoteOff { key }
}

#[test]
fn it_describes_itself() {
    let descriptor = Arpeggiator::new().descriptor();
    assert_eq!(descriptor.id, ID);
    assert_eq!(descriptor.kind, DeviceKind::Notes);
    let names: Vec<_> = descriptor.parameters.iter().map(|p| &*p.name).collect();
    assert_eq!(
        names,
        [
            "Order",
            "Speed",
            "Range",
            "Note length",
            "Keep going",
            "Start at step",
            "Each note plays",
            "Fade"
        ]
    );
    let speed = &descriptor.parameters[1].kind;
    assert!(matches!(speed, ParameterKind::Choice { names, .. } if names.len() == STEPS.len()));
}

#[test]
fn each_order_plays_as_its_name_says() {
    for (order, expected) in [
        (0.0, [60, 64, 67, 60, 64, 67, 60]),
        (1.0, [67, 64, 60, 67, 64, 60, 67]),
        (2.0, [60, 64, 67, 64, 60, 64, 67]),
        (3.0, [64, 67, 60, 64, 67, 60, 64]),
    ] {
        let mut test = Test::new(None);
        test.set(ORDER, order);
        for pitch in [64, 67, 60] {
            test.press(pitch);
        }
        test.run(7 * STEP, 512);
        assert_eq!(test.pitches(), expected, "{order}");
        // Each has the velocity of its own key.
        assert!(test.started.iter().all(|(_, p, v, _)| *v == p + 20));
    }
    for count in 1..5 {
        let places = (0..20).map(|step| Order::UpAndDown.place(step, count));
        assert!(places.clone().all(|place| place < count));
        assert_eq!(places.max(), Some(count - 1));
    }
}

#[test]
fn the_range_adds_octaves_and_leaves_out_what_is_too_high() {
    let mut test = Test::new(None);
    test.set(OCTAVES, 2.0);
    test.press(60);
    test.press(67);
    test.run(7 * STEP, 512);
    assert_eq!(test.pitches(), [60, 67, 72, 79, 84, 91, 60]);

    let mut test = Test::new(None);
    test.set(OCTAVES, 3.0);
    test.press(110);
    test.press(120);
    test.run(4 * STEP, 512);
    assert_eq!(test.pitches(), [110, 120, 122, 110]);
}

#[test]
fn steps_are_on_the_grid_of_the_song_at_any_block_size() {
    // Odd tempos, and one where every other sixteenth is exactly between two samples.
    for (bpm, speed) in [
        (120.0, 2.0),
        (97.3, 1.0),
        (173.0, 0.0),
        (128.0, 2.0),
        (144.0, 2.0),
    ] {
        let step = STEPS[speed as usize] * RATE * 60.0 / bpm;
        let play = |block| {
            // The song is well under way, and not at the start of a step.
            let mut test = Test::new(Some(1_000_003));
            test.bpm = bpm;
            test.set(SPEED, speed);
            test.press(60);
            test.press(64);
            test.event_in(30_001, on(67));
            test.run(100_000, block);
            (test.started, test.ended)
        };
        let whole = play(MOST);
        for block in [1, 7, 64, 511, 512] {
            assert_eq!(play(block), whole, "{bpm} at {block}");
        }
        let first = (1_000_003.0 / step).ceil();
        for (i, (at, ..)) in whole.0.iter().enumerate() {
            let exact = (first + i as f64) * step - 1_000_003.0;
            assert!((*at as f64 - exact).abs() <= 0.501, "{at} is not {exact}");
        }
    }
}

#[test]
fn a_chord_on_the_grid_plays_at_once() {
    for block in [64, 6_000 / 3, MOST] {
        let mut test = Test::new(Some(0));
        test.event_in(2 * STEP, on(60));
        test.event_in(2 * STEP, on(64));
        // It ends on the grid, where the next one begins. The old one gets no step there.
        for event in [off(60), off(64), on(50)] {
            test.event_in(5 * STEP, event);
        }
        test.event_in(7 * STEP, off(50));
        test.run(10 * STEP, block);
        assert_eq!(test.pitches(), [60, 64, 60, 50, 50]);
        assert_eq!(test.starts(), [2, 3, 4, 5, 6].map(|step| step * STEP));
        assert_eq!(test.sounding(), 0);
    }
}

#[test]
fn without_the_song_it_starts_with_the_first_key() {
    for block in [1, 100, MOST] {
        let mut test = Test::new(None);
        test.event_in(777, on(60));
        test.event_in(900, on(64));
        test.run(777 + 3 * STEP + 1, block);
        let starts = [0, 1, 2, 3].map(|step| 777 + step * STEP);
        assert_eq!(test.starts(), starts);
        assert_eq!(test.pitches(), [60, 64, 60, 64]);
        // And again after a rest.
        for pitch in [60, 64] {
            test.let_go(pitch);
        }
        test.run(1_000, block);
        assert_eq!(test.sounding(), 0);
        test.press(72);
        test.run(1, block);
        assert_eq!(test.starts()[4], 777 + 3 * STEP + 1_001);
    }
}

#[test]
fn a_note_lasts_its_share_of_the_step() {
    for (length, samples) in [(5.0, 300), (60.0, 3_600), (100.0, STEP)] {
        let mut test = Test::new(None);
        test.set(LENGTH, length);
        test.press(60);
        test.run(4 * STEP, 333);
        for ((start, .., key), (end, other)) in test.started.iter().zip(&test.ended) {
            assert_eq!((end - start, key), (samples, other));
        }
        assert!(test.ended.len() >= 3);
    }
}

#[test]
fn a_change_of_speed_counts_from_the_last_step() {
    let mut test = Test::new(None);
    test.press(60);
    test.run(STEP + 100, 128);
    test.set(SPEED, 0.0);
    test.run(STEP, 128);
    assert_eq!(test.starts(), [0, STEP, STEP + 3_000, 2 * STEP]);
}

#[test]
fn letting_go_ends_it_at_once() {
    let mut test = Test::new(None);
    test.press(60);
    test.press(64);
    test.run(100, 64);
    test.let_go(60);
    test.run(100, 64);
    assert_eq!(test.sounding(), 1);
    test.let_go(64);
    test.run(3 * STEP, 64);
    assert_eq!(test.pitches(), [60]);
    assert_eq!(test.ended, [(200, test.started[0].3)]);
}

#[test]
fn it_can_keep_going_until_the_next_chord() {
    let mut test = Test::new(None);
    test.set(KEEP_GOING, 1.0);
    for pitch in [60, 64] {
        test.press(pitch);
    }
    test.run(100, 64);
    for pitch in [60, 64] {
        test.let_go(pitch);
    }
    test.run(4 * STEP - 100, 64);
    assert_eq!(test.pitches(), [60, 64, 60, 64]);
    // A new chord takes over in time, from its first note.
    test.run(50, 64);
    test.press(70);
    test.press(72);
    test.run(2 * STEP, 64);
    assert_eq!(test.pitches()[4..], [60, 70, 72]);
    assert_eq!(test.starts()[5..], [5 * STEP, 6 * STEP]);
    // Turning it off ends what nobody holds.
    test.let_go(72);
    test.set(KEEP_GOING, 0.0);
    test.run(3 * STEP, 64);
    assert!(test.pitches()[7..].iter().all(|pitch| *pitch == 70));
    test.let_go(70);
    test.run(1, 64);
    assert_eq!(test.sounding(), 0);
}

#[test]
fn a_cut_ends_everything_and_forgets_the_keys() {
    for keep_going in [0.0, 1.0] {
        let mut test = Test::new(Some(0));
        test.set(KEEP_GOING, keep_going);
        test.press(60);
        test.run(100, 64);
        test.event(DeviceEvent::Cut);
        // Even in a call without any samples.
        test.call(0);
        assert_eq!(test.sounding(), 0);
        test.run(3 * STEP, 64);
        test.let_go(60);
        test.run(STEP, 64);
        assert_eq!(test.pitches(), [60]);
    }
}

#[test]
fn the_same_pitch_twice_plays_once() {
    let mut test = Test::new(None);
    test.press(60);
    test.press(64);
    let key = NoteKey(1);
    test.event(DeviceEvent::NoteOn {
        key,
        pitch: 60,
        velocity: 1,
    });
    test.run(4 * STEP, 512);
    assert_eq!(test.pitches(), [60, 64, 60, 64]);
    // One of the two keys still holds it.
    test.event(DeviceEvent::NoteOff { key });
    test.run(2 * STEP, 512);
    assert_eq!(test.pitches()[4..], [60, 64]);
}

#[test]
fn no_number_of_keys_or_events_leaves_a_note() {
    let mut test = Test::new(Some(12_345));
    test.set(OCTAVES, 3.0);
    test.set(SPEED, 0.0);
    test.bpm = 300.0;
    for round in 0_u32..20 {
        for i in 0..100_u8 {
            let step = usize::from(i) * 13 + round as usize;
            test.event_in(step, on(i));
            test.event_in(step + 4_000, off(i));
        }
        test.run(6_000, 1 + 97 * round as usize);
        assert_eq!(test.sounding(), 0);
    }
    assert!(!test.started.is_empty());
}

const C: u8 = 60;
const E: u8 = 64;
const G: u8 = 67;

/// A held chord of C, E and G that keeps going, with its steps joined up.
fn going() -> Test {
    let mut test = Test::new(None);
    test.set(KEEP_GOING, 1.0);
    test.set(LENGTH, 100.0);
    for pitch in [C, E, G] {
        test.press(pitch);
    }
    test
}

/// A key that joins the chord, or leaves it.
fn join(test: &mut Test, pitch: u8) {
    test.event(DeviceEvent::Join {
        key: NoteKey(pitch.into()),
    });
    test.press(pitch);
    test.let_go(pitch);
}

#[test]
fn a_note_that_joins_is_added_and_one_that_is_there_leaves() {
    let mut test = going();
    for pitch in [C, E, G] {
        test.let_go(pitch);
    }
    test.run(3 * STEP, 512);
    join(&mut test, 72);
    test.run(4 * STEP, 512);
    // The steps go on where they were, so the fourth is the new note.
    assert_eq!(test.pitches()[3..], [72, C, E, G]);
    join(&mut test, E);
    test.run(3 * STEP, 512);
    assert_eq!(test.pitches()[7..], [G, 72, C]);
    // A key that does not join starts a new chord.
    test.press(62);
    test.run(2 * STEP, 512);
    assert_eq!(test.pitches()[10..], [62, 62]);
}

#[test]
fn the_arpeggio_stops_when_its_last_note_leaves() {
    let mut test = going();
    for pitch in [C, E, G] {
        test.let_go(pitch);
    }
    test.run(STEP, 512);
    for pitch in [C, E, G] {
        join(&mut test, pitch);
    }
    test.run(4 * STEP, 512);
    assert_eq!(test.sounding(), 0);
    let so_far = test.pitches().len();
    test.run(4 * STEP, 512);
    assert_eq!(test.pitches().len(), so_far);
}

#[test]
fn without_keep_going_a_joining_key_is_an_ordinary_one() {
    let mut test = Test::new(None);
    test.press(C);
    join(&mut test, E);
    test.run(2 * STEP, 512);
    assert_eq!(test.pitches(), [C, C]);
}

#[test]
fn every_note_stays_on_its_step_while_the_chord_changes() {
    for playing in [None, Some(0)] {
        let mut test = Test::new(playing);
        test.set(KEEP_GOING, 1.0);
        test.press(C);
        test.let_go(C);
        // The same numbers each time.
        let mut seed = 7_u32;
        let mut below = |limit: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % limit
        };
        for _ in 0..100 {
            let pitch = 61 + below(12) as u8;
            test.run(1 + below(9_000) as usize, 512);
            join(&mut test, pitch);
        }
        test.run(4 * STEP, 512);
        assert!(test.started.len() > 20);
        for (at, ..) in &test.started {
            assert_eq!(at % STEP, 0, "playing: {playing:?}");
        }
    }
}

#[test]
fn it_starts_from_the_chosen_note_of_the_chord() {
    let mut test = going();
    // The second, as its choices count from 0.
    test.set(START, 1.0);
    test.run(4 * STEP, 512);
    assert_eq!(test.pitches(), [E, G, C, E]);
}

#[test]
fn each_note_can_play_more_than_once() {
    let mut test = going();
    test.set(REPEATS, 2.0);
    test.run(7 * STEP, 512);
    assert_eq!(test.pitches(), [C, C, C, E, E, E, G]);
}

#[test]
fn each_round_fades_until_silent_and_a_new_key_starts_it_again() {
    let mut test = going();
    test.set(FADE, 50.0);
    test.run(12 * STEP, 512);
    let velocities: Vec<_> = test.started.iter().map(|(_, _, v, _)| *v).collect();
    // Each key's velocity is 20 more than its pitch.
    assert_eq!(velocities, [80, 84, 87, 40, 42, 44]);
    join(&mut test, 72);
    test.run(4 * STEP, 512);
    let velocities: Vec<_> = test.started[6..].iter().map(|(_, _, v, _)| *v).collect();
    assert_eq!(velocities, [80, 84, 87, 92]);
}

#[test]
fn letting_go_of_the_kept_notes_ends_them() {
    let mut test = going();
    test.run(STEP, 512);
    for pitch in [C, E, G] {
        test.let_go(pitch);
    }
    test.event(DeviceEvent::LetGoKept);
    test.run(STEP, 512);
    assert_eq!(test.sounding(), 0);
    let so_far = test.pitches().len();
    test.run(4 * STEP, 512);
    assert_eq!(test.pitches().len(), so_far);
}
