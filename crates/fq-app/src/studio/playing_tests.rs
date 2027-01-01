//! Which notes, hits and clips show that they are heard while the song plays.

use std::time::{Duration, Instant};

use fq_gfx::{Color, Primitive, Rect, Scene};
use fq_model::{Clip, ClipTimes, LoopRange, Note, NoteId};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Motion;

use super::{tests::Test, *};

/// At 120.
const FRAMES_PER_STEP: usize = 6_000;
/// Where the drum rack is in the menu that adds a track.
const DRUMS: usize = 1;

/// A studio that fades, at a time of the test's own.
struct Playing {
    t: Test,
    start: Instant,
    ms: u64,
}

impl Playing {
    fn new(t: Test) -> Self {
        let start = Instant::now();
        let mut playing = Self { t, start, ms: 0 };
        playing.t.studio.set_motion(Motion::Full);
        playing.frame(0);
        playing
    }

    /// Adds a note with this velocity, which tells it apart. Returns it.
    fn add(&mut self, pitch: u8, start: i64, length: i64, velocity: u8) -> NoteId {
        let song = self.t.studio.song();
        let clip = song.first_clip(self.t.studio.tracks.chosen).unwrap().0;
        let id = song.new_note_id();
        let note = Note {
            pitch,
            start,
            length,
            velocity,
        };
        self.t.studio.apply(Command::AddNote(clip, id, note));
        self.frame(0);
        id
    }

    /// Lets this much of the made-up time go by, and follows what plays.
    fn frame(&mut self, ms: u64) {
        self.ms += ms;
        let now = self.start + Duration::from_millis(self.ms);
        self.t.studio.pretend_time = Some(now);
        self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    /// Long enough for every fade while the song plays.
    fn settle(&mut self) {
        for _ in 0..8 {
            self.frame(100);
        }
    }

    /// Plays on until the playhead is about this many sixteenths into the song.
    fn play_to(&mut self, steps: f64) {
        let target = (steps * STEP as f64) as i64;
        loop {
            // Rendered first, because until then this can be where the last Play stopped.
            self.t.listen(256);
            self.t.studio.update();
            if self.t.studio.sound.position().expect("it plays") >= target {
                break;
            }
        }
        self.frame(0);
    }

    fn press_space(&mut self) {
        self.t.key(Key::Space);
        self.frame(0);
    }

    fn track(&self) -> u8 {
        let song = self.t.studio.song();
        let track = song.track(self.t.studio.tracks.chosen).unwrap();
        track.info().color
    }

    /// The colour of a note at its usual strength, and while it rests.
    fn note_colors(&self, velocity: u8) -> [Color; 2] {
        let theme = self.t.studio.theme();
        let usual = theme.track_note(self.track(), velocity);
        [usual, theme.resting(usual, 0.7)]
    }

    fn filled(&self, color: Color) -> Vec<Rect> {
        let mut scene = Scene::default();
        self.t.studio.paint(&mut scene);
        let quads = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == color => Some(*rect),
            _ => None,
        });
        quads.collect()
    }

    /// Whether the note with this velocity shows as heard or as resting.
    fn is_heard(&self, velocity: u8) -> bool {
        let [usual, resting] = self.note_colors(velocity);
        let found = [usual, resting].map(|color| !self.filled(color).is_empty());
        assert_ne!(found[0], found[1], "one colour or the other: {found:?}");
        found[0]
    }
}

#[test]
fn only_the_note_that_is_heard_keeps_its_colour() {
    let mut p = Playing::new(Test::new());
    p.add(60, 0, 8 * STEP, 101);
    p.add(64, 12 * STEP, STEP, 102);
    p.press_space();
    p.play_to(2.0);
    p.settle();
    assert!(p.is_heard(101));
    assert!(!p.is_heard(102));
}

#[test]
fn a_note_that_timing_brings_early_responds_early() {
    let mut p = Playing::new(Test::new());
    p.add(60, 4 * STEP + STEP / 4, STEP, 101);
    p.press_space();
    p.play_to(4.12);
    p.settle();
    assert!(!p.is_heard(101), "not yet where it is drawn");
    p.press_space();
    p.frame(500);
    p.t.studio
        .run(ActionId::Timing(Some(100)), false, &mut p.t.text);
    p.press_space();
    p.play_to(4.12);
    p.settle();
    assert!(p.is_heard(101));
}

#[test]
fn a_chosen_note_does_not_change() {
    let mut p = Playing::new(Test::new());
    let id = p.add(60, 12 * STEP, STEP, 101);
    p.t.studio.roll().set_chosen(&BTreeSet::from([id]));
    let chosen = p.t.studio.theme().chosen_note_at(101);
    let before = p.filled(chosen);
    assert!(!before.is_empty());
    p.press_space();
    p.play_to(2.0);
    p.settle();
    assert_eq!(p.filled(chosen), before);
}

#[test]
fn a_muted_track_shows_its_notes_as_ever() {
    let mut p = Playing::new(Test::new());
    p.add(60, 12 * STEP, STEP, 101);
    let mute = p.t.studio.tracks.list.controls(0)[1];
    p.t.click_on(mute);
    p.press_space();
    p.play_to(2.0);
    p.settle();
    assert!(p.is_heard(101), "at its usual strength");
}

#[test]
fn a_step_responds() {
    let mut p = Playing::new(Test::with_steps());
    p.add(36, 0, STEP / 8, 101);
    p.add(38, 8 * STEP, STEP / 8, 101);
    let theme = p.t.studio.theme();
    let usual = theme.track_note(p.track(), 127);
    let resting = theme.resting(usual, 0.7);
    let steps = |p: &Playing, color| p.filled(color).len();
    assert_eq!([steps(&p, usual), steps(&p, resting)], [2, 0]);
    p.press_space();
    p.play_to(2.0);
    p.settle();
    assert_eq!([steps(&p, usual), steps(&p, resting)], [0, 2]);
    // A very short hit, over long before the next frame, still returns all the way.
    p.play_to(8.5);
    p.frame(150);
    assert_eq!([steps(&p, usual), steps(&p, resting)], [1, 1]);
}

#[test]
fn a_muted_pad_does_not_respond() {
    let mut rack = Test::new();
    rack.add_with(DRUMS);
    let mut p = Playing::new(rack);
    p.add(36, 0, STEP, 101);
    let track = p.t.studio.tracks.chosen;
    let (id, mut info) = {
        let pads = p.t.studio.song().track(track).unwrap().pads();
        let mut pads = pads.into_iter();
        let found = pads.find(|(_, pad)| pad.info().note == 36);
        found.map(|(id, pad)| (id, pad.info().clone())).unwrap()
    };
    info.muted = true;
    p.t.studio.apply(Command::ChangePad(id, info));
    p.press_space();
    p.play_to(0.5);
    p.settle();
    let theme = p.t.studio.theme();
    let usual = theme.track_note(p.track(), 127);
    assert!(p.filled(usual).is_empty());
    assert!(!p.filled(theme.resting(usual, 0.7)).is_empty());
}

/// Adds an empty clip to the first track, from the fifth bar.
fn add_clip(p: &mut Playing) {
    let track = p.t.studio.tracks.chosen;
    let song = p.t.studio.song();
    let id = song.new_clip_id();
    let times = ClipTimes::new(64 * STEP, 16 * STEP);
    p.t.studio
        .apply(Command::AddClip(track, id, Box::new(Clip::new(times))));
    p.frame(0);
}

#[test]
fn a_clip_responds_and_a_muted_one_does_not() {
    let mut p = Playing::new(Test::new());
    add_clip(&mut p);
    let theme = p.t.studio.theme();
    let usual = theme.clip(p.track());
    let resting = theme.resting(usual, 0.8);
    let clips = |p: &Playing| [p.filled(usual).len(), p.filled(resting).len()];
    assert_eq!(clips(&p), [2, 0]);
    p.press_space();
    p.play_to(2.0);
    p.settle();
    assert_eq!(clips(&p), [1, 1]);
    let mute = p.t.studio.tracks.list.controls(0)[1];
    p.t.click_on(mute);
    p.settle();
    assert_eq!(p.filled(resting), []);
}

#[test]
fn the_loop_goes_round() {
    let mut p = Playing::new(Test::new());
    p.add(60, 0, 2 * STEP, 101);
    let range = LoopRange {
        start: 0,
        length: 16 * STEP,
        on: true,
    };
    p.t.studio.apply(Command::SetLoop(range));
    p.press_space();
    p.play_to(8.0);
    p.settle();
    assert!(!p.is_heard(101));
    p.play_to(15.5);
    // Just past the end, so back at the start.
    p.t.listen(FRAMES_PER_STEP);
    p.t.studio.update();
    p.frame(0);
    assert!(p.t.studio.sound.position().unwrap() < 2 * STEP);
    p.settle();
    assert!(p.is_heard(101));
}

#[test]
fn after_stop_all_is_as_before_and_then_no_frame_is_asked_for() {
    let mut p = Playing::new(Test::new());
    p.add(60, 0, 8 * STEP, 101);
    p.add(64, 12 * STEP, STEP, 102);
    add_clip(&mut p);
    let picture = |p: &Playing| {
        let [usual, _] = p.note_colors(102);
        let theme = p.t.studio.theme();
        let clip = theme.clip(p.track());
        [p.filled(usual), p.filled(clip)]
    };
    let before = picture(&p);
    assert!(!p.t.studio.is_fading());
    p.press_space();
    p.play_to(2.0);
    p.settle();
    p.press_space();
    p.frame(100);
    let now = p.start + Duration::from_millis(p.ms);
    assert_eq!(p.t.studio.wake_at(now), Wake::NextFrame);
    assert_ne!(picture(&p), before);
    p.frame(150);
    p.frame(150);
    assert_eq!(picture(&p), before);
    assert!(!p.t.studio.is_fading());
    let now = p.start + Duration::from_millis(p.ms);
    assert_ne!(p.t.studio.wake_at(now), Wake::NextFrame);
}
