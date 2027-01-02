//! Rubbing out notes while the loop plays.

use fq_devices::drum_kit::PLACES;
use fq_platform::midi::{MidiEvent, MidiInput, MidiMessage, MidiNews, MidiSource, MidiSourceId};

use super::{
    live_tests::{LOOP, STEP},
    tests::{FakeMidi, Test},
    *,
};

const SNARE: u8 = 48;
const OTHER: u8 = 50;

impl Test {
    /// A loop of two bars with a hit of one pitch on every fourth step, and of another
    /// between them. `a` plays the first of the two.
    fn with_a_beat() -> Self {
        let mut t = Self::with_keys();
        for step in (0..32).step_by(4) {
            t.click(SNARE, step);
            t.click(OTHER, step + 2);
            // The app's sound goes on between clicks, and takes what each one played.
            t.listen(64);
        }
        t.rest();
        t
    }

    fn press_rub(&mut self) {
        let id = self.studio.ids.rub;
        self.click_on(id);
    }

    fn steps_of(&self, pitch: u8) -> Vec<i64> {
        let mut steps: Vec<_> = self
            .notes()
            .into_iter()
            .filter(|note| note.0 == pitch)
            .map(|note| note.1)
            .collect();
        steps.sort_unstable();
        steps
    }

    fn start_rubbing(&mut self) {
        self.studio.toggle_playing();
        self.wait(STEP / 2);
        self.press_rub();
        assert!(self.studio.is_rubbing());
    }
}

fn every_fourth(from: i64, to: i64) -> Vec<i64> {
    (from..to).step_by(4).collect()
}

#[test]
fn holding_a_key_for_one_loop_removes_every_note_of_its_pitch_and_undo_brings_them_back() {
    let mut t = Test::with_a_beat();
    let before = t.notes();
    t.start_rubbing();
    t.play('a');
    t.wait(LOOP);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.steps_of(SNARE), Vec::<i64>::new());
    assert_eq!(t.steps_of(OTHER), every_fourth(2, 32));
    t.undo();
    assert_eq!(t.notes(), before, "one step takes all of it back");
}

#[test]
fn only_the_notes_that_start_while_the_key_is_held_go() {
    let mut t = Test::with_a_beat();
    t.start_rubbing();
    // Half a step in, until half a step into the second bar.
    t.play('a');
    t.wait(16 * STEP);
    t.lift('a');
    t.wait(8 * STEP);
    // The first hit had passed before the key went down.
    let mut left = vec![0];
    left.extend(every_fourth(20, 32));
    assert_eq!(t.steps_of(SNARE), left);
    assert_eq!(t.steps_of(OTHER).len(), 8);
}

#[test]
fn notes_go_as_the_playhead_passes_them() {
    let mut t = Test::with_a_beat();
    t.start_rubbing();
    t.play('a');
    t.wait(10 * STEP);
    assert_eq!(
        t.steps_of(SNARE).len(),
        8 - 2,
        "the hits on steps 4 and 8 have gone"
    );
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.steps_of(SNARE).len(), 6);
}

#[test]
fn the_key_makes_no_sound_and_nor_do_the_notes_that_it_removes() {
    let mut t = Test::with_keys();
    for step in [16, 20] {
        t.click(SNARE, step);
    }
    t.rest();
    t.start_rubbing();
    // Until the sound of the clicks has died away.
    t.wait(11 * STEP);
    t.play('a');
    // Past both notes, and nothing is heard, from the key or from the song.
    assert_eq!(t.listen(10 * STEP), 0.0);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.notes(), Vec::new());
}

#[test]
fn a_midi_keyboard_rubs_out_too() {
    let mut t = Test::with_a_beat();
    t.start_rubbing();
    let mut input = FakeMidi::default();
    let receive = t.studio.take_midi_receiver().expect("the first time");
    input.start(receive).unwrap();
    t.studio.midi_started(Ok(Box::new(input.clone())));
    let source = MidiSourceId(1);
    input.report(MidiNews::Connected(MidiSource {
        id: source,
        name: "Pads".into(),
    }));
    t.studio.update();
    let send = |t: &mut Test, message| {
        input.send(MidiEvent {
            source,
            time_nanos: fq_platform::clock::now_nanos(),
            message,
        });
        t.studio.update();
    };
    let on = MidiMessage::NoteOn {
        channel: 0,
        note: SNARE,
        velocity: 100,
    };
    send(&mut t, on);
    t.wait(LOOP);
    let off = MidiMessage::NoteOff {
        channel: 0,
        note: SNARE,
    };
    send(&mut t, off);
    t.wait(STEP);
    assert_eq!(t.steps_of(SNARE), Vec::<i64>::new());
    assert_eq!(t.steps_of(OTHER).len(), 8);
}

#[test]
fn each_key_held_is_a_step_of_its_own_even_when_two_are_down_at_once() {
    let mut t = Test::with_a_beat();
    let before = t.notes();
    t.start_rubbing();
    t.play('a');
    // `d` is the other pitch.
    t.play('s');
    t.wait(LOOP);
    t.lift('s');
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.notes(), Vec::new());
    t.undo();
    assert_ne!(t.notes(), before);
    assert_eq!(t.notes().len(), 8);
    t.undo();
    assert_eq!(t.notes(), before);
}

#[test]
fn nothing_changes_while_the_song_is_stopped() {
    let mut t = Test::with_a_beat();
    let before = t.notes();
    t.press_rub();
    assert!(
        !t.studio.is_rubbing(),
        "the button is faint while the song is stopped"
    );
    t.tap('a');
    assert_eq!(t.notes(), before);
}

#[test]
fn stop_and_a_second_press_turn_it_off_and_so_does_record() {
    let mut t = Test::with_a_beat();
    t.start_rubbing();
    t.press_rub();
    assert!(!t.studio.is_rubbing());
    t.press_rub();
    t.studio.toggle_playing();
    t.studio.update();
    assert!(!t.studio.is_rubbing());
    t.start_rubbing();
    t.shortcut('r');
    assert!(!t.studio.is_rubbing() && t.is_recording());
    t.press_rub();
    assert!(t.studio.is_rubbing() && !t.is_recording());
}

#[test]
fn the_keyboard_presses_the_button() {
    let mut t = Test::with_a_beat();
    t.studio.toggle_playing();
    t.wait(STEP);
    t.rest();
    t.focus(t.studio.ids.rub);
    t.key(Key::Enter);
    assert!(t.studio.is_rubbing());
}

#[test]
fn what_is_rubbed_out_is_not_kept() {
    let mut t = Test::with_a_beat();
    t.start_rubbing();
    t.tap('a');
    assert!(!t.studio.live.can_keep());
}

#[test]
fn holding_the_pointer_on_a_drum_pad_rubs_out_that_drum() {
    const KICK: u8 = 36;
    const SNARE_DRUM: u8 = 38;
    let mut t = Test::with_drums();
    for step in [4, 12] {
        t.put(SNARE_DRUM, step * TICKS_PER_SIXTEENTH, TICKS_PER_SIXTEENTH);
        t.put(KICK, step * TICKS_PER_SIXTEENTH, TICKS_PER_SIXTEENTH);
    }
    t.show_sound_tab();
    t.start_rubbing();
    let pads = t.studio.sound_panel.pads().to_vec();
    let snare = pads[PLACES
        .iter()
        .position(|place| place.pitch == SNARE_DRUM)
        .unwrap()];
    let point = t.middle(snare);
    t.down(point);
    t.wait(LOOP);
    // They go while the pad is still held.
    assert_eq!(t.notes().len(), 2);
    t.send(Event::PointerUp { point });
    t.wait(STEP);
    let mut left: Vec<_> = t.notes().into_iter().map(|note| note.0).collect();
    left.sort_unstable();
    assert_eq!(left, [KICK, KICK]);
}

#[test]
fn in_the_smallest_window_the_menu_beside_record_has_rub_out() {
    let mut t = Test::with_a_beat();
    t.resize((640.0, 420.0));
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.resize((640.0, 420.0));
    assert!(!t.is_visible(t.studio.ids.rub));
    t.studio.toggle_playing();
    t.wait(STEP);
    t.focus(t.studio.ids.record_menu);
    // It comes after the lengths, and the speeds come after it.
    let keys = [Key::Enter, Key::Home, Key::Down, Key::Down, Key::Down];
    for key in keys.into_iter().chain([Key::Down, Key::Down, Key::Enter]) {
        t.key(key);
    }
    assert!(t.studio.is_rubbing());
}

#[test]
fn an_on_screen_key_rubs_out_too() {
    let mut t = Test::with_a_beat();
    let before = t.notes().len();
    t.start_rubbing();
    assert_eq!(t.studio.shows_rubbing, (true, true), "the button is lit");
    let point = t.white_key(0);
    t.down(point);
    t.wait(LOOP);
    t.send(Event::PointerUp { point });
    t.wait(STEP);
    assert_eq!(t.notes().len(), before / 2);
}

#[test]
fn a_sampler_pad_rubs_out_and_makes_no_sound() {
    const KICK: u8 = 36;
    const SNARE_DRUM: u8 = 38;
    let mut t = pad_tests::rack();
    t.start_rubbing();
    let point = t.middle(t.pad(SNARE_DRUM));
    t.down(point);
    assert_eq!(t.listen(STEP), 0.0, "the pad is silent");
    t.send(Event::PointerUp { point });
    for step in [4, 12] {
        t.put(SNARE_DRUM, step * TICKS_PER_SIXTEENTH, TICKS_PER_SIXTEENTH);
        t.put(KICK, step * TICKS_PER_SIXTEENTH, TICKS_PER_SIXTEENTH);
    }
    t.down(point);
    t.wait(LOOP);
    let left: Vec<_> = t.notes().into_iter().map(|note| note.0).collect();
    assert_eq!(left, [KICK, KICK]);
    t.send(Event::PointerUp { point });
}

#[test]
fn what_the_playhead_jumps_over_is_kept() {
    let mut t = Test::with_a_beat();
    let before = t.notes().len();
    t.start_rubbing();
    t.play('a');
    t.wait(5 * STEP);
    t.studio.move_cursor(24 * TICKS_PER_SIXTEENTH);
    t.wait(STEP);
    t.lift('a');
    t.wait(STEP);
    // Only the one at the fifth step, which it had passed.
    assert_eq!(t.notes().len(), before - 1);
}

#[test]
fn a_note_held_in_the_view_is_heard_while_rubbing_out() {
    let mut t = Test::with_keys();
    t.click(60, 16);
    t.rest();
    t.start_rubbing();
    let cell = t.cell(60, 16);
    let point = [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0];
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    assert!(t.listen(STEP) > 0.01);
    t.send(Event::PointerUp { point });
}
