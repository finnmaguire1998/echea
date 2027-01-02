//! Records from a pretend device whose delay is known, through everything that a real
//! recording goes through except CoreAudio.

use std::path::PathBuf;
use std::time::Duration;

use fq_engine::conductor::{Conductor, ConductorControls};
use fq_engine::engine::Engine;
use fq_engine::input::{self as engine_input, InputMeter, InputNode, input_queue};
use fq_engine::plan::{GraphSpec, Node, NodeId, Stereo, StereoMut, compile};
use fq_engine::record::{RecordControls, RecordNode, Window};
use fq_format::recording_file;
use fq_media::recording::{Event, Recorder, Recording, Settings, Worker};
use fq_platform::input::{
    InputBlock, InputChannels, InputClock, InputConfig, InputControl, InputEvent, InputRequest,
};
use fq_platform::simulated::{SimulatedConfig, SimulatedDevice};

/// 120 beats a minute at 48 kHz, with 960 ticks in a quarter note.
const SPEED: f64 = 25.0;

/// Plays each sample's own number, so that a recording of it shows where it came from.
struct Numbers(u64);

fn number(frame: u64) -> f32 {
    (frame % 8_000_000) as f32 / 8_388_608.0
}

impl Node for Numbers {
    fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
        for (left, right) in output.left.iter_mut().zip(output.right) {
            (*left, *right) = (number(self.0), number(self.0));
            self.0 += 1;
        }
    }
}

struct Studio {
    device: SimulatedDevice,
    input: InputControl,
    engine: Engine,
    clock: fq_engine::player::BlockClock,
    song: ConductorControls,
    controls: RecordControls,
    meter: InputMeter,
    recorder: Recorder,
    worker: Worker,
    opened: InputConfig,
    played: u64,
    path: PathBuf,
}

fn to_engine(block: InputBlock<'_>) -> engine_input::InputBlock<'_> {
    engine_input::InputBlock {
        sides: block.sides,
        nanos: block.nanos,
        position: block.position,
        stream: engine_input::InputStream {
            number: block.stream.number,
            sample_rate: block.stream.sample_rate,
            clock: match block.stream.clock {
                InputClock::SameDevice => engine_input::InputClock::SameDevice,
                InputClock::Shared => engine_input::InputClock::Shared,
                InputClock::Separate => engine_input::InputClock::Separate,
            },
        },
    }
}

impl Studio {
    fn new(config: SimulatedConfig, name: &str) -> Self {
        let rate = f64::from(config.sample_rate);
        let frames = config.output_frames;
        let device = SimulatedDevice::new(config);
        let (conductor, mut song) = Conductor::new(rate);
        let (mut sender, receiver) = input_queue(1);
        let (input_node, meter) = InputNode::new(rate, frames, receiver, &song);
        let (record, mut controls, feed) = RecordNode::new(rate, 1, 0, &input_node, &song);

        // The song is heard straight from the speakers. The recorded track stays quiet, as it
        // would with headphones, or the microphone would hear itself.
        let ids = [0, 1, 2, 3].map(NodeId);
        let spec = GraphSpec {
            nodes: vec![
                (ids[0], vec![]),
                (ids[1], vec![ids[0]]),
                (ids[2], vec![ids[0], ids[1]]),
                (ids[3], vec![ids[0]]),
            ],
            output: ids[3],
        };
        let nodes: Vec<(NodeId, Box<dyn Node>)> = vec![
            (ids[0], Box::new(conductor)),
            (ids[1], Box::new(input_node)),
            (ids[2], Box::new(record)),
            (ids[3], Box::new(Numbers(0))),
        ];
        let (engine, mut controller) = Engine::new(frames);
        controller
            .submit(compile(&spec, frames).unwrap(), nodes)
            .unwrap();

        let input = device.input();
        input.start(
            InputRequest {
                device: None,
                channels: InputChannels::Mono(0),
                buffer_frames: 64,
                output: None,
            },
            Box::new(move |block| sender.send(to_engine(block))),
        );
        device.catch_up();
        let Some(InputEvent::Opened(opened)) = input.next_event() else {
            panic!("the input did not open");
        };
        let settings = Settings {
            sample_rate: config.sample_rate,
            latency: opened.delay_at(config.sample_rate) + device.output_delay(),
            free_space: Box::new(|_| None),
        };
        let (recorder, worker) = Recorder::by_hand(feed, settings);
        song.set_tempo(SPEED).unwrap();
        controls.arm(true).unwrap();
        song.commit();
        let clock = song.block_clock();
        let file = format!("fq-simulated-{name}-{}.wav", std::process::id());
        let mut studio = Self {
            device,
            input,
            engine,
            clock,
            song,
            controls,
            meter,
            recorder,
            worker,
            opened,
            played: 0,
            path: std::env::temp_dir().join(file),
        };
        let _ = std::fs::remove_file(&studio.path);
        studio.run(200);
        studio
    }

    fn run(&mut self, blocks: usize) {
        for _ in 0..blocks {
            let (engine, clock) = (&mut self.engine, &self.clock);
            self.played += self.device.play_block(|left, right, nanos| {
                clock.set(nanos);
                engine.render(left, right);
            });
            self.worker.turn(Duration::from_millis(1));
        }
    }

    fn record(&mut self, blocks: usize) -> (u64, Recording) {
        self.recorder.record_to(self.path.clone());
        self.controls.record(Some(Window::Everything)).unwrap();
        self.song.play_from(0).unwrap();
        self.song.commit();
        let first = self.played;
        self.run(blocks);
        self.song.stop().unwrap();
        self.song.commit();
        self.run(200);
        let recording = loop {
            match self.recorder.next_event().expect("a recording") {
                Event::Finished(recording) => break recording,
                _ => continue,
            }
        };
        (first, recording)
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

const DEVICE: SimulatedConfig = SimulatedConfig {
    sample_rate: 48_000,
    input_frames: 64,
    output_frames: 64,
    input_delay: 37,
    output_delay: 211,
    hidden_delay: 0,
};

#[test]
fn recordings_land_on_the_exact_sample() {
    let configs = [
        DEVICE,
        SimulatedConfig {
            input_frames: 256,
            ..DEVICE
        },
        SimulatedConfig {
            output_frames: 512,
            ..DEVICE
        },
        SimulatedConfig {
            input_frames: 441,
            output_frames: 128,
            ..DEVICE
        },
        SimulatedConfig {
            input_delay: 0,
            output_delay: 0,
            ..DEVICE
        },
        SimulatedConfig {
            sample_rate: 96_000,
            output_delay: 5_000,
            ..DEVICE
        },
        SimulatedConfig {
            sample_rate: 44_100,
            input_delay: 1_999,
            ..DEVICE
        },
    ];
    for (index, config) in configs.into_iter().enumerate() {
        let mut studio = Studio::new(config, &format!("exact-{index}"));
        let (first, recording) = studio.record(1_000);
        let take = &recording.takes[0];
        let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
        assert_eq!(sound.len(), 1_000 * config.output_frames, "{config:?}");
        let mut expected = (first..).map(number);
        assert!(
            sound.iter().all(|found| Some(*found) == expected.next()),
            "{config:?}"
        );
        assert!(recording.gaps.is_empty());
        let delays = config.input_delay + config.output_delay;
        let engine = i64::from(studio.meter.delay().unwrap());
        assert_eq!(take.correction, engine + i64::from(delays));
    }
}

/// What "Check my timing" would one day find and add.
#[test]
fn a_delay_that_the_device_hides_moves_the_recording_by_as_much() {
    let config = SimulatedConfig {
        hidden_delay: 100,
        ..DEVICE
    };
    let mut studio = Studio::new(config, "hidden");
    let (first, recording) = studio.record(1_000);
    let shown = recording.takes[0].shown.clone();
    let sound = recording_file::read(&recording.path, shown.clone()).unwrap();
    assert_eq!(sound[0], number(first - 100));
    // The file holds enough to put it right later.
    let moved = shown.start + 100..shown.end;
    let sound = recording_file::read(&recording.path, moved).unwrap();
    assert_eq!(sound[0], number(first));
}

#[test]
fn unplugging_it_while_recording_keeps_the_rest_in_time() {
    let mut studio = Studio::new(DEVICE, "unplugged");
    studio.recorder.record_to(studio.path.clone());
    studio.controls.record(Some(Window::Everything)).unwrap();
    studio.song.play_from(0).unwrap();
    studio.song.commit();
    let first = studio.played;
    studio.run(1_000);
    studio.device.unplug();
    studio.run(1_000);
    studio.device.plug_in();
    studio.run(3_000);
    studio.song.stop().unwrap();
    studio.song.commit();
    studio.run(200);
    let news: Vec<_> = std::iter::from_fn(|| studio.input.next_event()).collect();
    assert!(
        matches!(&news[..], [InputEvent::NoInput, InputEvent::Opened(again)] if *again == studio.opened),
        "{news:?}"
    );
    let recording = loop {
        match studio.recorder.next_event().expect("a recording") {
            Event::Finished(recording) => break recording,
            _ => continue,
        }
    };
    let take = &recording.takes[0];
    let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
    assert_eq!(sound.len(), 5_000 * 64);
    let silent = sound.iter().filter(|sample| **sample == 0.0).count() as u64;
    assert!((60_000..80_000).contains(&silent), "{silent}");
    assert_eq!(
        recording.gaps.iter().map(|gap| gap.silent).sum::<u64>(),
        silent
    );
    for (found, frame) in sound.iter().zip(first..) {
        assert!(*found == 0.0 || *found == number(frame));
    }
}
