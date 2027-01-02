//! Copying, pasting and scrolling the values of dials and sliders.

use std::time::{Duration, Instant};

use fq_model::ControlId;
use fq_ui::{
    tree::{Modifiers, WidgetId},
    wheel::{ScrollKind, ScrollSource},
};

use super::{context_tests::names, tests::Test, *};
use crate::knobs::Target;

const CUTOFF_NUMBER: u32 = fq_devices::controls::CUTOFF.0;

fn cutoff() -> Target {
    Target::Instrument {
        kind: fq_devices::synth::ID.into(),
        control: CUTOFF_NUMBER,
    }
}

impl Test {
    /// A song with its synth chosen and the Sound tab showing.
    fn at_the_synth() -> Self {
        let mut t = Self::new();
        t.studio.pretend_time = Some(Instant::now());
        t.studio.run(ActionId::ShowSound, false, &mut t.text);
        for place in 0..t.studio.song().tracks().count() {
            t.studio.choose_knob_track(place);
            if t.studio.sound_panel.is_synth() {
                break;
            }
        }
        assert!(t.studio.sound_panel.is_synth(), "the song has a synth");
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t
    }

    fn control(&mut self, target: &Target) -> WidgetId {
        self.studio.knob_control(target).expect("it is there")
    }

    fn middle_of(&mut self, target: &Target) -> [f32; 2] {
        let id = self.control(target);
        self.reach(id);
        let rect = self.studio.tree.rect(id);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    fn number(&mut self, target: &Target) -> f64 {
        let id = self.control(target);
        self.studio.tree.turn(id).expect("it turns").number()
    }

    fn cutoff_in_song(&self) -> Option<f32> {
        let song = self.studio.song();
        let track = song.track(self.studio.tracks.chosen).unwrap();
        track.instrument().1.control(ControlId(CUTOFF_NUMBER))
    }

    /// Clicks a dial, which gives it the keyboard and changes nothing.
    fn choose_dial(&mut self, target: &Target) {
        let point = self.middle_of(target);
        self.drag(point, point);
    }

    fn command_key(&mut self, letter: char) {
        self.send(Event::KeyDown {
            key: Key::Character(letter),
            modifiers: Modifiers {
                command: true,
                ..Modifiers::default()
            },
            repeat: false,
        });
    }

    fn copied(&mut self) -> String {
        self.studio.clipboard.read().unwrap().unwrap_or_default()
    }

    fn put_on_clipboard(&mut self, text: &str) {
        self.studio.clipboard.write(text).unwrap();
    }

    fn wait_ms(&mut self, millis: u64) {
        let now = self.studio.pretend_time.expect("time is pretended");
        self.studio.pretend_time = Some(now + Duration::from_millis(millis));
    }

    /// Rests the pointer on a control, and scrolls this far up with a wheel or fingers.
    fn rest_over(&mut self, target: &Target) -> [f32; 2] {
        let point = self.middle_of(target);
        self.send(Event::PointerMove { point });
        self.wait_ms(400);
        point
    }

    fn scroll_up(&mut self, point: [f32; 2], distance: f32) {
        self.send(Event::Scroll {
            point,
            delta: [0.0, distance],
        });
    }
}

#[test]
fn command_c_and_v_copy_the_exact_value_to_another_dial() {
    let mut t = Test::at_the_synth();
    t.choose_dial(&cutoff());
    t.put_on_clipboard("850.25 Hz");
    t.command_key('v');
    assert_eq!(t.cutoff_in_song(), Some(850.25));
    t.put_on_clipboard("");
    t.command_key('c');
    assert_eq!(t.copied(), "850.25 Hz");
    assert_eq!(t.status(), "850 Hz copied.");
    t.undo();
    assert_eq!(t.cutoff_in_song(), None, "one step to undo");
}

#[test]
fn a_value_beyond_a_dial_goes_to_the_nearest_end_and_says_so() {
    let mut t = Test::at_the_synth();
    t.choose_dial(&cutoff());
    t.put_on_clipboard("90 kHz");
    t.command_key('v');
    let id = t.control(&cutoff());
    let highest = t.studio.tree.turn(id).unwrap().ends().1;
    assert_eq!(t.number(&cutoff()), highest);
    assert!(
        t.status().starts_with("That is beyond this dial"),
        "{}",
        t.status()
    );
}

#[test]
fn another_unit_is_not_pasted() {
    let mut t = Test::at_the_synth();
    t.choose_dial(&cutoff());
    t.put_on_clipboard("-6 dB");
    t.command_key('v');
    assert_eq!(t.cutoff_in_song(), None);
    assert_eq!(t.status(), "This dial is in hertz.");
}

#[test]
fn the_menu_of_a_dial_copies_pastes_and_puts_back() {
    let mut t = Test::at_the_synth();
    let point = t.middle_of(&cutoff());
    t.put_on_clipboard("500");
    t.secondary(point);
    assert_eq!(t.cutoff_in_song(), None, "a right click changes nothing");
    assert_eq!(
        names(&t),
        [
            "Copy",
            "Paste",
            "Back to the usual value",
            "-",
            "Connect a knob",
            "(Disconnect knob)"
        ]
    );
    t.choose_context("Paste");
    assert_eq!(t.cutoff_in_song(), Some(500.0));
    t.secondary(point);
    t.choose_context("Back to the usual value");
    assert_eq!(t.cutoff_in_song(), None);
    t.undo();
    assert_eq!(t.cutoff_in_song(), Some(500.0));
    t.secondary(point);
    t.choose_context("Copy");
    assert_eq!(t.copied(), "500 Hz");
}

#[test]
fn paste_is_faint_for_another_unit_and_the_menu_says_why() {
    let mut t = Test::at_the_synth();
    let point = t.middle_of(&cutoff());
    t.put_on_clipboard("-6 dB");
    t.secondary(point);
    assert_eq!(
        names(&t)[..3],
        ["Copy", "(Paste)", "(This dial is in hertz)"]
    );
}

#[test]
fn a_mixer_volume_and_pan_copy_and_paste() {
    let mut t = Test::at_the_synth();
    t.studio.run(ActionId::ShowMixer, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.choose_dial(&Target::TrackPan);
    t.put_on_clipboard("Left 30");
    t.command_key('v');
    let chosen = t.studio.tracks.chosen;
    let pan = t.studio.song().track(chosen).unwrap().info().pan;
    assert_eq!(pan, -0.3);
    t.command_key('c');
    assert_eq!(t.copied(), "Left 30");
    t.choose_dial(&Target::TrackVolume);
    t.put_on_clipboard("-6.5 dB");
    t.command_key('v');
    let volume = t.studio.song().track(chosen).unwrap().info().volume_db;
    assert_eq!(volume, -6.5);
    t.command_key('c');
    assert_eq!(t.copied(), "-6.5 dB");
}

#[test]
fn scrolling_turns_a_dial_and_scrolling_again_soon_is_the_same_step() {
    let mut t = Test::at_the_synth();
    let point = t.rest_over(&cutoff());
    let before = t.number(&cutoff());
    t.scroll_up(point, -30.0);
    let first = t.cutoff_in_song().expect("it turned");
    assert!(f64::from(first) < before);
    t.wait_ms(600);
    t.scroll_up(point, -30.0);
    assert!(t.cutoff_in_song().unwrap() < first);
    t.undo();
    assert_eq!(t.cutoff_in_song(), None, "one step to undo");
    let point = t.rest_over(&cutoff());
    t.scroll_up(point, -30.0);
    let first = t.cutoff_in_song();
    t.wait_ms(1_500);
    t.scroll_up(point, -30.0);
    t.undo();
    assert_eq!(t.cutoff_in_song(), first, "two steps after a second");
}

#[test]
fn scrolling_turns_the_volume_of_the_mixer_and_the_tempo() {
    let mut t = Test::at_the_synth();
    t.studio.set_scroll_source(ScrollSource {
        kind: ScrollKind::Wheel,
        natural: true,
        fine: false,
    });
    let tempo = t.studio.tree.rect(t.studio.ids.tempo);
    let point = [tempo.x + tempo.w / 2.0, tempo.y + tempo.h / 2.0];
    t.send(Event::PointerMove { point });
    t.wait_ms(400);
    let before = t.studio.song().tempo().bpm();
    t.scroll_up(point, 26.0);
    t.scroll_up(point, 26.0);
    assert_eq!(t.studio.song().tempo().bpm(), before + 2.0);
    t.undo();
    assert_eq!(t.studio.song().tempo().bpm(), before);
    t.studio.run(ActionId::ShowMixer, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let point = t.rest_over(&Target::MainVolume);
    t.scroll_up(point, -26.0);
    assert_eq!(t.studio.song().main_volume_db(), -0.5);
}

#[test]
fn the_view_menu_switches_scrolling_off() {
    let mut t = Test::at_the_synth();
    t.studio.run(ActionId::ScrollTurnsDials, false, &mut t.text);
    let point = t.rest_over(&cutoff());
    t.scroll_up(point, -30.0);
    assert_eq!(t.cutoff_in_song(), None);
    t.studio.run(ActionId::ScrollTurnsDials, false, &mut t.text);
    let point = t.rest_over(&cutoff());
    t.scroll_up(point, -30.0);
    assert!(t.cutoff_in_song().is_some());
}

#[test]
fn a_pad_dial_says_that_scrolling_turns_it_and_saves_no_sound_for_later() {
    let mut t = Test::new();
    t.studio.pretend_time = Some(Instant::now());
    t.resize((1600.0, 900.0));
    t.add_with(1);
    t.show_sound_tab();
    // The kick, on the first pad.
    t.tap_pad(36);
    for target in [Target::PadVolume, Target::PadPan] {
        let point = t.rest_over(&target);
        t.studio
            .tree
            .update_help(Instant::now() + Duration::from_secs(2));
        t.studio.layout(t.size, &mut t.text);
        let help = t.studio.tree.help_text().expect("it has help");
        assert!(help.contains("Scroll to turn it."), "{help}");
        let before = t.number(&target);
        t.scroll_up(point, -30.0);
        assert!(t.number(&target) < before);
        assert!(!t.studio.pad_turned);
    }
}
