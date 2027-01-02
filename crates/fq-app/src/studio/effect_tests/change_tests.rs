//! Hears only what an effect changes, and flips a waveform, as a person would.

use super::{Keyboard, Mouse, *};
use crate::{card::Card, compressor_panel::Press, effect_row::Choice};
use fq_devices::compressor;

const HEAR: ActionId = ActionId::Effect(Choice::HearChange);

impl Test {
    /// Whether the first card has the edge that says so, and the tick in its menu.
    fn shows_change(&self, place: usize) -> bool {
        let card = self.studio.sound_panel.card(place);
        let edge = self.studio.tree.get::<Card>(card).unwrap().hears_change;
        let menu = self.studio.tree.get::<MenuButton>(self.slot(place)[2]);
        let item = &menu.unwrap().items()[HEAR_CHANGE];
        assert_eq!(item.label(), "Hear the change");
        assert_eq!(item.is_ticked(), edge);
        edge
    }

    /// Whether everything says that only this effect's change is heard, or nothing does.
    fn checks_change(&mut self, place: usize, name: Option<&str>) {
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
        assert_eq!(self.shows_change(place), name.is_some());
        let only = name.map(|name| format!("You hear only what {name} changes."));
        match only {
            Some(only) => assert_eq!(self.status(), only),
            None => assert!(!self.status().contains("hear only"), "{}", self.status()),
        }
    }

    /// How loud a held note is, once every fade is over.
    fn held_level(&mut self) -> f32 {
        self.wait(9_600);
        self.listen(4_800)
    }

    fn set_first(&mut self, control: fq_engine::device::ParameterId, value: f32) {
        let id = self.effects()[0].0;
        let control = ControlId(control.0);
        self.studio
            .apply(Command::SetControl(id, control, Some(value)));
    }
}

/// A track with a Utility, and the computer's keys play it.
fn with_utility(size: (f32, f32)) -> Test {
    let mut t = Test::with_effects(0);
    t.add_kind(utility::ID, Mouse);
    t.resize(size);
    t.command_shift_k();
    t
}

#[test]
fn the_change_is_heard_and_shown_until_it_is_pressed_again() {
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        for by in BOTH {
            let mut t = with_utility(size);
            t.checks_change(0, None);
            let before = t.studio.song().clone();
            t.do_to(0, HEAR_CHANGE, by);
            t.checks_change(0, Some("Utility"));
            t.play('a');
            // It changes nothing at first, which is silence.
            assert!(t.held_level() < 1e-6, "{by:?}");
            // The difference follows the dial.
            t.set_first(utility::LEVEL, -60.0);
            let whole = t.held_level();
            t.set_first(utility::LEVEL, -6.0);
            let half = t.held_level();
            assert!(whole > 0.01 && half < 0.6 * whole && half > 0.4 * whole);
            t.checks_change(0, Some("Utility"));
            t.set_first(utility::LEVEL, 0.0);
            assert!(t.held_level() < 1e-6);
            t.do_to(0, HEAR_CHANGE, by);
            t.checks_change(0, None);
            assert!(t.held_level() > 0.01);
            // None of it was an edit.
            assert!(t.undo());
            assert_eq!(*t.studio.song(), before);
        }
    }
}

#[test]
fn it_is_no_edit() {
    let mut t = with_utility((1280.0, 800.0));
    let before = t.studio.song().clone();
    assert!(t.undo());
    assert!(t.redo());
    t.do_to(0, HEAR_CHANGE, Mouse);
    assert_eq!(*t.studio.song(), before);
    t.do_to(0, HEAR_CHANGE, Mouse);
    // The step before is still the effect itself.
    assert!(t.undo());
    assert!(t.effects().is_empty());
    assert!(t.redo());
    // What could be done again can still be, because nothing new was done.
    assert!(t.undo());
    assert!(t.studio.sound.change_of(t.studio.song()).is_none());
    assert!(t.redo());
}

#[test]
fn everything_is_heard_again_once_the_effect_is_off_or_gone_or_another_track_is_chosen() {
    type Act = fn(&mut Test);
    let acts: [(Act, &str); 4] = [
        (|t| t.do_to(0, SWITCH, Mouse), "turned off"),
        (|t| t.press_it(t.slot(0)[1], Keyboard), "switched off"),
        (|t| t.do_to(0, REMOVE, Mouse), "removed"),
        (|t| assert!(t.undo()), "undone"),
    ];
    for (act, what) in acts {
        let mut t = with_utility((1280.0, 800.0));
        t.do_to(0, HEAR_CHANGE, Mouse);
        t.play('a');
        assert!(t.held_level() < 1e-6);
        act(&mut t);
        t.studio.refresh();
        assert!(!t.status().contains("hear only"), "{what}");
        assert!(t.held_level() > 0.01, "{what}");
        // It stays so when the effect comes back.
        if !t.undo() || t.effects().is_empty() {
            assert!(t.redo());
        }
        t.studio.refresh();
        assert!(
            t.studio.sound.change_of(t.studio.song()).is_none(),
            "{what}"
        );
        assert!(t.held_level() > 0.01, "{what}");
    }

    let mut t = with_utility((1280.0, 800.0));
    let first = t.studio.tracks.chosen;
    t.do_to(0, HEAR_CHANGE, Mouse);
    let song = t.studio.song();
    let (id, track) = (
        song.new_track_id(),
        Track::new(song.new_track_info(), song.new_device_id()),
    );
    t.studio.apply(Command::AddTrack(id, 1, Box::new(track)));
    t.studio.run(ActionId::ChooseTrack(id), false, &mut t.text);
    assert!(t.studio.sound.change_of(t.studio.song()).is_none());
    t.studio
        .run(ActionId::ChooseTrack(first), false, &mut t.text);
    t.checks_change(0, None);
    t.play('a');
    assert!(t.held_level() > 0.01);
}

#[test]
fn one_effect_at_a_time() {
    let mut t = Test::with_effects(2);
    t.do_to(0, HEAR_CHANGE, Mouse);
    t.checks_change(0, Some("Echo"));
    assert!(!t.shows_change(1));
    t.do_to(1, HEAR_CHANGE, Keyboard);
    t.checks_change(1, Some("Echo 2"));
    assert!(!t.shows_change(0));
    // It goes with its effect.
    t.do_to(1, EARLIER, Mouse);
    t.checks_change(0, Some("Echo"));
    assert!(!t.shows_change(1));
}

#[test]
fn an_effect_that_is_off_has_no_change_to_hear() {
    let mut t = Test::with_effects(1);
    t.do_to(0, SWITCH, Mouse);
    let menu = t.studio.tree.get::<MenuButton>(t.slot(0)[2]).unwrap();
    assert!(menu.items()[HEAR_CHANGE].is_disabled());
    assert_eq!(t.studio.refusal(HEAR), Some("Turn the effect on first."));
}

/// It is before the instrument, where there is no sound yet.
#[test]
fn the_effect_on_notes_has_no_change_to_hear() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.show_sound_tab();
    t.add_kind(crate::effect_row::ON_NOTES.1, Mouse);
    let menu = t.studio.tree.get::<MenuButton>(t.slot(0)[2]).unwrap();
    assert!(menu.items()[HEAR_CHANGE].is_disabled());
    let why = Some("It changes the notes, not the sound.");
    assert_eq!(t.studio.refusal(HEAR), why);
}

#[test]
fn find_and_a_right_click_have_it_too() {
    let mut t = Test::with_effects(1);
    assert_eq!(t.studio.name_of(HEAR), "Hear only what the effect changes");
    t.studio.run(HEAR, false, &mut t.text);
    t.checks_change(0, Some("Echo"));
    assert_eq!(t.studio.name_of(HEAR), "Hear everything again");
    let point = on_card(&mut t, 0);
    t.secondary(point);
    assert!(t.context()[HEAR_CHANGE].is_ticked());
    t.choose_context("Hear the change");
    t.checks_change(0, None);
}

#[test]
fn the_effect_of_a_pad_has_it() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let song = t.studio.song();
    let (rack, device) = (song.new_track_id(), song.new_device_id());
    let track = Track::new(song.new_track_info(), device).with_kind(Track::RACK);
    t.studio.apply(Command::AddTrack(rack, 1, Box::new(track)));
    t.studio
        .run(ActionId::ChooseTrack(rack), false, &mut t.text);
    t.show_sound_tab();
    t.studio.run(ActionId::AddDrum(0), false, &mut t.text);
    t.studio
        .run(ActionId::AddEffect(utility::ID), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.do_to(0, HEAR_CHANGE, Mouse);
    t.studio.refresh();
    // The line names the pad, because each pad has effects of its own.
    assert_eq!(t.status(), "You hear only what Utility changes on Kick.");
    let pad = t.studio.sound_panel.row(t.studio.song())[0].0;
    assert_eq!(t.studio.sound.change_of(t.studio.song()), Some(pad));
}

#[test]
fn the_line_about_solo_stays_beside_the_line_about_the_change() {
    let mut t = with_utility((1280.0, 800.0));
    t.studio.toggle_solo(0);
    t.do_to(0, HEAR_CHANGE, Mouse);
    t.studio.refresh();
    let status = t.status();
    assert!(
        status.starts_with("You hear only what Utility changes. "),
        "{status}"
    );
    assert!(
        status.ends_with("is heard, because solo is on."),
        "{status}"
    );
}

#[test]
fn hearing_a_change_and_listen_end_each_other() {
    let mut t = with_utility((1280.0, 800.0));
    t.add_kind(compressor::ID, Mouse);
    let compressor = t.effects()[1].0;
    t.studio
        .press_effect(compressor, Press::Listen(compressor::LISTEN));
    assert!(t.studio.sound.listening().is_some());
    t.do_to(0, HEAR_CHANGE, Mouse);
    assert!(t.studio.sound.change_of(t.studio.song()).is_some());
    assert_eq!(t.studio.sound.listening(), None);
    t.studio
        .press_effect(compressor, Press::Listen(compressor::LISTEN));
    assert!(t.studio.sound.listening().is_some());
    assert_eq!(t.studio.sound.change_of(t.studio.song()), None);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.shows_change(0));
}

#[test]
fn an_export_never_has_only_the_change() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t.resize((1280.0, 800.0));
    t.show_sound_tab();
    t.add_kind(utility::ID, Mouse);
    let mut files = Vec::new();
    for (name, hears) in [("Whole.wav", None), ("Change.wav", Some("Utility"))] {
        if hears.is_some() {
            t.do_to(0, HEAR_CHANGE, Mouse);
        }
        assert_eq!(t.shows_change(0), hears.is_some());
        t.export();
        t.export_to(folder.join(name));
        t.finish();
        assert_eq!(
            t.studio.sound.change_of(t.studio.song()).is_some(),
            hears.is_some()
        );
        files.push(std::fs::read(folder.join(name)).unwrap());
    }
    // A silent song would have made no file.
    assert!(files[0] == files[1]);
}

/// The second song has a track and an effect with the same numbers.
#[test]
fn a_song_opens_with_everything_heard() {
    let folder = Folder::new();
    let mut t = with_an_echo(folder.start());
    t.save_as(folder.join("One.echea"));
    t.save_as(folder.join("Two.echea"));
    let id = t.effects()[0].0;
    for name in ["One.echea", "Two.echea"] {
        t.studio
            .sound
            .hear_change(Some(id), t.studio.history.song());
        t.studio.show_sound();
        assert!(t.shows_change(0));
        // Saving leaves it alone, and it is not in the file.
        t.command('s', false);
        assert!(t.shows_change(0));
        t.open(folder.join(name));
        assert_eq!(t.effects()[0].0, id);
        t.checks_change(0, None);
    }
}

#[test]
fn flip_is_chosen_from_a_list_by_mouse_or_keyboard() {
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        for by in BOTH {
            let mut t = with_utility(size);
            let controls = t.studio.sound_panel.controls();
            let mut flips = controls.filter(|(_, p)| p.id == utility::FLIP);
            let flip = flips.next().unwrap().0;
            drop(flips);
            assert_eq!(t.value_of(flip), 0.0);
            let before = t.studio.song().clone();
            for (item, name) in ["Off", "Both", "Left", "Right"]
                .into_iter()
                .enumerate()
                .skip(1)
            {
                t.pick(flip, item, by);
                t.studio.layout(t.size, &mut t.text);
                let value = t.effects()[0].1.sound().control(ControlId(utility::FLIP.0));
                assert_eq!(value, Some(item as f32));
                let list = t.studio.tree.get::<MenuButton>(flip).unwrap();
                assert_eq!(list.items()[item].label(), name);
                t.reach(flip);
                assert!(t.is_visible(flip), "{size:?}");
                t.words_fit(flip);
            }
            (0..3).for_each(|_| assert!(t.undo()));
            assert_eq!(*t.studio.song(), before);
        }
    }
}

#[test]
fn two_copies_of_a_track_cancel_once_one_is_flipped() {
    for flip in [0.0, 1.0] {
        let mut t = Test::new();
        t.click(60, 0);
        t.resize((1280.0, 800.0));
        t.show_sound_tab();
        t.add_kind(utility::ID, Mouse);
        let duplicate = ActionId::Track(track_list::Choice::Duplicate);
        t.studio.run(duplicate, false, &mut t.text);
        assert_eq!(t.studio.song().tracks().count(), 2);
        t.set_first(utility::FLIP, flip);
        // The note that was clicked has sounded, and only on one of them.
        t.wait(96_000);
        t.key(Key::Space);
        let level = t.listen(24_000);
        assert_eq!(level == 0.0, flip == 1.0, "{flip}: {level}");
    }
}
