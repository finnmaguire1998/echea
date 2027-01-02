//! Uses the pads of a drum rack as a person would.

use fq_devices::{drum_kit, echo, one_drum};
use fq_model::{Chain, Command, ControlId, Effect, PadInfo, Track};
use fq_ui::{menu::MenuButton, text_field::TextField, tree::Modifiers};

use super::{drum_tests::render, tests::Test, *};
use crate::pads::{Choice, DrumPad};

const DRUMS: usize = 1;
const STEP: i64 = TICKS_PER_SIXTEENTH;
const LARGE: (f32, f32) = (1280.0, 800.0);
const KICK: u8 = 36;
const SNARE: u8 = 38;
const TOM: u8 = 45;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;

/// A new drum track with its pads in view.
pub(super) fn rack() -> Test {
    let mut t = Test::new();
    t.resize(LARGE);
    t.add_with(DRUMS);
    t.show_sound_tab();
    t
}

impl Test {
    /// The pad that plays this note, among the sixteen from 36.
    pub fn pad(&self, note: u8) -> WidgetId {
        self.studio.sound_panel.board.pads[usize::from(note - KICK)]
    }

    pub fn info(&self, note: u8) -> Option<PadInfo> {
        let track = self.studio.song().track(self.studio.tracks.chosen)?;
        let mut pads = track.pads();
        let found = pads.find(|(_, pad)| pad.info().note == note);
        found.map(|(_, pad)| pad.info().clone())
    }

    pub fn notes_with_pads(&self) -> Vec<u8> {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        let pads = track.into_iter().flat_map(Track::pads);
        pads.map(|(_, pad)| pad.info().note).collect()
    }

    pub fn chosen_note(&self) -> Option<u8> {
        self.studio.chosen_pad().map(|(_, info)| info.note)
    }

    pub fn tap_pad(&mut self, note: u8) {
        self.click_on(self.pad(note));
    }

    /// Clicks an item of the menu that is open.
    pub fn pick_pad_item(&mut self, item: usize) {
        let (owner, popup) = self.studio.tree.popup().expect("the menu is open");
        let menu = self.studio.tree.get::<MenuButton>(owner);
        let count = match menu {
            Some(menu) => menu.items().len(),
            None => self.studio.tree.get::<DrumPad>(owner).unwrap().items(),
        };
        let row = (popup.h - 8.0) / count as f32;
        let point = [popup.x + 30.0, popup.y + 4.0 + (item as f32 + 0.5) * row];
        self.drag(point, point);
    }

    pub fn pad_menu(&mut self, note: u8, choice: Choice) {
        let point = self.middle(self.pad(note));
        self.send(Event::SecondaryDown {
            point,
            modifiers: Modifiers::default(),
        });
        let item = Choice::ALL.iter().position(|other| *other == choice);
        self.pick_pad_item(item.unwrap());
    }

    /// Puts the drum at this place in the list on an empty pad. It opens on the first, and
    /// the arrow keys skip the names of the groups.
    fn fill(&mut self, note: u8, drum: usize) {
        self.tap_pad(note);
        for _ in 0..drum {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }

    /// Whether anything is heard, and then waits until nothing is.
    fn heard(&mut self) -> bool {
        let heard = self.listen(4_800) > 0.0;
        for _ in 0..200 {
            if self.listen(4_800) == 0.0 {
                break;
            }
        }
        heard
    }

    /// The song is as it was after one step back, and as it is now after one forward.
    pub fn is_one_step(&mut self, before: &Song) {
        let after = self.studio.song().clone();
        assert_ne!(after, *before);
        assert!(self.undo());
        assert_eq!(self.studio.song(), before);
        assert!(self.redo());
        assert_eq!(*self.studio.song(), after);
    }
}

#[test]
fn a_new_drum_track_has_the_six_drums_on_their_usual_notes() {
    let t = rack();
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    assert_eq!(track.kind(), Track::RACK);
    assert_eq!(t.notes_with_pads(), [36, 38, 39, 42, 45, 46]);
    for (id, pad) in track.pads() {
        let cut_by = &pad.info().cut_by;
        let closed = track.pads().find(|(_, pad)| pad.info().note == CLOSED);
        if pad.info().note == OPEN {
            assert!(cut_by.iter().eq([&closed.unwrap().0]), "{id:?}");
        } else {
            assert!(cut_by.is_empty());
        }
    }
    let face = |note| {
        let pad = t.studio.tree.get::<DrumPad>(t.pad(note)).unwrap();
        pad.face().clone()
    };
    assert_eq!(face(KICK).name.as_deref(), Some("Kick"));
    assert!(face(OPEN).cut && !face(KICK).cut);
    assert_eq!(face(37).name, None);
}

#[test]
fn a_press_on_a_pad_plays_it_and_shows_its_controls_without_a_step() {
    let mut t = rack();
    let before = t.studio.song().clone();
    t.tap_pad(SNARE);
    assert!(t.heard());
    assert_eq!(t.chosen_note(), Some(SNARE));
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn an_empty_pad_offers_the_drums_and_plays_the_one_chosen() {
    let mut t = rack();
    let before = t.studio.song().clone();
    t.fill(37, 5);
    assert_eq!(t.info(37).unwrap().name, "Tom");
    assert_eq!(t.chosen_note(), Some(37));
    assert!(t.heard());
    t.is_one_step(&before);
}

#[test]
fn an_empty_pad_offers_twelve_drums_in_two_groups() {
    let t = rack();
    let pad = t.studio.tree.get::<DrumPad>(t.pad(37)).unwrap();
    let rows: Vec<_> = pad
        .listed()
        .iter()
        .map(|item| (item.label(), item.is_disabled(), item.has_line_above()))
        .collect();
    let drum = |name| (name, false, false);
    assert_eq!(
        rows,
        [
            ("Main drums", true, false),
            drum("Kick"),
            drum("Snare"),
            drum("Clap"),
            drum("Closed hat"),
            drum("Open hat"),
            drum("Tom"),
            ("Cymbals and percussion", true, true),
            drum("Rim"),
            drum("Shaker"),
            drum("Cowbell"),
            drum("Crash"),
            drum("Ride"),
            drum("Hand drum"),
            ("Sound file…", false, true),
        ]
    );
}

#[test]
fn each_new_drum_goes_on_a_pad_and_plays() {
    for (i, drum) in one_drum::DRUMS.iter().enumerate().skip(6) {
        let mut t = rack();
        let before = t.studio.song().clone();
        t.fill(37, i);
        assert_eq!(t.info(37).unwrap().name, drum.name);
        assert!(t.heard(), "{}", drum.name);
        t.is_one_step(&before);
        // From Find it goes to its own note, which is free and among the pads that show.
        let mut t = rack();
        t.studio.run(ActionId::AddDrum(i as u8), false, &mut t.text);
        t.studio.refresh();
        assert_eq!(t.info(drum.pitch).unwrap().name, drum.name);
        assert_eq!(t.chosen_note(), Some(drum.pitch));
    }
}

#[test]
fn a_click_on_the_name_of_a_group_adds_nothing() {
    let mut t = rack();
    let before = t.studio.song().clone();
    t.tap_pad(37);
    let (_, popup) = t.studio.tree.popup().unwrap();
    let point = [popup.x + 30.0, popup.y + 10.0];
    t.drag(point, point);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_list_of_drums_is_whole_in_the_smallest_window() {
    let mut t = rack();
    t.resize(crate::SMALLEST_WINDOW);
    t.show_sound_tab();
    let pad = t.pad(37);
    t.reach(pad);
    t.click_on(pad);
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    assert!(popup.x >= 0.0 && popup.x + popup.w <= t.size.w);
    assert!(popup.y >= 0.0 && popup.y + popup.h <= t.size.h);
    // The last ones can be reached by scrolling, as the keyboard does.
    for _ in 0..11 {
        t.key(Key::Down);
    }
    t.key(Key::Enter);
    assert_eq!(t.info(37).unwrap().name, "Hand drum");
}

#[test]
fn a_dragged_pad_moves_with_its_notes_and_swaps_with_one_that_is_there() {
    let mut t = rack();
    t.put(KICK, 0, STEP);
    t.put(SNARE, 2 * STEP, STEP);
    // To an empty place.
    let before = t.studio.song().clone();
    let (from, to) = (t.middle(t.pad(KICK)), t.middle(t.pad(37)));
    t.drag(from, to);
    assert!(t.info(KICK).is_none());
    assert_eq!(t.info(37).unwrap().name, "Kick");
    assert_eq!(t.notes(), [(37, 0, 1), (SNARE, 2, 1)]);
    t.is_one_step(&before);
    // To a place that is taken.
    let before = t.studio.song().clone();
    let (from, to) = (t.middle(t.pad(37)), t.middle(t.pad(SNARE)));
    t.drag(from, to);
    assert_eq!(t.info(SNARE).unwrap().name, "Kick");
    assert_eq!(t.info(37).unwrap().name, "Snare");
    let mut notes = t.notes();
    notes.sort_unstable();
    assert_eq!(notes, [(37, 2, 1), (SNARE, 0, 1)]);
    t.is_one_step(&before);
}

#[test]
fn the_menu_of_a_pad_colours_mutes_solos_and_removes_it() {
    let mut t = rack();
    let before = t.studio.song().clone();
    let color = t.info(SNARE).unwrap().color;
    t.pad_menu(SNARE, Choice::Color);
    assert_ne!(t.info(SNARE).unwrap().color, color);
    t.is_one_step(&before);

    let before = t.studio.song().clone();
    t.pad_menu(SNARE, Choice::Mute);
    assert!(t.info(SNARE).unwrap().muted);
    let shown = t.studio.tree.get::<DrumPad>(t.pad(SNARE)).unwrap();
    assert!(shown.face().muted, "a muted pad is drawn faint");
    t.is_one_step(&before);

    let before = t.studio.song().clone();
    t.pad_menu(TOM, Choice::Solo);
    assert_eq!(t.studio.sound_panel.solo.len(), 1);
    assert_eq!(*t.studio.song(), before, "solo is not saved");
    t.tap_pad(KICK);
    assert!(!t.heard(), "only the soloed pad sounds");
    t.pad_menu(TOM, Choice::Solo);
    assert!(t.studio.sound_panel.solo.is_empty());

    let before = t.studio.song().clone();
    t.pad_menu(TOM, Choice::Remove);
    assert!(t.info(TOM).is_none());
    t.is_one_step(&before);
}

#[test]
fn a_pad_can_be_renamed() {
    let mut t = rack();
    let before = t.studio.song().clone();
    t.pad_menu(SNARE, Choice::Rename);
    let field = t.studio.sound_panel.pad_card().name;
    assert_eq!(t.focused(), Some(field));
    t.shortcut('a');
    t.type_text("Crack");
    t.key(Key::Enter);
    assert_eq!(t.info(SNARE).unwrap().name, "Crack");
    let shown = t.studio.tree.get::<TextField>(field).unwrap();
    assert_eq!(shown.text(), "Crack");
    t.is_one_step(&before);
}

#[test]
fn a_removed_pad_leaves_its_notes_and_says_how_many() {
    let mut t = rack();
    t.put(TOM, 0, STEP);
    t.put(TOM, 4 * STEP, STEP);
    t.pad_menu(TOM, Choice::Remove);
    assert_eq!(t.notes().len(), 2);
    assert_eq!(t.status(), "2 notes are kept for Tom.");
}

#[test]
fn a_turned_dial_plays_the_pad_once_unless_the_song_plays() {
    let mut t = rack();
    t.tap_pad(SNARE);
    t.heard();
    let volume = t.studio.sound_panel.pad_card().volume;
    let before = t.studio.song().clone();
    t.turn(volume, 40.0);
    assert!(t.info(SNARE).unwrap().volume_db > before_volume(&before));
    assert!(t.heard());
    t.is_one_step(&before);

    t.key(Key::Space);
    assert!(t.studio.is_playing());
    let before = t.studio.song().clone();
    t.turn(volume, -40.0);
    assert_ne!(*t.studio.song(), before);
    assert!(!t.heard(), "a dial plays nothing while the song plays");
}

fn before_volume(song: &Song) -> f32 {
    let mut pads = song.tracks().flat_map(|(_, track)| track.pads());
    let snare = pads.find(|(_, pad)| pad.info().note == SNARE);
    snare.unwrap().1.info().volume_db
}

#[test]
fn cut_off_by_is_a_list_of_the_other_pads_with_ticks() {
    let mut t = rack();
    t.tap_pad(SNARE);
    let menu = t.studio.sound_panel.pad_card().cut_by;
    let before = t.studio.song().clone();
    t.reach(menu);
    t.click_on(menu);
    t.pick_pad_item(0);
    assert_eq!(t.info(SNARE).unwrap().cut_by.len(), 1);
    t.is_one_step(&before);
}

#[test]
fn the_arrows_show_the_next_sixteen_without_a_step() {
    let mut t = rack();
    let before = t.studio.song().clone();
    let board = t.studio.sound_panel.board;
    t.click_on(board.after);
    assert_eq!(t.studio.sound_panel.bank(), 52);
    t.click_on(board.before);
    t.click_on(board.before);
    assert_eq!(t.studio.sound_panel.bank(), 20);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_letters_are_the_sixteen_places_while_keys_is_on() {
    let mut t = rack();
    let places = "zxcvasdfqwer1234";
    for (note, letter) in (KICK..).zip(places.chars()) {
        t.play(letter);
        assert!(t.held().is_empty(), "Keys is off");
        t.lift(letter);
        t.command_shift_k();
        t.play(letter);
        assert_eq!(t.held(), [note], "{letter}");
        t.lift(letter);
        t.command_shift_k();
    }
}

#[test]
fn a_letter_typed_in_the_name_of_a_pad_plays_nothing() {
    let mut t = rack();
    t.command_shift_k();
    t.pad_menu(SNARE, Choice::Rename);
    t.play('z');
    assert!(t.held().is_empty());
}

#[test]
fn a_pad_lights_when_it_is_played() {
    let mut t = rack();
    t.command_shift_k();
    t.play('z');
    t.wait(100);
    let lit = |t: &Test, note| t.studio.tree.get::<DrumPad>(t.pad(note)).unwrap().is_lit();
    assert!(lit(&t, KICK) && !lit(&t, SNARE));
    t.lift('z');
    t.wait(100);
    assert!(!lit(&t, KICK));
}

#[test]
fn the_keyboard_moves_between_pads_plays_them_and_fills_empty_ones() {
    let mut t = rack();
    let kick = t.pad(KICK);
    t.focus(kick);
    t.key(Key::Right);
    assert_eq!(t.focused(), Some(t.pad(37)));
    t.key(Key::Up);
    assert_eq!(t.focused(), Some(t.pad(41)));
    t.key(Key::Down);
    t.key(Key::Left);
    assert_eq!(t.focused(), Some(kick));
    t.key(Key::Space);
    assert!(t.heard());
    t.key(Key::Right);
    let before = t.studio.song().clone();
    t.key(Key::Enter);
    assert!(t.studio.tree.popup().is_some());
    t.key(Key::Down);
    t.key(Key::Enter);
    assert!(t.info(37).is_some());
    t.is_one_step(&before);
}

#[test]
fn an_echo_on_only_the_snare_takes_three_clicks() {
    let mut t = rack();
    t.tap_pad(SNARE);
    let add = t.studio.sound_panel.add_button();
    t.reach(add);
    t.click_on(add);
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    let count = crate::effect_row::EFFECTS.len();
    let place = crate::effect_row::EFFECTS
        .iter()
        .position(|(_, kind)| *kind == echo::ID)
        .unwrap();
    let row = (popup.h - 8.0) / count as f32;
    let point = [popup.x + 30.0, popup.y + 4.0 + (place as f32 + 0.5) * row];
    t.drag(point, point);
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    assert!(track.effects().next().is_none());
    for (_, pad) in track.pads() {
        let has = pad.effects().next().is_some();
        assert_eq!(has, pad.info().note == SNARE);
    }
}

#[test]
fn an_old_kit_sounds_the_same_as_pads_and_undo_brings_it_back() {
    let mut t = Test::new();
    t.resize(LARGE);
    t.add_kit();
    let song = t.studio.song();
    let track = t.studio.tracks.chosen;
    let device = song.track(track).unwrap().instrument().0;
    // The kick's pitch, the snare's level and an echo.
    let id = song.new_device_id();
    let echo = Box::new(Effect::new(echo::ID));
    t.studio
        .apply(Command::SetControl(device, ControlId(11), Some(70.0)));
    t.studio
        .apply(Command::SetControl(device, ControlId(20), Some(-9.0)));
    t.studio
        .apply(Command::AddEffect(Chain::Track(track), id, 0, echo));
    t.put(KICK, 0, STEP);
    t.put(SNARE, 4 * STEP, STEP);
    t.put(CLOSED, 8 * STEP, STEP);
    t.show_sound_tab();
    let before = t.studio.song().clone();
    let sound = render(&before, 96_000);
    let turn = t.studio.sound_panel.turn_tool().expect("a kit offers it");
    t.reach(turn);
    t.click_on(turn);
    let found = t.studio.song().track(track).unwrap();
    assert_eq!(found.kind(), Track::RACK);
    assert_eq!(found.effects().count(), 1);
    let cut = found
        .pads()
        .filter(|(_, pad)| !pad.info().cut_by.is_empty());
    assert_eq!(cut.count(), 1, "the closed hat still cuts off the open one");
    let after = render(t.studio.song(), 96_000);
    // The same but for the last bit of a sum, which the pads add up in another order.
    let far = |a: &[f32], b: &[f32]| a.iter().zip(b).any(|(a, b)| (a - b).abs() > 1e-6);
    assert!(!far(&sound.0, &after.0) && !far(&sound.1, &after.1));
    t.is_one_step(&before);
}

#[test]
fn the_notes_have_a_row_for_each_pad_the_highest_at_the_top() {
    let mut t = rack();
    t.studio.show_panel(0, true);
    t.studio.layout(t.size, &mut t.text);
    let top = t.cell(OPEN, 0);
    let bottom = t.cell(KICK, 0);
    assert!(top.y < bottom.y);
    assert!((bottom.y - top.y - 5.0 * top.h).abs() < 1.0, "six rows");
}

#[test]
fn pad_rows_that_do_not_fit_can_be_scrolled() {
    let mut t = rack();
    let track = t.studio.tracks.chosen;
    for note in 52..100 {
        let song = t.studio.song();
        let pad = crate::rack::drum_pad(song, 0, note, 0, 0);
        let id = song.new_pad_id();
        t.studio.apply(Command::AddPad(track, id, Box::new(pad)));
    }
    t.studio.show_panel(0, true);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let shows = |t: &Test| {
        let (row, grid) = (t.cell(KICK, 0), t.grid());
        row.y >= grid.y && row.y + row.h <= grid.y + grid.h
    };
    while t.scroll([0.0, -10_000.0]) {}
    let at_one_end = shows(&t);
    while t.scroll([0.0, 10_000.0]) {}
    assert_ne!(
        at_one_end,
        shows(&t),
        "the bottom row is reached by scrolling"
    );
}

#[test]
fn every_pad_is_big_enough_and_in_the_window() {
    for (size, expanded) in [
        (crate::SMALLEST_WINDOW, false),
        (LARGE, false),
        (LARGE, true),
    ] {
        for count in [0, 6, 64] {
            let mut t = Test::new();
            t.add_with(DRUMS);
            t.resize(size);
            let track = t.studio.tracks.chosen;
            let ids: Vec<_> = {
                let found = t.studio.song().track(track).unwrap();
                found.pads().map(|(id, _)| id).collect()
            };
            for id in ids.into_iter().skip(count) {
                t.studio.apply(Command::RemovePad(id));
            }
            let mut note = 52;
            while t.notes_with_pads().len() < count {
                if t.info(note).is_none() {
                    let song = t.studio.song();
                    let pad = crate::rack::drum_pad(song, 0, note, 0, 0);
                    let id = song.new_pad_id();
                    t.studio.apply(Command::AddPad(track, id, Box::new(pad)));
                }
                note += 1;
            }
            t.show_sound_tab();
            t.expand(expanded);
            t.studio.layout(t.size, &mut t.text);
            let window = t.studio.tree.rect(t.studio.ids.sound.id);
            for id in t.studio.sound_panel.board.pads {
                let area = t.studio.tree.rect(id);
                let what = format!("{size:?} {expanded} {count}: {area:?}");
                assert!(area.w >= 44.0 && area.h >= 32.0, "{what}");
                assert!(area.x >= window.x, "{what}");
                assert!(area.y >= window.y, "{what}");
                assert!(area.x + area.w <= window.x + window.w, "{what}");
                assert!(area.y + area.h <= window.y + window.h + 0.01, "{what}");
            }
        }
    }
}

#[test]
fn a_song_from_before_keeps_its_kit() {
    let mut t = Test::new();
    t.resize(LARGE);
    t.add_kit();
    t.show_sound_tab();
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    assert_eq!(track.kind(), drum_kit::ID);
    assert!(!t.studio.sound_panel.is_rack());
    assert!(t.studio.sound_panel.turn_tool().is_some());
}

#[test]
fn the_step_sequencer_has_the_rows_of_the_pads() {
    let mut t = rack();
    t.studio.show_panel(0, true);
    t.studio.run(ActionId::Steps, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.click(TOM, 2);
    assert_eq!(t.notes(), [(TOM, 2, 1)]);
}

#[test]
fn a_pad_lights_when_the_song_hits_it() {
    let mut t = rack();
    t.put(SNARE, 0, 4 * STEP);
    t.key(Key::Space);
    t.wait(1_000);
    let lit = |note| t.studio.tree.get::<DrumPad>(t.pad(note)).unwrap().is_lit();
    assert!(lit(SNARE) && !lit(KICK));
}

#[test]
fn a_pad_lights_when_a_swinging_song_hits_it() {
    let mut t = rack();
    t.put(SNARE, STEP, STEP);
    let triplet = crate::swing::Choice::Sixteenth(crate::swing::Amount::Triplet);
    t.studio.choose_swing(triplet);
    t.key(Key::Space);
    let lit = |t: &Test| t.studio.tree.get::<DrumPad>(t.pad(SNARE)).unwrap().is_lit();
    // A step is 6,000 samples, and this one is heard at 8,000.
    t.wait(7_000);
    assert!(!lit(&t));
    t.wait(2_000);
    assert!(lit(&t));
}

#[test]
fn a_pad_lights_for_every_clip_of_its_track() {
    let mut t = rack();
    let open = t.studio.tracks.clip;
    t.add_clip(t.studio.chosen_place(), 2, 1, SNARE);
    assert_eq!(t.studio.tracks.clip, open);
    t.click_ruler(2);
    t.key(Key::Space);
    t.wait(1_000);
    let lit = |note| t.studio.tree.get::<DrumPad>(t.pad(note)).unwrap().is_lit();
    assert!(lit(SNARE) && !lit(KICK));
}

#[test]
fn an_empty_track_that_gets_another_kind_of_instrument_shows_the_middle() {
    let mut t = Test::new();
    t.resize(LARGE);
    t.add_kit();
    t.studio.show_panel(0, true);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.change_instrument(Track::SYNTH, None, &mut t.text));
    t.studio.layout(t.size, &mut t.text);
    let (cell, grid) = (t.cell(60, 0), t.grid());
    assert!(cell.y >= grid.y && cell.y + cell.h <= grid.y + grid.h);
}

fn kind_of_chosen(t: &Test) -> String {
    let track = t.studio.song().track(t.studio.tracks.chosen);
    track.unwrap().kind().to_owned()
}

#[test]
fn a_track_with_notes_stays_drums_or_not_drums() {
    for (make, other) in [
        (None, drum_kit::ID),
        (Some(true), Track::SYNTH),
        (Some(false), Track::SYNTH),
    ] {
        let mut t = Test::new();
        t.resize(LARGE);
        match make {
            Some(true) => t.add_with(DRUMS),
            Some(false) => t.add_kit(),
            None => {}
        }
        t.put(KICK, 0, STEP);
        let before = t.studio.song().clone();
        assert!(
            !t.studio.change_instrument(other, None, &mut t.text),
            "{make:?}"
        );
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn an_empty_track_can_become_drums_with_pads_and_back() {
    let mut t = Test::new();
    t.resize(LARGE);
    let before = t.studio.song().clone();
    assert!(t.studio.change_instrument(drum_kit::ID, None, &mut t.text));
    assert_eq!(kind_of_chosen(&t), Track::RACK);
    assert_eq!(t.notes_with_pads(), [36, 38, 39, 42, 45, 46]);
    t.is_one_step(&before);

    let before = t.studio.song().clone();
    assert!(t.studio.change_instrument(Track::SYNTH, None, &mut t.text));
    assert_eq!(kind_of_chosen(&t), Track::SYNTH);
    assert!(t.notes_with_pads().is_empty());
    t.is_one_step(&before);
}

#[test]
fn a_pad_pressed_on_the_sound_tab_plays_as_softly_as_the_keys() {
    // From the keyboard, Space plays a pad only after the keyboard has moved to it.
    let space: fn(&mut Test) = |t| {
        t.focus(t.pad(KICK));
        t.key(Key::Right);
        t.key(Key::Left);
        while t.listen(4_800) > 0.0 {}
        t.key(Key::Space);
    };
    // A click goes by its height on the pad, until that is switched off.
    let pointer: fn(&mut Test) = |t| {
        t.studio.keys().go_by_place(false);
        while t.listen(4_800) > 0.0 {}
        t.tap_pad(KICK);
    };
    for press in [space, pointer] {
        let loudest = |softer: bool| {
            let mut t = rack();
            t.command_shift_k();
            if softer {
                t.play('5');
                t.lift('5');
            }
            press(&mut t);
            t.listen(4_800)
        };
        let (soft, plain) = (loudest(true), loudest(false));
        assert!(soft > 0.0 && soft < plain, "{soft} {plain}");
    }
}

#[test]
fn choosing_another_drum_pad_turns_no_dial_bit_by_bit() {
    let mut t = rack();
    let start = std::time::Instant::now();
    t.studio.set_motion(fq_ui::tree::Motion::Full);
    let hands = |t: &mut Test, after: u64| {
        t.studio
            .set_time(start + std::time::Duration::from_millis(after));
        t.studio.layout(t.size, &mut t.text);
        t.studio.paint(&mut Scene::default());
        let dials = t.controls().into_iter();
        let dials = dials
            .filter(|(id, _)| t.is_visible(*id))
            .collect::<Vec<_>>();
        let dials = dials.into_iter();
        let dial = |(id, _)| Some(t.studio.tree.get::<fq_ui::dial::Dial>(id)?.hand());
        dials.filter_map(dial).collect::<Vec<_>>()
    };
    hands(&mut t, 0);
    t.click_on(t.pad(KICK + 2));
    let there = hands(&mut t, 0);
    assert_eq!(hands(&mut t, 250), there);
}

#[test]
fn option_click_on_a_pad_hears_it_alone_and_mutes_the_others() {
    let mut t = rack();
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    let press = |t: &mut Test, id| {
        let point = t.middle(id);
        t.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: option,
        });
        t.send(Event::PointerUp { point });
    };
    t.pad_menu(KICK, Choice::Solo);
    let kick = t.studio.sound_panel.solo.clone();

    t.tap_pad(SNARE);
    let button = t.studio.sound_panel.pad_card().solo[0];
    press(&mut t, button);
    assert_eq!(t.studio.sound_panel.solo.len(), 1);
    assert_ne!(t.studio.sound_panel.solo, kick);
    let button = t.studio.sound_panel.pad_card().solo[1];
    press(&mut t, button);
    assert_eq!(t.studio.sound_panel.solo, kick, "what was on comes back");

    let muted = |t: &Test| {
        let notes = t.notes_with_pads();
        let muted = notes
            .into_iter()
            .filter(|note| t.info(*note).unwrap().muted);
        muted.count()
    };
    let others = t.notes_with_pads().len() - 1;
    let before = t.studio.song().clone();
    let button = t.studio.sound_panel.pad_card().mute[0];
    press(&mut t, button);
    assert!(!t.info(SNARE).unwrap().muted);
    assert_eq!(muted(&t), others);
    t.is_one_step(&before);
    let button = t.studio.sound_panel.pad_card().mute[0];
    press(&mut t, button);
    assert_eq!(muted(&t), 0);

    let button = t.studio.sound_panel.pad_card().mute[0];
    t.click_on(button);
    t.studio.run(ActionId::ClearSolo, false, &mut t.text);
    t.studio.run(ActionId::ClearMutes, false, &mut t.text);
    assert!(t.studio.sound_panel.solo.is_empty());
    assert_eq!(muted(&t), 0);
}
