//! The three dials above the pads, used as a person would.

use fq_model::KitDials;
use fq_ui::dial::Dial;

use super::{drum_tests::render, tests::Test, *};

const DRUMS: usize = 1;
const KICK: u8 = 36;
const PITCH: usize = 0;
const LENGTH: usize = 1;
const PUNCH: usize = 2;

fn rack() -> Test {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.add_with(DRUMS);
    t.show_sound_tab();
    t
}

impl Test {
    fn kit_dial(&self, which: usize) -> WidgetId {
        self.studio.sound_panel.board.kit[which]
    }

    fn kit(&self) -> KitDials {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        track.unwrap().kit()
    }

    fn dial_at(&self, id: WidgetId) -> &Dial {
        self.studio.tree.get::<Dial>(id).unwrap()
    }

    /// Drags a kit dial this far up, in one movement of two steps.
    fn turn_kit(&mut self, which: usize, up: f32) {
        let [x, y] = self.middle(self.kit_dial(which));
        self.down([x, y]);
        for part in [0.5, 1.0] {
            let point = [x, y - up * part];
            self.send(Event::PointerMove { point });
        }
        let point = [x, y - up];
        self.send(Event::PointerUp { point });
    }

    /// The pitch dial of the chosen pad's card.
    fn pad_control(&self, name: &str) -> &Dial {
        let shown = self.studio.sound_panel.shown_controls();
        let control = shown.iter().find(|control| control.parameter.name == name);
        self.dial_at(control.unwrap().id)
    }
}

#[test]
fn a_rack_has_a_row_of_kit_dials_in_the_middle() {
    let t = rack();
    for which in [PITCH, LENGTH, PUNCH] {
        assert!(t.is_visible(t.kit_dial(which)));
    }
    assert_eq!(t.kit(), KitDials::default());
    let values = [PITCH, LENGTH, PUNCH].map(|which| t.dial_at(t.kit_dial(which)).value());
    assert_eq!(values, [0.0, 1.0, 0.0]);
}

#[test]
fn one_movement_turns_the_kit_and_is_one_step() {
    let mut t = rack();
    let before = t.studio.song().clone();
    t.turn_kit(LENGTH, -50.0);
    assert!(t.kit().length < 1.0, "{:?}", t.kit());
    t.is_one_step(&before);
    t.turn_kit(PITCH, 40.0);
    assert!(t.kit().pitch > 0.0);
    t.turn_kit(PUNCH, 40.0);
    assert!(t.kit().punch > 0.0);
    assert!(t.undo() && t.undo() && t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_double_click_puts_a_kit_dial_back_and_the_kit_is_as_it_was() {
    let mut t = rack();
    t.put(KICK, 0, TICKS_PER_SIXTEENTH);
    let before = t.studio.song().clone();
    let heard = render(&before, 48_000);
    t.turn_kit(PITCH, 60.0);
    assert!(render(t.studio.song(), 48_000) != heard);
    t.double_click_at(t.middle(t.kit_dial(PITCH)));
    assert_eq!(t.kit(), KitDials::default());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_pads_own_dial_stays_and_a_line_shows_where_the_kit_takes_it() {
    let mut t = rack();
    t.tap_pad(KICK);
    assert_eq!(t.pad_control("Pitch").shadow(), None);
    t.turn_kit(PITCH, 50.0);
    let pitch = f64::from(t.kit().pitch);
    assert_eq!(t.pad_control("Pitch").value(), 0.0);
    assert_eq!(t.pad_control("Pitch").shadow(), Some(pitch));
    assert_eq!(t.pad_control("Length").shadow(), None);
    t.double_click_at(t.middle(t.kit_dial(PITCH)));
    assert_eq!(t.pad_control("Pitch").shadow(), None);
}

#[test]
fn the_faint_line_goes_when_another_track_is_chosen() {
    let mut t = rack();
    t.tap_pad(KICK);
    t.turn_kit(PITCH, 50.0);
    // A track that is one kick drum, which shows the same card.
    let kick = fq_devices::one_drum::IDS[0].1;
    let info = t.studio.song().new_track_info();
    let id = t.studio.song().new_track_id();
    let device = t.studio.song().new_device_id();
    let new = Track::new(info, device).with_kind(kick);
    t.studio
        .apply(Command::AddTrack(id, usize::MAX, Box::new(new)));
    t.studio.set_chosen(id);
    t.studio.show_song();
    t.send(Event::PointerLeave);
    assert_eq!(t.pad_control("Pitch").shadow(), None);
}

#[test]
fn the_kit_dials_work_from_the_keyboard() {
    let mut t = rack();
    t.focus_by_key(t.kit_dial(LENGTH));
    for _ in 0..5 {
        t.key(Key::Down);
    }
    assert!(t.kit().length < 1.0);
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.kit_dial(PUNCH)));
}

#[test]
fn the_kit_row_is_whole_in_the_smallest_window() {
    let mut t = rack();
    t.resize(crate::SMALLEST_WINDOW);
    let board = t.studio.tree.rect(t.studio.sound_panel.board.holder);
    let mut widgets = vec![t.studio.sound_panel.board.kit_title];
    widgets.extend(t.studio.sound_panel.board.kit);
    widgets.extend(t.studio.sound_panel.board.pads);
    let mut last_right = board.x;
    for (i, id) in widgets.iter().enumerate() {
        let area = t.studio.tree.rect(*id);
        assert!(area.w > 0.0 && area.h > 0.0, "{i}");
        assert!(
            area.x >= board.x && area.x + area.w <= board.x + board.w,
            "{i}"
        );
        assert!(
            area.y >= board.y && area.y + area.h <= board.y + board.h,
            "{i}"
        );
        // Those of the row are beside each other.
        if i < 4 {
            assert!(area.x >= last_right, "{i}");
            last_right = area.x + area.w;
        }
    }
    // Pads keep room for their letter and their name.
    let pad = t.studio.tree.rect(t.studio.sound_panel.board.pads[0]);
    assert!(pad.h >= 30.0, "{pad:?}");
}
