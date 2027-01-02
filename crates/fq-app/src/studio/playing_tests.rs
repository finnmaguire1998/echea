//! Which notes, hits and clips show that they are heard while the song plays.

use std::time::{Duration, Instant};

use fq_devices::echo;
use fq_gfx::{Color, Primitive, Rect, Scene};
use fq_model::{
    Chain, Clip, ClipTimes, ControlId, DeviceId, Effect, LoopRange, Note, NoteId, Swing,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo, grid::GridSize};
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

/// A note on the first step, through an echo of one beat, with the Sound tab open.
fn echoing() -> (Playing, DeviceId) {
    let mut p = Playing::new(Test::new());
    p.add(60, 0, STEP, 101);
    let track = p.t.studio.tracks.chosen;
    let id = p.t.studio.song().new_device_id();
    let echo = Box::new(Effect::new(echo::ID));
    p.t.studio
        .apply(Command::AddEffect(Chain::Track(track), id, 0, echo));
    p.set(id, echo::TIME.0, 3.0);
    p.t.studio.show_panel(SOUND, true);
    p.frame(0);
    (p, id)
}

impl Playing {
    fn set(&mut self, effect: DeviceId, control: u32, value: f32) {
        let command = Command::SetControl(effect, ControlId(control), Some(value));
        self.t.studio.apply(command);
        self.frame(0);
    }

    /// Which bars of the first echo's picture show as heard, while all the others have
    /// stepped back.
    fn bars_heard(&self) -> Vec<usize> {
        let strengths = &self
            .t
            .studio
            .sound_panel
            .echo_strengths(&self.t.studio.tree)[0];
        let mut heard = Vec::new();
        for (bar, strength) in strengths.iter().enumerate() {
            if *strength > 0.999 {
                heard.push(bar);
            } else {
                assert!((strength - 0.7).abs() < 0.01, "{strengths:?}");
            }
        }
        heard
    }

    fn all_bars_are_as_ever(&self) -> bool {
        let strengths = self
            .t
            .studio
            .sound_panel
            .echo_strengths(&self.t.studio.tree);
        strengths.iter().flatten().all(|strength| *strength == 1.0)
    }
}

#[test]
fn each_repeat_of_a_note_keeps_its_colour_when_it_is_heard() {
    let (mut p, _) = echoing();
    assert!(p.all_bars_are_as_ever());
    p.press_space();
    for (steps, bar) in [(0.5, 0), (4.5, 1), (8.5, 2)] {
        p.play_to(steps);
        p.settle();
        assert_eq!(p.bars_heard(), [bar], "at {steps}");
    }
    p.play_to(10.0);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0]);
    p.press_space();
    p.frame(0);
    p.frame(400);
    assert!(p.all_bars_are_as_ever());
    assert!(!p.t.studio.sound_panel.echoes_move());
}

#[test]
fn nudge_moves_the_repeats_and_not_the_note() {
    let (mut p, echo) = echoing();
    // 30 ms at 120 beats a minute is about a quarter of a sixteenth.
    p.set(echo, echo::NUDGE.0, 30.0);
    p.press_space();
    p.play_to(0.1);
    p.settle();
    assert_eq!(p.bars_heard(), [0]);
    p.play_to(4.1);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0]);
    p.play_to(4.5);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
}

#[test]
fn a_picture_of_an_echo_that_is_not_heard_stays_still() {
    for (control, value) in [(echo::AMOUNT.0, 0.0), (echo::HOLD.0, 1.0)] {
        let (mut p, echo) = echoing();
        p.set(echo, control, value);
        p.press_space();
        p.play_to(4.5);
        p.settle();
        assert!(p.all_bars_are_as_ever(), "control {control}");
    }
    let (mut p, _) = echoing();
    let mute = p.t.studio.tracks.list.controls(0)[1];
    p.t.click_on(mute);
    p.press_space();
    p.play_to(4.5);
    p.settle();
    assert!(p.all_bars_are_as_ever(), "muted");
}

#[test]
fn an_echo_that_is_switched_off_stays_still() {
    let (mut p, echo) = echoing();
    p.t.studio.apply(Command::SwitchEffect(echo, false));
    p.press_space();
    p.play_to(4.5);
    p.settle();
    assert!(p.all_bars_are_as_ever());
}

#[test]
fn an_echo_on_one_pad_follows_the_hits_of_that_pad_only() {
    let mut rack = Test::new();
    rack.add_with(DRUMS);
    let mut p = Playing::new(rack);
    // The second pad, on the first beat, and the first on the third.
    p.add(38, 0, STEP, 101);
    p.add(36, 8 * STEP, STEP, 102);
    let track = p.t.studio.tracks.chosen;
    let pad = {
        let mut pads = p.t.studio.song().track(track).unwrap().pads();
        pads.find(|(_, pad)| pad.info().note == 36).unwrap().0
    };
    let id = p.t.studio.song().new_device_id();
    let echo = Box::new(Effect::new(echo::ID));
    p.t.studio
        .apply(Command::AddEffect(Chain::Pad(pad), id, 0, echo));
    p.set(id, echo::TIME.0, 3.0);
    p.t.studio.show_panel(SOUND, true);
    p.t.studio.sound_panel.choose_pad(Some(pad));
    p.frame(0);
    p.press_space();
    p.play_to(4.5);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0], "the other pad");
    p.play_to(12.5);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
}

#[test]
fn the_repeats_keep_time_after_the_tempo_changes() {
    let (mut p, _) = echoing();
    let slow = Tempo::new(60.0).unwrap();
    p.t.studio.apply(Command::SetTempo(slow));
    p.press_space();
    p.play_to(4.1);
    p.frame(0);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
}

#[test]
fn a_tempo_change_while_playing_moves_the_repeat_that_is_on_its_way() {
    let (mut p, _) = echoing();
    p.press_space();
    // 375 ms into the note. The echo waits 500 ms of sound, and from now 1 s.
    p.play_to(3.0);
    p.t.studio
        .apply(Command::SetTempo(Tempo::new(60.0).unwrap()));
    // At 125 ms of the slower song, which is 500 ms after the note.
    p.play_to(3.6);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0], "not yet");
    // 1 s after the note.
    p.play_to(5.6);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
}

#[test]
fn a_new_time_while_playing_moves_the_repeats() {
    let (mut p, echo) = echoing();
    p.press_space();
    p.play_to(2.0);
    p.set(echo, echo::TIME.0, 5.0);
    p.play_to(4.5);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0], "the old time");
    p.play_to(8.5);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
}

#[test]
fn an_echo_on_a_muted_pad_stays_still() {
    let mut rack = Test::new();
    rack.add_with(DRUMS);
    let mut p = Playing::new(rack);
    p.add(36, 0, STEP, 101);
    let track = p.t.studio.tracks.chosen;
    let (pad, mut info) = {
        let mut pads = p.t.studio.song().track(track).unwrap().pads();
        let found = pads.find(|(_, pad)| pad.info().note == 36);
        found.map(|(id, pad)| (id, pad.info().clone())).unwrap()
    };
    let id = p.t.studio.song().new_device_id();
    let echo = Box::new(Effect::new(echo::ID));
    p.t.studio
        .apply(Command::AddEffect(Chain::Pad(pad), id, 0, echo));
    info.muted = true;
    p.t.studio.apply(Command::ChangePad(pad, info));
    p.t.studio.show_panel(SOUND, true);
    p.t.studio.sound_panel.choose_pad(Some(pad));
    p.frame(0);
    p.press_space();
    p.play_to(0.5);
    p.settle();
    assert!(p.all_bars_are_as_ever());
}

#[test]
fn an_echo_removed_while_it_fades_leaves_nothing_moving() {
    let (mut p, echo) = echoing();
    p.press_space();
    p.play_to(0.5);
    // Half way through stepping back.
    p.frame(50);
    assert!(p.t.studio.sound_panel.echoes_move());
    p.t.studio.apply(Command::RemoveEffect(echo));
    p.frame(0);
    assert!(!p.t.studio.sound_panel.echoes_move());
}

#[test]
fn a_bar_that_has_stepped_back_is_drawn_so() {
    let (mut p, _) = echoing();
    // Wide enough to show the Echo's card beside the synth.
    p.t.size = Size::new(3_000.0, 900.0);
    p.frame(0);
    let theme = p.t.studio.theme();
    let line = theme.wave(p.track(), 0);
    let stepped_back = theme.card().mix(line, 0.7);
    assert!(p.filled(stepped_back).is_empty());
    p.press_space();
    p.play_to(2.0);
    p.settle();
    assert!(!p.filled(stepped_back).is_empty());
}

#[test]
fn a_tempo_change_after_a_repeat_moves_the_ones_after_it() {
    let (mut p, _) = echoing();
    p.press_space();
    // 750 ms after the note, so the first repeat has sounded, at 500 ms.
    p.play_to(6.0);
    p.t.studio
        .apply(Command::SetTempo(Tempo::new(60.0).unwrap()));
    // From now the echo reads 1 s back, which is the note itself again.
    p.play_to(7.2);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
    // The second comes 1 s after the first.
    p.play_to(9.2);
    p.settle();
    assert_eq!(p.bars_heard(), [2]);
}

#[test]
fn what_is_played_while_an_echo_is_off_never_comes_back() {
    let (mut p, echo) = echoing();
    p.t.studio.apply(Command::SwitchEffect(echo, false));
    p.press_space();
    p.play_to(2.0);
    p.t.studio.apply(Command::SwitchEffect(echo, true));
    p.frame(0);
    p.play_to(4.5);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0]);
}

#[test]
fn switching_an_echo_off_empties_it() {
    let (mut p, echo) = echoing();
    p.press_space();
    p.play_to(2.0);
    p.t.studio.apply(Command::SwitchEffect(echo, false));
    p.frame(0);
    p.t.studio.apply(Command::SwitchEffect(echo, true));
    p.frame(0);
    p.play_to(4.5);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0]);
}

#[test]
fn the_bars_of_a_swung_note_wait_for_it() {
    let (mut p, _) = echoing();
    // The second sixteenth of each pair is heard half a sixteenth late.
    let late = Swing {
        grid: GridSize::Sixteenth,
        late: STEP / 2,
    };
    p.t.studio.apply(Command::SetSwing(late));
    p.add(60, 3 * STEP, STEP / 4, 102);
    p.press_space();
    p.play_to(0.5);
    p.frame(800);
    p.play_to(7.2);
    p.settle();
    assert_eq!(p.bars_heard(), [0_usize; 0], "not yet");
    p.play_to(7.55);
    p.settle();
    assert_eq!(p.bars_heard(), [1]);
}
