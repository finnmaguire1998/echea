//! Uses the card of Soften S as a person would.

use std::time::Duration;

use fq_devices::{
    drum_kit, filter,
    soften_s::{AMOUNT, HEAR_WHAT_GOES, ID, SENSITIVE, WHERE},
};
use fq_engine::device::ParameterId;
use fq_model::{ControlId, DeviceId, Effect};
use fq_ui::tree::Key;

use super::{file_tests::Folder, tests::Test, *};
use crate::{actions::ActionId, soften_panel::Parts, sound_history::HistoryPicture};

/// A song with Soften S on the chosen track, with the Sound tab open and time that only passes
/// when a test says so.
struct With {
    t: Test,
    id: DeviceId,
    now: Instant,
    /// Where it is among the effects.
    place: usize,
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
        let mut with = Self {
            t,
            id,
            now,
            place: 0,
        };
        with.look();
        with
    }

    fn look(&mut self) {
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn parts(&self) -> Parts {
        self.t.studio.sound_panel.soften(self.place)
    }

    fn picture(&self) -> &HistoryPicture {
        let id = self.parts().picture;
        self.t.studio.tree.get::<HistoryPicture>(id).unwrap()
    }

    /// Lets this many frames of 1/60 s go by, and gives the highest level.
    fn frames(&mut self, count: usize) -> f32 {
        let mut highest = 0.0_f32;
        for _ in 0..count {
            highest = highest.max(self.t.listen(800));
            self.now += Duration::from_secs_f64(1.0 / 60.0);
            self.t.studio.pretend_time = Some(self.now);
            self.t.studio.update();
            self.look();
        }
        highest
    }

    /// Cuts the lows away before it, so that all that is left is sharp.
    fn with_only_highs(self) -> Self {
        self.with_filter(1.0, 6_000.0)
    }

    fn with_filter(mut self, kind: f32, cutoff: f32) -> Self {
        let id = self.t.studio.song().new_device_id();
        let chain = self.t.studio.sound_panel.row_chain();
        let effect = Box::new(Effect::new(filter::ID));
        let commands = [
            Command::AddEffect(chain, id, 0, effect),
            Command::SetControl(id, ControlId(filter::TYPE.0), Some(kind)),
            Command::SetControl(id, ControlId(filter::CUTOFF.0), Some(cutoff)),
        ];
        for command in commands {
            self.t.studio.apply(command);
        }
        self.t.studio.history.end_step();
        self.t.studio.show_sound();
        self.place = 1;
        self.look();
        self
    }

    /// Whether any moment in the picture is marked.
    fn is_marked(&self) -> bool {
        self.picture().history.furthest_db() > 0.5
    }

    fn hold_a_note(&mut self) {
        self.t.command_shift_k();
        self.t.play('a');
        self.frames(60);
    }

    fn value(&self, control: ParameterId) -> Option<f32> {
        let effect = self.t.studio.song().effect(self.id).unwrap();
        effect.sound().control(ControlId(control.0))
    }

    fn press(&mut self, id: WidgetId) {
        self.t.click_on(id);
        self.look();
    }

    fn listened(&self) -> Option<DeviceId> {
        self.t.studio.sound.listening().map(|listen| listen.effect)
    }
}

/// Its dials, with values that each may have.
const DIALS: [(ParameterId, f32); 3] = [(AMOUNT, 6.0), (WHERE, 6_000.0), (SENSITIVE, 50.0)];

#[test]
fn each_dial_turns_by_mouse_and_by_keyboard_in_one_step() {
    let mut c = With::new();
    let dials = c.parts().dials;
    assert_eq!(dials.len(), DIALS.len());
    for (dial, (control, usual)) in dials.into_iter().zip(DIALS) {
        assert_eq!(c.value(control), None);
        c.t.turn(dial, 30.0);
        assert!(c.value(control).is_some_and(|value| value > usual));
        assert!(c.t.undo());
        assert_eq!(c.value(control), None);
        c.t.focus(dial);
        c.t.key(Key::Down);
        assert!(c.value(control).is_some_and(|value| value < usual));
    }
}

#[test]
fn a_sharp_sound_is_marked_and_a_soft_one_is_not() {
    let mut c = With::new().with_only_highs();
    assert!(!c.picture().has_sound());
    c.hold_a_note();
    assert!(c.picture().has_sound() && c.is_marked());
    let held = c.picture().held();
    assert!(held.starts_with("Up to ") && held.ends_with(" dB held back"));
    // The marks are painted in the track's colour, at the top of the picture.
    c.t.reach(c.parts().picture);
    let area = c.t.studio.tree.rect(c.parts().picture);
    let color = fq_ui::look::Theme::Charcoal.track(0);
    let marks = |c: &With| {
        let all = super::tests::drawn(&c.t, color).into_iter();
        all.filter(|mark| mark.y == area.y && mark.x >= area.x)
            .count()
    };
    assert!(marks(&c) > 0);
    // Their bars are stronger than the others.
    let strong = fq_ui::look::Theme::Charcoal.window().mix(color, 0.7);
    let bars = |c: &With| super::tests::drawn(&c.t, strong).len();
    assert!(bars(&c) > 0);

    // The starting sound cut off above 1 kHz has nothing sharp in it.
    let mut c = With::new().with_filter(0.0, 1_000.0);
    c.hold_a_note();
    assert!(c.picture().has_sound() && !c.is_marked());
    c.t.reach(c.parts().picture);
    assert_eq!((marks(&c), bars(&c), c.picture().held()), (0, 0, ""));
}

#[test]
fn the_picture_holds_two_seconds_and_stands_still_once_the_sound_has_died() {
    let mut c = With::new();
    c.hold_a_note();
    c.frames(100);
    assert_eq!(c.picture().history.len(), 120);
    c.t.lift('a');
    c.frames(300);
    assert_ne!(c.t.studio.wake(), Wake::NextFrame);
}

#[test]
fn another_tab_empties_the_picture() {
    let mut c = With::new();
    c.hold_a_note();
    c.t.studio.run(ActionId::ShowNotes, false, &mut c.t.text);
    c.frames(1);
    c.t.show_sound_tab();
    assert!(!c.picture().has_sound());
}

#[test]
fn hear_what_goes_plays_only_that_and_is_no_part_of_the_song() {
    let mut c = With::new();
    c.hold_a_note();
    // Long enough for the start of the note to be over.
    c.frames(60);
    let all = c.frames(10);
    let song = c.t.studio.song().clone();
    let can_undo = c.t.studio.history.can_undo();
    c.press(c.parts().hear);
    assert_eq!(c.listened(), Some(c.id));
    c.frames(10);
    let gone = c.frames(10);
    assert!(gone < 0.2 * all, "{gone} and {all}");
    assert_eq!(*c.t.studio.song(), song);
    assert_eq!(c.value(HEAR_WHAT_GOES), None);
    assert_eq!(c.t.studio.history.can_undo(), can_undo);
    // Pressed again, it stops.
    c.press(c.parts().hear);
    assert_eq!(c.listened(), None);
    c.frames(10);
    assert!(c.frames(10) > 0.8 * all);

    // Where there is something sharp, that is heard.
    let mut c = With::new().with_only_highs();
    c.press(c.parts().hear);
    c.hold_a_note();
    assert!(c.frames(10) > 0.0);
}

#[test]
fn hear_what_goes_works_by_keyboard_and_is_blue_while_on() {
    let mut c = With::new();
    let hear = c.parts().hear;
    c.t.studio.tree.set_motion(fq_ui::tree::Motion::Off);
    c.t.reach(hear);
    let blue = |c: &With| {
        let accent = fq_ui::look::Theme::Charcoal.accent();
        let button = c.t.studio.tree.rect(hear);
        super::tests::drawn(&c.t, accent).contains(&button)
    };
    assert!(!blue(&c));
    c.t.focus(hear);
    c.t.key(Key::Enter);
    c.look();
    c.t.leave();
    assert_eq!(c.listened(), Some(c.id));
    assert!(blue(&c));
    c.t.key(Key::Enter);
    c.look();
    assert_eq!(c.listened(), None);
    assert!(!blue(&c));
}

#[test]
fn hear_what_goes_switches_itself_off_when_another_track_is_chosen() {
    let mut c = With::new();
    let first = c.t.studio.tracks.chosen;
    c.press(c.parts().hear);
    assert_eq!(c.listened(), Some(c.id));
    c.t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut c.t.text);
    c.frames(1);
    assert_eq!(c.listened(), None);
    // It stays off when the first track is chosen again.
    c.t.studio
        .run(ActionId::ChooseTrack(first), false, &mut c.t.text);
    c.frames(1);
    assert_eq!(c.listened(), None);
}

#[test]
fn hear_what_goes_never_reaches_an_export() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(fq_time::Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    let mut c = With::in_app(t);
    let export = |c: &mut With, name: &str| {
        c.t.export();
        c.t.export_to(folder.join(name));
        c.t.finish();
        c.look();
        std::fs::read(folder.join(name)).unwrap()
    };
    let without = export(&mut c, "Without.wav");
    c.press(c.parts().hear);
    assert_eq!(c.listened(), Some(c.id));
    assert!(export(&mut c, "With.wav") == without);
}

#[test]
fn the_ready_made_settings_are_in_the_list() {
    let mut c = With::new();
    let list = c.t.studio.sound_panel.settings(0);
    let names: Vec<_> = (c.t.studio.tree.get::<MenuButton>(list).unwrap().items())
        .iter()
        .map(|item| item.label().to_owned())
        .collect();
    assert_eq!(names, ["High voice", "Low voice", "Cymbals"]);
    c.t.click_on(list);
    c.t.key(Key::End);
    c.t.key(Key::Enter);
    let values = DIALS.map(|(control, _)| c.value(control));
    assert_eq!(values, [Some(4.0), Some(8_000.0), Some(60.0)]);
}

#[test]
fn it_works_on_a_drum_pad() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    // Drum pads are the second kind of track in the menu.
    t.add_with(1);
    t.show_sound_tab();
    assert!(t.studio.sound_panel.pad().is_some());
    let mut c = With::in_app(t);
    // The first of the sixteen pads is the chosen one, which a press also plays.
    let kick = c.t.studio.sound_panel.board.pads[0];
    c.press(kick);
    c.frames(30);
    assert!(c.picture().has_sound());
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let mut c = With::new();
    c.t.resize(crate::SMALLEST_WINDOW);
    let parts = c.parts();
    c.t.reach(*parts.dials.last().unwrap());
    let panel = c.t.studio.tree.rect(c.t.studio.ids.sound.id);
    let others = [parts.words, parts.picture, parts.hear];
    for id in parts.dials.iter().copied().chain(others) {
        let area = c.t.studio.tree.rect(id);
        assert!(area.w > 0.0 && area.h > 0.0, "{area:?}");
        assert!(
            area.y >= panel.y && area.y + area.h <= panel.y + panel.h,
            "{area:?} {panel:?}"
        );
        assert!(
            area.x >= panel.x && area.x + area.w <= panel.x + panel.w,
            "{area:?} {panel:?}"
        );
    }
}

#[test]
fn the_sentence_follows_the_dials() {
    let mut c = With::new();
    let words = |c: &With| {
        let label = c.t.studio.tree.get::<crate::label::Label>(c.parts().words);
        label.unwrap().text().to_owned()
    };
    assert_eq!(words(&c), "Calms sharp sounds above 6.0 kHz");
    let amount = c.parts().dials[0];
    c.t.turn(amount, -5_000.0);
    c.look();
    assert_eq!(words(&c), "Changes nothing at 0.0 dB");
}
