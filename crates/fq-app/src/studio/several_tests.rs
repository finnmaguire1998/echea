//! Changes several tracks at once, as a person would.

use fq_model::TrackInfo;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::track_list::{Choice, Request as Asked};

const COMMAND: Modifiers = Modifiers {
    command: true,
    shift: false,
    word: false,
    control: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};

impl Test {
    /// Presses the middle of a widget with these keys held.
    fn press_with(&mut self, id: WidgetId, modifiers: Modifiers) {
        let point = self.middle(id);
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers,
        });
        self.send(Event::PointerUp { point });
    }

    fn name_of(&self, place: usize) -> WidgetId {
        self.studio.tracks.list.controls(place)[0]
    }

    fn chosen_places(&self) -> Vec<usize> {
        let set = self.studio.chosen_set();
        let ids = self.ids();
        (0..ids.len())
            .filter(|place| set.contains(&ids[*place]))
            .collect()
    }

    fn set_volumes(&mut self, volumes: [f32; 3]) {
        for (place, volume_db) in volumes.into_iter().enumerate() {
            self.studio
                .change_info(place, |info| info.volume_db = volume_db);
        }
        self.studio.history.end_step();
    }

    fn levels(&self) -> Vec<f32> {
        self.infos().iter().map(|info| info.volume_db).collect()
    }

    fn volume_to(&mut self, place: usize, volume_db: f32) {
        self.studio
            .change_tracks(Asked::Volume(place, volume_db), None, &mut self.text);
        self.studio.history.end_step();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Tracks A, B and C, all chosen, with A the one that shows.
    fn all_chosen() -> Self {
        let mut t = Self::with_three();
        t.click_on(t.name_of(0));
        t.press_with(t.name_of(2), SHIFT);
        assert_eq!(t.chosen_places(), [0, 1, 2]);
        t
    }
}

#[test]
fn command_and_shift_choose_tracks_in_the_list_and_the_mixer() {
    let mut t = Test::with_three();
    t.click_on(t.name_of(0));
    assert!(t.chosen_places().is_empty(), "only the one that shows");
    t.press_with(t.name_of(2), COMMAND);
    assert_eq!(t.chosen_places(), [0, 2]);
    assert_eq!(t.chosen_track(), 0);
    assert!(t.studio.tracks.list.is_also(&t.studio.tree, 2));
    assert!(t.status().contains("2 tracks are chosen"), "{}", t.status());
    t.press_with(t.name_of(2), COMMAND);
    assert!(t.chosen_places().is_empty());
    t.press_with(t.name_of(2), SHIFT);
    assert_eq!(t.chosen_places(), [0, 1, 2]);
    t.click_on(t.name_of(1));
    assert!(t.chosen_places().is_empty(), "a plain click lets go");

    t.show_mixer();
    let name = t.studio.mixer.name(2);
    t.press_with(name, COMMAND);
    assert_eq!(t.chosen_places(), [1, 2]);
    assert!(t.studio.mixer.is_also(&t.studio.tree, 2));
    let name = t.studio.mixer.name(0);
    t.press_with(name, SHIFT);
    assert_eq!(t.chosen_places(), [0, 1]);
}

#[test]
fn shift_with_the_arrows_chooses_a_range() {
    let mut t = Test::with_three();
    t.click_on(t.name_of(0));
    t.focus_by_key(t.name_of(0));
    t.key_with(Key::Down, SHIFT);
    t.key_with(Key::Down, SHIFT);
    assert_eq!(t.chosen_places(), [0, 1, 2]);
    t.key_with(Key::Up, SHIFT);
    assert_eq!(t.chosen_places(), [0, 1]);

    t.show_mixer();
    t.click_on(t.studio.mixer.name(0));
    t.key_with(Key::Right, SHIFT);
    assert_eq!(t.chosen_places(), [0, 1]);
}

#[test]
fn turning_down_keeps_the_differences_even_past_silence() {
    let mut t = Test::with_three();
    t.set_volumes([-6.0, -30.0, -12.0]);
    t.click_on(t.name_of(0));
    t.press_with(t.name_of(2), SHIFT);
    t.volume_to(0, -46.0);
    assert_eq!(t.levels(), [-46.0, TrackInfo::SILENT_DB, -52.0]);
    t.volume_to(0, -6.0);
    assert_eq!(t.levels(), [-6.0, -30.0, -12.0]);
}

#[test]
fn a_drag_of_a_fader_in_the_mixer_moves_them_all_as_one_step() {
    let mut t = Test::all_chosen();
    t.show_mixer();
    let before = t.studio.song().clone();
    let from = t.middle(t.studio.mixer.strip(1).fader);
    t.down(from);
    for y in [10.0, 30.0, 40.0] {
        t.send(Event::PointerMove {
            point: [from[0], from[1] + y],
        });
    }
    t.send(Event::PointerUp {
        point: [from[0], from[1] + 40.0],
    });
    let levels = t.levels();
    assert!(levels[0] < 0.0, "{levels:?}");
    assert_eq!(levels, [levels[0]; 3]);
    t.undo();
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn option_changes_only_the_track_under_the_pointer() {
    let mut t = Test::all_chosen();
    t.send(Event::ModifiersChanged(Modifiers {
        word: true,
        ..Modifiers::default()
    }));
    t.volume_to(1, -10.0);
    assert_eq!(t.levels(), [0.0, -10.0, 0.0]);
}

#[test]
fn switches_are_the_same_for_all_and_one_step() {
    let mut t = Test::all_chosen();
    t.studio.change_info(1, |info| info.muted = true);
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    let mute = t.studio.tracks.list.controls(0)[1];
    t.click_on(mute);
    assert!(t.infos().iter().all(|info| info.muted));
    t.undo();
    assert_eq!(t.studio.song(), &before);
    t.studio.toggle_solo(1);
    assert_eq!(t.studio.solo.len(), 3);
    t.studio.toggle_solo(1);
    assert!(t.studio.solo.is_empty());
}

#[test]
fn pan_colour_moving_and_deleting_reach_all_of_them() {
    let mut t = Test::with_three();
    t.click_on(t.name_of(1));
    t.press_with(t.name_of(2), COMMAND);
    t.studio.set_pan(1, 0.5);
    t.studio.history.end_step();
    let pans: Vec<_> = t.infos().iter().map(|info| info.pan).collect();
    assert_eq!(pans, [0.0, 0.5, 0.5]);

    let first = t.infos()[0].color;
    t.studio
        .change_tracks(Asked::Menu(1, Choice::Color), None, &mut t.text);
    let colors: Vec<_> = t.infos().iter().map(|info| info.color).collect();
    assert_eq!((colors[0], colors[1] == colors[2]), (first, true));

    let before = t.studio.song().clone();
    let names = |t: &Test| -> Vec<String> { t.infos().into_iter().map(|i| i.name).collect() };
    t.studio
        .change_tracks(Asked::Menu(1, Choice::Up), None, &mut t.text);
    assert_eq!(names(&t), ["B", "C", "A"]);
    t.undo();
    assert_eq!(t.studio.song(), &before);

    t.click_on(t.name_of(1));
    t.press_with(t.name_of(2), COMMAND);
    t.studio
        .change_tracks(Asked::Menu(2, Choice::Delete), None, &mut t.text);
    assert_eq!(names(&t), ["A"]);
    t.undo();
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn every_track_cannot_be_deleted() {
    let mut t = Test::all_chosen();
    t.studio
        .change_tracks(Asked::Menu(0, Choice::Delete), None, &mut t.text);
    assert_eq!(t.ids().len(), 3);
}

#[test]
fn the_menus_say_how_many_tracks_a_change_reaches() {
    let mut t = Test::with_three();
    t.click_on(t.name_of(0));
    t.press_with(t.name_of(1), COMMAND);
    let menu = t.studio.tracks.list.controls(0)[3];
    let items = t.studio.tree.get::<fq_ui::menu::MenuButton>(menu).unwrap();
    let names: Vec<_> = items.items().iter().map(|item| item.label()).collect();
    assert!(names.contains(&"Delete 2 tracks"), "{names:?}");
    let point = t.middle(t.name_of(1));
    assert!(t.studio.open_context(point, false, &mut t.text));
    let names: Vec<_> = t.context().iter().map(|i| i.label().to_owned()).collect();
    assert!(names.contains(&"Mute 2 tracks".to_owned()), "{names:?}");
    assert!(names.contains(&"Delete 2 tracks".to_owned()), "{names:?}");
    assert_eq!(t.chosen_places(), [0, 1], "a right click keeps them");
}

#[test]
fn a_right_click_on_another_tracks_volume_lets_go_of_the_chosen_ones() {
    let mut t = Test::with_three();
    t.click_on(t.name_of(0));
    t.press_with(t.name_of(1), SHIFT);
    let volume = t.studio.tracks.list.controls(2)[2];
    let point = t.middle(volume);
    t.secondary(point);
    assert!(t.chosen_places().is_empty(), "{:?}", t.chosen_places());
}

#[test]
fn a_right_click_on_a_chosen_tracks_volume_keeps_them_chosen() {
    let mut t = Test::all_chosen();
    let volume = t.studio.tracks.list.controls(2)[2];
    let point = t.middle(volume);
    t.secondary(point);
    assert_eq!(t.chosen_places(), [0, 1, 2]);
}

#[test]
fn actions_say_how_many_tracks_they_reach() {
    let mut t = Test::with_three();
    t.click_on(t.name_of(0));
    t.press_with(t.name_of(1), SHIFT);
    let named = |t: &mut Test, choice| t.studio.name_of(ActionId::Track(choice));
    assert_eq!(t.studio.name_of(ActionId::MuteTrack), "Mute 2 tracks");
    assert_eq!(named(&mut t, Choice::Delete), "Delete 2 tracks");
    assert_eq!(named(&mut t, Choice::Down), "Move 2 tracks down");
    assert_eq!(t.studio.refusal(ActionId::Track(Choice::Delete)), None);
}

#[test]
fn every_track_cannot_be_deleted_and_tracks_that_can_move_do() {
    let mut t = Test::all_chosen();
    assert!(t.studio.refusal(ActionId::Track(Choice::Delete)).is_some());
    assert!(t.studio.refusal(ActionId::Track(Choice::Up)).is_some());
    // The first shows and cannot move up, but another chosen one can.
    t.click_on(t.name_of(0));
    t.press_with(t.name_of(2), COMMAND);
    assert_eq!(t.studio.refusal(ActionId::Track(Choice::Up)), None);
}

/// A chosen strip is shaded. The shade must not lie over what the strip says.
#[test]
fn nothing_is_painted_over_the_numbers_of_a_chosen_strip() {
    use fq_gfx::{Primitive, Scene};

    let mut t = Test::all_chosen();
    t.show_mixer();
    let mut scene = Scene::default();
    t.studio.tree.paint(&mut scene);
    let items: Vec<_> = scene.items().map(|(item, _)| item.clone()).collect();
    let mut numbers = 0;
    for (at, item) in items.iter().enumerate() {
        let Primitive::Text { origin, .. } = item else {
            continue;
        };
        let covered = items[at + 1..].iter().any(|later| {
            let Primitive::Quad { rect, fill, .. } = later else {
                return false;
            };
            let over = origin[0] >= rect.x
                && origin[0] < rect.x + rect.w
                && origin[1] >= rect.y
                && origin[1] < rect.y + rect.h;
            // A whole strip, and solid.
            over && rect.h > 100.0 && rect.w < 200.0 && *fill == t.studio.tree.theme().chosen_row()
        });
        assert!(!covered, "at {origin:?}");
        numbers += 1;
    }
    assert!(numbers > 0);
}
