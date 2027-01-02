//! Uses the limiter's card as a person would.

use std::time::Duration;

use fq_devices::{
    effect_presets::effect_presets,
    limiter::{AUTO_RECOVER, CEILING, ID, LOUDER, RECOVER},
};
use fq_engine::device::ParameterId;
use fq_model::{ControlId, DeviceId, Effect};
use fq_ui::tree::Key;

use super::{tests::Test, *};
use crate::{actions::ActionId, limiter_panel::Parts, sound_history::HistoryPicture};

const FRAME_SAMPLES: usize = 800;

/// A song with a limiter on the chosen track, with the Sound tab open and time that only
/// passes when a test says so.
struct With {
    t: Test,
    id: DeviceId,
    now: Instant,
}

impl With {
    fn new() -> Self {
        Self::in_app(Test::new())
    }

    fn in_app(mut t: Test) -> Self {
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        let now = Instant::now();
        t.studio.pretend_time = Some(now);
        let id = t.studio.song().new_device_id();
        let chain = t.studio.sound_panel.row_chain();
        let effect = Box::new(Effect::new(ID));
        t.studio.apply(Command::AddEffect(chain, id, 0, effect));
        t.studio.history.end_step();
        let mut with = Self { t, id, now };
        with.look();
        with
    }

    fn look(&mut self) {
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn parts(&self) -> Parts {
        self.t.studio.sound_panel.limiter(0)
    }

    fn picture(&self) -> &HistoryPicture {
        let id = self.parts().picture;
        self.t.studio.tree.get::<HistoryPicture>(id).unwrap()
    }

    /// The sentence above the picture.
    fn words(&self) -> &str {
        let label = self
            .t
            .studio
            .tree
            .get::<crate::label::Label>(self.parts().words);
        label.unwrap().text()
    }

    /// Lets this many frames of 1/60 s go by.
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.t.listen(FRAME_SAMPLES);
            self.now += Duration::from_secs_f64(1.0 / 60.0);
            self.t.studio.pretend_time = Some(self.now);
            self.t.studio.update();
            self.look();
        }
    }

    /// Holds a key of the on-screen keyboard for a while.
    fn hold_a_note(&mut self) {
        self.t.command_shift_k();
        self.t.play('a');
        self.frames(60);
    }

    fn value(&self, control: ParameterId) -> Option<f32> {
        let effect = self.t.studio.song().effect(self.id).unwrap();
        effect.sound().control(ControlId(control.0))
    }

    fn ceiling(&self) -> f32 {
        self.value(CEILING).unwrap_or(-1.0)
    }

    fn set(&mut self, control: ParameterId, value: f32) {
        let set = Command::SetControl(self.id, ControlId(control.0), Some(value));
        self.t.studio.history.end_step();
        self.t.studio.apply(set);
        self.t.studio.history.end_step();
        self.t.studio.show_sound();
        self.look();
    }

    /// Chooses the ready-made setting with this name.
    fn choose_setting(&mut self, name: &str) {
        let mut presets = effect_presets(ID).iter();
        let place = presets.position(|preset| preset.name == name).unwrap();
        let list = self.t.studio.sound_panel.settings(0);
        self.t.click_on(list);
        self.t.key(Key::Home);
        (0..place).for_each(|_| self.t.key(Key::Down));
        self.t.key(Key::Enter);
        self.look();
    }

    fn middle(&self, id: WidgetId) -> [f32; 2] {
        let area = self.t.studio.tree.rect(id);
        [area.x + area.w / 2.0, area.y + area.h / 2.0]
    }

    /// Drags on the picture, up by this much of its height.
    fn drag_line(&mut self, part: f32, shift: bool) {
        let picture = self.parts().picture;
        self.t.reach(picture);
        let from = self.middle(picture);
        let height = self.t.studio.tree.rect(picture).h;
        let to = [from[0], from[1] - part * height];
        let modifiers = Modifiers {
            shift,
            ..Modifiers::default()
        };
        self.t.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers,
        });
        self.t.send(Event::PointerMove { point: to });
        self.t.send(Event::PointerUp { point: to });
        self.look();
    }

    /// Turns the dial or list of this control as far as it goes, with the pointer.
    fn pull(&mut self, place: usize, up: f32) {
        let id = self.parts().cells[place].1;
        self.t.reach(id);
        let from = self.middle(id);
        self.t.drag(from, [from[0], from[1] - up]);
        self.look();
    }
}

#[test]
fn a_drag_on_the_picture_moves_the_ceiling_as_far_as_the_pointer() {
    let mut c = With::new();
    // The picture spans 60 dB, so this is 6 dB.
    c.drag_line(-0.1, false);
    assert!((c.ceiling() - -7.0).abs() <= 0.15, "{}", c.ceiling());
    assert!(c.t.undo());
    assert_eq!(c.ceiling(), -1.0);
    c.look();
    // Ten times finer with Shift.
    c.drag_line(-0.1, true);
    assert!((c.ceiling() - -1.6).abs() <= 0.15, "{}", c.ceiling());
    // Both ends of the range.
    c.drag_line(1.0, false);
    assert_eq!(c.ceiling(), 0.0);
    c.drag_line(-1.0, false);
    assert_eq!(c.ceiling(), -12.0);
}

#[test]
fn a_double_click_puts_the_ceiling_back() {
    let mut c = With::new();
    c.choose_setting("Loud");
    c.set(CEILING, -6.0);
    let picture = c.parts().picture;
    c.t.reach(picture);
    let point = c.middle(picture);
    c.t.send(Event::PointerDown {
        point,
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    c.t.send(Event::PointerUp { point });
    assert_eq!(c.ceiling(), -1.0);
}

#[test]
fn the_arrows_move_the_ceiling_by_one_dial_step() {
    let mut c = With::new();
    // One step of the dial.
    c.t.focus(c.parts().cells[1].1);
    c.t.key(Key::Down);
    let step = -1.0 - c.ceiling();
    assert!(step > 0.0 && step < 1.0, "{step}");
    c.set(CEILING, -1.0);
    c.t.focus(c.parts().picture);
    c.t.key(Key::Down);
    assert_eq!(c.ceiling(), -1.0 - step);
    c.t.key(Key::Up);
    assert_eq!(c.ceiling(), -1.0);
    c.set(CEILING, 0.0);
    c.t.key(Key::Up);
    assert_eq!(c.ceiling(), 0.0);
    c.set(CEILING, -12.0);
    c.t.key(Key::Down);
    assert_eq!(c.ceiling(), -12.0);
}

#[test]
fn each_dial_goes_to_both_its_ends() {
    let mut c = With::new();
    for (place, control, [low, high]) in [
        (0, LOUDER, [0.0, 24.0]),
        (1, CEILING, [-12.0, 0.0]),
        (2, RECOVER, [10.0, 1_000.0]),
    ] {
        c.pull(place, 2_000.0);
        assert_eq!(c.value(control), Some(high), "{control:?}");
        c.pull(place, -2_000.0);
        // Louder's low end is where it starts, so it may not be stored.
        assert_eq!(c.value(control).unwrap_or(low), low, "{control:?}");
    }
}

#[test]
fn the_words_say_what_no_peak_passes() {
    let mut c = With::new();
    assert_eq!(c.words(), "Nothing goes above −1.0 dB");
    c.set(CEILING, -12.0);
    assert_eq!(c.words(), "Nothing goes above −12.0 dB");
    c.set(CEILING, 0.0);
    assert_eq!(c.words(), "Nothing goes above 0.0 dB");
}

#[test]
fn a_sound_pushed_hard_is_held_back_and_said_to_be_squashed() {
    let mut c = With::new();
    c.set(LOUDER, 3.0);
    c.hold_a_note();
    assert_eq!(c.words(), "Nothing goes above −1.0 dB");
    c.set(LOUDER, 24.0);
    c.set(CEILING, -12.0);
    c.frames(60);
    assert_eq!(c.words(), "This may sound squashed");
    let held = c.picture().held().to_owned();
    assert!(
        held.starts_with("Up to ") && held.ends_with(" dB held back"),
        "{held}"
    );
    // Once the last four seconds no longer hold any of it, the usual words come back.
    c.t.lift('a');
    c.set(LOUDER, 0.0);
    c.t.studio.run(ActionId::Play, false, &mut c.t.text);
    c.frames(360);
    assert_eq!(c.words(), "Nothing goes above −12.0 dB");
}

#[test]
fn the_picture_follows_the_sound_and_stands_still_once_it_has_died() {
    let mut c = With::new();
    c.frames(30);
    assert_eq!(c.picture().history.len(), 0, "nothing was played");
    c.hold_a_note();
    let heard = c.picture().history.len();
    assert!(heard >= 50, "{heard}");
    c.t.lift('a');
    c.frames(400);
    let still = c.picture().history.len();
    assert_ne!(c.t.studio.wake(), Wake::NextFrame);
    c.frames(60);
    assert_eq!(c.picture().history.len(), still);
}

#[test]
fn another_tab_empties_the_picture() {
    let mut c = With::new();
    c.set(LOUDER, 24.0);
    c.set(CEILING, -12.0);
    c.hold_a_note();
    assert_eq!(c.words(), "This may sound squashed");
    c.t.studio.run(ActionId::ShowNotes, false, &mut c.t.text);
    c.frames(1);
    c.t.show_sound_tab();
    c.look();
    assert_eq!(c.picture().history.len(), 0);
    assert_eq!(c.words(), "Nothing goes above −12.0 dB");
}

#[test]
fn find_lists_it_for_each_of_its_words() {
    // "Louder" is also a thing to do with notes, which comes first, so this looks down the list.
    for word in "loud louder maximise peak ceiling master dynamics fx".split(' ') {
        let mut t = Test::new();
        t.show_box();
        t.type_text(word);
        let mut rows = t.finder().rows().iter();
        assert!(rows.any(|row| row.name == "Add a limiter"), "{word}");
    }
}

/// How long a frame takes to prepare, without the graphics card, while a note is held and
/// this effect is the only one: the middle of 1,000 frames, in milliseconds.
fn frame_ms(kind: &str) -> f64 {
    let mut t = Test::new();
    t.size = Size::new(1280.0, 800.0);
    t.show_sound_tab();
    let mut now = Instant::now();
    t.studio.pretend_time = Some(now);
    let id = t.studio.song().new_device_id();
    let chain = t.studio.sound_panel.row_chain();
    let effect = Box::new(Effect::new(kind));
    t.studio.apply(Command::AddEffect(chain, id, 0, effect));
    t.studio.show_sound();
    t.studio.layout(t.size, &mut t.text);
    t.command_shift_k();
    t.play('a');
    let mut times: Vec<f64> = (0..1_000)
        .map(|_| {
            t.listen(FRAME_SAMPLES);
            now += Duration::from_secs_f64(1.0 / 60.0);
            t.studio.pretend_time = Some(now);
            let start = Instant::now();
            t.studio.update();
            t.studio.layout(t.size, &mut t.text);
            let mut scene = Scene::default();
            t.studio.paint(&mut scene);
            start.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

#[test]
#[ignore = "a measurement, which needs a release build"]
fn a_frame_with_a_limiter_takes_little_longer_than_with_a_reverb() {
    for run in 1..=3 {
        let [limiter, reverb] = [ID, fq_devices::reverb::ID].map(frame_ms);
        println!("run {run}: limiter {limiter:.4} ms, reverb {reverb:.4} ms");
        assert!(limiter - reverb <= 0.5, "the limit is 0.5 ms longer");
    }
}

/// The words painted inside a widget, each with its width.
fn painted(c: &With, id: WidgetId) -> Vec<(f32, fq_gfx::Color)> {
    let area = c.t.studio.tree.rect(id);
    let mut scene = Scene::default();
    c.t.studio.paint(&mut scene);
    let words = scene.items().filter_map(|(item, _)| match item {
        fq_gfx::Primitive::Text {
            layout,
            origin,
            color,
        } if area.contains(*origin) => Some((layout.width(), *color)),
        _ => None,
    });
    words.collect()
}

#[test]
fn an_empty_picture_says_to_play() {
    let mut c = With::new();
    let picture = c.parts().picture;
    c.t.reach(picture);
    let words = "Play to see the sound here";
    let width =
        c.t.text
            .layout(words, fq_ui::look::SMALL_TEXT, None)
            .width();
    let says_it = |c: &With| painted(c, picture).iter().any(|word| word.0 == width);
    assert!(says_it(&c));
    c.hold_a_note();
    assert!(!says_it(&c));
}

#[test]
fn recover_is_faint_only_while_auto_recover_is_on_and_turns_all_the_same() {
    let mut c = With::new();
    let recover = c.parts().cells[2].1;
    let colors = |c: &With| {
        let words = painted(c, recover).into_iter();
        words.map(|word| word.1).collect::<Vec<_>>()
    };
    c.t.reach(recover);
    c.t.leave();
    let faint = colors(&c);
    c.pull(2, 40.0);
    assert!(c.value(RECOVER).is_some_and(|value| value > 80.0));
    c.set(RECOVER, 80.0);
    c.t.reach(recover);
    c.t.leave();
    c.set(AUTO_RECOVER, 0.0);
    assert_ne!(colors(&c), faint);
}

#[test]
fn a_ready_made_setting_clears_what_it_does_not_list() {
    let mut c = With::new();
    c.set(CEILING, -6.0);
    c.choose_setting("Gentle");
    assert_eq!((c.value(LOUDER), c.value(CEILING)), (Some(4.0), None));
}

#[test]
fn on_a_drum_pad_the_picture_shows_the_pads_sound() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    // Drum pads are the second kind of track in the menu.
    t.add_with(1);
    t.show_sound_tab();
    assert!(t.studio.sound_panel.pad().is_some());
    let mut c = With::in_app(t);
    let kick = c.t.studio.sound_panel.board.pads[0];
    c.t.click_on(kick);
    c.look();
    c.frames(30);
    assert!(c.picture().has_sound());
}

#[test]
fn in_the_smallest_window_the_whole_card_shows_without_scrolling_up_or_down() {
    let mut c = With::new();
    c.t.resize(crate::SMALLEST_WINDOW);
    let parts = c.parts();
    c.t.reach(parts.picture);
    let panel = c.t.studio.tree.rect(c.t.studio.ids.sound.id);
    let ids = parts.cells.iter().map(|(_, id)| *id);
    for id in ids.chain([parts.words, parts.picture]) {
        let area = c.t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0, "{area:?}");
        assert!(
            area.y >= panel.y && area.y + area.h <= panel.y + panel.h,
            "{area:?} {panel:?}"
        );
    }
}
