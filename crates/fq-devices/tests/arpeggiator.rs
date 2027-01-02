//! What the arpeggiator sends. Whole songs with it are tested in `fq-compiler`.

use fq_devices::arpeggiator::{
    Arpeggiator, ID, KEEP_GOING, LENGTH, OCTAVES, ORDER, OWN, Order, PATTERN_LENGTH, PATTERN_STEPS,
    SPEED, STEPS, join_id, loudness_id, note_id,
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
        names[..7],
        [
            "Order",
            "Speed",
            "Range",
            "Note length",
            "Keep going",
            "Your own",
            "Steps"
        ]
    );
    assert_eq!(names.len(), 7 + 3 * PATTERN_STEPS);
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

/// Every swing that the app offers: the length of its step, and how late the second is, in
/// ticks. There are 80,640 in a quarter note.
const SWINGS: [(f64, f64); 8] = [
    (20_160.0, 1_613.0),
    (20_160.0, 3_226.0),
    (20_160.0, 4_838.0),
    (20_160.0, 6_720.0),
    (40_320.0, 3_226.0),
    (40_320.0, 6_451.0),
    (40_320.0, 9_677.0),
    (40_320.0, 13_440.0),
];
const TICKS: f64 = 80_640.0;

fn swing((step, late): (f64, f64)) -> DeviceEvent {
    DeviceEvent::Swing {
        step: step as i64,
        late: late as i64,
        ticks_per_quarter: TICKS as i64,
    }
}

/// Where something written at this tick is heard, in whole ticks as a written note is.
fn heard((step, late): (f64, f64), tick: f64) -> f64 {
    let tick = tick.round();
    let into = tick % (2.0 * step);
    let moved = if into <= step {
        late * into / step
    } else {
        late * (2.0 * step - into) / step
    };
    tick + moved.round()
}

#[test]
fn steps_start_and_end_where_swing_puts_them_at_any_block_size() {
    // Well under way, and not at the start of a step.
    const FROM: usize = 1_000_003;
    for swung in SWINGS {
        for (speed, step) in STEPS.into_iter().enumerate() {
            for (bpm, length) in [(120.0, 60.0), (173.0, 100.0), (97.3, 5.0)] {
                let samples_per_tick = RATE * 60.0 / bpm / TICKS;
                let play = |block| {
                    let mut test = Test::new(Some(FROM));
                    test.bpm = bpm;
                    test.event(swing(swung));
                    test.set(SPEED, speed as f32);
                    test.set(LENGTH, length);
                    test.press(60);
                    test.press(64);
                    test.run(150_000, block);
                    (test.started, test.ended)
                };
                let whole = play(MOST);
                for block in [1, 64, 256] {
                    assert_eq!(play(block), whole, "{swung:?} {step} at {block}");
                }
                let sample =
                    |step_ticks: f64| heard(swung, step_ticks) * samples_per_tick - FROM as f64;
                let place = |line: usize| line as f64 * step * TICKS;
                let first = (0..).find(|line| sample(place(*line)) > -0.5).unwrap();
                let count = (first..)
                    .take_while(|line| sample(place(*line)) < 149_999.0)
                    .count();
                assert_eq!(whole.0.len(), count, "{swung:?} {step}");
                for (i, (at, .., key)) in whole.0.iter().enumerate() {
                    let start = place(first + i);
                    let off = *at as f64 - sample(start);
                    assert!(off.abs() <= 0.501, "{swung:?} {step}: {off}");
                    if let Some((end, other)) = whole.1.get(i) {
                        let exact = sample(start + step * TICKS * f64::from(length) / 100.0);
                        let off = *end as f64 - exact;
                        assert!(off.abs() <= 0.501, "{swung:?} {step}: end {off}");
                        assert_eq!(other, key);
                    }
                }
            }
        }
    }
}

#[test]
fn without_swing_or_without_the_song_every_step_is_where_it_was() {
    let play = |song, event: Option<DeviceEvent>| {
        let mut test = Test::new(song);
        test.bpm = 144.0;
        if let Some(event) = event {
            test.event(event);
        }
        test.press(60);
        test.press(64);
        test.run(200_000, 256);
        (test.started, test.ended)
    };
    for song in [Some(1_000_003), None] {
        let before = play(song, None);
        let straight = play(song, Some(swing((40_320.0, 0.0))));
        assert_eq!(straight, before);
        let swung = play(song, Some(swing(SWINGS[3])));
        // There is no beat to swing against while the song is stopped.
        assert_eq!(swung == before, song.is_none());
        // A swing that makes no sense changes nothing.
        for (step, late, ticks_per_quarter) in [
            (0, 0, 960),
            (-240, 24, 960),
            (i64::MAX, 24, 960),
            (240, 24, 0),
            (240, 24, i64::MIN),
        ] {
            let event = DeviceEvent::Swing {
                step,
                late,
                ticks_per_quarter,
            };
            let bad = play(song, Some(event));
            assert_eq!(bad, before, "{step} {late} {ticks_per_quarter}");
        }
    }
}

#[test]
fn a_step_that_has_played_does_not_play_again_when_the_swing_grows() {
    let mut test = Test::new(Some(0));
    test.press(60);
    test.press(64);
    // The second step plays at once, and then it would be 2,000 samples later.
    test.run(STEP + 100, 64);
    test.event(swing(SWINGS[3]));
    test.run(3 * STEP - 100, 64);
    assert_eq!(test.starts(), [0, STEP, 2 * STEP, 3 * STEP + 2_000]);
    // Back again. The next one is on the even grid at once.
    test.event(swing((20_160.0, 0.0)));
    test.run(2 * STEP, 64);
    assert_eq!(test.starts()[4..], [4 * STEP, 5 * STEP]);
    // The song goes back to its start, where the same steps play once more.
    test.song = Some(0);
    test.event(swing(SWINGS[3]));
    test.run(2 * STEP + 1, 64);
    let again = [0, STEP + 2_000, 2 * STEP].map(|at| 6 * STEP + at);
    assert_eq!(test.starts()[6..], again);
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

/// An arpeggiator that plays these notes of the chord, each for all of its step.
fn with_pattern(song: Option<usize>, notes: &[u8]) -> Test {
    let mut test = Test::new(song);
    test.set(OWN, 1.0);
    test.set(LENGTH, 100.0);
    test.set(PATTERN_LENGTH, notes.len() as f32 - 1.0);
    for (step, note) in notes.iter().enumerate() {
        test.set(note_id(step), f32::from(*note));
    }
    test
}

fn hold(test: &mut Test, pitches: [u8; 3]) {
    for pitch in pitches {
        test.press(pitch);
    }
}

#[test]
fn a_new_pattern_goes_up_through_eight_steps() {
    let mut test = Test::new(None);
    test.set(OWN, 1.0);
    hold(&mut test, [67, 60, 64]);
    test.run(9 * STEP, 512);
    assert_eq!(test.pitches(), [60, 64, 67, 72, 76, 79, 84, 88, 60]);
}

#[test]
fn a_step_names_a_note_of_the_chord_and_goes_on_an_octave_higher() {
    let mut test = with_pattern(None, &[3, 1, 4, 8]);
    // "As played" does not count in a pattern of your own.
    test.set(ORDER, 3.0);
    hold(&mut test, [67, 60, 64]);
    test.run(5 * STEP, 512);
    assert_eq!(test.pitches(), [67, 60, 72, 88, 67]);
}

#[test]
fn an_empty_step_is_a_rest() {
    let mut test = with_pattern(None, &[1, 0, 2, 0]);
    hold(&mut test, [60, 64, 67]);
    test.run(5 * STEP, 512);
    assert_eq!(test.starts(), [0, 2 * STEP, 4 * STEP]);
    assert_eq!(test.pitches(), [60, 64, 60]);
}

#[test]
fn each_step_is_louder_or_softer_than_the_key() {
    let mut test = with_pattern(None, &[1, 1, 1, 1]);
    test.set(loudness_id(1), 50.0);
    test.set(loudness_id(2), 200.0);
    test.set(loudness_id(3), 10.0);
    // The key is pressed with its pitch and 20.
    test.press(100);
    test.run(4 * STEP, 512);
    let loud: Vec<_> = test.started.iter().map(|(.., v, _)| *v).collect();
    assert_eq!(loud, [120, 60, 127, 12]);
}

#[test]
fn a_joined_note_lasts_through_the_next_step() {
    for song in [None, Some(0)] {
        let mut test = with_pattern(song, &[1, 2, 3, 1]);
        test.set(join_id(0), 1.0);
        test.set(join_id(1), 1.0);
        // There is no step after the last one to join it to.
        test.set(join_id(3), 1.0);
        test.set(LENGTH, 50.0);
        hold(&mut test, [60, 64, 67]);
        test.run(5 * STEP, 512);
        assert_eq!(test.starts(), [0, 3 * STEP, 4 * STEP]);
        assert_eq!(test.pitches(), [60, 60, 60]);
        let ends: Vec<_> = test.ended.iter().map(|(at, _)| *at).collect();
        assert_eq!(ends[..2], [2 * STEP + STEP / 2, 3 * STEP + STEP / 2]);
    }
}

#[test]
fn the_whole_pattern_plays_once_in_each_octave() {
    let mut test = with_pattern(None, &[2, 1]);
    test.set(OCTAVES, 2.0);
    hold(&mut test, [60, 64, 67]);
    test.run(7 * STEP, 512);
    assert_eq!(test.pitches(), [64, 60, 76, 72, 88, 84, 64]);
}

#[test]
fn every_step_of_a_pattern_starts_on_its_sample_at_any_block_size() {
    for block in [1, 64, 256, MOST] {
        let mut test = with_pattern(Some(0), &[1, 0, 2, 3, 1]);
        test.set(join_id(2), 1.0);
        hold(&mut test, [60, 64, 67]);
        test.run(10 * STEP, block);
        let expected = [0, 2, 4, 5, 7, 9].map(|step| step * STEP);
        assert_eq!(test.starts(), expected, "{block}");
    }
}

#[test]
fn changing_the_pattern_while_it_plays_leaves_no_note_hanging() {
    let mut test = with_pattern(Some(0), &[1; 16]);
    hold(&mut test, [60, 64, 67]);
    let mut random = 7_u32;
    let mut below = |limit: u32| {
        random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (random >> 16) % limit
    };
    for _ in 0..10_000 {
        let step = below(PATTERN_STEPS as u32) as usize;
        match below(5) {
            0 => test.set(note_id(step), below(9) as f32),
            1 => test.set(join_id(step), below(2) as f32),
            2 => test.set(PATTERN_LENGTH, below(16) as f32),
            3 => test.set(OWN, below(2) as f32),
            _ => test.set(loudness_id(step), 10.0 + below(190) as f32),
        }
        test.run(below(2_000) as usize + 1, 256);
        assert!(test.sounding() <= 1);
    }
    for pitch in [60, 64, 67] {
        test.let_go(pitch);
    }
    test.run(1, 1);
    assert_eq!(test.sounding(), 0);
}
