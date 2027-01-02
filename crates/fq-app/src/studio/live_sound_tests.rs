//! The sound that moves behind the pictures of a filter, and what moves with it.

use std::time::{Duration, Instant};

use fq_devices::{controls, filter};
use fq_engine::device::ParameterId;
use fq_model::{Chain, ControlId, Effect};
use fq_platform::audio::AudioEvent;
use fq_ui::{
    graph::{Graph, Live},
    tree::Motion,
};

use super::{tests::Test, *};
use crate::pictures::Picture;

/// A studio with its Sound tab, at a time of the test's own.
struct Filters {
    t: Test,
    now: Instant,
}

impl Filters {
    /// The synth has a filter that opens with each note, and a Filter effect after it.
    fn new() -> Self {
        let mut t = Test::new();
        t.resize((1_900.0, 900.0));
        t.studio.show_panel(SOUND, false);
        let track = t.studio.tracks.chosen;
        let id = t.studio.song().new_device_id();
        let effect = Box::new(Effect::new(filter::ID));
        let add = Command::AddEffect(Chain::Track(track), id, 0, effect);
        t.studio.apply(add);
        t.studio.set_motion(Motion::Full);
        let now = Instant::now();
        let mut filters = Self { t, now };
        for (id, value) in [
            (controls::FILTER_PANEL, controls::PANEL_ON),
            (controls::CUTOFF, 500.0),
            (controls::SHAPE_AMOUNT, 2.0),
            (controls::FILTER_ATTACK, 100.0),
            (controls::FILTER_DECAY, 100.0),
            (controls::FILTER_SUSTAIN, 50.0),
            (controls::SWEEP_WAVE, 1.0),
            (controls::SWEEP_SPEED, 2.0),
            (controls::WOBBLE, 1.0),
        ] {
            filters.set(None, id, value);
        }
        filters.frame();
        filters
    }

    /// `None` is the synth.
    fn set(&mut self, effect: Option<()>, id: ParameterId, value: f32) {
        let track = self.t.studio.song().track(self.t.studio.tracks.chosen);
        let track = track.unwrap();
        let device = match effect {
            None => track.instrument().0,
            Some(()) => track.effects().next().unwrap().0,
        };
        let set = Command::SetControl(device, ControlId(id.0), Some(value));
        self.t.studio.apply(set);
    }

    /// Plays for 10 ms of the made-up time, and looks at it.
    fn frame(&mut self) {
        self.t.listen(480);
        self.still();
    }

    /// Lets 10 ms go by without any sound.
    fn still(&mut self) {
        self.now += Duration::from_millis(10);
        self.t.studio.pretend_time = Some(self.now);
        self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn frames(&mut self, count: usize) {
        (0..count).for_each(|_| self.frame());
    }

    fn show(&mut self, page: usize) {
        let synth = self.t.studio.sound_panel.filter_tabs();
        let studio = &mut self.t.studio;
        studio.tree.get_mut::<Tabs>(synth).unwrap().select(page);
        let action = Action::Selected(page);
        assert!(
            studio
                .sound_panel
                .follow_tab(&mut studio.tree, synth, &action)
        );
        self.frame();
    }

    fn effect(&self) -> WidgetId {
        self.t.studio.sound_panel.filter(0).unwrap().picture
    }

    fn page(&self, picture: Picture) -> WidgetId {
        self.t.studio.sound_panel.picture(picture)
    }

    fn live(&self, graph: WidgetId) -> Live {
        let graph = self.t.studio.tree.get::<Graph>(graph).unwrap();
        graph.live().clone()
    }

    fn is_watched(&self, effect: bool) -> bool {
        let studio = &self.t.studio;
        let track = studio.song().track(studio.tracks.chosen).unwrap();
        let id = effect.then(|| track.effects().next().unwrap().0);
        let scope = studio.sound.scope(id);
        scope.expect("it has one").is_watched()
    }
}

fn highest(shape: &[f32]) -> f32 {
    shape.iter().copied().fold(0.0, f32::max)
}

#[test]
fn the_sound_shows_behind_the_curve_and_fades_when_it_ends() {
    let mut f = Filters::new();
    let (effect, kept) = (f.effect(), f.page(Picture::Kept));
    for graph in [effect, kept] {
        assert_eq!(f.live(graph), Live::default());
    }
    f.set(Some(()), filter::CUTOFF, 20_000.0);
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(40);
    for graph in [effect, kept] {
        let live = f.live(graph);
        assert!(highest(&live.before) > 0.3 && highest(&live.after) > 0.3);
        assert!(live.shown > 0.9);
    }
    // The synth's filter takes the top away, and the other one is open.
    let top = |shape: &[f32]| shape[260..330].iter().sum::<f32>();
    let [of_effect, of_synth] = [effect, kept].map(|graph| f.live(graph));
    assert!(top(&of_synth.after) < 0.7 * top(&of_synth.before));
    let both = of_effect.before.iter().zip(&of_effect.after);
    let apart = both.map(|(before, after)| (before - after).abs());
    assert!(apart.fold(0.0, f32::max) < 0.02);
    assert_eq!(f.t.studio.wake_at(f.now), Wake::NextFrame);

    // Nothing more comes from the sound device, as if the sound had just ended.
    for _ in 0..50 {
        f.still();
    }
    for graph in [effect, kept] {
        let live = f.live(graph);
        assert_eq!((highest(&live.before), highest(&live.after)), (0.0, 0.0));
        assert_eq!((live.shown, live.strength), (0.0, 0.0));
    }
    assert!(!f.t.studio.live_sound.is_moving());
}

#[test]
fn once_everything_is_silent_no_more_frames_are_drawn() {
    let mut f = Filters::new();
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(20);
    f.t.lift('a');
    f.frames(400);
    for graph in [f.effect(), f.page(Picture::Kept)] {
        assert_eq!(f.live(graph).shown, 0.0);
    }
    assert!(!f.t.studio.live_sound.is_moving());
    assert_ne!(f.t.studio.wake_at(f.now), Wake::NextFrame);
}

#[test]
fn only_pictures_in_sight_are_watched() {
    let mut f = Filters::new();
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(20);
    assert!(f.is_watched(false) && f.is_watched(true));

    // A filter that is off shows no sound.
    let track = f.t.studio.tracks.chosen;
    let id = f.t.studio.song().track(track).unwrap().effects().next();
    let id = id.unwrap().0;
    f.t.studio.apply(Command::SwitchEffect(id, false));
    f.frames(1);
    assert!(!f.is_watched(true));
    f.frames(50);
    assert_eq!(f.live(f.effect()).shown, 0.0);
    f.set(None, controls::FILTER_PANEL, controls::PANEL_OFF);
    f.frames(50);
    assert!(!f.is_watched(false));
    assert_eq!(f.live(f.page(Picture::Kept)).shown, 0.0);
    f.set(None, controls::FILTER_PANEL, controls::PANEL_ON);
    f.t.studio.apply(Command::SwitchEffect(id, true));
    f.frames(20);
    assert!(f.is_watched(false) && f.is_watched(true));

    // Another tab, where nothing of it is left.
    let device = f.t.studio.sound.scope(None).unwrap();
    f.t.studio.show_panel(NOTES, false);
    f.frame();
    f.frame();
    assert!(!device.is_watched());
    assert_eq!(f.live(f.effect()), Live::default());

    // A window so narrow that the effect is out of sight.
    f.t.resize((700.0, 900.0));
    f.t.studio.show_panel(SOUND, false);
    f.frames(3);
    assert!(f.t.studio.tree.seen(f.effect()).is_empty());
    assert!(!f.is_watched(true));
}

#[test]
fn the_marks_follow_the_newest_note() {
    let mut f = Filters::new();
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(10);
    let kept = f.page(Picture::Kept);
    let live = f.live(kept);
    assert!(live.strength > 0.5 && !live.now.is_empty() && live.mark.is_none());

    // The mark goes along the picture of the note, stays on its line, and waits at the end of
    // the held part.
    f.show(1);
    let graph = f.page(Picture::NoteFilter);
    assert_eq!(f.live(kept), Live::default(), "it is out of sight");
    f.t.play('s');
    let mut last = -1.0;
    for _ in 0..60 {
        f.frame();
        let Some([x, y]) = f.live(graph).mark else {
            continue;
        };
        assert!(x >= last || last > 0.5, "{x} after {last}");
        assert!((0.0..=1.0).contains(&y));
        last = x;
    }
    let points = f.t.studio.tree.get::<Graph>(graph).unwrap().points();
    let (decay, end) = (points[1].at[0], points[2].at[0]);
    assert!(last > decay + 0.1 && last < end, "{decay}, {last}, {end}");
    assert!(
        f.live(graph).before.is_empty(),
        "it is no picture of a sound"
    );

    // Two turns in a second, which is as wide as the picture.
    f.show(2);
    let graph = f.page(Picture::Sweep);
    f.frames(5);
    let places: Vec<_> = (0..100)
        .map(|_| {
            f.frame();
            f.live(graph).mark.expect("a note is held")
        })
        .collect();
    let steps = places.windows(2).filter(|two| two[1][0] < two[0][0]);
    assert_eq!(steps.count(), 1, "it starts again once a second");
    let heights = places.iter().map(|place| place[1]);
    let (low, high) = heights.fold((1.0_f32, 0.0_f32), |(l, h), y| (l.min(y), h.max(y)));
    // An octave each way.
    assert!((high - low - 2.0 * 2.0_f32.log10() / 3.0).abs() < 0.02);
}

#[test]
fn with_reduce_motion_only_the_sound_shows() {
    let mut f = Filters::new();
    f.t.studio.set_motion(Motion::FadesOnly);
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(30);
    let live = f.live(f.page(Picture::Kept));
    assert!(live.shown > 0.9 && live.strength == 0.0);
    for (page, picture) in [(1, Picture::NoteFilter), (2, Picture::Sweep)] {
        f.show(page);
        f.frames(10);
        assert_eq!(f.live(f.page(picture)).mark, None);
    }
}

#[test]
fn another_instrument_or_sound_device_is_followed_too() {
    let mut f = Filters::new();
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(20);
    let old = f.t.studio.sound.scope(None).unwrap();
    let changed = AudioEvent::SampleRateChanged(96_000);
    f.t.device.0.borrow_mut().events.push_back(changed);
    f.frames(20);
    f.t.play('s');
    f.frames(40);
    assert!(!old.is_watched());
    assert!(f.is_watched(false));
    assert!(f.live(f.effect()).shown > 0.9);
}

#[test]
fn the_note_under_the_pointer_is_named() {
    let mut f = Filters::new();
    let parts = f.t.studio.sound_panel.filter(0).unwrap();
    let place = |f: &Filters, sentence| {
        let tree = &f.t.studio.tree;
        let sentence = tree.get::<crate::filter_panel::Sentence>(sentence);
        sentence.unwrap().place().map(str::to_owned)
    };
    assert_eq!(place(&f, parts.sentence), None);
    let graph = f.t.studio.tree.get::<Graph>(parts.picture).unwrap();
    let rect = f.t.studio.tree.rect(parts.picture);
    let at = (110.0_f32 / 20.0).log10() / 3.0;
    let point = graph.on_screen(rect, [at, 0.9]);
    f.t.move_to(point);
    assert_eq!(place(&f, parts.sentence).as_deref(), Some("A2, 110 Hz"));
    f.t.move_to([1.0, 1.0]);
    assert_eq!(place(&f, parts.sentence), None);
    f.t.move_to(point);
    f.t.studio.event(&Event::PointerLeave, &mut f.t.text);
    assert_eq!(place(&f, parts.sentence), None);

    // With the keyboard, it is that of the point.
    f.set(Some(()), filter::CUTOFF, 880.0);
    f.t.focus_by_key(parts.keys[0]);
    f.frame();
    assert_eq!(place(&f, parts.sentence).as_deref(), Some("A5, 880 Hz"));
}
