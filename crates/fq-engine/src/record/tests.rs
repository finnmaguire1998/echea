use super::*;
use crate::conductor::Conductor;
use crate::engine::tests::heap_calls;
use crate::input::{InputBlock, InputClock, InputSender, InputStream, input_queue};
use crate::player::BlockClock;

const RATE: f64 = 48_000.0;
const QUARTER: i64 = 960;
/// At 120 beats a minute.
const SPEED: f64 = 25.0;
const FRAMES: usize = 64;
/// Long enough for a fade to be over.
const FADE: usize = 400;

struct Rig {
    conductor: Conductor,
    song: ConductorControls,
    sender: InputSender,
    input: InputNode,
    node: RecordNode,
    controls: RecordControls,
    feed: RecordFeed,
    clock: BlockClock,
    sent: u64,
    is_read: bool,
    /// Blocks that the input misses.
    skips: u64,
    /// What came out. The input is 1 on both sides, and the clips of the track are 100.
    out: Vec<f32>,
    marks: Vec<Marked>,
    sound: Vec<f32>,
}

impl Rig {
    fn new() -> Self {
        let (conductor, mut song) = Conductor::new(RATE);
        let (sender, receiver) = input_queue(1);
        let (input, _) = InputNode::new(RATE, FRAMES, receiver, &song);
        let (node, controls, feed) = RecordNode::new(RATE, 1, 0, &input, &song);
        song.set_tempo(SPEED).unwrap();
        let clock = song.block_clock();
        let mut rig = Self {
            conductor,
            song,
            sender,
            input,
            node,
            controls,
            feed,
            clock,
            sent: 0,
            is_read: true,
            skips: 0,
            out: Vec::new(),
            marks: Vec::new(),
            sound: Vec::new(),
        };
        rig.song.commit();
        rig.run(4);
        rig.out.clear();
        rig
    }

    fn start(&self) -> i64 {
        self.sent as i64 * FRAMES as i64
    }

    fn block(&mut self) {
        let nanos = |block: u64| 1_000_000_000 + block * FRAMES as u64 * 1_000_000_000 / 48_000;
        if self.skips > 0 {
            self.skips -= 1;
        } else {
            // Each sample holds its own number, in a way that a float keeps.
            let first = self.sent * FRAMES as u64;
            let samples: Vec<f32> = (first..first + FRAMES as u64).map(number).collect();
            self.sender.send(InputBlock {
                sides: [&samples, &samples],
                nanos: nanos(self.sent),
                position: Some(first as i64),
                stream: InputStream {
                    number: 1,
                    sample_rate: 48_000,
                    clock: InputClock::SameDevice,
                },
            });
        }
        self.clock.set(nanos(self.sent + 2));
        self.sent += 1;
        let (mut silent, mut silent_too) = ([0.0; FRAMES], [0.0; FRAMES]);
        let (mut left, mut right) = ([9.0; FRAMES], [9.0; FRAMES]);
        let clips = [100.0; FRAMES];
        let (mut live, mut live_too) = ([0.0; FRAMES], [0.0; FRAMES]);
        let calls = heap_calls(|| {
            self.conductor.process(
                &[],
                StereoMut {
                    left: &mut silent,
                    right: &mut silent_too,
                },
            );
            self.input.process(
                &[],
                StereoMut {
                    left: &mut live,
                    right: &mut live_too,
                },
            );
            let stereo = |left, right| Stereo { left, right };
            let inputs = [
                stereo(&silent[..], &silent_too[..]),
                stereo(&live[..], &live_too[..]),
                stereo(&clips[..], &clips[..]),
            ];
            self.node.process(
                &inputs,
                StereoMut {
                    left: &mut left,
                    right: &mut right,
                },
            );
        });
        assert_eq!(calls, 0);
        assert_eq!(left, right);
        self.out.extend(left);
        if self.is_read {
            self.read();
        }
    }

    fn read(&mut self) {
        while let Some(piece) = self.feed.next() {
            match piece {
                Piece::Mark(mark) => self.marks.push(mark),
                Piece::Sound(frames) => {
                    let mut sound = vec![0.0; frames];
                    self.feed.take(&mut sound);
                    self.sound.extend(sound);
                }
            }
        }
    }

    fn run(&mut self, blocks: usize) {
        for _ in 0..blocks {
            self.block();
        }
    }

    fn arm(&mut self) {
        self.controls.arm(true).unwrap();
        self.song.commit();
        self.run(20);
        self.marks.clear();
        self.out.clear();
    }

    /// What the marks say, and how many samples after `from` they are.
    fn marks_after(&mut self, from: i64) -> Vec<(i64, Mark)> {
        let marks = std::mem::take(&mut self.marks).into_iter();
        marks
            .map(|marked| (marked.at - from, marked.mark))
            .collect()
    }
}

fn number(frame: u64) -> f32 {
    1.0 + (frame % 4_096) as f32 / 65_536.0
}

/// Clips are 100 and the input is about 1.
fn is_live(sample: f32) -> bool {
    (1.0..1.1).contains(&sample)
}

fn is_clips(sample: f32) -> bool {
    sample == 100.0
}

const fn ticks(samples: i64) -> i64 {
    samples / SPEED as i64
}

#[test]
fn nothing_is_passed_on_until_the_track_is_armed() {
    let mut rig = Rig::new();
    rig.run(50);
    assert!(rig.sound.is_empty() && rig.marks.is_empty());
    // Nobody hears the input either.
    assert!(rig.out.iter().all(|sample| is_clips(*sample)));
    rig.controls.arm(true).unwrap();
    rig.run(1);
    assert!(rig.marks.is_empty(), "it waits for the commit");
    rig.song.commit();
    rig.run(50);
    let [Marked { at, mark }] = rig.marks[..] else {
        panic!("{:?}", rig.marks);
    };
    assert_eq!(mark, Mark::Begin { delay: 128 });
    // Each sample says which one it is, so it must be the one that was heard when it was
    // captured. The input's first sample is two blocks before the first that is heard.
    for (place, sample) in (at..).zip(&rig.sound) {
        assert_eq!(*sample, number((place + 2 * FRAMES as i64) as u64));
    }
    assert_eq!(rig.sound.len(), 50 * FRAMES);
    rig.controls.arm(false).unwrap();
    rig.song.commit();
    rig.run(10);
    assert_eq!(rig.marks[1].mark, Mark::End);
    assert_eq!(rig.sound.len(), 50 * FRAMES);
}

#[test]
fn a_punch_is_on_the_exact_sample() {
    for (start, end) in [(1_000, 3_000), (1_001, 2_999), (64, 4_096), (999, 1_003)] {
        let mut rig = Rig::new();
        rig.arm();
        let window = ticks(start * 25)..ticks(end * 25);
        let [start, end] = [start * 25, end * 25];
        rig.controls
            .record(Some(Window::Part(window.clone())))
            .unwrap();
        rig.song.play_from(0).unwrap();
        rig.song.commit();
        let from = rig.start();
        rig.run(2_000);
        rig.song.stop().unwrap();
        rig.song.commit();
        rig.run(20);
        let stopped = 2_000 * FRAMES as i64;
        let marks = rig.marks_after(from);
        let [began, began_in, ended_in, over] = marks[..] else {
            panic!("{marks:?}");
        };
        assert_eq!(
            began,
            (
                0,
                Mark::Play {
                    tick: 0,
                    count: 0,
                    delay: 128
                }
            )
        );
        let (at, Mark::In { tick, pass, .. }) = began_in else {
            panic!("{began_in:?}");
        };
        assert_eq!((at, tick, pass), (start, window.start, 0));
        assert_eq!(ended_in, (end, Mark::Out { tick: window.end }));
        assert_eq!((over.0, over.1), (stopped, Mark::Stop { tick: 5_120 }));

        // The clips play up to that sample, and the input takes over from there.
        let sound = |at: i64| rig.out[at as usize];
        assert!((FADE as i64..start).all(|at| is_clips(sound(at))));
        assert!(!is_clips(sound(start)));
        if end - start > FADE as i64 {
            assert!((start + FADE as i64..end).all(|at| is_live(sound(at))));
            assert!(!is_live(sound(end)));
        }
        assert!((end + FADE as i64..stopped).all(|at| is_clips(sound(at))));
        // Once it stops, the singer hears themselves again.
        assert!(is_live(*rig.out.last().unwrap()));
    }
}

#[test]
fn no_change_of_source_is_a_click() {
    let mut rig = Rig::new();
    rig.arm();
    let window = Window::Part(ticks(20_000)..ticks(40_000));
    rig.controls.record(Some(window)).unwrap();
    rig.song.play_from(0).unwrap();
    rig.song.commit();
    rig.run(1_000);
    rig.controls.listen(Listen::Off).unwrap();
    rig.song.commit();
    rig.run(20);
    rig.controls.listen(Listen::Always).unwrap();
    rig.song.commit();
    rig.run(20);
    let jumps = rig.out.windows(2).map(|two| (two[1] - two[0]).abs());
    // From 100 to nothing in 5 ms, and a bit more where the curve is steepest.
    let most = jumps.fold(0.0, f32::max);
    assert!(most < 0.8, "{most}");
}

#[test]
fn a_recording_round_a_loop_is_split_on_the_exact_sample() {
    let mut rig = Rig::new();
    // The loop lasts 48,025 samples, so it never ends with a block.
    let (start, end) = (480, 480 + 1_921);
    rig.song.set_range(100_000, Some(start..end)).unwrap();
    rig.arm();
    rig.controls.record(Some(Window::Everything)).unwrap();
    rig.song.play_from(0).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(2_000);
    rig.song.stop().unwrap();
    rig.song.commit();
    rig.run(1);
    let marks = rig.marks_after(from);
    let first = end * 25;
    let second = first + 1_921 * 25;
    let place = |mark: &(i64, Mark)| match mark.1 {
        Mark::Play { tick, .. } => (mark.0, "play", tick, 0),
        Mark::In { tick, pass, .. } => (mark.0, "in", tick, pass),
        Mark::Out { tick } => (mark.0, "out", tick, 0),
        Mark::Jump { from, .. } => (mark.0, "jump", from, 0),
        Mark::Stop { tick } => (mark.0, "stop", tick, 0),
        other => panic!("{other:?}"),
    };
    let stopped = 2_000 * 64;
    let last = start + (stopped - second) / 25;
    assert_eq!(
        marks.iter().map(place).collect::<Vec<_>>(),
        [
            (0, "play", 0, 0),
            (0, "in", 0, 0),
            (first, "out", end, 0),
            (first, "jump", end, 0),
            (first, "in", start, 1),
            (second, "out", end, 0),
            (second, "jump", end, 0),
            (second, "in", start, 2),
            (stopped, "out", last, 0),
            (stopped, "stop", last, 0),
        ]
    );
    // There is no break in the sound that it hears.
    assert!(rig.out[FADE..].iter().all(|sample| is_live(*sample)));
}

#[test]
fn a_punch_inside_a_loop_comes_round_each_time() {
    let mut rig = Rig::new();
    rig.song.set_range(100_000, Some(0..960)).unwrap();
    rig.arm();
    rig.controls.record(Some(Window::Part(480..960))).unwrap();
    rig.song.play_from(0).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(1_200);
    let marks = rig.marks_after(from);
    let ins = marks.iter().filter_map(|(at, mark)| match mark {
        Mark::In { tick, pass, .. } => Some((*at, *tick, *pass)),
        _ => None,
    });
    let expected = [(12_000, 480, 0), (36_000, 480, 1), (60_000, 480, 2)];
    assert!(ins.eq(expected));
    let outs = marks
        .iter()
        .filter(|(_, mark)| matches!(mark, Mark::Out { .. }));
    assert!(outs.map(|(at, _)| *at).eq([24_000, 48_000, 72_000]));
}

#[test]
fn a_run_up_can_begin_before_the_first_bar() {
    let bar = 4 * QUARTER;
    assert_eq!(run_up(8 * bar, 2 * bar), (6 * bar, 0));
    assert_eq!(run_up(2 * bar, 2 * bar), (0, 0));
    assert_eq!(run_up(bar, 2 * bar), (0, bar));
    assert_eq!(run_up(0, 2 * bar), (0, 2 * bar));

    let mut rig = Rig::new();
    rig.arm();
    let (from_tick, count) = run_up(0, 2 * bar);
    rig.controls.record(Some(Window::Part(0..bar))).unwrap();
    rig.song.count_in(from_tick, count).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(5_000);
    let marks = rig.marks_after(from);
    let wait = 2 * bar * 25;
    let play = Mark::Play {
        tick: 0,
        count: wait as u64,
        delay: 128,
    };
    assert_eq!(marks[0], (0, play));
    assert!(matches!(marks[1], (at, Mark::In { tick: 0, .. }) if at == wait));
    assert_eq!(marks[2], (wait + bar * 25, Mark::Out { tick: bar }));
    // Before the song begins there are no clips to hear, so the singer hears themselves.
    assert!(rig.out[FADE..wait as usize].iter().all(|s| is_live(*s)));
}

#[test]
fn recording_can_be_switched_on_and_off_while_playing() {
    let mut rig = Rig::new();
    rig.arm();
    rig.song.play_from(960).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(100);
    rig.controls.record(Some(Window::Everything)).unwrap();
    rig.song.commit();
    rig.run(100);
    rig.controls.record(None).unwrap();
    rig.song.commit();
    rig.run(100);
    let marks = rig.marks_after(from);
    assert_eq!(
        marks[0],
        (
            0,
            Mark::Play {
                tick: 960,
                count: 0,
                delay: 128
            }
        )
    );
    assert!(matches!(marks[1], (6_400, Mark::In { tick: 1_216, .. })));
    assert_eq!(marks[2], (12_800, Mark::Out { tick: 1_472 }));
    assert_eq!(marks.len(), 3);
}

#[test]
fn arming_while_it_plays_says_where_the_song_is() {
    let mut rig = Rig::new();
    rig.song.play_from(960).unwrap();
    rig.song.commit();
    rig.run(100);
    let from = rig.start();
    rig.controls.arm(true).unwrap();
    rig.song.commit();
    rig.run(1);
    let marks = rig.marks_after(from);
    let tick = 960 + 6_400 / 25;
    assert_eq!(
        marks[1],
        (
            0,
            Mark::Play {
                tick,
                count: 0,
                delay: 128
            }
        )
    );
}

#[test]
fn who_is_heard_depends_on_the_button() {
    let clips_and_live = |sample: f32| (101.0..101.1).contains(&sample);
    let nothing = |sample: f32| sample == 0.0;
    // Stopped, playing, and recording.
    type Heard = fn(f32) -> bool;
    let table: [(Listen, [Heard; 3]); 3] = [
        (Listen::Auto, [is_live, is_clips, is_live]),
        (Listen::Always, [clips_and_live, clips_and_live, is_live]),
        (Listen::Off, [is_clips, is_clips, nothing]),
    ];
    for (listen, [stopped, playing, recording]) in table {
        let mut rig = Rig::new();
        rig.controls.listen(listen).unwrap();
        rig.arm();
        rig.run(20);
        let last = |rig: &Rig| *rig.out.last().unwrap();
        // The pretend clips never stop, so that this shows who would be heard.
        assert!(stopped(last(&rig)), "{listen:?} {}", last(&rig));
        rig.song.play_from(0).unwrap();
        rig.song.commit();
        rig.run(20);
        assert!(playing(last(&rig)), "{listen:?} {}", last(&rig));
        rig.controls.record(Some(Window::Everything)).unwrap();
        rig.song.commit();
        rig.run(20);
        assert!(recording(last(&rig)), "{listen:?} {}", last(&rig));
        // For safety, the app can silence it without changing the button.
        rig.controls.mute(true).unwrap();
        rig.song.commit();
        rig.run(20);
        assert!(nothing(last(&rig)), "{listen:?} {}", last(&rig));
    }
}

#[test]
fn always_hears_a_track_that_is_not_armed() {
    let mut rig = Rig::new();
    rig.controls.listen(Listen::Always).unwrap();
    rig.song.commit();
    rig.run(20);
    assert!((101.0..101.1).contains(rig.out.last().unwrap()));
    assert!(rig.sound.is_empty());
}

#[test]
fn lost_input_is_marked_and_later_sound_keeps_its_place() {
    let mut rig = Rig::new();
    rig.arm();
    let before = rig.sound.len();
    rig.skips = 3;
    rig.run(40);
    // Some of the silence is in the sound, and the rest is only told.
    let silent = rig.sound[before..].iter().filter(|s| **s == 0.0).count() as u64;
    let (mut lost, mut missing) = (0, 0);
    for marked in &rig.marks {
        match marked.mark {
            Mark::Lost { silent, cut: 0 } => lost += silent,
            Mark::Missing { frames } => missing += frames,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!((lost, lost + missing), (silent, 192));
    // Counting both, every sample is where it was captured.
    let first = rig.sound.len() - 64;
    let late = rig.sound[first];
    let between = first - (before - 64) + missing as usize;
    let expected = rig.sound[before - 64] + between as f32 / 65_536.0;
    assert!((late - expected).abs() < 1e-6);
}

#[test]
fn a_writer_that_falls_behind_finds_a_gap_of_the_right_length() {
    let mut rig = Rig::new();
    rig.arm();
    rig.sound.clear();
    // The queue holds ten seconds. Nobody reads for twelve.
    rig.is_read = false;
    rig.run(9_000);
    rig.is_read = true;
    rig.read();
    let held = rig.sound.len();
    assert!(held >= 5 * 48_000, "{held}");
    assert!(rig.marks.is_empty());
    rig.run(10);
    let Mark::Missing { frames } = rig.marks[0].mark else {
        panic!("{:?}", rig.marks);
    };
    assert_eq!(held + frames as usize, 9_000 * FRAMES);
    assert!(!rig.feed.lost_marks());
}

#[test]
fn the_end_of_a_recording_still_arrives_after_disarming() {
    let mut rig = Rig::new();
    rig.arm();
    rig.controls.record(Some(Window::Everything)).unwrap();
    rig.song.play_from(0).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(100);
    rig.sound.clear();
    rig.controls.arm(false).unwrap();
    rig.song.stop().unwrap();
    rig.song.commit();
    rig.run(1_000);
    let marks = rig.marks_after(from);
    let names: Vec<_> = marks.iter().map(|(_, mark)| mark_name(mark)).collect();
    assert_eq!(names, ["play", "in", "out", "end"]);
    assert_eq!(marks[2].0, 6_400);
    // The input is two blocks late, and then there is half a second to spare.
    assert_eq!(rig.sound.len(), 24_000 + 2 * FRAMES);
}

#[test]
fn effects_on_the_way_do_not_move_the_recording() {
    let mut rig = Rig::new();
    rig.arm();
    let place = |rig: &Rig| rig.node.next_place;
    let plain = place(&rig).unwrap();
    // The same block, through effects that take 100 samples.
    let (node, mut controls, _feed) = RecordNode::new(RATE, 1, 100, &rig.input, &rig.song);
    controls.arm(true).unwrap();
    rig.song.commit();
    let _old = std::mem::replace(&mut rig.node, node);
    rig.run(1);
    assert_eq!(place(&rig).unwrap(), plain + FRAMES as i64 - 100);
}

#[test]
fn the_end_of_the_song_stops_it_on_the_exact_sample() {
    let mut rig = Rig::new();
    rig.song.set_range(401, None).unwrap();
    rig.arm();
    rig.controls.record(Some(Window::Everything)).unwrap();
    rig.song.play_from(0).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(300);
    let marks = rig.marks_after(from);
    let end = 401 * 25;
    assert_eq!(
        marks[2..],
        [
            (end, Mark::Out { tick: 401 }),
            (end, Mark::Stop { tick: 401 })
        ]
    );
}

#[test]
fn a_new_start_ends_what_was_recorded_before() {
    let mut rig = Rig::new();
    rig.arm();
    rig.controls.record(Some(Window::Everything)).unwrap();
    rig.song.play_from(0).unwrap();
    rig.song.commit();
    let from = rig.start();
    rig.run(10);
    rig.song.play_from(960).unwrap();
    rig.song.commit();
    rig.run(10);
    let marks = rig.marks_after(from);
    let kinds: Vec<_> = marks
        .iter()
        .map(|(at, mark)| (*at, mark_name(mark)))
        .collect();
    let expected = [
        (0, "play"),
        (0, "in"),
        (640, "out"),
        (640, "stop"),
        (640, "play"),
        (640, "in"),
    ];
    assert_eq!(kinds, expected);
}

fn mark_name(mark: &Mark) -> &'static str {
    match mark {
        Mark::Begin { .. } => "begin",
        Mark::End => "end",
        Mark::Play { .. } => "play",
        Mark::Jump { .. } => "jump",
        Mark::Stop { .. } => "stop",
        Mark::In { .. } => "in",
        Mark::Out { .. } => "out",
        Mark::Missing { .. } => "missing",
        Mark::Lost { .. } => "lost",
    }
}
