//! Plays pretend devices whose clocks and delays are known.

use super::*;
use crate::conductor::Conductor;
use crate::engine::tests::heap_calls;
use crate::player::BlockClock;

/// When the devices started. A real clock has run for days.
const START: f64 = 3.0e14;

/// Times are in samples of the output.
struct Rig {
    sender: InputSender,
    node: InputNode,
    meter: InputMeter,
    clock: BlockClock,
    stream: InputStream,
    rate_in: f64,
    rate_out: f64,
    /// How many samples the devices handle at a time.
    blocks: (usize, usize),
    /// How long before a block is heard it is asked for, in nanoseconds.
    lead: f64,
    /// How wrong the times that devices tell can be, in nanoseconds.
    jitter: f64,
    random: u64,
    sent: u64,
    played: u64,
    /// What was heard at each moment: the time in nanoseconds, the sample and how late the
    /// input was then, or `None` while there was no input.
    heard: Vec<(f64, f32, Option<i64>)>,
    signal: fn(f64, u64) -> f32,
}

/// Each sample is its own number, from 1.
fn numbers(_: f64, frame: u64) -> f32 {
    frame as f32 + 1.0
}

/// 1 kHz. The time is in seconds.
fn tone(time: f64, _: u64) -> f32 {
    (time * 1_000.0 * std::f64::consts::TAU).sin() as f32
}

impl Rig {
    fn new(clock: InputClock, rates: (f64, f64), blocks: (usize, usize)) -> Self {
        let rounded = ((rates.0 / 100.0).round() * 100.0) as u32;
        let nominal_out = (rates.1 / 100.0).round() * 100.0;
        let (_, controls) = Conductor::new(nominal_out);
        let (sender, receiver) = input_queue(2);
        let (node, meter) = InputNode::new(nominal_out, 1_024, receiver, &controls);
        Self {
            sender,
            node,
            meter,
            clock: controls.block_clock(),
            stream: InputStream {
                number: 1,
                sample_rate: rounded,
                clock,
            },
            rate_in: rates.0,
            rate_out: rates.1,
            blocks,
            lead: blocks.1 as f64 * 1.5e9 / rates.1,
            jitter: 0.0,
            random: 88_172_645_463_325_252,
            sent: 0,
            played: 0,
            heard: Vec::new(),
            signal: numbers,
        }
    }

    fn wobble(&mut self) -> f64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random % 2_001) as f64 / 1_000.0 * self.jitter - self.jitter
    }

    fn captured(&self, frame: u64) -> f64 {
        frame as f64 * 1e9 / self.rate_in
    }

    fn played_at(&self, frame: u64) -> f64 {
        frame as f64 * 1e9 / self.rate_out
    }

    /// The input device hands over its next block.
    fn send(&mut self) {
        let frames = self.sent..self.sent + self.blocks.0 as u64;
        let signal = self.signal;
        let sound = |frame| signal(self.captured(frame) / 1e9, frame);
        let left: Vec<f32> = frames.clone().map(sound).collect();
        let right: Vec<f32> = left.iter().map(|sample| -sample).collect();
        let nanos = (START + self.captured(self.sent) + self.wobble()) as u64;
        let block = InputBlock {
            sides: [&left, &right],
            nanos,
            position: Some(self.sent as i64),
            stream: self.stream,
        };
        assert_eq!(heap_calls(|| self.sender.send(block)), 0);
        self.sent = frames.end;
    }

    /// The output device asks for its next block.
    fn play(&mut self) {
        let frames = self.blocks.1;
        let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
        let nanos = START + self.played_at(self.played) + self.wobble();
        self.clock.set(nanos as u64);
        let output = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        assert_eq!(heap_calls(|| self.node.process(&[], output)), 0);
        let arrival = self.node.arrival().now();
        for (at, (left, right)) in left.iter().zip(&right).enumerate() {
            assert_eq!(*right, -*left);
            let time = self.played_at(self.played + at as u64);
            let delay = arrival.place.map(|place| arrival.start - place);
            self.heard.push((time, *left, delay));
        }
        self.played += frames as u64;
    }

    /// Lets both devices run until this many seconds have been played.
    fn run_to(&mut self, seconds: f64) {
        while (self.played as f64) < seconds * self.rate_out {
            let arrives = self.captured(self.sent + self.blocks.0 as u64);
            if arrives <= self.played_at(self.played) - self.lead {
                self.send();
            } else {
                self.play();
            }
        }
    }

    /// Checks that everything from this second on is exactly the input that was captured as
    /// much earlier as the node says. Returns that delay.
    fn check_numbers(&self, from: f64) -> i64 {
        let first = (from * self.rate_out) as usize;
        let delay = self.heard[first].2.expect("there is input");
        for (frame, (_, sample, late)) in self.heard.iter().enumerate().skip(first) {
            assert_eq!(*late, Some(delay), "frame {frame}");
            let expected = (frame as i64 - delay + 1) as f32;
            assert_eq!(*sample, expected, "frame {frame}");
        }
        delay
    }

    /// The same for the tone, whose clock may differ. Returns the largest error.
    fn worst_tone(&self, from: f64) -> f32 {
        let first = (from * self.rate_out) as usize;
        let nominal = (self.rate_out / 100.0).round() * 100.0;
        let errors = self.heard[first..].iter().map(|(time, sample, late)| {
            let late = late.expect("there is input") as f64 / nominal;
            (sample - tone(time / 1e9 - late, 0)).abs()
        });
        errors.fold(0.0, f32::max)
    }
}

const SAME: (f64, f64) = (48_000.0, 48_000.0);

#[test]
fn one_device_gives_every_sample_as_it_came() {
    for blocks in [(64, 64), (128, 64), (64, 256), (441, 512), (512, 32)] {
        for clock in [InputClock::SameDevice, InputClock::Shared] {
            let mut rig = Rig::new(clock, SAME, blocks);
            rig.run_to(1.0);
            let delay = rig.check_numbers(0.5);
            // The output asks for a block one and a half blocks early, and needs all of it.
            // The input hands over a whole block, and one is kept in hand.
            let most = 2 * blocks.0 + blocks.1 * 5 / 2 + 1;
            assert!(delay as usize <= most, "{blocks:?} {clock:?}: {delay}");
            assert_eq!(rig.meter.delay(), Some(delay as u32));
        }
    }
}

#[test]
fn a_little_noise_in_the_times_changes_nothing_on_one_device() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    rig.jitter = 20_000.0;
    rig.run_to(5.0);
    rig.check_numbers(0.5);
}

#[test]
fn two_clocks_stay_together() {
    for parts_per_million in [-150.0, 0.0, 150.0] {
        let rate = 48_000.0 * (1.0 + parts_per_million / 1e6);
        let mut rig = Rig::new(InputClock::Separate, (rate, 48_000.0), (128, 128));
        rig.signal = tone;
        rig.run_to(60.0);
        // 0.01 is about a twelfth of a sample.
        let worst = rig.worst_tone(20.0);
        assert!(worst < 0.01, "{parts_per_million}: {worst}");
        // Nothing was lost or left out on the way, which a jump in the delay would be.
        let late = rig.heard.last().unwrap().2;
        assert!(rig.heard[48_000..].iter().all(|heard| heard.2 == late));
    }
}

#[test]
fn noise_in_the_times_of_two_clocks_is_smoothed() {
    let mut rig = Rig::new(InputClock::Separate, (48_004.0, 47_998.0), (128, 128));
    rig.signal = tone;
    rig.jitter = 50_000.0;
    rig.run_to(60.0);
    let worst = rig.worst_tone(30.0);
    assert!(worst < 0.05, "{worst}");
}

#[test]
fn another_sample_rate_is_matched() {
    for (rate_in, rate_out) in [
        (44_100.0, 48_000.0),
        (48_000.0, 44_100.0),
        (96_000.0, 48_000.0),
        (16_000.0, 48_000.0),
    ] {
        let mut rig = Rig::new(InputClock::Separate, (rate_in, rate_out), (256, 128));
        rig.signal = tone;
        rig.run_to(20.0);
        let worst = rig.worst_tone(15.0);
        assert!(worst < 0.01, "{rate_in} to {rate_out}: {worst}");
    }
}

#[test]
fn samples_that_the_device_skipped_become_silence() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    rig.run_to(1.0);
    let delay = rig.check_numbers(0.5);
    // Two blocks never came.
    let lost = rig.sent + 1..rig.sent + 129;
    rig.sent += 128;
    let before = rig.heard.len();
    rig.run_to(2.0);
    // Nothing arrives for that long, so the sound stops. Every sample after it has its own
    // place, and is no later than before.
    let mut lost_numbers = lost.clone().collect::<std::collections::BTreeSet<_>>();
    let mut next = before as i64 - delay + 1;
    for (frame, (_, sample, late)) in rig.heard.iter().enumerate().skip(before) {
        let Some(late) = *late else {
            assert_eq!(*sample, 0.0);
            continue;
        };
        assert!(late >= delay);
        let number = (frame as i64 - late + 1) as u64;
        // Only silence was left out on the way.
        for left_out in next as u64..number {
            assert!(lost_numbers.remove(&left_out), "{left_out}");
        }
        next = number as i64 + 1;
        let expected = if lost_numbers.remove(&number) {
            0
        } else {
            number
        };
        assert_eq!(*sample, expected as f32, "frame {frame}");
    }
    assert!(lost_numbers.is_empty());
    assert_eq!(rig.check_numbers(1.5), delay);
    assert_eq!(rig.meter.lost(), 128);
}

#[test]
fn when_the_output_skips_the_input_keeps_its_time() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    rig.run_to(1.0);
    let delay = rig.check_numbers(0.5);
    // The device moved on by three blocks without asking for them.
    rig.played += 192;
    let before = rig.heard.len();
    rig.run_to(2.0);
    for (frame, (_, sample, late)) in rig.heard.iter().enumerate().skip(before) {
        assert_eq!(*late, Some(delay));
        assert_eq!(*sample, (frame as i64 + 192 - delay + 1) as f32);
    }
    assert_eq!(rig.meter.lost(), 192);
}

#[test]
fn input_that_comes_late_loses_nothing() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    rig.run_to(1.0);
    let delay = rig.check_numbers(0.5);
    // The output runs five times before the input gets its turn.
    let before = rig.heard.len();
    for _ in 0..5 {
        rig.play();
    }
    rig.run_to(2.0);
    // Without the silence while it waited, every sample follows the one before it.
    let heard = rig.heard[before..].iter().filter(|heard| heard.2.is_some());
    let first = before as i64 - delay + 1;
    for (expected, (_, sample, late)) in (first..).zip(heard) {
        assert_eq!(*sample, expected as f32);
        assert!(late.unwrap() >= delay);
    }
    assert_eq!(rig.meter.lost(), 0);
    rig.check_numbers(1.5);
}

#[test]
fn nothing_is_heard_without_input_and_it_comes_back_by_itself() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    for _ in 0..100 {
        rig.play();
    }
    assert!(rig.heard.iter().all(|heard| heard.1 == 0.0));
    assert_eq!(rig.meter.delay(), None);
    // The input started later than the output.
    rig.sent = rig.played;
    rig.run_to(1.0);
    rig.check_numbers(0.5);

    // It is unplugged for a second. Another device then starts to count from its own number.
    while rig.played < 96_000 {
        rig.play();
    }
    assert!(rig.heard[60_000..].iter().all(|heard| heard.1 == 0.0));
    rig.sent = rig.played;
    rig.stream.number = 2;
    rig.run_to(3.0);
    rig.check_numbers(2.5);
}

#[test]
fn an_engine_that_paused_does_not_play_old_sound() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    rig.run_to(0.5);
    // Nobody reads for ten seconds, which is more than the queue holds.
    for _ in 0..7_500 {
        rig.send();
    }
    let paused = rig.sent - rig.played;
    rig.played = rig.sent;
    let before = rig.heard.len();
    rig.run_to(12.0);
    for (frame, (_, sample, late)) in rig.heard.iter().enumerate().skip(before + 24_000) {
        let delay = late.expect("there is input");
        let played = frame as i64 + paused as i64;
        assert_eq!(*sample, (played - delay + 1) as f32);
    }
}

#[test]
fn without_times_there_is_silence() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    for _ in 0..100 {
        rig.send();
        rig.clock.set(0);
        let (mut left, mut right) = ([9.0; 64], [9.0; 64]);
        let output = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        rig.node.process(&[], output);
        assert_eq!((left, right), ([0.0; 64], [0.0; 64]));
    }
}

#[test]
fn a_block_in_parts_has_one_time() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    let mut sound = Vec::new();
    for block in 0..100 {
        rig.send();
        rig.clock
            .set((START + rig.played_at(block * 64 + 128)) as u64);
        // The engine was asked for more than it renders at once.
        for _ in 0..2 {
            let (mut left, mut right) = ([9.0; 32], [9.0; 32]);
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            rig.node.process(&[], output);
            sound.extend(left);
        }
    }
    let first = sound[640];
    assert!(first > 1.0);
    assert!((sound[640..].iter().zip(0..)).all(|(sample, i)| *sample == first + i as f32));
}

#[test]
fn the_meter_shows_the_highest_level() {
    let mut rig = Rig::new(InputClock::SameDevice, SAME, (64, 64));
    rig.signal = |_, frame| if frame == 9_000 { -1.5 } else { 0.25 };
    rig.run_to(1.0);
    let peak = rig.meter.take();
    assert_eq!((peak.left, peak.right), (1.5, 1.5));
    rig.run_to(1.5);
    assert_eq!(rig.meter.take().left, 0.25);
}
