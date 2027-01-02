//! Works out when a file that someone tries out starts, so that it is in time with the song.
//!
//! The window may be late, so the audio thread chooses the bar. A [`Player`] that has the
//! song's tempo and loop in its [`Pattern`] asks here at every change what comes next.
//!
//! [`Player`]: crate::player::Player
//! [`Pattern`]: crate::player::Pattern

use crate::conductor::{Course, Span};
use crate::device::{NoteKey, ParameterId};
use crate::player::Place;
use crate::sample::Sample;

/// Every bar is 4/4 for now.
const BEATS_PER_BAR: i64 = 4;

/// A sound to play once, or as a loop.
pub struct Cue {
    pub sample: Sample,
    /// The note at which the device plays the sound at its own speed.
    pub pitch: u8,
    pub start: CueStart,
}

pub enum CueStart {
    /// With the next block, whatever the song does.
    Now,
    /// At the next bar line, or at once if the song is stopped. The start of the part that
    /// repeats counts as a bar line.
    InTime {
        /// Where the song was when someone asked for the sound. If a bar line has gone by
        /// since, it starts at the next beat.
        asked: Option<Place>,
        repeats: Option<CueLoop>,
    },
}

/// A sound that lasts a whole number of bars. It follows the song's tempo, and repeats until
/// the song stops. If it was missed at its bar line, it joins in at the place that it would
/// have reached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CueLoop {
    /// How long it is in the song.
    pub ticks: i64,
    /// The tempo at which it plays at its own speed.
    pub samples_per_tick: f64,
    /// The control that tunes the device, in semitones.
    pub tune: ParameterId,
}

/// What time it is in the song.
#[derive(Clone, Copy)]
pub(crate) struct Now<'a> {
    /// `None` while stopped.
    pub(crate) course: Option<&'a Course>,
    pub(crate) span: &'a Span,
    pub(crate) samples_per_tick: f64,
    pub(crate) ticks_per_quarter: i64,
}

impl Now<'_> {
    fn bar(&self) -> i64 {
        self.ticks_per_quarter.saturating_mul(BEATS_PER_BAR)
    }
}

/// What a [`Cueing`] needs on this sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Due {
    /// Nothing for this many samples, or until something else changes.
    Nothing(Option<usize>),
    /// End its last note, and start this far into the sound, at this many times its own speed.
    Start { ticks: i64, speed: f64 },
    /// End its last note. Nothing more comes.
    Over,
}

/// The time at which a loop last started.
#[derive(Clone, Copy)]
struct Began {
    /// On the line without jumps of a [`Course`]. If it joined in later, this is where it
    /// would have started.
    at: i64,
    samples_per_tick: f64,
    /// How far the song had jumped back by then.
    back: i64,
}

/// A [`Cue`] that waits or repeats. Real-time safe, and dropping it frees nothing.
pub(crate) struct Cueing {
    pub(crate) cue: Cue,
    /// The last note that it started.
    pub(crate) key: Option<NoteKey>,
    /// Where in the sound the device was last told to start.
    pub(crate) from: Option<usize>,
    /// Which Play of the song it follows.
    play: Option<u64>,
    /// The time of a loop that started while the song was stopped.
    own: Option<Course>,
    /// `None` while it waits for a bar line, or for a beat if it is late.
    began: Option<Began>,
    late: bool,
}

impl Cueing {
    pub(crate) fn new(cue: Cue, now: Option<Now<'_>>) -> Self {
        let asked = match &cue.start {
            CueStart::InTime { asked, .. } => *asked,
            CueStart::Now => None,
        };
        let late = now.zip(asked).is_some_and(|(now, asked)| {
            now.course.is_some_and(|course| {
                let place = course.place(course.total(), now.span);
                let bar = |place: Place| place.tick.div_euclid(now.bar().max(1));
                // If less time has gone by since Play than before, the song was started again.
                place.total >= asked.total && (place.pass != asked.pass || bar(place) != bar(asked))
            })
        });
        Self {
            cue,
            key: None,
            from: None,
            play: now.and_then(|now| Some(now.course?.play())),
            own: None,
            began: None,
            late,
        }
    }

    /// Whether it starts again and again.
    pub(crate) fn repeats(&self) -> Option<CueLoop> {
        match self.cue.start {
            CueStart::InTime { repeats, .. } => repeats,
            CueStart::Now => None,
        }
    }

    /// What happens on this sample. After [`Due::Start`], ask again if it repeats. The song
    /// must have jumped already if it does so here.
    pub(crate) fn due(&mut self, now: Option<Now<'_>>) -> Due {
        let start = Due::Start {
            ticks: 0,
            speed: 1.0,
        };
        if matches!(self.cue.start, CueStart::Now) {
            return start;
        }
        // The time stands still without a pattern.
        let Some(now) = now else {
            return Due::Nothing(None);
        };
        if let Some(course) = now.course {
            if self.play != Some(course.play()) {
                // Play was pressed, so it starts over in time with that. Until then, what is
                // heard of it goes on.
                self.play = Some(course.play());
                (self.own, self.began, self.late) = (None, None, false);
            }
        } else if self.play.is_some() {
            return Due::Over;
        }
        let Some(repeats) = self.repeats() else {
            let wait = now.course.map_or(0, |course| {
                course.wait_on_line(self.next_start(course, &now))
            });
            return if wait > 0 {
                Due::Nothing(Some(wait))
            } else {
                start
            };
        };
        // Without the song, it counts its own bars.
        let free = Span::default();
        let (course, now) = match (now.course, &mut self.own) {
            (Some(course), _) => (*course, now),
            (None, own) => {
                let new = || Course::new(0, 0, 0, now.samples_per_tick, &free);
                let own = own.get_or_insert_with(new);
                if own.samples_per_tick() != now.samples_per_tick {
                    own.change(&free, &free, now.samples_per_tick);
                }
                (*own, Now { span: &free, ..now })
            }
        };
        let (bar, back) = (now.bar(), course.back());
        // If the song jumped back by part of a bar, its bars are somewhere else now.
        let moved = |began: &Began| back.saturating_sub(began.back) % bar != 0;
        let began = self.began.take_if(|began| !moved(began));
        let at = match began {
            Some(began) => {
                let end = began.at.saturating_add(repeats.ticks);
                if began.samples_per_tick == now.samples_per_tick {
                    end
                } else {
                    // The tempo has changed. It follows from the next bar.
                    end.min(course.next_line(now.span, bar))
                }
            }
            None => self.next_start(&course, &now),
        };
        let wait = course.wait_on_line(at);
        if wait > 0 {
            self.began = began;
            return Due::Nothing(Some(wait));
        }
        let begins = match began {
            // It goes on from the same place in the sound.
            Some(began) if at < began.at.saturating_add(repeats.ticks) => began.at,
            Some(_) => at,
            None => course.line_before(now.span, bar, at),
        };
        self.began = Some(Began {
            at: begins,
            samples_per_tick: now.samples_per_tick,
            back,
        });
        Due::Start {
            ticks: at.saturating_sub(begins),
            speed: repeats.samples_per_tick / now.samples_per_tick,
        }
    }

    /// The next bar line, or the next beat if it is late.
    fn next_start(&self, course: &Course, now: &Now<'_>) -> i64 {
        let step = if self.late {
            now.ticks_per_quarter
        } else {
            now.bar()
        };
        course.next_line(now.span, step)
    }

    /// Call this when the player moves on.
    pub(crate) fn advance(&mut self, frames: usize) {
        if let Some(own) = &mut self.own {
            own.advance(frames);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::conductor::{Conductor, ConductorControls};
    use crate::device::{
        Device, DeviceDescriptor, DeviceEvent, DeviceKind, ProcessConfig, ProcessContext, Tail,
    };
    use crate::engine::tests::heap_calls;
    use crate::plan::{Node, StereoMut};
    use crate::player::{Pattern, PatternNote, Player, PlayerControls, Sounding};
    use crate::sample::{Level, SoundData};

    const RATE: f64 = 48_000.0;
    const QUARTER: i64 = 960;
    const BAR: i64 = 4 * QUARTER;
    const BLOCKS: [usize; 6] = [1, 7, 64, 256, 1_000, 4_096];
    const TUNE: ParameterId = ParameterId(2);
    const KEY: u8 = 48;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Start {
        at: usize,
        /// Where in the sound.
        from: usize,
        semitones: f32,
    }

    #[derive(Default)]
    struct Log {
        samples: usize,
        from: usize,
        tune: f32,
        starts: Vec<Start>,
        ends: Vec<usize>,
    }

    /// Writes down what it is asked to play. It makes no list longer while blocks are made.
    struct Recorder(Arc<Mutex<Log>>);

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {
            let mut log = self.0.lock().unwrap();
            log.starts.reserve(1_000);
            log.ends.reserve(1_000);
        }

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut log = self.0.lock().unwrap();
            for event in context.events {
                let at = log.samples + event.frame;
                match event.event {
                    DeviceEvent::NoteOn { pitch, .. } => {
                        let semitones = f32::from(pitch) - f32::from(KEY) + log.tune;
                        let from = log.from;
                        log.starts.push(Start {
                            at,
                            from,
                            semitones,
                        });
                    }
                    DeviceEvent::NoteOff { .. } => log.ends.push(at),
                    DeviceEvent::SetParameter { id, value } => {
                        assert_eq!(id, TUNE);
                        log.tune = value;
                    }
                    DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::MoveNote { .. }
                    | DeviceEvent::Cut => {
                        panic!("a song without these sends none")
                    }
                }
            }
            log.samples += context.output.left.len();
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }

        fn set_sample(&mut self, sample: Option<Sample>) {
            self.0.lock().unwrap().from = sample.map_or(0, |sample| sample.start);
        }
    }

    /// A song with a note on every bar line, and a player for the cue.
    struct Stage {
        conductor: Conductor,
        controls: ConductorControls,
        bars: (Player, PlayerControls, Arc<Mutex<Log>>),
        file: (Player, PlayerControls, Arc<Mutex<Log>>),
        end: i64,
        repeat: Option<(i64, i64)>,
        block: usize,
    }

    fn speed(bpm: f64) -> f64 {
        RATE * 60.0 / (bpm * QUARTER as f64)
    }

    impl Stage {
        fn new(end: i64, repeat: Option<(i64, i64)>, bpm: f64, block: usize) -> Self {
            let (conductor, controls) = Conductor::new(RATE);
            let player = || {
                let log = Arc::<Mutex<Log>>::default();
                let device = Box::new(Recorder(Arc::clone(&log)));
                let (player, controls) = Player::with_conductor(RATE, 4_096, device, &controls);
                (player, controls, log)
            };
            let (bars, file) = (player(), player());
            let mut stage = Self {
                conductor,
                bars,
                file,
                controls,
                end,
                repeat,
                block,
            };
            stage.set_tempo(bpm);
            stage
        }

        fn set_tempo(&mut self, bpm: f64) {
            let repeat = self.repeat.map(|(start, end)| start..end);
            // The start of the loop is a bar line too.
            let mut lines: Vec<_> = (0..self.end).step_by(BAR as usize).collect();
            lines.extend(self.repeat.map(|(start, _)| start));
            lines.sort_unstable();
            lines.dedup();
            let notes: Vec<_> = lines
                .into_iter()
                .map(|start| PatternNote {
                    pitch: KEY,
                    velocity: 100,
                    start,
                    length: 1,
                })
                .collect();
            let pattern = |notes: &[PatternNote]| {
                Pattern::new(notes, self.end, repeat.clone(), speed(bpm), QUARTER).unwrap()
            };
            self.bars.1.set_pattern(pattern(&notes)).unwrap();
            self.file.1.set_pattern(pattern(&[])).unwrap();
            self.controls.set_tempo(speed(bpm)).unwrap();
            self.controls.set_range(self.end, repeat).unwrap();
            self.controls.commit();
        }

        fn play(&mut self, from: i64) {
            self.controls.play_from(from).unwrap();
            for (_, controls, _) in [&mut self.bars, &mut self.file] {
                controls.play_from(from, Sounding::default()).unwrap();
            }
            self.controls.commit();
        }

        fn count_in(&mut self, from: i64, count: i64) {
            self.controls.count_in(from, count).unwrap();
            for (_, controls, _) in [&mut self.bars, &mut self.file] {
                controls
                    .count_in(from, Sounding::default(), count, None)
                    .unwrap();
            }
            self.controls.commit();
        }

        fn stop(&mut self) {
            self.controls.stop().unwrap();
            for (_, controls, _) in [&mut self.bars, &mut self.file] {
                controls.stop().unwrap();
            }
            self.controls.commit();
        }

        fn cue(&mut self, asked: Option<Place>, repeats: Option<CueLoop>) {
            let start = CueStart::InTime { asked, repeats };
            self.file.1.cue(cue(start)).unwrap();
        }

        /// Plays this many samples, and checks that the heap is never used.
        fn run(&mut self, frames: usize) {
            let (mut left, mut right) = (vec![0.0; self.block], vec![0.0; self.block]);
            let mut done = 0;
            while done < frames {
                let count = self.block.min(frames - done);
                let calls = heap_calls(|| {
                    for node in [
                        &mut self.conductor as &mut dyn Node,
                        &mut self.bars.0,
                        &mut self.file.0,
                    ] {
                        let (left, right) = (&mut left[..count], &mut right[..count]);
                        node.process(&[], StereoMut { left, right });
                    }
                });
                assert_eq!(calls, 0);
                done += count;
            }
        }

        fn starts(&self) -> Vec<Start> {
            self.file.2.lock().unwrap().starts.clone()
        }

        fn started_at(&self) -> Vec<usize> {
            self.starts().iter().map(|start| start.at).collect()
        }

        fn ends(&self) -> Vec<usize> {
            self.file.2.lock().unwrap().ends.clone()
        }

        fn bar_lines(&self) -> Vec<usize> {
            let log = self.bars.2.lock().unwrap();
            log.starts.iter().map(|start| start.at).collect()
        }
    }

    /// Ten minutes of nothing, which takes little memory because it has 100 samples a second.
    fn cue(start: CueStart) -> Cue {
        let side = vec![0.0; 60_000].into_boxed_slice();
        let level = Level {
            left: side,
            right: None,
        };
        let data = SoundData::new(100, vec![level]).unwrap();
        Cue {
            sample: Sample {
                data,
                start: 0,
                end: 60_000,
                loop_start: 0,
                loop_end: 60_000,
            },
            pitch: KEY,
            start,
        }
    }

    fn bars(bars: i64, bpm: f64) -> Option<CueLoop> {
        Some(CueLoop {
            ticks: bars * BAR,
            samples_per_tick: speed(bpm),
            tune: TUNE,
        })
    }

    #[test]
    fn it_starts_on_the_exact_sample_of_the_next_bar() {
        for block in BLOCKS {
            let mut stage = Stage::new(8 * BAR, None, 173.0, block);
            stage.play(1_000);
            stage.run(10_000);
            stage.cue(stage.controls.place(), None);
            assert!(!stage.file.1.cue_started());
            stage.run(100_000);
            assert_eq!(stage.started_at(), stage.bar_lines()[..1], "{block}");
            assert!(stage.bar_lines()[0] > 10_000);
            assert!(stage.file.1.cue_started());
            assert_eq!(stage.starts()[0].semitones, 0.0);
        }
    }

    #[test]
    fn the_first_sample_after_play_is_a_bar_line() {
        for block in BLOCKS {
            let mut stage = Stage::new(8 * BAR, None, 173.0, block);
            stage.play(BAR);
            stage.cue(None, None);
            stage.run(1);
            assert_eq!(stage.started_at(), [0], "{block}");
        }
    }

    #[test]
    fn the_start_of_the_songs_loop_counts_as_a_bar_line() {
        // It jumps back in the middle of a bar, to another middle.
        let repeat = Some((BAR / 2, 3 * BAR + BAR / 4));
        for block in BLOCKS {
            let mut stage = Stage::new(8 * BAR, repeat, 173.0, block);
            stage.play(3 * BAR + 10);
            stage.run(1_000);
            stage.cue(stage.controls.place(), None);
            stage.run(60_000);
            assert_eq!(stage.started_at(), stage.bar_lines()[..1], "{block}");
            let quarter_bar = (BAR / 4 - 10) as f64 * speed(173.0);
            assert_eq!(stage.started_at()[0], quarter_bar.round() as usize);
        }
    }

    #[test]
    fn it_starts_at_once_while_the_song_is_stopped() {
        for block in BLOCKS {
            let mut stage = Stage::new(8 * BAR, None, 173.0, block);
            stage.run(5_000);
            stage.cue(None, None);
            stage.run(5_000);
            assert_eq!(stage.started_at(), [5_000], "{block}");
            // The song may start and stop. It plays on.
            stage.play(0);
            stage.run(5_000);
            stage.stop();
            stage.run(5_000);
            assert_eq!((stage.started_at(), stage.ends()), (vec![5_000], vec![]));
        }
    }

    #[test]
    fn it_waits_for_the_song_during_a_count() {
        // At 118 a bar is not a whole number of samples.
        for (block, bpm) in BLOCKS
            .into_iter()
            .flat_map(|block| [(block, 120.0), (block, 118.0)])
        {
            // Asked for during the count, and a loop that was heard before Play.
            for (repeats, before) in [(None, false), (bars(1, bpm), false), (bars(1, bpm), true)] {
                let mut stage = Stage::new(8 * BAR, None, bpm, block);
                if before {
                    stage.cue(None, repeats);
                }
                stage.run(5_000);
                let so_far = stage.started_at().len();
                stage.count_in(0, 2 * BAR);
                if !before {
                    stage.run(1_000);
                    stage.cue(stage.controls.place(), repeats);
                }
                stage.run(200_000);
                // The song starts after a count of two bars.
                let start = 5_000 + (2.0 * BAR as f64 * speed(bpm)).round() as usize;
                let first = stage.started_at()[so_far..].first().copied();
                assert_eq!(first, Some(start), "{block} {bpm} {repeats:?} {before}");
            }
        }
    }

    #[test]
    fn no_bar_line_of_a_count_counts_when_the_song_starts_mid_bar() {
        for block in BLOCKS {
            let mut stage = Stage::new(8 * BAR, None, 118.0, block);
            stage.count_in(BAR + BAR / 2, BAR);
            stage.run(1_000);
            stage.cue(stage.controls.place(), None);
            stage.run(300_000);
            // A count of one bar, and then half a bar of the song to its next bar line.
            let line = (1.5 * BAR as f64 * speed(118.0)).round() as usize;
            assert_eq!(stage.started_at(), [line], "{block}");
        }
    }

    #[test]
    fn a_late_one_starts_at_the_next_beat() {
        let beat = QUARTER as f64 * speed(120.0);
        for block in BLOCKS {
            for repeat in [None, Some((0, BAR))] {
                let mut stage = Stage::new(8 * BAR, repeat, 120.0, block);
                stage.play(0);
                // Asked for in the fourth beat, and ready in the second of the next bar.
                stage.run((3.5 * beat) as usize);
                let asked = stage.controls.place();
                stage.run((1.7 * beat) as usize);
                stage.cue(asked, None);
                stage.run(3 * beat as usize);
                assert_eq!(
                    stage.started_at(),
                    [6 * beat as usize],
                    "{block} {repeat:?}"
                );
            }
        }
    }

    #[test]
    fn a_late_loop_joins_in_where_it_would_have_been() {
        let beat = QUARTER as f64 * speed(120.0);
        let mut stage = Stage::new(80 * BAR, None, 120.0, 256);
        stage.play(0);
        stage.run((3.5 * beat) as usize);
        let asked = stage.controls.place();
        stage.run((1.7 * beat) as usize);
        stage.cue(asked, bars(2, 60.0));
        stage.run(30 * beat as usize);
        // Two beats at 60 a minute are two seconds, so 200 samples of the sound.
        let start = |beats: usize, from| Start {
            at: beats * beat as usize,
            from,
            semitones: 12.0,
        };
        let starts = [start(6, 200), start(12, 0), start(20, 0), start(28, 0)];
        assert_eq!(stage.starts(), starts);
    }

    #[test]
    fn one_asked_for_before_play_was_pressed_again_is_not_late() {
        let mut stage = Stage::new(80 * BAR, None, 120.0, 256);
        stage.play(0);
        stage.run(500_000);
        let asked = stage.controls.place();
        stage.play(BAR + 10);
        stage.run(1_000);
        stage.cue(asked, None);
        stage.run(100_000);
        assert_eq!(stage.started_at()[0], stage.bar_lines().pop().unwrap());
    }

    #[test]
    fn a_loop_is_on_the_exact_sample_of_its_bar_after_five_minutes() {
        for (repeat, block) in [(None, 256), (Some((BAR, 5 * BAR)), 4_096)] {
            let mut stage = Stage::new(400 * BAR, repeat, 173.21, block);
            stage.play(0);
            stage.run(10);
            stage.cue(stage.controls.place(), bars(2, 90.0));
            stage.run(5 * 60 * RATE as usize);
            let expected: Vec<_> = (stage.bar_lines().into_iter()).skip(1).step_by(2).collect();
            assert!(expected.len() > 100);
            assert_eq!(stage.started_at(), expected);
            assert_eq!(stage.ends(), expected[1..], "each ends as the next starts");
            let semitones = 12.0 * (173.21_f64 / 90.0).log2();
            for start in stage.starts() {
                assert_eq!(start.from, 0);
                assert!((f64::from(start.semitones) - semitones).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn a_loop_follows_a_new_tempo_from_the_next_bar() {
        for block in BLOCKS {
            let mut stage = Stage::new(400 * BAR, None, 120.0, block);
            stage.play(0);
            stage.cue(None, bars(4, 60.0));
            stage.run(100_000);
            // In the second bar.
            stage.set_tempo(77.7);
            stage.run(1_300_000);
            stage.set_tempo(200.0);
            stage.run(1_500_000);
            let lines = stage.bar_lines();
            let starts = stage.starts();
            assert_eq!(starts[0].semitones, 12.0);
            // Two bars at 60 a minute are 8 seconds of the sound.
            assert_eq!((starts[1].at, starts[1].from), (lines[2], 800), "{block}");
            let semitones = |bpm: f64| 12.0 * (bpm / 60.0).log2() as f32;
            assert!((starts[1].semitones - semitones(77.7)).abs() < 1e-5);
            // Then every fourth bar, apart from the next change.
            let changes = |start: &&Start| start.from != 0;
            assert_eq!(starts.iter().filter(changes).count(), 2);
            for start in &starts {
                let bar = lines.iter().position(|line| *line == start.at);
                let bar = bar.expect("it starts on a bar line");
                assert_eq!(start.from, bar % 4 * 400);
            }
            assert!((starts.last().unwrap().semitones - semitones(200.0)).abs() < 1e-5);
        }
    }

    #[test]
    fn a_loop_stays_on_the_bars_of_a_song_that_jumps_by_part_of_a_bar() {
        let repeat = Some((BAR, 2 * BAR + BAR / 2));
        for block in BLOCKS {
            let mut stage = Stage::new(8 * BAR, repeat, 140.0, block);
            stage.play(0);
            stage.cue(None, bars(1, 140.0));
            stage.run(1_000_000);
            assert_eq!(stage.started_at(), stage.bar_lines(), "{block}");
        }
    }

    #[test]
    fn a_loop_plays_without_the_song_and_starts_over_with_it() {
        let bar = BAR as f64 * speed(101.3);
        for block in BLOCKS {
            let mut stage = Stage::new(80 * BAR, None, 101.3, block);
            stage.cue(None, bars(1, 90.0));
            stage.run(300_000);
            let line = |bar_number: usize| (bar_number as f64 * bar).round() as usize;
            assert_eq!(stage.started_at(), [line(0), line(1), line(2)], "{block}");
            stage.play(BAR - 100);
            stage.run(300_000);
            let starts = stage.started_at();
            assert_eq!(starts[3..], stage.bar_lines());
            assert!(starts[3] > 300_000 && starts[3] < 304_000);
            // It ends with the song, once.
            stage.stop();
            stage.run(300_000);
            assert_eq!(stage.started_at(), starts);
            let mut ends = starts[1..].to_vec();
            ends.push(600_000);
            assert_eq!(stage.ends(), ends);
        }
    }

    #[test]
    fn a_loop_without_the_song_follows_the_tempo_from_its_own_next_bar() {
        let mut stage = Stage::new(80 * BAR, None, 120.0, 256);
        stage.cue(None, bars(2, 120.0));
        // Half a bar, of 96,000 samples.
        stage.run(48_000);
        stage.set_tempo(60.0);
        stage.run(400_000);
        let starts: Vec<_> = stage.starts().iter().map(|s| (s.at, s.from)).collect();
        // The rest of that bar takes twice as long.
        assert_eq!(starts, [(0, 0), (144_000, 200), (336_000, 0)]);
    }

    #[test]
    fn what_waits_or_repeats_ends_with_the_song() {
        for repeats in [None, bars(1, 120.0)] {
            for block in BLOCKS {
                let mut stage = Stage::new(2 * BAR, None, 120.0, block);
                stage.play(BAR + 100);
                stage.cue(None, repeats);
                stage.run(200_000);
                assert_eq!(stage.starts(), [], "{block}");
                stage.play(BAR);
                stage.cue(None, repeats);
                stage.run(300_000);
                assert_eq!(stage.started_at(), [200_000]);
                let ends = repeats.map(|_| 296_000);
                assert_eq!(stage.ends(), Vec::from_iter(ends));
            }
        }
    }

    #[test]
    fn a_new_cue_ends_a_loop() {
        let mut stage = Stage::new(80 * BAR, None, 120.0, 256);
        stage.cue(None, bars(1, 120.0));
        stage.run(10_240);
        stage.file.1.cue(cue(CueStart::Now)).unwrap();
        stage.run(500_000);
        assert_eq!(stage.started_at(), [0, 10_240]);
        assert_eq!(stage.ends(), [10_240]);
    }
}
