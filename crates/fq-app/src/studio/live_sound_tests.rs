//! The sound that moves behind the pictures of a filter, and what moves with it.

use std::time::{Duration, Instant};

use fq_devices::{controls, filter, synth::NoteNow};
use fq_engine::device::ParameterId;
use fq_model::{Chain, ControlId, Effect};
use fq_platform::audio::AudioEvent;
use fq_ui::{
    dial::Dial,
    graph::{Graph, Live},
    tree::Motion,
};

use super::{tests::Test, *};
use crate::{live_sound::Moved, pictures::Picture, wave_now::WaveNow};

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

    /// Where the second hand of a dial is, and how strong.
    fn now_of(&self, moved: Moved) -> Option<(f64, f32)> {
        let dial = self.t.studio.sound_panel.moved(moved);
        self.t.studio.tree.get::<Dial>(dial).unwrap().now()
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
    assert_eq!(f.live(f.page(Picture::Kept)).shown, 0.0);
    assert!(
        f.is_watched(false),
        "the picture of the note is still there"
    );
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

#[test]
fn a_second_hand_shows_where_each_dial_is_now() {
    let mut f = Filters::new();
    for (id, value) in [
        (controls::MOVEMENT_PANEL, controls::PANEL_ON),
        (controls::VIBRATO, 50.0),
        (controls::LFO_SPEED, 4.0),
        (controls::MOVEMENT_WAVES, controls::ONLY_WAVE_1),
        (controls::FINE_1, 10.0),
        (controls::TUNING_1, 5.0),
        (controls::WAVE_2_ON, 0.0),
    ] {
        f.set(None, id, value);
    }
    f.frame();
    let all = [Moved::Cutoff, Moved::Fine(0), Moved::Tuning(0)];
    assert_eq!(all.map(|moved| f.now_of(moved)), [None; 3]);
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(20);
    let scope = f.t.studio.sound.scope(None).unwrap();
    let mut fine = Vec::new();
    for _ in 0..60 {
        f.frame();
        let note = NoteNow::read(&scope).unwrap();
        let (cutoff, strength) = f.now_of(Moved::Cutoff).unwrap();
        assert!(strength > 0.9);
        // A tenth of a semitone.
        assert!((cutoff as f32 / note.cutoff_hertz).log2().abs() < 0.1 / 12.0);
        fine.push(f.now_of(Moved::Fine(0)).unwrap().0);
        assert_eq!(f.now_of(Moved::Tuning(0)).unwrap().0, 5.0);
    }
    let (low, high) = fine
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    assert!(
        (low + 40.0).abs() < 2.0 && (high - 60.0).abs() < 2.0,
        "{low} {high}"
    );
    assert_eq!(f.now_of(Moved::Fine(1)), None, "that wave is off");
    // The dials themselves stay where they were set.
    let dial = f.t.studio.sound_panel.moved(Moved::Fine(0));
    assert_eq!(f.t.studio.tree.get::<Dial>(dial).unwrap().value(), 10.0);

    f.t.lift('a');
    f.frames(400);
    assert_eq!(all.map(|moved| f.now_of(moved)), [None; 3]);
    assert!(!f.t.studio.live_sound.is_moving());
}

#[test]
fn a_dot_goes_along_the_shape_of_the_note() {
    let mut f = Filters::new();
    for (id, value) in [
        (controls::VOLUME_ATTACK, 200.0),
        (controls::VOLUME_DECAY, 200.0),
        (controls::VOLUME_SUSTAIN, 50.0),
        (controls::VOLUME_RELEASE, 300.0),
    ] {
        f.set(None, id, value);
    }
    f.frame();
    let graph = f.page(Picture::Note);
    f.t.command_shift_k();
    f.t.play('a');
    let scope = f.t.studio.sound.scope(None).unwrap();
    let points = f.t.studio.tree.get::<Graph>(graph).unwrap().points();
    let [start, held, end] = [0, 1, 2].map(|i| points[i].at[0]);
    let mut last = 0.0;
    let mut step = |f: &mut Filters| {
        f.frame();
        let [x, y] = f.live(graph).mark?;
        // Once the note has gone, the dot only fades.
        let level = NoteNow::read(&scope).map_or(0.0, |note| note.volume_level);
        assert!((y - level).abs() < 0.01);
        assert!(x >= last, "{x} after {last}");
        last = x;
        Some(x)
    };
    let early = (0..10).filter_map(|_| step(&mut f)).last().unwrap();
    assert!(early > 0.0 && early < start);
    let held_at = (0..90).filter_map(|_| step(&mut f)).last().unwrap();
    assert!(held_at > held && held_at < end);
    f.t.lift('a');
    let ended = (0..400).filter_map(|_| step(&mut f)).last().unwrap();
    assert!((ended - end).abs() < 0.03, "{ended} {end}");
    assert_eq!(f.live(graph).strength, 0.0);

    // With Reduce motion on there is none, nor a hand on a dial.
    f.t.studio.set_motion(Motion::FadesOnly);
    f.t.play('a');
    f.frames(20);
    assert_eq!(f.live(graph).mark, None);
    assert_eq!(f.now_of(Moved::Cutoff), None);
}

#[test]
fn a_note_that_ends_early_glides_to_its_release() {
    let mut f = Filters::new();
    for (id, value) in [
        (controls::VOLUME_ATTACK, 1_000.0),
        (controls::VOLUME_RELEASE, 2_000.0),
    ] {
        f.set(None, id, value);
    }
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(30);
    f.t.lift('a');
    let graph = f.page(Picture::Note);
    let places: Vec<_> = (0..25)
        .map(|_| {
            f.frame();
            f.live(graph).mark.unwrap()[0]
        })
        .collect();
    let most = places.windows(2).map(|two| two[1] - two[0]);
    assert!(
        most.fold(0.0, f32::max) < 0.2,
        "it does not jump: {places:?}"
    );
    let held = f.t.studio.tree.get::<Graph>(graph).unwrap().points()[1].at[0];
    assert!(places[20] > held, "{places:?}");
}

#[test]
fn in_the_smallest_window_it_all_fits() {
    let mut f = Filters::new();
    f.t.resize(crate::SMALLEST_WINDOW);
    f.set(Some(()), filter::CUTOFF, 20_000.0);
    f.t.command_shift_k();
    f.t.play('a');
    for graph in [f.effect(), f.page(Picture::Kept), f.page(Picture::Note)] {
        // The keyboard brings it into view.
        let key = f.t.studio.sound_panel.first_key(graph);
        f.t.focus_by_key(key);
        f.frames(40);
        let tree = &f.t.studio.tree;
        let (whole, part) = (tree.rect(graph), tree.seen(graph));
        // The row goes on to the right, and scrolls.
        assert!(whole.h > 20.0 && part.h == whole.h, "{whole:?} {part:?}");
        assert!(part.w > 0.5 * whole.w, "{whole:?} {part:?}");
        let live = f.live(graph);
        assert!(highest(&live.after) > 0.3 || live.mark.is_some());
    }
    for moved in [Moved::Cutoff, Moved::Fine(0), Moved::Tuning(0)] {
        let dial = f.t.studio.sound_panel.moved(moved);
        f.t.focus_by_key(dial);
        f.frames(20);
        let tree = &f.t.studio.tree;
        assert_eq!(tree.rect(dial), tree.seen(dial));
        assert!(f.now_of(moved).unwrap().1 > 0.9, "{moved:?}");
    }
}

impl Filters {
    fn wave(&self) -> (Vec<f32>, f32) {
        let wave = self.t.studio.sound_panel.wave_now();
        let (line, strength) = self.t.studio.tree.get::<WaveNow>(wave).unwrap().shown();
        (line.to_vec(), strength)
    }
}

#[test]
fn the_wave_shows_in_the_top_line_while_the_synth_sounds() {
    let mut f = Filters::new();
    assert_eq!(f.wave(), (Vec::new(), 0.0));
    // It is the sound itself, so it also shows with Reduce motion on.
    f.t.studio.set_motion(Motion::FadesOnly);
    f.t.command_shift_k();
    f.t.play('a');
    f.frames(30);
    let (line, strength) = f.wave();
    assert!(strength > 0.9 && line.iter().any(|height| *height > 0.5));
    assert_eq!(f.t.studio.wake_at(f.now), Wake::NextFrame);

    // A turned dial changes its shape.
    f.set(None, controls::CUTOFF, 100.0);
    f.set(None, controls::SHAPE_AMOUNT, 0.0);
    f.frames(30);
    let apart = line.iter().zip(f.wave().0).map(|(a, b)| (a - b).abs());
    assert!(apart.fold(0.0, f32::max) > 0.1);

    f.t.lift('a');
    f.frames(400);
    assert_eq!(f.wave(), (Vec::new(), 0.0));
    assert!(!f.t.studio.live_sound.is_moving());

    // It is gone within half a second of the last sound, as if the device had just stopped.
    f.t.play('a');
    f.frames(30);
    (0..50).for_each(|_| f.still());
    assert_eq!(f.wave().1, 0.0);
}

#[test]
fn the_wave_moves_nothing_and_can_not_be_pressed() {
    let mut f = Filters::new();
    let wave = f.t.studio.sound_panel.wave_now();
    let rect = f.t.studio.tree.rect(wave);
    assert_eq!((rect.w, rect.h), (200.0, 28.0));
    let add = f.t.studio.sound_panel.add_wave().unwrap();
    for more in [None, Some(()), Some(())] {
        if more.is_some() {
            f.t.click_on(add);
            f.frame();
        }
        for size in [(1_900.0, 900.0), crate::SMALLEST_WINDOW] {
            f.t.resize(size);
            f.frame();
            let tree = &f.t.studio.tree;
            let (rect, add) = (tree.rect(wave), tree.rect(add));
            let put_back = tree.rect(f.t.studio.sound_panel.put_back());
            let list = tree.rect(f.t.studio.sound_panel.presets());
            if tree.seen(wave).is_empty() {
                continue;
            }
            assert!(rect.w >= 96.0 && rect.w <= 200.0, "{rect:?}");
            assert!(rect.x > list.x + list.w);
            assert!(rect.x + rect.w < add.x.min(put_back.x), "{rect:?} {add:?}");
        }
    }
    // The keyboard goes past it.
    f.t.focus_by_key(add);
    assert_ne!(f.t.studio.tree.focused(), Some(wave));
}
