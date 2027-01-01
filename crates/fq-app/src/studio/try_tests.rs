//! Trying sounds from the list, then keeping one or going back.

use fq_devices::presets::{KITS, PRESETS};
use fq_model::{ControlId, Track};
use fq_ui::tree::Key;

use super::{tests::Test, *};

impl Test {
    /// The sound whose row says that it is being tried.
    fn tried(&self) -> Option<&str> {
        self.studio.instruments.trying(&self.studio.tree)
    }

    /// Turns a dial of the chosen track's instrument, as one step.
    fn change_by_hand(&mut self) {
        let (device, _) = self.current().instrument();
        let control = ControlId(fq_devices::controls::CUTOFF.0);
        self.studio
            .apply(Command::SetControl(device, control, Some(900.0)));
        self.studio.history.end_step();
        self.studio.record();
    }

    fn edited(&self) -> bool {
        !self.studio.title().1
    }

    /// Clicks the first sound, then walks down the list.
    fn try_ten(&mut self) {
        self.pick_sound(PRESETS[1].name);
        for _ in 0..9 {
            self.key(Key::Down);
        }
    }
}

#[test]
fn a_clicked_row_says_that_it_is_being_tried() {
    let mut t = Test::wide();
    assert_eq!(t.tried(), None);
    t.pick_sound("Deep Water");
    assert_eq!(t.tried(), Some("Deep Water"));
    t.key(Key::Down);
    assert_eq!(t.tried(), Some("Loose Wire"));
}

#[test]
fn escape_after_ten_brings_back_the_song_as_it_was() {
    let mut t = Test::wide();
    t.change_by_hand();
    let before = t.studio.song().clone();
    let could_undo = t.studio.history.can_undo();
    t.try_ten();
    assert_ne!(t.studio.song(), &before);
    t.key(Key::Escape);
    assert_eq!(t.studio.song(), &before);
    assert_eq!(t.tried(), None);
    assert_eq!(t.studio.history.can_undo(), could_undo);
    // The only step left is the change by hand.
    assert!(t.undo());
    assert!(!t.studio.history.can_undo());
}

#[test]
fn a_song_that_was_not_edited_is_not_after_escape() {
    let mut t = Test::wide();
    assert!(!t.edited());
    t.try_ten();
    assert!(t.edited());
    t.key(Key::Escape);
    assert!(!t.edited());
    assert!(!t.studio.history.can_undo());
}

#[test]
fn return_keeps_the_sound_as_one_step() {
    let mut t = Test::wide();
    let before = t.current().clone();
    t.try_ten();
    let kept = t.current().clone();
    t.key(Key::Enter);
    assert_eq!(t.tried(), None);
    // There is nothing left for Escape to give back.
    t.key(Key::Escape);
    assert_eq!(t.current(), &kept);
    assert!(t.undo());
    assert_eq!(t.current(), &before);
    assert!(!t.studio.history.can_undo());
    assert!(t.redo());
    assert_eq!(t.current(), &kept);
}

#[test]
fn the_first_sound_picked_again_is_as_it_was() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.key(Key::Enter);
    t.change_by_hand();
    let before = t.current().clone();
    t.pick_sound("Loose Wire");
    t.pick_sound("Deep Water");
    assert_eq!(t.current(), &before);
    assert_eq!(t.tried(), None);
}

#[test]
fn a_click_elsewhere_keeps_the_sound() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.click(60, 0);
    assert_eq!(t.tried(), None);
    t.key(Key::Escape);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
}

#[test]
fn a_shortcut_keeps_the_sound() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.shortcut('s');
    assert_eq!(t.tried(), None);
    t.key(Key::Escape);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
}

#[test]
fn space_and_the_play_button_carry_on_trying() {
    let mut t = Test::wide();
    let before = t.current().clone();
    t.pick_sound("Deep Water");
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.key(Key::Down);
    t.click_on(t.studio.ids.play);
    assert!(!t.studio.is_playing());
    assert_eq!(t.tried(), Some("Loose Wire"));
    t.key(Key::Escape);
    assert_eq!(t.current(), &before);
}

#[test]
fn searching_carries_on_trying() {
    let mut t = Test::wide();
    let before = t.current().clone();
    t.pick_sound("Deep Water");
    t.search_for("wire");
    t.pick_sound("Loose Wire");
    t.key(Key::Escape);
    assert_eq!(t.current(), &before);
}

#[test]
fn undo_during_a_try_takes_back_the_whole_try() {
    let mut t = Test::wide();
    t.change_by_hand();
    let before = t.current().clone();
    t.try_ten();
    assert!(t.undo());
    assert_eq!(t.current(), &before);
    assert_eq!(t.tried(), None);
}

#[test]
fn saving_during_a_try_keeps_the_sound() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.studio.run(ActionId::Save, false, &mut t.text);
    t.studio.refresh();
    assert_eq!(t.tried(), None);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
}

#[test]
fn plus_keeps_the_try_and_adds_a_track() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    let point = t.sound_at("Loose Wire", 2);
    t.click_at(point);
    assert_eq!(t.studio.song().tracks().count(), 2);
    assert_eq!(t.tried(), None);
    assert!(t.undo());
    assert_eq!(t.sound_of_chosen(), "Deep Water");
}

#[test]
fn a_drum_rack_gets_its_own_drums_back() {
    let mut t = Test::wide();
    t.pick_sound(KITS[0].name);
    t.key(Key::Enter);
    let before = t.studio.song().clone();
    t.pick_sound(KITS[1].name);
    t.key(Key::Down);
    t.key(Key::Escape);
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_track_that_becomes_drums_and_back_is_as_it_was() {
    let mut t = Test::wide();
    t.change_by_hand();
    let before = t.studio.song().clone();
    t.pick_sound(KITS[0].name);
    assert_eq!(t.current().kind(), Track::RACK);
    t.pick_sound("Deep Water");
    assert_eq!(t.current().kind(), Track::SYNTH);
    t.pick_sound(KITS[1].name);
    t.key(Key::Escape);
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn trying_while_the_song_plays_leaves_no_note_held() {
    for drums in [false, true] {
        let mut t = Test::wide();
        t.command_shift_k();
        t.key(Key::Space);
        t.play('a');
        assert!(t.listen(4_800) > 0.01, "the held key sounds");
        t.try_ten();
        assert!(t.listen(4_800) > 0.01, "and on the tried sound");
        if drums {
            t.pick_sound(KITS[0].name);
        }
        t.key(Key::Escape);
        t.lift('a');
        assert!(t.studio.is_playing());
        assert!(t.held().is_empty(), "{drums}");
        // The song has no notes, so once the tails have gone there is silence.
        t.listen(480_000);
        assert!(t.listen(48_000) < 0.001, "{drums}");
    }
}

#[test]
fn a_window_too_narrow_for_the_panel_keeps_the_sound() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.resize((800.0, 600.0));
    t.key(Key::Escape);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
}

#[test]
fn a_sampler_track_keeps_its_own_sound() {
    let mut t = Test::wide();
    let song = t.studio.song();
    let track =
        Track::new(song.new_track_info(), song.new_device_id()).with_kind(fq_devices::sampler::ID);
    let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
    t.studio.apply(add);
    t.studio.history.end_step();
    t.studio.record();
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    let before = t.studio.song().clone();
    t.try_ten();
    assert_eq!(t.current().kind(), Track::SYNTH);
    t.key(Key::Escape);
    assert_eq!(t.studio.song(), &before);
}
