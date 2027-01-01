//! What the pointer looks like over each thing, and while it is dragged.

use fq_devices::presets::PRESETS;
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};
use fq_ui::{
    dial::Dial,
    graph::Graph,
    text_field::TextField,
    tree::{Modifiers, PointerShape},
};

use super::{browser_tests::Sounds, tests::Test, *};
use crate::{file_browser::Part, instruments::INSTRUMENTS_TAB};

use PointerShape::{Cross, Grab, Grabbing, Hand, Sideways, Text, UpDown, Usual};

const LARGE: (f32, f32) = (1280.0, 800.0);

impl Test {
    /// The pointer's shape once the pointer is here.
    fn shape_at(&mut self, point: [f32; 2]) -> PointerShape {
        self.send(Event::PointerMove { point });
        self.studio.tree.pointer_shape()
    }

    fn shape_over(&mut self, id: WidgetId) -> PointerShape {
        let point = self.middle(id);
        self.shape_at(point)
    }

    /// The shape while this is held and taken far outside it, and then let go.
    fn shape_dragged(&mut self, from: [f32; 2]) -> PointerShape {
        self.send(Event::PointerMove { point: from });
        self.down(from);
        let shape = self.shape_at([from[0] - 30.0, from[1] - 250.0]);
        self.send(Event::PointerCancel);
        shape
    }

    /// The first widget of a kind inside another.
    fn first<W: fq_ui::tree::Widget>(&self, inside: WidgetId) -> WidgetId {
        let mut all = vec![inside];
        let mut place = 0;
        while let Some(id) = all.get(place).copied() {
            if self.studio.tree.get::<W>(id).is_some() && self.is_visible(id) {
                return id;
            }
            all.extend(self.studio.tree.children(id).to_vec());
            place += 1;
        }
        panic!("there is none in sight");
    }

    fn note_point(&self, pitch: u8, steps: f32) -> [f32; 2] {
        let cell = self.cell(pitch, 0);
        [cell.x + steps * cell.w, cell.y + cell.h / 2.0]
    }

    fn command_b(&mut self) {
        self.shortcut('b');
    }
}

fn large() -> Test {
    let mut t = Test::new();
    t.resize(LARGE);
    t
}

#[test]
fn buttons_are_a_hand_and_faint_ones_the_arrow() {
    let mut t = large();
    let ids = [
        t.studio.ids.play,
        t.studio.ids.draw,
        t.studio.ids.length,
        t.studio.ids.song_menu,
    ];
    for id in ids {
        assert_eq!(t.shape_over(id), Hand);
    }
    let strip_menu = t.studio.tracks.list.strip()[0];
    if t.is_visible(strip_menu) {
        assert_eq!(t.shape_over(strip_menu), Hand);
    }
    // There is nothing to keep yet.
    assert_eq!(t.shape_over(t.studio.ids.keep), Usual);
}

#[test]
fn a_track_has_a_hand_on_its_name_and_controls_and_arrows_on_its_volume() {
    let mut t = large();
    let [name, mute, volume, menu, _] = t.row(0);
    for id in [name, mute, menu, t.studio.tracks.list.add()] {
        assert_eq!(t.shape_over(id), Hand);
    }
    assert_eq!(t.shape_over(volume), Sideways);
}

#[test]
fn numbers_dragged_sideways_and_sliders_show_it() {
    let mut t = large();
    let tempo = t.studio.ids.tempo;
    assert_eq!(t.shape_over(tempo), Sideways);
    let outside = t.middle(tempo);
    assert_eq!(t.shape_dragged(outside), Sideways);
    // Typing a value, it is a text box.
    t.click_on(tempo);
    assert_eq!(t.shape_over(tempo), Text);
    t.key(Key::Escape);
    t.show_mixer();
    let strip = t.studio.mixer.strip(0);
    assert_eq!(t.shape_over(strip.pan), Sideways);
    assert_eq!(t.shape_over(strip.fader), UpDown);
    assert_eq!(t.shape_over(strip.name), Hand);
}

#[test]
fn dials_and_points_of_a_picture_can_be_picked_up() {
    let mut t = large();
    t.show_sound_tab();
    let panel = t.studio.ids.sound.id;
    let dial = t.first::<Dial>(panel);
    assert_eq!(t.shape_over(dial), Grab);
    let from = t.middle(dial);
    assert_eq!(t.shape_dragged(from), Grabbing);
    let graph = t.studio.sound_panel.picture(crate::pictures::Picture::Note);
    let area = t.studio.tree.rect(graph);
    let picture = t.studio.tree.get::<Graph>(graph).unwrap();
    let point = picture.on_screen(area, picture.points()[0].at);
    assert_eq!(t.shape_at(point), Grab);
    assert_eq!(t.shape_dragged(point), Grabbing);
}

#[test]
fn notes_show_their_middle_and_ends_and_the_empty_grid_shows_drawing() {
    let mut t = Test::with_notes(&[(60, 4 * STEP, 8 * STEP)]);
    let middle = t.note_point(60, 6.0);
    assert_eq!(t.shape_at(middle), Grab);
    assert_eq!(t.shape_dragged(middle), Grabbing);
    let end = t.note_point(60, 7.9);
    assert_eq!(t.shape_at(end), Sideways);
    assert_eq!(t.shape_dragged(end), Sideways);
    let empty = t.note_point(62, 12.5);
    assert_eq!(t.shape_at(empty), Cross);
    assert_eq!(t.shape_dragged(empty), Cross);
}

#[test]
fn turning_draw_on_changes_the_shape_under_a_still_pointer() {
    let mut t = Test::as_opened(None);
    let empty = t.note_point(62, 12.5);
    assert_eq!(t.shape_at(empty), Usual);
    t.command_b();
    assert_eq!(t.studio.tree.pointer_shape(), Cross);
}

#[test]
fn drum_steps_drum_pads_and_on_screen_keys_are_a_hand() {
    let mut t = Test::with_drums();
    let cell = t.note_point(36, 0.5);
    assert_eq!(t.shape_at(cell), Cross, "drum notes without steps");
    t.studio.run(ActionId::Steps, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let cell = t.note_point(36, 0.5);
    assert_eq!(t.shape_at(cell), Hand);
    let mut t = large();
    t.add_with(1);
    t.show_sound_tab();
    assert_eq!(t.shape_over(t.pad(36)), Hand);
    let mut t = large();
    t.command_shift_k();
    let area = t.studio.tree.rect(t.studio.ids.keys);
    assert_eq!(
        t.shape_at([area.x + area.w / 2.0, area.y + area.h - 4.0]),
        Hand
    );
}

#[test]
fn a_clip_and_the_loop_show_their_middle_and_ends() {
    let mut t = large();
    let body = t.row_point(0, bar_start(1) / 2);
    assert_eq!(t.shape_at(body), Grab);
    assert_eq!(t.shape_dragged(body), Grabbing);
    let [x, y] = t.row_point(0, 0);
    assert_eq!(t.shape_at([x + 2.0, y]), Sideways);
    assert_eq!(t.shape_dragged([x + 2.0, y]), Sideways);
    let start = t.ruler_point(0);
    assert_eq!(t.shape_at([start[0] + 1.0, start[1]]), Sideways);
    // An empty part of the timeline.
    let empty = t.row_point(0, bar_start(6));
    assert_eq!(t.shape_at(empty), Usual);
}

#[test]
fn the_end_of_the_part_and_the_panels_edges_show_which_way_they_go() {
    let mut t = large();
    let id = t.studio.ids.roll;
    let clip = t.studio.tracks.clip.unwrap();
    let length = t.studio.song().clip(clip).unwrap().times().loop_length;
    let roll = t.studio.tree.get::<PianoRoll>(id).unwrap();
    let [x, y] = roll.number_point(t.studio.tree.rect(id), length);
    assert_eq!(t.shape_at([x - 3.0, y]), Sideways);
    assert_eq!(t.shape_over(t.studio.ids.divider), UpDown);
    let edge = t.studio.instruments.edge();
    assert_eq!(t.shape_over(edge), Sideways);
}

#[test]
fn below_the_notes_loudness_goes_up_and_down_and_the_pedal_is_drawn() {
    let mut t = Test::with_notes(&[(60, 0, 2 * STEP)]);
    let show = |t: &mut Test, lane| {
        t.studio.run(ActionId::ShowLane(lane), false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
    };
    show(&mut t, Lane::Loudness);
    let id = t.studio.ids.roll;
    let roll = t.studio.tree.get::<PianoRoll>(id).unwrap();
    let [_, lane] = roll.areas(t.studio.tree.rect(id));
    let bar = [t.note_point(60, 0.0)[0] + 2.0, lane.y + lane.h - 4.0];
    assert_eq!(t.shape_at(bar), UpDown);
    assert_eq!(t.shape_dragged(bar), UpDown);
    show(&mut t, Lane::Pedal);
    let empty = [t.note_point(60, 9.0)[0], lane.y + lane.h / 2.0];
    assert_eq!(t.shape_at(empty), Cross);
}

#[test]
fn text_boxes_have_a_text_cursor() {
    let mut t = large();
    let search = t.first::<TextField>(t.studio.instruments.id());
    assert_eq!(t.shape_over(search), Text);
    // Renaming a track.
    let name = t.row(0)[0];
    let point = t.middle(name);
    for clicks in [1, 2] {
        t.send(Event::PointerDown {
            point,
            clicks,
            modifiers: Modifiers::default(),
        });
        t.send(Event::PointerUp { point });
    }
    let focused = t.studio.tree.focused().unwrap();
    assert!(t.studio.tree.get::<TextField>(focused).is_some());
    assert_eq!(t.shape_over(focused), Text);
}

#[test]
fn an_open_menu_has_a_hand_on_its_items_only() {
    let mut t = large();
    t.click_on(t.studio.ids.length);
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    assert_eq!(t.shape_at([popup.x + 30.0, popup.y + 12.0]), Hand);
    assert_eq!(t.shape_at([popup.x + 30.0, popup.y + 1.0]), Usual);
    assert_eq!(t.shape_at([2.0, LARGE.1 - 2.0]), Usual);
}

#[test]
fn find_has_a_hand_on_its_rows_and_a_text_cursor_in_its_field() {
    let mut t = large();
    t.shortcut('k');
    let area = t.studio.tree.rect(t.studio.ids.finder);
    let middle = area.x + area.w / 2.0;
    let shapes: Vec<_> = (0..40)
        .map(|step| t.shape_at([middle, area.y + step as f32 * 12.0]))
        .collect();
    for expected in [Usual, Text, Hand] {
        assert!(shapes.contains(&expected), "{expected:?} in {shapes:?}");
    }
}

#[test]
fn a_sound_is_a_hand_and_closed_while_it_is_dragged() {
    let mut t = large();
    let sound = t.sound_at(PRESETS[0].name, 3);
    let point = [sound[0] - 40.0, sound[1]];
    assert_eq!(t.shape_at(point), Hand);
    t.down(point);
    assert_eq!(t.shape_at([point[0] + 300.0, point[1]]), Grabbing);
    t.send(Event::PointerCancel);
}

#[test]
fn a_file_row_is_a_hand_and_closed_while_it_is_dragged() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let place = t.studio.listed().shows().count() - 2;
    let id = t.studio.instruments.files();
    let area = t.studio.tree.rect(id);
    let [x, y] = t.studio.listed().point_of(place, Part::Name, area.w);
    let point = [area.x + x, area.y + y];
    assert_eq!(t.shape_at(point), Hand);
    t.down(point);
    assert_eq!(t.shape_at([point[0] + 300.0, point[1]]), Grabbing);
    t.send(Event::PointerCancel);
}

#[test]
fn a_groups_name_and_the_button_to_the_other_tab_are_a_hand() {
    let mut t = large();
    let group = t.studio.instruments.group_point(&t.studio.tree, "Drums");
    assert_eq!(t.shape_at(group), Hand);
    // Something that only the Files tab finds.
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.click_tab(INSTRUMENTS_TAB);
    t.search_files("loop");
    assert_eq!(t.shape_over(t.studio.instruments.other_tab()), Hand);
}
