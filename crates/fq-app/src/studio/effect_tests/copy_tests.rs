//! Copies and moves effects between tracks as a person would.

use fq_model::{Song, TrackId};
use fq_ui::{dial::Dial, menu::MenuItem, tree::Modifiers};

use super::*;
use crate::studio::effects::{HAS_NOTES, ONLY_ON_A_SYNTH};

const COPY: usize = 2;
const COPY_ALL: usize = 3;

const OPTION: Modifiers = Modifiers {
    word: true,
    shift: false,
    command: false,
    control: false,
};

impl Test {
    fn track(&self, place: usize) -> TrackId {
        self.studio.song().tracks().nth(place).unwrap().0
    }

    fn effects_of(&self, place: usize) -> Vec<Effect> {
        let track = self.studio.song().track(self.track(place)).unwrap();
        track.effects().map(|(_, effect)| effect.clone()).collect()
    }

    fn name_of_track(&self, place: usize) -> String {
        let track = self.studio.song().track(self.track(place)).unwrap();
        track.info().name.clone()
    }

    fn show_track(&mut self, place: usize) {
        let [name, ..] = self.studio.tracks.list.controls(place);
        self.click_on(name);
    }

    /// Where a drop lands on a track: on its name.
    fn row_of_track(&self, place: usize) -> [f32; 2] {
        self.middle(self.studio.tracks.list.controls(place)[0])
    }

    /// Takes hold of an effect's card and holds it there.
    fn carry(&mut self, effect: usize, to: [f32; 2]) {
        let [name, ..] = self.slot(effect);
        self.reach(name);
        let from = self.middle(name);
        self.down(from);
        self.send(Event::PointerMove { point: to });
    }

    fn drop_card(&mut self, at: [f32; 2]) {
        self.send(Event::PointerUp { point: at });
    }

    /// Chooses "Paste effect", the last item of "+ Effect".
    fn paste_from_add(&mut self, by: By) {
        let add = self.studio.sound_panel.adds(echo::ID).0;
        self.press_it(add, by);
        let (_, popup) = self.studio.tree.popup().expect("the menu is open");
        match by {
            Mouse => {
                let point = [popup.x + 20.0, popup.y + popup.h - 17.0];
                self.drag(point, point);
            }
            Keyboard => {
                self.key(Key::End);
                self.key(Key::Enter);
            }
        }
    }

    /// The same from "+ Add panel", which a synth has, with the keyboard.
    fn paste_from_add_panel(&mut self) {
        let [on_map, in_row] = self.studio.sound_panel.add_panel();
        let panel = self.studio.tree.rect(self.studio.ids.sound.id);
        let low = panel.h < crate::route_map::LEAST_ROOM;
        self.press_it(if low { in_row } else { on_map }, Keyboard);
        self.key(Key::End);
        self.key(Key::Enter);
    }

    fn command_key(&mut self, letter: char) {
        self.shortcut(letter);
    }
}

/// Two synth tracks. The first, which is chosen, has this many echoes, of which the first is
/// turned off and has a setting of its own.
fn two_tracks(echoes: usize) -> Test {
    let mut t = Test::with_effects(0);
    t.add_track();
    t.show_track(0);
    t.show_sound_tab();
    (0..echoes).for_each(|_| t.add_echo(Mouse));
    if echoes > 0 {
        let id = t.effects()[0].0;
        t.studio.history.end_step();
        let amount = ControlId(echo::AMOUNT.0);
        t.studio.apply(Command::SetControl(id, amount, Some(73.0)));
        t.studio.apply(Command::SwitchEffect(id, false));
        t.studio.history.end_step();
        t.studio.layout(t.size, &mut t.text);
    }
    t
}

/// One undo takes it all back, and one redo does it all again.
fn is_one_step(t: &mut Test, before: &Song) {
    let after = t.studio.song().clone();
    assert!(t.undo());
    assert!(t.studio.song() == before);
    assert!(t.redo());
    assert!(*t.studio.song() == after);
}

#[test]
fn a_card_dropped_on_a_track_moves_its_effect_there() {
    let mut t = two_tracks(2);
    let (before, was) = (t.studio.song().clone(), t.effects_of(0));
    let to = t.row_of_track(1);
    t.carry(0, to);
    let label = format!("Move Echo to {}", t.name_of_track(1));
    assert_eq!(t.studio.effect_label(), Some(label.as_str()));
    t.drop_card(to);
    assert_eq!(t.studio.effect_label(), None);
    assert_eq!(t.effects_of(0), was[1..]);
    assert_eq!(
        t.effects_of(1),
        was[..1],
        "with every setting, and still off"
    );
    assert_eq!(t.studio.tracks.chosen, t.track(0));
    is_one_step(&mut t, &before);
}

#[test]
fn option_copies_and_the_label_follows_the_key() {
    let mut t = two_tracks(1);
    let (before, was) = (t.studio.song().clone(), t.effects_of(0));
    let to = t.row_of_track(1);
    t.carry(0, to);
    assert!(t.send(Event::ModifiersChanged(OPTION)));
    let label = format!("Copy Echo to {}", t.name_of_track(1));
    assert_eq!(t.studio.effect_label(), Some(label.as_str()));
    t.drop_card(to);
    assert_eq!((t.effects_of(0), t.effects_of(1)), (was.clone(), was));
    is_one_step(&mut t, &before);
}

#[test]
fn a_card_let_go_on_its_own_track_or_below_them_stays() {
    let mut t = two_tracks(2);
    let before = t.studio.song().clone();
    let own = t.row_of_track(0);
    let [_, below] = t.row_of_track(1);
    for to in [own, [own[0], below + 60.0]] {
        t.carry(0, to);
        assert_eq!(t.studio.effect_label(), None);
        t.drop_card(to);
        assert!(*t.studio.song() == before);
    }
}

#[test]
fn a_full_track_says_so_and_takes_nothing() {
    let mut t = two_tracks(1);
    t.show_track(1);
    t.show_sound_tab();
    (0..Track::MOST_EFFECTS).for_each(|_| t.add_echo(Mouse));
    t.show_track(0);
    t.show_sound_tab();
    let before = t.studio.song().clone();
    let to = t.row_of_track(1);
    t.carry(0, to);
    assert_eq!(t.studio.effect_label(), Some(effect_row::FULL));
    t.drop_card(to);
    assert!(*t.studio.song() == before);
    assert_eq!(t.studio.status(), effect_row::FULL);

    t.do_to(0, COPY, Mouse);
    t.show_track(1);
    t.studio.run(ActionId::PasteEffect, false, &mut t.text);
    assert!(*t.studio.song() == before);
    t.command_key('v');
    assert!(*t.studio.song() == before);
}

#[test]
fn command_v_on_a_full_track_says_why_not() {
    let mut t = two_tracks(Track::MOST_EFFECTS);
    let [_, switch, _] = t.slot(0);
    t.reach(switch);
    t.focus(switch);
    t.command_key('c');
    let before = t.studio.song().clone();
    t.command_key('v');
    assert!(*t.studio.song() == before);
    assert_eq!(t.studio.status(), effect_row::FULL);
}

#[test]
fn copy_and_paste_from_the_menus() {
    for by in BOTH {
        let mut t = two_tracks(2);
        let was = t.effects_of(0);
        t.do_to(1, COPY, by);
        t.show_track(1);
        t.show_sound_tab();
        let before = t.studio.song().clone();
        t.paste_from_add(by);
        assert_eq!(t.effects_of(1), was[1..], "{by:?}");
        is_one_step(&mut t, &before);

        t.show_track(0);
        t.show_sound_tab();
        t.do_to(1, COPY_ALL, by);
        t.show_track(1);
        t.show_sound_tab();
        let before = t.studio.song().clone();
        t.studio.run(ActionId::PasteEffect, false, &mut t.text);
        assert_eq!(t.effects_of(1)[1..], was, "in their order, {by:?}");
        is_one_step(&mut t, &before);
    }
}

#[test]
fn copy_and_paste_from_the_menu_of_a_card() {
    let mut t = two_tracks(1);
    let card = t.studio.sound_panel.card(0);
    t.reach(card);
    let rect = t.studio.tree.rect(card);
    let point = [rect.x + 4.0, rect.y + rect.h - 4.0];
    t.secondary(point);
    t.choose_context("Copy");
    t.secondary(point);
    t.choose_context("Paste effect");
    assert_eq!(t.effects_of(0).len(), 2);
    assert_eq!(t.effects_of(0)[0], t.effects_of(0)[1]);
}

#[test]
fn command_c_and_v_mean_the_effect_while_its_card_has_the_keyboard() {
    let mut t = two_tracks(1);
    let was = t.effects_of(0);
    let [_, switch, _] = t.slot(0);
    t.focus(switch);
    t.command_key('c');
    t.command_key('v');
    assert_eq!(t.effects_of(0), [was[0].clone(), was[0].clone()]);
}

#[test]
fn command_v_on_the_timeline_does_not_paste_an_effect() {
    let mut t = two_tracks(1);
    t.do_to(0, COPY, Mouse);
    let clips = t.studio.tracks.list.controls(0)[4];
    t.focus(clips);
    let before = t.studio.song().clone();
    t.command_key('v');
    assert_eq!(t.effects_of(0).len(), 1);
    assert!(*t.studio.song() == before, "no clip was copied either");
}

#[test]
fn another_song_has_nothing_to_paste() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.size = Size::new(1280.0, 800.0);
    t.show_sound_tab();
    t.add_echo(Mouse);
    t.do_to(0, COPY, Mouse);
    t.save_as(folder.join("One.echea"));
    t.save_as(folder.join("Two.echea"));
    t.open(folder.join("One.echea"));
    assert_eq!(t.studio.paste_refusal(), Some("Copy an effect first."));
}

#[test]
fn a_song_full_of_echoes_can_still_move_one() {
    let mut t = two_tracks(1);
    // The song's other 127 are on the pads of a drum rack.
    t.studio.history.end_step();
    let song = t.studio.song();
    let (rack, device) = (song.new_track_id(), song.new_device_id());
    let track = Track::new(song.new_track_info(), device).with_kind(Track::RACK);
    t.studio.apply(Command::AddTrack(rack, 2, Box::new(track)));
    let mut pad = None;
    for i in 0..Song::MOST_ECHOES_AND_REVERBS - 1 {
        let song = t.studio.song();
        if i % Track::MOST_EFFECTS == 0 {
            let info = PadInfo {
                note: (i / Track::MOST_EFFECTS) as u8,
                name: "Pad".into(),
                color: 1,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                cut_by: Default::default(),
            };
            let (id, device) = (song.new_pad_id(), song.new_device_id());
            let new = Box::new(Pad::new(info, device));
            t.studio.apply(Command::AddPad(rack, id, new));
            pad = Some(id);
        }
        let id = t.studio.song().new_device_id();
        let echo = Box::new(Effect::new(echo::ID));
        t.studio
            .apply(Command::AddEffect(Chain::Pad(pad.unwrap()), id, 0, echo));
    }
    let effect = t.effects()[0].0;
    let to = t.track(1);
    let moving = t.studio.drop_label(effect, to, false);
    assert_eq!(moving, format!("Move Echo to {}", t.name_of_track(1)));
    assert_eq!(t.studio.drop_label(effect, to, true), effect_row::SONG_FULL);
    t.studio.send_effect(effect, to, false);
    assert_eq!((t.effects_of(0).len(), t.effects_of(1).len()), (0, 1));
}

#[test]
fn the_menu_above_the_pads_pastes_to_the_whole_track() {
    let mut t = two_tracks(1);
    t.do_to(0, COPY, Mouse);
    // A drum track.
    t.add_with(1);
    t.show_sound_tab();
    let add = t.studio.sound_panel.board.add;
    let menu = t.studio.tree.get::<MenuButton>(add).unwrap();
    assert_eq!(menu.items().len(), EFFECTS.len() + 1);
    assert_eq!(
        menu.items()[EFFECTS.len()],
        MenuItem::new("Paste effect").line_above()
    );
}

#[test]
fn a_move_while_playing_does_not_click() {
    let mut t = two_tracks(1);
    let id = t.effects()[0].0;
    t.studio.apply(Command::SwitchEffect(id, true));
    t.command_shift_k();
    t.play('a');
    t.wait(9_600);
    let steepest = |samples: &[f32]| {
        let steps = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0_f32, f32::max)
    };
    let (left, _) = t.device.record(9_600);
    let to = t.track(1);
    t.studio.send_effect(id, to, false);
    assert_eq!((t.effects_of(0).len(), t.effects_of(1).len()), (0, 1));
    let (after, _) = t.device.record(9_600);
    let joined = [left[left.len() - 1]].into_iter().chain(after);
    let joined: Vec<_> = joined.collect();
    let (was, now) = (steepest(&left), steepest(&joined));
    assert!(now <= was * 1.5, "{now} after {was}");
}

#[test]
fn the_longest_menus_stay_in_the_smallest_window() {
    let mut t = two_tracks(2);
    t.resize((640.0, 420.0));
    let [_, _, menu] = t.slot(1);
    for id in [menu, t.studio.sound_panel.add_panel()[1]] {
        t.press_it(id, Mouse);
        let (_, popup) = t.studio.tree.popup().expect("the menu is open");
        assert!(popup.x >= 0.0 && popup.x + popup.w <= 640.0, "{popup:?}");
        assert!(popup.y >= 0.0 && popup.y + popup.h <= 420.0, "{popup:?}");
        t.key(Key::Escape);
    }
}

/// Gives the chosen track an Arpeggiator, which is the first card.
fn add_arpeggiator(t: &mut Test) {
    let asked = effect_row::Request::Add(effect_row::ON_NOTES.1);
    t.studio.change_effects(asked, None, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn a_pasted_arpeggiator_goes_before_the_instrument_and_a_track_has_one() {
    let mut t = two_tracks(0);
    add_arpeggiator(&mut t);
    t.add_echo(Mouse);
    let was = t.effects_of(0);
    t.do_to(0, COPY_ALL, Mouse);
    t.show_track(1);
    t.show_sound_tab();
    t.add_echo(Mouse);
    let there = t.effects_of(1);
    let before = t.studio.song().clone();
    t.paste_from_add_panel();
    let pasted = [was[0].clone(), there[0].clone(), was[1].clone()];
    assert_eq!(t.effects_of(1), pasted);
    is_one_step(&mut t, &before);

    let before = t.studio.song().clone();
    assert_eq!(t.studio.paste_refusal(), Some(HAS_NOTES));
    t.studio
        .change_effects(effect_row::Request::Paste, None, &mut t.text);
    assert!(*t.studio.song() == before);
}

#[test]
fn only_a_synth_takes_a_pasted_arpeggiator() {
    let mut t = two_tracks(0);
    add_arpeggiator(&mut t);
    t.do_to(0, COPY, Mouse);
    // A drum track.
    t.add_with(1);
    t.show_sound_tab();
    assert_eq!(t.studio.paste_refusal(), Some(ONLY_ON_A_SYNTH));
}

#[test]
fn command_c_and_v_on_a_dial_of_a_card_mean_its_value() {
    let mut t = two_tracks(1);
    let mut inside = vec![t.studio.sound_panel.card(0)];
    let dial = loop {
        let id = inside.pop().expect("the card of an echo has a dial");
        if t.studio.tree.get::<Dial>(id).is_some() {
            break id;
        }
        inside.extend_from_slice(t.studio.tree.children(id));
    };
    t.focus(dial);
    t.command_key('c');
    t.command_key('v');
    assert_eq!(t.effects_of(0).len(), 1, "no effect was pasted");
    assert!(t.studio.clipboard.read().unwrap().is_some());
}
