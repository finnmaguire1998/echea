//! Choosing speakers and headphones, and plugging them in and out.

use fq_platform::audio::{AudioEvent, RateChange};
use fq_platform::outputs::{OutputDevice, OutputId, OutputList};
use fq_ui::menu::MenuButton;

use super::file_tests::Folder;
use super::tests::Test;
use super::*;

const SPEAKERS: &str = "MacBook Pro Speakers";
const PHONES: &str = "External Headphones";

/// Places in the list.
const SAME: usize = 0;
const PHONES_ITEM: usize = 2;
/// The settings for how steady the sound is follow the outputs.
const SETTINGS: usize = crate::steadiness::SIZES.len();

fn id(name: &str) -> OutputId {
    OutputId(format!("{name} id"))
}

/// The first is the Mac's own choice.
fn list(names: &[&str]) -> OutputList {
    let device = |name: &&str| OutputDevice {
        id: id(name),
        name: (*name).into(),
    };
    OutputList {
        devices: names.iter().map(device).collect(),
        default: names.first().map(|name| id(name)),
    }
}

fn both() -> OutputList {
    list(&[SPEAKERS, PHONES])
}

impl Test {
    fn plug(&mut self, list: OutputList) {
        self.studio.outputs_changed(list);
        self.studio.layout(self.size, &mut self.text);
    }

    fn button(&self) -> &MenuButton {
        let id = self.studio.ids.output;
        self.studio.tree.get(id).expect("this is a menu button")
    }

    /// What the button says.
    fn output(&self) -> &str {
        self.button().face().expect("it always says something")
    }

    /// Opens the list and clicks a place in it, with the keyboard.
    fn choose_output(&mut self, item: usize) {
        self.click_on(self.studio.ids.output);
        self.key(Key::Home);
        for _ in 0..item {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }

    /// The outputs that the device was told to use, in order.
    fn asked_for(&self) -> Vec<Option<OutputId>> {
        self.device.0.borrow().chosen.clone()
    }

    fn last_asked_for(&self) -> Option<OutputId> {
        self.asked_for().pop().expect("it was told")
    }

    fn starts(&self) -> usize {
        self.device.0.borrow().starts.len()
    }

    pub(super) fn report(&mut self, event: AudioEvent) {
        self.device.0.borrow_mut().events.push_back(event);
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Plays for a moment, so that the song is somewhere.
    fn play_a_while(&mut self) {
        self.studio.toggle_playing();
        self.listen(9_600);
        self.studio.update();
    }
}

/// Both plugged in, with the headphones chosen.
fn with_phones() -> Test {
    let mut t = Test::new();
    t.plug(both());
    t.choose_output(PHONES_ITEM);
    t
}

const GONE_PLAYING: &str =
    "External Headphones was disconnected. Press Play to use another output.";
const GONE: &str = "External Headphones was disconnected. Sound plays on the Mac’s output for now.";
const AWAY: &str = "External Headphones is not connected. Sound plays on the Mac’s output for now.";
const BACK: &str = "Sound plays on External Headphones again.";

#[test]
fn the_button_shows_the_output_in_use() {
    let mut t = Test::new();
    assert_eq!(t.output(), "Sound output");
    t.plug(both());
    assert_eq!(t.output(), SPEAKERS);
    t.plug(OutputList::default());
    assert_eq!(t.output(), "No output");
}

#[test]
fn choosing_an_output_while_playing_plays_on() {
    let mut t = Test::new();
    t.plug(both());
    t.play_a_while();
    let (place, starts) = (t.studio.sound.position(), t.starts());
    t.choose_output(PHONES_ITEM);
    assert_eq!(t.output(), PHONES);
    assert_eq!(t.last_asked_for(), Some(id(PHONES)));
    assert!(t.studio.is_playing());
    assert_eq!((t.studio.sound.position(), t.starts()), (place, starts));
    t.choose_output(SAME);
    assert_eq!((t.output(), t.last_asked_for()), (SPEAKERS, None));
    assert!(t.studio.is_playing());
}

#[test]
fn the_choice_is_there_the_next_time() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.plug(both());
    t.choose_output(PHONES_ITEM);
    drop(t);
    let mut t = folder.launch();
    assert_eq!(t.asked_for(), [Some(id(PHONES))], "before anything plays");
    t.plug(both());
    assert_eq!(t.output(), PHONES);
}

#[test]
fn unplugging_the_output_in_use_stops_the_song() {
    for item in [PHONES_ITEM, SAME] {
        let mut t = Test::new();
        t.plug(list(&[PHONES, SPEAKERS]));
        t.choose_output(if item == SAME { SAME } else { 1 });
        t.play_a_while();
        t.plug(list(&[SPEAKERS]));
        assert!(!t.studio.is_playing(), "{item}");
        assert_eq!(t.status(), GONE_PLAYING);
        assert_eq!(t.output(), SPEAKERS);
    }
}

#[test]
fn what_was_recorded_is_kept_when_its_output_is_unplugged() {
    let mut t = with_phones();
    t.command_shift_k();
    t.studio.toggle_recording();
    t.wait(4_096);
    t.tap('a');
    // This one is still held.
    t.play('s');
    t.wait(4_096);
    t.plug(list(&[SPEAKERS]));
    assert!(!t.studio.is_playing() && !t.is_recording());
    // The engine says where the held note ended with its next block.
    t.wait(4_096);
    assert_eq!(t.all_notes().len(), 2);
}

#[test]
fn unplugging_stops_the_song_once() {
    // A second stop would start it again.
    for stream_first in [false, true] {
        let mut t = with_phones();
        t.play_a_while();
        if stream_first {
            t.report(AudioEvent::OutputMissing(id(PHONES)));
            assert!(!t.studio.is_playing());
            t.plug(list(&[SPEAKERS]));
        } else {
            t.plug(list(&[SPEAKERS]));
            t.report(AudioEvent::OutputMissing(id(PHONES)));
        }
        assert!(!t.studio.is_playing(), "{stream_first}");
        assert_eq!(t.status(), GONE_PLAYING);
    }
}

#[test]
fn another_mac_output_does_not_stop_the_song() {
    let mut t = Test::new();
    t.plug(both());
    t.play_a_while();
    let mut moved = both();
    moved.default = Some(id(PHONES));
    t.plug(moved);
    assert!(t.studio.is_playing());
    assert_eq!(t.output(), PHONES);
}

#[test]
fn an_empty_list_does_not_stop_the_song() {
    let mut t = with_phones();
    t.play_a_while();
    t.plug(OutputList::default());
    assert!(t.studio.is_playing());
    t.plug(both());
    assert!(t.studio.is_playing());
    assert_eq!(t.output(), PHONES);
}

/// The headphones were chosen, have gone and are back, and something is going on.
fn returns_while(start: impl Fn(&mut Test), stop: impl Fn(&mut Test)) {
    let mut t = with_phones();
    t.command_shift_k();
    t.plug(list(&[SPEAKERS]));
    start(&mut t);
    let asked = t.asked_for().len();
    t.plug(both());
    assert_eq!((t.output(), t.asked_for().len()), (SPEAKERS, asked));
    stop(&mut t);
    assert_eq!((t.output(), t.last_asked_for()), (PHONES, Some(id(PHONES))));
    assert_eq!(t.asked_for().len(), asked + 1);
    assert_eq!(t.status(), BACK);
}

#[test]
fn a_chosen_output_that_returns_waits_for_stop() {
    returns_while(
        |t| t.studio.toggle_playing(),
        |t| {
            t.studio.toggle_playing();
            t.studio.refresh();
        },
    );
}

#[test]
fn a_chosen_output_that_returns_waits_for_a_held_note() {
    returns_while(
        |t| t.play('a'),
        |t| {
            t.lift('a');
            t.studio.update();
        },
    );
}

#[test]
fn a_chosen_output_that_returns_waits_for_recording_to_end() {
    returns_while(
        |t| t.studio.toggle_recording(),
        |t| {
            t.studio.toggle_playing();
            t.studio.update();
        },
    );
}

#[test]
fn a_chosen_output_that_returns_is_used_by_the_next_play() {
    let mut t = with_phones();
    // News only comes while the device is open.
    t.play_a_while();
    t.studio.toggle_playing();
    t.studio.refresh();
    // The list still has it, but the stream could not use it.
    t.report(AudioEvent::OutputMissing(id(PHONES)));
    assert_eq!((t.output(), t.status()), (SPEAKERS, GONE));
    let asked = t.asked_for().len();
    t.studio.update();
    assert_eq!(t.asked_for().len(), asked, "nothing has changed");
    t.studio.toggle_playing();
    assert_eq!(t.asked_for().len(), asked + 1);
    t.studio.refresh();
    assert_eq!(t.output(), PHONES);
}

#[test]
fn an_output_that_is_away_when_the_app_starts_is_said_to_be() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.plug(both());
    t.choose_output(PHONES_ITEM);
    drop(t);
    let mut t = folder.launch();
    t.plug(list(&[SPEAKERS]));
    assert_eq!((t.output(), t.status()), (SPEAKERS, AWAY));
}

#[test]
fn a_message_goes_after_ten_seconds() {
    let mut t = with_phones();
    t.plug(list(&[SPEAKERS]));
    assert_eq!(t.status(), GONE);
    let Wake::After(time) = t.studio.wake() else {
        panic!("it has to be taken down");
    };
    assert!(time <= Duration::from_secs(10));
    t.studio.outputs.finish_message();
    t.studio.update();
    assert_ne!(t.status(), GONE);
}

#[test]
fn an_output_that_does_not_work_is_said_to_be_one() {
    let mut t = with_phones();
    t.play_a_while();
    t.report(AudioEvent::DeviceLost);
    let cannot = "External Headphones cannot be used right now. Trying again, or choose another.";
    assert_eq!(t.status(), cannot);
    // Choosing another may solve it.
    t.choose_output(SAME);
    assert_ne!(t.status(), cannot);
    t.report(AudioEvent::DeviceLost);
    t.plug(OutputList::default());
    assert_eq!(
        t.status(),
        "The sound device was disconnected. Sound returns when you connect one."
    );
}

#[test]
fn news_of_outputs_comes_before_news_of_sample_rates() {
    let mut t = with_phones();
    t.play_a_while();
    let change = RateChange {
        from: 44_100,
        to: 48_000,
    };
    t.report(AudioEvent::DeviceRateSet(change));
    assert_eq!(t.status(), crate::sound::rate_message(change));
    t.plug(list(&[SPEAKERS]));
    assert_eq!(t.status(), GONE_PLAYING);
}

#[test]
fn an_open_list_follows_what_is_plugged_in() {
    let mut t = Test::new();
    t.plug(list(&[SPEAKERS]));
    t.click_on(t.studio.ids.output);
    assert!(t.button().is_open());
    assert_eq!(t.button().items().len(), 2 + SETTINGS);
    t.plug(both());
    assert!(t.button().is_open(), "it stays open");
    assert_eq!(t.button().items().len(), 3 + SETTINGS);
    assert_eq!(t.button().chosen(), Some(SAME));
}

#[test]
fn choosing_an_output_is_not_an_edit() {
    let mut t = Test::new();
    let title = t.studio.title();
    t.plug(both());
    // With the pointer, as most people would. The headphones are the third row.
    t.click_on(t.studio.ids.output);
    let (_, list) = t.studio.tree.popup().expect("the list is open");
    // Two rows of 26 points and a line of 9 are above it, inside a margin of 4.
    let row = [
        list.x + list.w / 2.0,
        list.y + 4.0 + 2.0 * 26.0 + 9.0 + 13.0,
    ];
    t.drag(row, row);
    assert_eq!(t.output(), PHONES);
    assert_eq!(t.studio.title(), title);
    assert!(!t.undo(), "there is nothing to undo");
    // Space plays, and does not open the list again.
    t.key(Key::Space);
    assert!(t.studio.is_playing() && !t.button().is_open());
}

#[test]
fn the_output_is_chosen_with_the_keyboard_alone() {
    let mut t = Test::new();
    t.plug(both());
    for _ in 0..200 {
        if t.focused() == Some(t.studio.ids.output) {
            break;
        }
        t.key(Key::Tab);
    }
    assert_eq!(t.focused(), Some(t.studio.ids.output), "Tab reaches it");
    for open in [Key::Enter, Key::Space, Key::Down, Key::Up] {
        t.key(open);
        assert!(t.button().is_open(), "{open:?}");
        t.key(Key::Escape);
    }
    t.key(Key::Enter);
    t.key(Key::Home);
    for _ in 0..PHONES_ITEM {
        t.key(Key::Down);
    }
    t.key(Key::Enter);
    assert_eq!(t.output(), PHONES);
}
