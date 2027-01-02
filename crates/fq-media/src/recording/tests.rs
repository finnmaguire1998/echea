use std::cell::Cell;
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

use fq_engine::conductor::{Conductor, ConductorControls};
use fq_engine::input::{InputBlock, InputClock, InputNode, InputSender, InputStream, input_queue};
use fq_engine::plan::{Node, Stereo, StereoMut};
use fq_engine::player::BlockClock;
use fq_engine::record::{RecordControls, RecordNode, Window};
use fq_format::recording_file;

use super::*;

const RATE: u32 = 48_000;
const FRAMES: usize = 480;
/// At 120 beats a minute, with 960 ticks in a quarter note.
const SPEED: f64 = 25.0;
/// How late the devices are, beside what the engine knows.
const LATENCY: u32 = 700;
/// How late the engine's input is: two blocks.
const DELAY: u64 = 2 * FRAMES as u64;
const SECOND: u64 = 48_000;

/// A folder that is deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("fq-recorder-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn files(&self) -> usize {
        fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A singer who sings exactly what they hear: the song, whose every sample holds its own
/// number. They hear it late, and the microphone is late too.
struct Rig {
    conductor: Conductor,
    song: ConductorControls,
    sender: InputSender,
    input: InputNode,
    node: Option<RecordNode>,
    controls: RecordControls,
    recorder: Recorder,
    worker: Worker,
    clock: BlockClock,
    /// Samples since the start.
    now: u64,
    /// What is sung at each sample that is heard.
    sung: fn(u64) -> f32,
    is_plugged_in: bool,
    folder: Folder,
    free: Arc<AtomicU64>,
}

fn number(heard: u64) -> f32 {
    (heard % 4_000_000) as f32 / 8_388_608.0
}

impl Rig {
    fn new() -> Self {
        let (conductor, mut song) = Conductor::new(RATE.into());
        let (sender, receiver) = input_queue(1);
        let (input, _) = InputNode::new(RATE.into(), FRAMES, receiver, &song);
        let (node, controls, feed) = RecordNode::new(RATE.into(), 1, 0, &input, &song);
        let free = Arc::new(AtomicU64::new(u64::MAX));
        let space = Arc::clone(&free);
        let settings = Settings {
            sample_rate: RATE,
            latency: LATENCY,
            free_space: Box::new(move |_| Some(space.load(Ordering::Relaxed))),
        };
        let (recorder, worker) = Recorder::by_hand(feed, settings);
        song.set_tempo(SPEED).unwrap();
        song.commit();
        let clock = song.block_clock();
        let mut rig = Self {
            conductor,
            song,
            sender,
            input,
            node: Some(node),
            controls,
            recorder,
            worker,
            clock,
            now: 0,
            sung: number,
            is_plugged_in: true,
            folder: Folder::new(),
            free,
        };
        rig.controls.arm(true).unwrap();
        rig.song.commit();
        rig.run(SECOND);
        rig
    }

    fn block(&mut self) {
        let nanos = |frame: u64| 1_000_000_000 + frame * 1_000_000_000 / u64::from(RATE);
        // What is captured now was played this much earlier.
        let sing = |frame: u64| {
            let heard = (self.now + frame).checked_sub(DELAY + u64::from(LATENCY));
            heard.map_or(0.0, self.sung)
        };
        let samples: Vec<f32> = (0..FRAMES as u64).map(sing).collect();
        if self.is_plugged_in {
            self.sender.send(InputBlock {
                sides: [&samples, &samples],
                nanos: nanos(self.now),
                position: Some(self.now as i64),
                stream: InputStream {
                    number: 1,
                    sample_rate: RATE,
                    clock: InputClock::SameDevice,
                },
            });
        }
        self.clock.set(nanos(self.now + DELAY));
        let mut buffers = [[0.0_f32; FRAMES]; 6];
        let [a, b, c, d, e, f] = &mut buffers;
        fn out<'a>(left: &'a mut [f32], right: &'a mut [f32]) -> StereoMut<'a> {
            StereoMut { left, right }
        }
        self.conductor.process(&[], out(a, b));
        self.input.process(&[], out(c, d));
        let inputs = [Stereo { left: a, right: b }, Stereo { left: c, right: d }];
        if let Some(node) = &mut self.node {
            node.process(&inputs, out(e, f));
        }
        self.now += FRAMES as u64;
        self.worker.turn(Duration::from_millis(10));
    }

    fn run(&mut self, samples: u64) {
        assert_eq!(samples % FRAMES as u64, 0);
        for _ in 0..samples / FRAMES as u64 {
            self.block();
        }
    }

    /// Starts the song, and returns the number of its first sample.
    fn play(&mut self, tick: i64, window: Option<Window>) -> u64 {
        self.controls.record(window).unwrap();
        self.song.play_from(tick).unwrap();
        self.song.commit();
        self.now
    }

    fn stop(&mut self) {
        self.song.stop().unwrap();
        self.song.commit();
        self.run(SECOND / 10);
    }

    fn events(&self) -> Vec<Event> {
        std::iter::from_fn(|| self.recorder.next_event()).collect()
    }

    #[track_caller]
    fn finished(&self) -> Recording {
        let events = self.events();
        let mut finished = events.into_iter().filter_map(|event| match event {
            Event::Finished(recording) | Event::Kept(recording) => Some(recording),
            _ => None,
        });
        let recording = finished.next().expect("a recording");
        assert!(finished.next().is_none());
        recording
    }
}

/// Checks that a take holds exactly what was sung along with these samples of the song.
#[track_caller]
fn check(recording: &Recording, take: &Take, first: u64, samples: u64) {
    assert_eq!(take.shown.end - take.shown.start, samples);
    let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
    assert_eq!(sound.len() as u64, samples);
    for (found, heard) in sound.iter().zip(first..) {
        assert_eq!(*found, number(heard));
    }
}

#[test]
fn a_recording_lands_on_the_exact_sample() {
    let mut rig = Rig::new();
    let path = rig.folder.file("take.wav");
    rig.recorder.record_to(path.clone());
    let first = rig.play(960, Some(Window::Everything));
    rig.run(2 * SECOND);
    rig.stop();
    let recording = rig.finished();
    assert_eq!(recording.path, path);
    assert_eq!((recording.sample_rate, recording.channels), (RATE, 1));
    assert_eq!(recording.ended, Ended::Stopped);
    assert!(recording.gaps.is_empty());
    let [take] = &recording.takes[..] else {
        panic!("{:?}", recording.takes);
    };
    check(&recording, take, first, 2 * SECOND);
    assert_eq!(
        (take.tick, take.end_tick),
        (Some(960), Some(960 + 96_000 / 25))
    );
    // What the microphone captured then, and how far that was moved.
    assert_eq!(take.correction, DELAY as i64 + i64::from(LATENCY));
    assert_eq!(take.captured + take.correction, take.shown.start as i64);
    let file = recording_file::repair(&path).unwrap();
    assert!(!file.was_damaged);
    assert_eq!(file.frames, recording.frames);
}

#[test]
fn a_punch_shows_only_its_part_and_keeps_the_rest() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    // From a second and a tick into the song, for half a second.
    let part = 1_921..2_881;
    let first = rig.play(0, Some(Window::Part(part.clone())));
    rig.run(3 * SECOND);
    rig.stop();
    let recording = rig.finished();
    let take = &recording.takes[0];
    check(&recording, take, first + 1_921 * 25, 24_000);
    assert_eq!((take.tick, take.end_tick), (Some(1_921), Some(2_881)));
    // Dragging an edge shows what was sung before and after it.
    let hidden = take.shown.start - 1_921 * 25;
    let all = Take {
        shown: hidden..hidden + 3 * SECOND,
        ..take.clone()
    };
    check(&recording, &all, first, 3 * SECOND);
}

#[test]
fn each_pass_of_a_loop_is_a_take() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    // Two seconds and a bit.
    rig.song.set_range(100_000, Some(960..4_801)).unwrap();
    let first = rig.play(0, Some(Window::Everything));
    rig.run(6 * SECOND);
    rig.stop();
    let mut recording = rig.finished();
    let loop_samples = 3_841 * 25;
    let edge = first + 4_801 * 25;
    let takes = &recording.takes;
    assert_eq!(takes.len(), 3);
    check(&recording, &takes[0], first, 4_801 * 25);
    check(&recording, &takes[1], edge, loop_samples);
    let last = first + 6 * SECOND - edge - loop_samples;
    check(&recording, &takes[2], edge + loop_samples, last);
    let places = takes.iter().map(|take| (take.tick, take.pass));
    assert!(places.eq([(Some(0), 0), (Some(960), 1), (Some(960), 2)]));
    assert_eq!(takes[0].shown.end, takes[1].shown.start);

    // The last is about 2,900 ticks long.
    recording.drop_short_last_pass(2_000);
    assert_eq!(recording.takes.len(), 3);
    recording.drop_short_last_pass(3_000);
    assert_eq!(recording.takes.len(), 2);
    // Only a pass that was cut short is dropped.
    recording.drop_short_last_pass(3_000);
    assert_eq!(recording.takes.len(), 2);
}

/// So that someone can note them down, and a crash does not lose where each of them belongs.
#[test]
fn each_take_is_told_when_it_begins_and_ends() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    rig.song.set_range(100_000, Some(960..4_801)).unwrap();
    rig.play(0, Some(Window::Everything));
    let told = |rig: &Rig| {
        let events = rig.events().into_iter();
        let takes = events.filter_map(|event| match event {
            Event::Take {
                number,
                take,
                is_over,
            } => Some((number, take, is_over)),
            _ => None,
        });
        takes.collect::<Vec<_>>()
    };
    rig.run(SECOND);
    let first = told(&rig);
    let [(0, begun, false)] = &first[..] else {
        panic!("{first:?}");
    };
    assert_eq!((begun.tick, begun.end_tick), (Some(0), None));
    rig.run(5 * SECOND);
    let later = told(&rig);
    let order: Vec<_> = later.iter().map(|(n, _, is_over)| (*n, *is_over)).collect();
    assert_eq!(order, [(0, true), (1, false), (1, true), (2, false)]);
    rig.stop();
    let last = told(&rig);
    assert_eq!(last.len(), 0, "the recording itself says so");
    // They are the same as those of the recording.
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    rig.play(960, Some(Window::Part(1_000..2_000)));
    rig.run(3 * SECOND);
    rig.stop();
    let events = rig.events();
    let mut takes = events.iter().filter_map(|event| match event {
        Event::Take { take, is_over, .. } => Some((take, *is_over)),
        _ => None,
    });
    let (begun, ended) = (takes.next().unwrap(), takes.next().unwrap());
    let Some(Event::Finished(recording)) = events.last() else {
        panic!("{events:?}");
    };
    assert_eq!(ended, (&recording.takes[0], true));
    let same = |take: &Take| (take.shown.start, take.tick, take.skipped, take.captured);
    assert_eq!(same(begun.0), same(ended.0));
    assert!(!begun.1);
}

#[test]
fn a_short_recording_without_a_loop_is_never_dropped() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    rig.play(0, Some(Window::Everything));
    rig.run(4_800);
    rig.stop();
    let mut recording = rig.finished();
    recording.drop_short_last_pass(100_000);
    assert_eq!(recording.takes.len(), 1);
}

#[test]
fn recording_that_begins_while_playing_still_has_the_start() {
    let mut rig = Rig::new();
    let first = rig.play(0, None);
    rig.run(3 * SECOND);
    assert_eq!(rig.folder.files(), 0, "nobody asked for it yet");
    rig.recorder.record_to(rig.folder.file("take.wav"));
    rig.controls.record(Some(Window::Everything)).unwrap();
    rig.song.commit();
    rig.run(SECOND);
    rig.controls.record(None).unwrap();
    rig.song.commit();
    rig.run(SECOND);
    rig.stop();
    let recording = rig.finished();
    let take = &recording.takes[0];
    check(&recording, take, first + 3 * SECOND, SECOND);
    assert!(take.shown.start >= 3 * SECOND, "the run-up is there too");
    assert!(recording.frames >= 5 * SECOND);
}

#[test]
fn a_file_that_is_named_late_still_gets_everything() {
    let mut rig = Rig::new();
    let first = rig.play(0, Some(Window::Everything));
    rig.run(3 * SECOND);
    assert_eq!(rig.events(), [Event::NeedsFile]);
    rig.stop();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    rig.run(480);
    let recording = rig.finished();
    check(&recording, &recording.takes[0], first, 3 * SECOND);
}

#[test]
fn starting_again_makes_another_recording() {
    let mut rig = Rig::new();
    for name in ["1.wav", "2.wav"] {
        rig.recorder.record_to(rig.folder.file(name));
    }
    let first = rig.play(0, Some(Window::Everything));
    rig.run(SECOND);
    let second = rig.play(960, Some(Window::Everything));
    rig.run(SECOND);
    rig.stop();
    let events = rig.events();
    let recordings: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Finished(recording) => Some(recording),
            _ => None,
        })
        .collect();
    let [one, two] = recordings[..] else {
        panic!("{events:?}");
    };
    check(one, &one.takes[0], first, SECOND);
    check(two, &two.takes[0], second, SECOND);
    assert_eq!(two.takes[0].tick, Some(960));
}

#[test]
fn what_was_just_played_can_be_kept() {
    let mut rig = Rig::new();
    // Nobody pressed Record. Two passes of a second, and a half.
    rig.song.set_range(100_000, Some(0..1_920)).unwrap();
    let first = rig.play(0, None);
    rig.run(SECOND * 5 / 2);
    rig.stop();
    rig.run(SECOND);
    assert_eq!(rig.folder.files(), 0);
    assert!(rig.recorder.remembered() > 3 * SECOND);
    rig.recorder.keep(rig.folder.file("kept.wav"));
    rig.run(480);
    let recording = rig.finished();
    let takes = &recording.takes;
    assert_eq!(takes.len(), 3);
    check(&recording, &takes[0], first, SECOND);
    check(&recording, &takes[1], first + SECOND, SECOND);
    check(&recording, &takes[2], first + 2 * SECOND, SECOND / 2);
    assert!(takes.iter().map(|take| take.pass).eq(0..3));
    // It can be kept again, for example after undoing.
    rig.recorder.keep(rig.folder.file("again.wav"));
    rig.run(480);
    assert_eq!(rig.finished().takes, recording.takes);
}

#[test]
fn what_was_played_without_the_song_has_no_place_and_no_silence_before_it() {
    let mut rig = Rig::new();
    rig.sung = |_| 0.0;
    rig.run(5 * SECOND);
    rig.sung = |_| 0.25;
    let began = rig.now;
    rig.run(2 * SECOND);
    rig.recorder.keep(rig.folder.file("kept.wav"));
    rig.run(480);
    let recording = rig.finished();
    let [take] = &recording.takes[..] else {
        panic!("{:?}", recording.takes);
    };
    assert_eq!((take.tick, take.skipped), (None, take.shown.start));
    // It begins a moment before the sound. The silence before it is hidden, not gone.
    let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
    let silent = sound.iter().take_while(|sample| **sample == 0.0).count() as u32;
    assert!((1..=RATE / 10).contains(&silent), "{silent}");
    assert!(take.shown.start > 4 * SECOND, "{began} {:?}", take.shown);
}

#[test]
fn silence_before_the_first_note_of_a_song_is_hidden_and_counted() {
    let mut rig = Rig::new();
    rig.sung = |_| 0.0;
    rig.play(960, None);
    rig.run(SECOND);
    rig.sung = |_| 0.5;
    rig.run(2 * SECOND);
    rig.stop();
    rig.recorder.keep(rig.folder.file("kept.wav"));
    rig.run(480);
    let recording = rig.finished();
    let take = &recording.takes[0];
    assert_eq!(take.tick, Some(960));
    // The clip starts this much later than the tick.
    let seconds = take.skipped as f64 / f64::from(RATE);
    assert!((0.85..1.0).contains(&seconds), "{seconds}");
    let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
    assert_eq!(sound.len() as u64 + take.skipped, 3 * SECOND);
}

#[test]
fn only_two_minutes_are_remembered_and_never_on_the_disk() {
    let mut rig = Rig::new();
    let first = rig.play(0, None);
    rig.run(200 * SECOND);
    assert_eq!(rig.recorder.remembered(), 120 * SECOND);
    assert_eq!(rig.folder.files(), 0);
    rig.recorder.keep(rig.folder.file("kept.wav"));
    rig.run(480);
    let recording = rig.finished();
    assert_eq!(recording.frames, 120 * SECOND);
    let take = &recording.takes[0];
    let length = take.shown.end - take.shown.start;
    // The song began before what is remembered, so the clip starts that much later.
    assert_eq!(take.tick, Some(0));
    check(&recording, take, first + take.skipped, length);
    // The last of it is still on its way through the devices.
    let late = DELAY + u64::from(LATENCY);
    assert_eq!(length + take.skipped, 200 * SECOND + 480 - late);
}

#[test]
fn disarming_forgets_everything() {
    let mut rig = Rig::new();
    rig.run(5 * SECOND);
    assert!(rig.recorder.remembered() > 0);
    rig.controls.arm(false).unwrap();
    rig.song.commit();
    rig.run(480);
    assert_eq!(rig.recorder.remembered(), 0);
    rig.recorder.keep(rig.folder.file("kept.wav"));
    rig.run(480);
    assert_eq!(rig.events(), [Event::NothingToKeep]);
    assert_eq!(rig.folder.files(), 0);
    // The memory itself holds nothing either.
    assert!(rig.worker.holds_only_silence());
}

#[test]
fn a_recording_longer_than_the_memory_is_whole() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    let first = rig.play(0, Some(Window::Everything));
    rig.run(80 * SECOND);
    rig.stop();
    let recording = rig.finished();
    check(&recording, &recording.takes[0], first, 80 * SECOND);

    rig.recorder.record_to(rig.folder.file("long.wav"));
    rig.sung = |heard| number(heard / 4);
    let first = rig.play(0, Some(Window::Everything));
    rig.run(300 * SECOND);
    rig.stop();
    let recording = rig.finished();
    let take = &recording.takes[0];
    let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
    assert_eq!(sound.len() as u64, 300 * SECOND);
    let is_right = |(heard, found): (u64, &f32)| *found == number(heard / 4);
    assert!((first..).zip(&sound).all(is_right));
}

#[test]
fn the_length_is_saved_while_recording() {
    let mut rig = Rig::new();
    let path = rig.folder.file("take.wav");
    rig.recorder.record_to(path.clone());
    rig.play(0, Some(Window::Everything));
    for seconds in 1..6 {
        rig.run(SECOND);
        // What a crash at this moment would leave.
        let copy = rig.folder.file("copy.wav");
        fs::copy(&path, &copy).unwrap();
        let on_disk = recording_file::repair(&copy).unwrap().frames;
        let lost = seconds * SECOND - on_disk.min(seconds * SECOND);
        assert!(lost < SECOND / 4, "{lost} samples at {seconds} seconds");
        let header = fs::read(&path).unwrap();
        let said = u32::from_le_bytes(*header[76..].first_chunk().unwrap()) / 3;
        assert!(u64::from(said) + 2 * SECOND > seconds * SECOND);
    }
}

#[test]
fn a_disk_that_fills_up_ends_the_recording_cleanly() {
    let mut rig = Rig::new();
    let path = rig.folder.file("take.wav");
    // Enough for 29 minutes on top of what must stay free.
    rig.free
        .store(KEEP_FREE + 29 * 60 * 144_000, Ordering::Relaxed);
    rig.recorder.record_to(path.clone());
    let first = rig.play(0, Some(Window::Everything));
    rig.run(3 * SECOND);
    let low: Vec<_> = rig.events();
    assert!(
        matches!(&low[..], [Event::Started(_), Event::Take { .. }, Event::SpaceIsLow { seconds_left }]
            if (28 * 60..=29 * 60).contains(seconds_left)),
        "{low:?}"
    );
    rig.free.store(KEEP_FREE - 1, Ordering::Relaxed);
    rig.run(3 * SECOND);
    let recording = rig.finished();
    assert_eq!(recording.ended, Ended::DiskFull);
    let take = &recording.takes[0];
    let length = take.shown.end - take.shown.start;
    assert!(length > 2 * SECOND);
    check(&recording, take, first, length);
    assert!(!recording_file::repair(&path).unwrap().was_damaged);
    // The song plays on, and nothing else is written.
    let before = fs::metadata(&path).unwrap().len();
    rig.run(3 * SECOND);
    rig.stop();
    assert_eq!(fs::metadata(&path).unwrap().len(), before);
    assert_eq!(rig.events(), []);
}

#[test]
fn a_full_disk_is_noticed_before_it_starts() {
    let mut rig = Rig::new();
    rig.free.store(KEEP_FREE - 1, Ordering::Relaxed);
    rig.recorder.record_to(rig.folder.file("take.wav"));
    rig.play(0, Some(Window::Everything));
    rig.run(SECOND);
    let full = Event::Failed(ErrorKind::StorageFull);
    assert_eq!(rig.events(), [full]);
    assert_eq!(rig.folder.files(), 0);
}

#[test]
fn a_file_that_cannot_be_made_is_reported_once() {
    let mut rig = Rig::new();
    let path = rig.folder.file("missing/take.wav");
    rig.recorder.record_to(path);
    rig.play(0, Some(Window::Everything));
    rig.run(SECOND);
    assert_eq!(rig.events(), [Event::Failed(ErrorKind::NotFound)]);
}

#[test]
fn an_input_that_goes_away_leaves_silence_that_is_counted() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    let first = rig.play(0, Some(Window::Everything));
    rig.run(2 * SECOND);
    rig.is_plugged_in = false;
    rig.run(SECOND / 10);
    rig.is_plugged_in = true;
    rig.run(2 * SECOND);
    rig.stop();
    let recording = rig.finished();
    let take = &recording.takes[0];
    let sound = recording_file::read(&recording.path, take.shown.clone()).unwrap();
    assert_eq!(sound.len() as u64, 2 * 2 * SECOND + SECOND / 10);
    let silent: Vec<_> = (0..sound.len()).filter(|i| sound[*i] == 0.0).collect();
    assert_eq!(silent.len() as u64, SECOND / 10);
    // Everything else is still where it belongs.
    for (at, found) in sound.iter().enumerate().filter(|(_, found)| **found != 0.0) {
        assert_eq!(*found, number(first + at as u64));
    }
    let gap = Gap {
        at: take.shown.start + silent[0] as u64,
        silent: SECOND / 10,
        cut: 0,
    };
    assert_eq!(recording.gaps, [gap]);
}

#[test]
fn a_recording_ends_even_if_the_input_never_comes_back() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    let first = rig.play(0, Some(Window::Everything));
    rig.run(2 * SECOND);
    rig.is_plugged_in = false;
    rig.run(SECOND);
    rig.stop();
    rig.run(2 * SECOND);
    let recording = rig.finished();
    let take = &recording.takes[0];
    let length = take.shown.end - take.shown.start;
    assert!(length >= 2 * SECOND - DELAY - u64::from(LATENCY));
    check(&recording, take, first, length);
}

#[test]
fn an_engine_that_goes_away_ends_the_recording() {
    let mut rig = Rig::new();
    rig.recorder.record_to(rig.folder.file("take.wav"));
    let first = rig.play(0, Some(Window::Everything));
    rig.run(2 * SECOND);
    // The sound device changed, so everything that plays is made again.
    rig.node = None;
    assert!(
        !rig.worker.turn(Duration::ZERO),
        "it has nothing left to do"
    );
    let recording = rig.finished();
    let take = &recording.takes[0];
    let length = take.shown.end - take.shown.start;
    assert_eq!(length, 2 * SECOND - DELAY - u64::from(LATENCY));
    check(&recording, take, first, length);
}

#[test]
fn samples_at_full_level_are_remembered() {
    thread_local!(static FIRST: Cell<u64> = const { Cell::new(0) });
    let mut rig = Rig::new();
    rig.sung = |heard| match heard.checked_sub(FIRST.get()) {
        // Too loud for three samples, and again a second later.
        Some(10_000..10_003) => 1.0,
        Some(58_000) => -1.5,
        _ => 0.5,
    };
    rig.recorder.record_to(rig.folder.file("take.wav"));
    FIRST.set(rig.play(0, Some(Window::Everything)));
    rig.run(3 * SECOND);
    rig.stop();
    let recording = rig.finished();
    let start = recording.takes[0].shown.start;
    assert_eq!(recording.too_loud, [start + 10_000, start + 58_000]);
    assert_eq!(recording.peak, 1.5);
}

#[test]
fn a_new_latency_counts_from_the_next_recording() {
    let mut rig = Rig::new();
    rig.recorder.set_latency(LATENCY + 48);
    rig.recorder.record_to(rig.folder.file("take.wav"));
    let first = rig.play(0, Some(Window::Everything));
    rig.run(SECOND);
    rig.stop();
    let recording = rig.finished();
    let sound = recording_file::read(&recording.path, recording.takes[0].shown.clone());
    assert_eq!(sound.unwrap()[0], number(first + 48));
}

#[test]
fn it_works_on_a_thread_of_its_own() {
    let folder = Folder::new();
    let mut rig = Rig::new();
    let (node, controls, feed) = RecordNode::new(RATE.into(), 1, 0, &rig.input, &rig.song);
    rig.node = Some(node);
    rig.controls = controls;
    let (sender, news) = std::sync::mpsc::channel();
    let settings = Settings {
        sample_rate: RATE,
        latency: LATENCY,
        free_space: Box::new(|_| None),
    };
    let recorder = Recorder::start(feed, settings, move || _ = sender.send(())).unwrap();
    recorder.record_to(folder.file("take.wav"));
    rig.controls.arm(true).unwrap();
    rig.song.commit();
    rig.run(4_800);
    let first = rig.play(0, Some(Window::Everything));
    rig.run(SECOND);
    rig.stop();
    let recording = loop {
        news.recv_timeout(Duration::from_secs(20)).expect("news");
        match recorder.next_event() {
            Some(Event::Finished(recording)) => break recording,
            _ => continue,
        }
    };
    check(&recording, &recording.takes[0], first, SECOND);
}
