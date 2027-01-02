//! Choosing how steady the sound is, and being told when it breaks up.

use std::time::Duration;

use fq_platform::audio::{AudioEvent, StreamConfig};
use fq_platform::outputs::{OutputDevice, OutputId, OutputList};
use fq_ui::menu::MenuButton;
use winit::keyboard::KeyCode;

use super::file_tests::Folder;
use super::live::KeyChange;
use super::tests::Test;
use super::*;
use crate::keys::Letter;
use crate::steadiness::BROKE_UP;

/// Places in the list, which has the Mac's own choice and one speaker before these.
const QUICKEST: usize = 2;
const NORMAL: usize = 3;
const STEADIEST: usize = 5;

impl Test {
    fn with_speaker(folder: Option<&Path>) -> Self {
        let mut t = Self::with_folder(folder);
        let id = OutputId("Speakers id".into());
        t.studio.outputs_changed(OutputList {
            devices: vec![OutputDevice {
                id: id.clone(),
                name: "Speakers".into(),
            }],
            default: Some(id),
        });
        t.studio.layout(t.size, &mut t.text);
        t
    }

    fn sizes(&self) -> Vec<(String, bool)> {
        let id = self.studio.ids.output;
        let button: &MenuButton = self.studio.tree.get(id).expect("this is a menu button");
        let items = button.items()[QUICKEST..].iter();
        items
            .map(|item| (item.label().to_owned(), item.is_ticked()))
            .collect()
    }

    fn ticked_size(&self) -> String {
        let mut ticked = self.sizes().into_iter().filter(|(_, ticked)| *ticked);
        let (label, _) = ticked.next().expect("one is ticked");
        assert!(ticked.next().is_none(), "only one is ticked");
        label
    }

    /// Opens the list and presses Enter on a place in it.
    fn choose_setting(&mut self, item: usize) {
        self.click_on(self.studio.ids.output);
        self.key(Key::Home);
        for _ in 0..item {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }

    fn asked_sizes(&self) -> Vec<u32> {
        let device = self.device.0.borrow();
        device.starts.iter().map(|c| c.buffer_frames).collect()
    }

    /// The output counts one more gap, and the studio looks.
    fn gap(&mut self) {
        self.device.0.borrow_mut().stats.skipped_samples += 256;
        self.studio.update();
        self.studio
            .sound
            .gaps()
            .pretend_later(Duration::from_secs(1));
    }

    /// Plays, once the device is past its first moments.
    fn play_steadily(&mut self) {
        self.studio.toggle_playing();
        self.studio.update();
        self.studio.sound.gaps().finish_settling();
    }
}

#[test]
fn the_list_offers_four_settings_and_ticks_the_usual_one() {
    let t = Test::with_speaker(None);
    assert_eq!(t.sizes().len(), 4);
    assert_eq!(t.ticked_size(), "Normal (256), 5.3 ms delay");
}

#[test]
fn repeated_gaps_are_explained_and_one_alone_is_not() {
    let mut t = Test::with_speaker(None);
    t.play_steadily();
    t.gap();
    assert!(!t.status().contains(BROKE_UP), "{}", t.status());
    t.gap();
    t.gap();
    assert_eq!(t.status(), BROKE_UP);
    // It goes, and does not come back.
    t.studio.sound.finish_notice();
    t.studio.update();
    for _ in 0..6 {
        t.gap();
    }
    assert_ne!(t.status(), BROKE_UP);
}

#[test]
fn there_is_no_advice_when_nothing_is_steadier() {
    let mut t = Test::with_speaker(None);
    t.choose_setting(STEADIEST);
    t.play_steadily();
    for _ in 0..4 {
        t.gap();
    }
    assert_ne!(t.status(), BROKE_UP);
}

#[test]
fn choosing_while_the_song_plays_carries_on_from_the_same_place() {
    let mut t = Test::with_speaker(None);
    t.play_steadily();
    t.listen(48_000);
    t.studio.update();
    let place = t.studio.sound.position().unwrap();
    assert!(place > 0);
    t.choose_setting(STEADIEST);
    assert_eq!(t.asked_sizes(), [256, 1024]);
    assert!(t.studio.is_playing());
    t.listen(256);
    let now = t.studio.sound.position().unwrap();
    assert!(
        now > place && now < place + TICKS_PER_QUARTER / 50,
        "{place} then {now}"
    );
    // The same again opens nothing.
    t.choose_setting(STEADIEST);
    assert_eq!(t.asked_sizes(), [256, 1024]);
    assert_eq!(t.ticked_size(), "Steadiest (1024), 21.3 ms delay");
}

#[test]
fn choosing_while_silent_opens_nothing_until_there_is_a_sound() {
    let mut t = Test::with_speaker(None);
    t.choose_setting(QUICKEST);
    assert!(t.asked_sizes().is_empty());
    t.play_steadily();
    assert_eq!(t.asked_sizes(), [128]);
}

#[test]
fn a_held_note_does_not_stick_when_the_setting_changes() {
    let mut t = Test::with_speaker(None);
    t.click(60, 0);
    // A letter goes down, and stays down.
    t.command_shift_k();
    t.send(Event::Text("a".into()));
    t.studio.key_changed(KeyChange {
        letter: Letter::at(KeyCode::KeyA),
        down: true,
        repeat: false,
        modified: false,
    });
    t.studio.update();
    t.studio.sound.gaps().finish_settling();
    let sounds = |t: &mut Test| {
        let (left, _) = t.device.record(96_000);
        left[48_000..].iter().any(|sample| sample.abs() > 1e-3)
    };
    assert!(sounds(&mut t), "the note is held");
    t.choose_setting(STEADIEST);
    let (left, _) = t.device.record(96_000);
    assert!(left[48_000..].iter().all(|sample| sample.abs() < 1e-4));
}

#[test]
fn a_device_that_cannot_use_a_size_shows_the_one_it_uses() {
    let mut t = Test::with_speaker(None);
    t.device.0.borrow_mut().frames = Some(256);
    t.choose_setting(QUICKEST);
    t.play_steadily();
    assert_eq!(t.ticked_size(), "Quickest (128), uses 256: 5.3 ms");
    // A move to a device that can.
    let config = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 128,
    };
    t.device
        .0
        .borrow_mut()
        .events
        .push_back(AudioEvent::DeviceChanged {
            config,
            rate_change: None,
        });
    t.studio.update();
    assert_eq!(t.ticked_size(), "Quickest (128), 2.7 ms delay");
    // Nothing is known about another choice until it has been used.
    t.studio.toggle_playing();
    t.choose_setting(NORMAL);
    assert_eq!(t.ticked_size(), "Normal (256), 5.3 ms delay");
}

#[test]
fn the_choice_is_still_there_after_closing() {
    let folder = Folder::new();
    let here = folder.join("");
    let mut t = Test::with_speaker(Some(&here));
    t.choose_setting(STEADIEST);
    t.studio.sound.shutdown();
    let mut t = Test::with_speaker(Some(&here));
    assert_eq!(t.ticked_size(), "Steadiest (1024), 21.3 ms delay");
    t.play_steadily();
    assert_eq!(t.asked_sizes(), [1024]);
}

#[test]
fn gaps_on_the_steadiest_setting_do_not_use_up_the_message() {
    let mut t = Test::with_speaker(None);
    t.choose_setting(STEADIEST);
    t.play_steadily();
    for _ in 0..4 {
        t.gap();
    }
    t.choose_setting(QUICKEST);
    t.studio.update();
    t.studio.sound.gaps().finish_settling();
    for _ in 0..3 {
        t.gap();
    }
    assert_eq!(t.status(), BROKE_UP);
}

#[test]
fn another_output_chosen_while_closed_forgets_the_size_the_last_one_used() {
    let mut t = Test::with_speaker(None);
    t.device.0.borrow_mut().frames = Some(256);
    t.choose_setting(QUICKEST);
    t.play_steadily();
    t.studio.toggle_playing();
    t.studio.sound.forget_last_use();
    t.studio.update();
    // The speaker, by name.
    t.choose_setting(1);
    t.studio.update();
    assert_eq!(t.ticked_size(), "Quickest (128), 2.7 ms delay");
}

#[test]
fn a_setting_is_chosen_with_the_pointer() {
    let mut t = Test::with_speaker(None);
    t.click_on(t.studio.ids.output);
    let (_, list) = t.studio.tree.popup().expect("the list is open");
    // The last row is 26 points high, inside a margin of 4.
    let row = [list.x + list.w / 2.0, list.y + list.h - 4.0 - 13.0];
    t.drag(row, row);
    assert_eq!(t.ticked_size(), "Steadiest (1024), 21.3 ms delay");
}
