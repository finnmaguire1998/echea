//! Stops all sound at once, with ⌘. and from the box that finds actions.

use fq_compiler::{FilePlay, FileStart};
use fq_devices::{
    echo,
    phrases::phrase,
    presets::{Category, PRESETS},
    reverb,
};
use fq_model::{Chain, ControlId, Effect};
use fq_ui::tree::Key;

use super::{
    action_tests::{COMMAND, SMALLEST},
    tests::Test,
    *,
};
use crate::sound::PhraseOn;

const STOPPED: &str = "All sound stopped.";
/// 50 ms.
const SOON: usize = 2_400;

impl Test {
    /// With one note, which has many echoes and then a reverb.
    fn howling() -> Self {
        let mut t = Self::with_keys();
        t.click(60, 0);
        let track = t.studio.song().tracks().next().unwrap().0;
        for kind in [reverb::ID, echo::ID] {
            let id = t.studio.song().new_device_id();
            let add = Command::AddEffect(Chain::Track(track), id, 0, Box::new(Effect::new(kind)));
            t.studio.apply(add);
            if kind == echo::ID {
                let repeats = ControlId(echo::REPEATS.0);
                t.studio.apply(Command::SetControl(id, repeats, Some(80.0)));
            }
        }
        t
    }

    fn howl(&mut self) {
        self.key(Key::Space);
        self.wait(40_000);
        assert!(self.listen(4_800) > 0.01);
    }

    /// Whether nothing at all is heard from 50 ms on. The studio looks as often as in the app.
    fn is_exactly_silent(&mut self) -> bool {
        self.listen(1_024);
        self.studio.update();
        self.listen(SOON - 1_024);
        (0..10).all(|_| {
            self.studio.update();
            self.listen(4_096) == 0.0
        })
    }
}

#[test]
fn command_and_full_stop_stops_the_song_and_its_echoes() {
    let mut t = Test::howling();
    t.howl();
    t.shortcut('.');
    assert_eq!(t.status(), STOPPED);
    assert!(!t.studio.is_playing());
    assert!(t.is_exactly_silent());
    // It is said until the next key or click.
    assert_eq!(t.status(), STOPPED);
    t.howl();
    assert_ne!(t.status(), STOPPED);
}

#[test]
fn it_also_works_while_the_song_is_stopped_and_space_never_does_this() {
    let mut t = Test::howling();
    t.howl();
    t.key(Key::Space);
    t.key(Key::Space);
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    t.wait(40_000);
    assert!(t.listen(4_800) > 0.01, "the echoes go on");
    t.shortcut('.');
    assert_eq!(t.status(), STOPPED);
    assert!(t.is_exactly_silent());
    // Even with nothing to stop, it says that it has.
    t.key(Key::Down);
    t.shortcut('.');
    assert_eq!(t.status(), STOPPED);
}

#[test]
fn the_box_finds_it_by_stop_and_by_panic() {
    for typed in ["stop", "panic", "stop all", "silence"] {
        let mut t = Test::howling();
        t.howl();
        t.show_box();
        t.type_text(typed);
        let rows = t.finder().rows().iter();
        let row = rows.clone().find(|row| row.name == "Stop all sound");
        let row = row.unwrap_or_else(|| panic!("{typed} does not find it"));
        assert_eq!(row.keys.as_deref(), Some("⌘."));
        t.key(Key::Escape);
        // By keyboard.
        t.ask("panic");
        assert_eq!(t.status(), STOPPED);
        assert!(!t.studio.is_playing() && t.is_exactly_silent());
    }
}

#[test]
fn it_works_with_the_mouse_in_the_smallest_window() {
    let mut t = Test::howling();
    t.resize(SMALLEST);
    t.howl();
    t.show_box();
    t.type_text("panic");
    // Beside the keys, which are a button of their own.
    let keys = t.finder().keys_area(0, t.size).unwrap();
    let point = [keys.x - 100.0, keys.y + keys.h / 2.0];
    t.drag(point, point);
    assert!(!t.is_open());
    assert_eq!(t.status(), STOPPED);
    assert!(t.is_exactly_silent());
    // Nothing is cut off.
    let room = t.studio.tree.rect(t.studio.ids.status).w;
    let width = t
        .text
        .layout(STOPPED, fq_ui::look::SMALL_TEXT, None)
        .width();
    assert!(width <= room, "{width} in {room}");
}

#[test]
fn an_open_box_or_menu_does_not_hold_it_up() {
    let mut t = Test::howling();
    t.howl();
    t.show_box();
    t.type_text("zoom");
    t.shortcut('.');
    assert!(t.is_open() && t.finder().text() == "zoom");
    assert!(!t.studio.is_playing() && t.is_exactly_silent());
    t.key(Key::Escape);

    t.studio.has_address = true;
    t.studio.run(ActionId::SendFeedback, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.studio.toggle_playing();
    t.wait(20_000);
    t.shortcut('.');
    assert!(t.studio.shell().is_feedback_open());
    assert!(!t.studio.is_playing() && t.is_exactly_silent());
    t.key(Key::Escape);

    t.click_on(t.studio.ids.click_menu);
    assert!(t.studio.tree.popup().is_some());
    t.studio.toggle_playing();
    t.wait(20_000);
    t.shortcut('.');
    assert!(!t.studio.is_playing() && t.is_exactly_silent());
}

#[test]
fn someone_who_is_typing_keeps_what_they_typed() {
    let mut t = Test::howling();
    let tempo = t.studio.ids.tempo;
    t.click_on(tempo);
    t.type_text("95");
    t.shortcut('.');
    assert_eq!(t.status(), STOPPED);
    assert_eq!(t.focused(), Some(tempo));
    t.key(Key::Enter);
    assert_eq!(t.studio.song().tempo().bpm(), 95.0);
}

#[test]
fn nothing_in_the_song_changes() {
    let mut t = Test::howling();
    t.studio.run(ActionId::MuteTrack, false, &mut t.text);
    t.studio.run(ActionId::Solo, false, &mut t.text);
    let solo = t.studio.solo.clone();
    assert_eq!(solo.len(), 1);
    t.wait(4_096);
    let song = t.studio.song().clone();
    t.howl();
    t.shortcut('.');
    t.wait(4_096);
    assert!(*t.studio.song() == song);
    assert_eq!(t.studio.solo, solo);
    // So what Undo takes back is what came before.
    let is_muted = |t: &Test| t.studio.song().tracks().next().unwrap().1.info().muted;
    assert!(is_muted(&t));
    t.undo();
    assert!(!is_muted(&t));
}

#[test]
fn a_recording_ends_and_keeps_its_notes() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(1_000);
    t.play('a');
    t.wait(12_000);
    t.shortcut('.');
    t.wait(4_096);
    assert!(!t.is_recording() && !t.studio.is_playing());
    assert_eq!(t.all_notes().len(), 1);
    assert_eq!(t.status(), STOPPED);
}

#[test]
fn a_held_letter_is_silent_until_it_is_pressed_again() {
    let mut t = Test::with_keys();
    t.play('a');
    t.wait(4_096);
    assert!(t.listen(1_024) > 0.01);
    t.shortcut('.');
    assert!(t.is_exactly_silent());
    assert!(t.held().is_empty());
    t.lift('a');
    assert!(t.is_exactly_silent());
    t.play('a');
    assert!(t.listen(4_800) > 0.01);
}

#[test]
fn a_sound_or_a_file_that_is_tried_ends_too() {
    let mut t = Test::new();
    let bass = &PRESETS[1];
    let song = t.studio.song().clone();
    let track = Box::new(song.tracks().next().unwrap().1.clone());
    let notes = phrase(Category::Bass);
    let on = PhraseOn::Sound(track);
    t.studio.sound.play_phrase(bass.id, notes, on, &song);
    assert!(t.listen(9_600) > 0.01);
    t.shortcut('.');
    assert_eq!(t.studio.sound.phrase(), None);
    assert!(t.is_exactly_silent());

    let sound = fq_devices::sampler::prepare(48_000, vec![0.5; 96_000], None).unwrap();
    let file = FilePlay {
        sound,
        start: FileStart::Now,
        through: None,
        tune: 0.0,
    };
    t.studio.sound.play_file(file, &song);
    assert!(t.listen(9_600) > 0.1);
    t.shortcut('.');
    assert!(!t.studio.is_previewing());
    assert!(t.is_exactly_silent());
}

#[test]
fn nothing_waits_for_a_device_that_is_still_opening() {
    let mut t = Test::with_notes(&[(60, 0, 6_000)]);
    t.studio.sound.forget_last_use();
    t.studio.update();
    t.set_slow(true);
    t.key(Key::Space);
    t.play('a');
    t.shortcut('.');
    assert!(!t.studio.is_playing());
    t.set_slow(false);
    t.studio.update();
    assert!(t.is_exactly_silent());
    // It still works after that.
    t.key(Key::Space);
    t.studio.update();
    assert!(t.listen(4_800) > 0.01);
}

#[test]
fn holding_it_down_does_it_once() {
    let mut t = Test::howling();
    t.howl();
    let hold = |repeat| Event::KeyDown {
        key: Key::Character('.'),
        modifiers: COMMAND,
        repeat,
    };
    t.send(hold(false));
    t.studio.toggle_playing();
    t.send(hold(true));
    assert!(t.studio.is_playing());
}
