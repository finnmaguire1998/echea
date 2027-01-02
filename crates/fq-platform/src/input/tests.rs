use std::sync::{Arc, Mutex};

use super::*;
use crate::outputs::DeviceKind;

fn device(id: &str, name: &str) -> InputDevice {
    InputDevice {
        id: InputId(id.into()),
        name: name.into(),
        channels: 2,
        kind: DeviceKind::Other,
    }
}

#[test]
fn a_device_is_known_by_its_lasting_id() {
    let known = KnownInput {
        id: InputId("b".into()),
        name: "My microphone".into(),
    };
    let mut list = InputList {
        devices: vec![device("a", "My microphone"), device("b", "Renamed")],
        default: None,
    };
    let found = list.find(&known);
    assert_eq!(found, Some(&device("b", "Renamed")));
    assert_eq!(known.label(&list), "Renamed");
    // Another with the same name is not the same device.
    list.devices.pop();
    assert_eq!(list.find(&known), None);
    assert_eq!(known.label(&list), "My microphone (not connected)");
}

#[test]
fn one_or_two_channels_are_picked_from_any_buffer() {
    // A device with a stream of two channels and one of one.
    let pair = [1.0, 10.0, 2.0, 20.0, 3.0, 30.0];
    let single = [100.0, 200.0, 300.0];
    let pick = |channels: InputChannels| {
        let (sender, blocks) = channel();
        let capture = Box::new(move |block: InputBlock<'_>| {
            let sides = block.sides.map(<[f32]>::to_vec);
            sender.send((sides, block.nanos, block.position)).unwrap();
        });
        let mut capture = Capture::new(capture, channels, 2);
        let stream = InputStream {
            number: 7,
            sample_rate: 1_000,
            clock: InputClock::SameDevice,
        };
        capture.take(3, (5_000, Some(40)), stream, |offset, wanted, out| {
            let first = Channels {
                count: 2,
                first: 0,
                total: 3,
            };
            let second = Channels {
                count: 1,
                first: 2,
                total: 3,
            };
            copy_from_channels(&pair, first, wanted, out, offset);
            copy_from_channels(&single, second, wanted, out, offset);
        });
        blocks.try_iter().collect::<Vec<_>>()
    };
    // The scratch space holds two frames, so there are two blocks.
    let expected = |left: [f32; 3], right: [f32; 3]| {
        vec![
            ([left[..2].to_vec(), right[..2].to_vec()], 5_000, Some(40)),
            (
                [left[2..].to_vec(), right[2..].to_vec()],
                2_005_000,
                Some(42),
            ),
        ]
    };
    let (one, two, three) = ([1.0, 2.0, 3.0], [10.0, 20.0, 30.0], [100.0, 200.0, 300.0]);
    assert_eq!(pick(InputChannels::Mono(0)), expected(one, one));
    assert_eq!(pick(InputChannels::Mono(2)), expected(three, three));
    assert_eq!(pick(InputChannels::Stereo(0)), expected(one, two));
    assert_eq!(pick(InputChannels::Stereo(1)), expected(two, three));
    // A channel that the device does not have is silent.
    assert_eq!(pick(InputChannels::Stereo(2)), expected(three, [0.0; 3]));
    assert_eq!(pick(InputChannels::Mono(9)), expected([0.0; 3], [0.0; 3]));
}

/// Pretend devices, which do what the test says.
#[derive(Clone)]
struct Fake(Arc<Mutex<State>>, &'static Slot<Capture>);

impl Fake {
    fn new() -> Self {
        Self(Arc::default(), Box::leak(Box::new(Slot::new())))
    }
}

#[derive(Default)]
struct State {
    connected: Vec<&'static str>,
    default: Option<&'static str>,
    refuses: bool,
    rate: u32,
    callbacks: u64,
    /// The device that is open.
    open: Option<String>,
    opened: u32,
    numbers: Vec<u32>,
}

struct FakeSession(Fake);

impl Drop for FakeSession {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().open = None;
    }
}

impl InputSystem for Fake {
    type Session = FakeSession;

    fn connected(&mut self, chosen: Option<&InputId>) -> Option<InputId> {
        let state = self.0.lock().unwrap();
        let id = chosen.map_or(state.default, |id| {
            state.connected.iter().copied().find(|name| *name == id.0)
        });
        id.map(|id| InputId(id.into()))
    }

    fn open(
        &mut self,
        device: &InputId,
        request: &InputRequest,
        number: u32,
    ) -> Result<(FakeSession, InputConfig), AudioError> {
        let mut state = self.0.lock().unwrap();
        assert_eq!(state.open, None, "the last one must be closed first");
        if state.refuses {
            return Err(AudioError::UnsupportedFormat);
        }
        state.open = Some(device.0.clone());
        state.opened += 1;
        state.numbers.push(number);
        let config = InputConfig {
            device: device.clone(),
            sample_rate: state.rate,
            buffer_frames: request.buffer_frames,
            delay: 0,
            clock: InputClock::Separate,
        };
        Ok((FakeSession(self.clone()), config))
    }

    fn look(&mut self, _: &FakeSession) -> Look {
        let state = self.0.lock().unwrap();
        let is_there = |open: &String| state.connected.contains(&open.as_str());
        Look {
            is_alive: state.open.as_ref().is_some_and(is_there),
            sample_rate: Some(state.rate),
            callbacks: state.callbacks,
        }
    }

    fn slot(&self) -> &Slot<Capture> {
        self.1
    }
}

struct Rig {
    fake: Fake,
    control: InputControl,
    worker: InputWorker<Fake>,
    now: Instant,
}

impl Rig {
    fn new() -> Self {
        let fake = Fake::new();
        {
            let mut state = fake.0.lock().unwrap();
            state.connected = vec!["a", "b"];
            state.default = Some("a");
            state.rate = 48_000;
        }
        let (control, worker) = InputControl::by_hand(fake.clone());
        Self {
            fake,
            control,
            worker,
            now: Instant::now(),
        }
    }

    fn start(&self, device: Option<&str>) {
        let request = InputRequest {
            device: device.map(|id| InputId(id.into())),
            channels: InputChannels::Mono(0),
            buffer_frames: 128,
            output: None,
        };
        self.control.start(request, Box::new(|_| {}));
    }

    /// Lets this much time pass, with sound or without.
    fn pass(&mut self, seconds: f32, has_sound: bool) -> Vec<InputEvent> {
        let end = self.now + Duration::from_secs_f32(seconds);
        while self.now < end {
            self.now += Duration::from_millis(100);
            if has_sound {
                self.fake.0.lock().unwrap().callbacks += 1;
            }
            assert!(self.worker.turn(self.now));
        }
        std::iter::from_fn(|| self.control.next_event()).collect()
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.fake.0.lock().unwrap());
    }

    fn open(&self) -> Option<String> {
        self.fake.0.lock().unwrap().open.clone()
    }
}

fn opened(id: &str, sample_rate: u32) -> InputEvent {
    InputEvent::Opened(InputConfig {
        device: InputId(id.into()),
        sample_rate,
        buffer_frames: 128,
        delay: 0,
        clock: InputClock::Separate,
    })
}

fn id(id: &str) -> InputId {
    InputId(id.into())
}

#[test]
fn nothing_listens_until_it_is_asked_to() {
    let mut rig = Rig::new();
    assert_eq!(rig.pass(2.0, false), []);
    assert_eq!(rig.open(), None);
    rig.start(None);
    assert_eq!(rig.pass(2.0, true), [opened("a", 48_000)]);
    rig.control.stop();
    assert_eq!(rig.pass(1.0, false), []);
    assert_eq!(rig.open(), None);
}

#[test]
fn a_chosen_device_that_leaves_is_waited_for() {
    let mut rig = Rig::new();
    rig.start(Some("b"));
    assert_eq!(rig.pass(1.0, true), [opened("b", 48_000)]);
    rig.change(|state| state.connected = vec!["a"]);
    // No other microphone takes its place. It is told once.
    assert_eq!(rig.pass(5.0, false), [InputEvent::NotConnected(id("b"))]);
    assert_eq!(rig.open(), None);
    rig.change(|state| state.connected = vec!["a", "b"]);
    assert_eq!(rig.pass(2.0, true), [opened("b", 48_000)]);
    // Each time that it starts, it is a new stream.
    assert_eq!(rig.fake.0.lock().unwrap().numbers, [1, 2]);
}

#[test]
fn a_device_that_is_away_from_the_start_is_waited_for() {
    let mut rig = Rig::new();
    rig.start(Some("c"));
    assert_eq!(rig.pass(5.0, false), [InputEvent::NotConnected(id("c"))]);
    rig.change(|state| state.connected.push("c"));
    assert_eq!(rig.pass(2.0, true), [opened("c", 48_000)]);
}

#[test]
fn without_a_choice_it_follows_the_default() {
    let mut rig = Rig::new();
    rig.start(None);
    rig.pass(1.0, true);
    rig.change(|state| state.default = Some("b"));
    assert_eq!(rig.pass(2.0, true), [opened("b", 48_000)]);
    rig.change(|state| {
        state.default = None;
        state.connected.clear();
    });
    assert_eq!(rig.pass(3.0, false), [InputEvent::NoInput]);
    rig.change(|state| {
        state.default = Some("a");
        state.connected.push("a");
    });
    assert_eq!(rig.pass(2.0, true), [opened("a", 48_000)]);
}

#[test]
fn a_new_sample_rate_opens_it_again() {
    let mut rig = Rig::new();
    rig.start(Some("a"));
    rig.pass(1.0, true);
    rig.change(|state| state.rate = 44_100);
    assert_eq!(rig.pass(2.0, true), [opened("a", 44_100)]);
}

#[test]
fn a_device_that_falls_silent_is_started_again() {
    let mut rig = Rig::new();
    rig.start(Some("a"));
    rig.pass(1.0, true);
    let events = rig.pass(4.0, false);
    assert_eq!(events, [InputEvent::Stalled, opened("a", 48_000)]);
    // The news is not repeated while it stays silent, and the attempts get rarer.
    assert!(
        rig.pass(60.0, false)
            .iter()
            .all(|event| *event == opened("a", 48_000))
    );
    let opened = rig.fake.0.lock().unwrap().opened;
    assert!((3..=8).contains(&opened), "{opened}");
}

#[test]
fn a_device_that_refuses_is_tried_again_and_reported_once() {
    let mut rig = Rig::new();
    rig.change(|state| state.refuses = true);
    rig.start(Some("a"));
    let failed = InputEvent::Failed(AudioError::UnsupportedFormat);
    assert_eq!(rig.pass(5.0, false), [failed]);
    rig.change(|state| state.refuses = false);
    assert_eq!(rig.pass(3.0, true), [opened("a", 48_000)]);
}

#[test]
fn starting_again_replaces_the_last_one_and_its_news() {
    let mut rig = Rig::new();
    rig.start(Some("a"));
    rig.pass(1.0, true);
    rig.start(Some("c"));
    rig.start(Some("b"));
    assert_eq!(rig.pass(1.0, true), [opened("b", 48_000)]);
    assert_eq!(rig.open().as_deref(), Some("b"));
}

#[test]
fn dropping_it_closes_the_device() {
    let mut rig = Rig::new();
    rig.start(Some("a"));
    rig.pass(1.0, true);
    let (control, _) = InputControl::by_hand(Fake::new());
    drop(std::mem::replace(&mut rig.control, control));
    assert!(!rig.worker.turn(rig.now));
    assert_eq!(rig.open(), None);
}

#[test]
fn delays_are_told_in_the_samples_of_the_engine() {
    let config = InputConfig {
        device: id("a"),
        sample_rate: 44_100,
        buffer_frames: 128,
        delay: 441,
        clock: InputClock::Separate,
    };
    assert_eq!(config.delay_at(48_000), 480);
    assert_eq!(config.delay_at(44_100), 441);
}
