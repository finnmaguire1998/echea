//! The touch of a MIDI keyboard, and its knobs.

use std::time::{Duration, Instant};

use fq_model::{ControlId, TrackId};
use fq_platform::midi::MidiSourceId;

use super::{
    file_tests::Folder,
    live_tests::STEP,
    midi_tests::{Midi, PIANO},
    tests::Test,
    *,
};
use crate::{knobs::Target, touch::Touch};

const KNOB: u8 = 74;

impl Midi {
    fn turn(&mut self, value: u8) {
        self.control_on(PIANO, KNOB, value);
        self.t.studio.update();
    }

    fn run(&mut self, action: ActionId) {
        self.t.studio.run(action, false, &mut self.t.text);
        self.t.studio.refresh();
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    /// Links the knob, which is at `at`, to `target`.
    fn link(&mut self, target: Target, at: u8) {
        self.t.studio.connect_knob(target);
        self.turn(at);
    }

    fn main_volume(&self) -> f32 {
        self.t.studio.song().main_volume_db()
    }

    /// The middle of the control that `target` means.
    fn middle(&mut self, target: &Target) -> [f32; 2] {
        let id = self.t.studio.knob_control(target).expect("it is there");
        let rect = self.t.studio.tree.rect(id);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    fn right_click(&mut self, point: [f32; 2]) {
        self.t.send(Event::SecondaryDown {
            point,
            modifiers: Modifiers::default(),
        });
    }

    fn menu_names(&self) -> Vec<String> {
        let menu = self
            .t
            .studio
            .tree
            .get::<MenuButton>(self.t.studio.ids.context);
        let items = menu.expect("this widget is the menu").items();
        let names = items.iter().filter(|item| !item.is_disabled());
        names.map(|item| item.label().to_owned()).collect()
    }

    fn cutoff(&mut self, track: TrackId) -> f32 {
        let song = self.t.studio.song();
        let sound = song.track(track).unwrap().instrument().1;
        sound.control(ControlId(CUTOFF_NUMBER)).unwrap_or(-1.0)
    }
}

const CUTOFF_NUMBER: u32 = fq_devices::controls::CUTOFF.0;

fn cutoff() -> Target {
    Target::Instrument {
        kind: fq_devices::synth::ID.into(),
        control: CUTOFF_NUMBER,
    }
}

/// The velocities of the notes that are in the first clip.
fn velocities(t: &Test) -> Vec<u8> {
    let song = t.studio.song();
    song.notes().map(|(_, note)| note.velocity).collect()
}

/// Records one note that was hit this hard.
fn record_a_hit(midi: &mut Midi, pitch: u8, velocity: u8) {
    midi.run(ActionId::Record);
    midi.down_on(PIANO, 0, pitch, velocity);
    midi.t.wait(STEP);
    midi.up_on(PIANO, 0, pitch);
    midi.t.wait(STEP);
    midi.run(ActionId::Record);
    midi.t.wait(STEP);
}

#[test]
fn a_recorded_note_has_the_loudness_that_the_touch_gives_it() {
    for touch in Touch::ALL {
        let mut midi = Midi::new();
        let before = velocities(&midi.t);
        midi.run(ActionId::Touch(touch));
        record_a_hit(&mut midi, 40, 30);
        let mut heard = velocities(&midi.t);
        for old in &before {
            let place = heard.iter().position(|v| v == old).unwrap();
            heard.remove(place);
        }
        assert_eq!(heard, [touch.velocity(30)], "{touch:?}");
        assert_eq!(velocities(&midi.t).len(), before.len() + 1);
    }
}

#[test]
fn the_touch_can_change_while_a_key_is_held() {
    let mut midi = Midi::new();
    let before = velocities(&midi.t);
    midi.down_on(PIANO, 0, 40, 30);
    midi.t.wait(STEP);
    midi.run(ActionId::Touch(Touch::Same));
    midi.up_on(PIANO, 0, 40);
    midi.t.wait(STEP);
    assert_eq!(
        velocities(&midi.t),
        before,
        "notes in the song do not change"
    );
    assert!(midi.t.held().is_empty());
}

#[test]
fn the_more_menu_ticks_the_touch_and_it_is_remembered() {
    let folder = Folder::new();
    let ticked = |midi: &Midi| midi.t.studio.from_keyboard.touch();
    let mut midi = Midi::start(folder.start());
    assert_eq!(ticked(&midi), Touch::AsPlayed);
    let menu = midi
        .t
        .studio
        .tree
        .get::<MenuButton>(midi.t.studio.ids.note_menu);
    let names: Vec<&str> = menu.unwrap().items().iter().map(MenuItem::label).collect();
    let touches = Touch::ALL.map(Touch::name);
    assert_eq!(&names[names.len() - 4..], touches);
    let first = names.len() - 4;
    let menu = midi.t.studio.ids.note_menu;
    let chosen = midi.t.studio.meaning(menu, &Action::Chosen(first + 2));
    assert_eq!(chosen, Some(ActionId::Touch(Touch::Heavy)));
    midi.run(ActionId::Touch(Touch::Heavy));
    assert_eq!(ticked(&midi), Touch::Heavy);
    drop(midi);
    let midi = Midi::start(folder.launch());
    assert_eq!(ticked(&midi), Touch::Heavy);
}

#[test]
fn a_knob_is_connected_from_a_dials_menu_and_disconnected_there() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowMixer);
    let main = Target::MainVolume;
    let at = midi.middle(&main);
    midi.right_click(at);
    assert_eq!(midi.menu_names(), ["Type a value…", "Connect a knob"]);
    midi.t.key(Key::Down);
    midi.t.key(Key::Down);
    midi.t.key(Key::Enter);
    assert!(midi.t.studio.from_keyboard.prompt().is_some());
    midi.turn(20);
    assert!(midi.t.studio.from_keyboard.prompt().is_none());
    assert!(midi.t.studio.is_knob_linked(&main));
    midi.t.studio.refresh();
    let id = midi.t.studio.knob_control(&main).unwrap();
    assert!(
        !midi.t.studio.tree.turn(id).unwrap().set_linked(true),
        "marked"
    );
    midi.t.key(Key::Escape);
    let at = midi.middle(&main);
    midi.right_click(at);
    assert_eq!(
        midi.menu_names(),
        ["Type a value…", "Connect a knob", "Disconnect knob"]
    );
    midi.t.key(Key::Up);
    midi.t.key(Key::Enter);
    assert!(!midi.t.studio.is_knob_linked(&main));
    let before = midi.main_volume();
    midi.turn(127);
    assert_eq!(midi.main_volume(), before);
}

#[test]
fn escape_and_a_click_elsewhere_stop_the_wait_for_a_knob() {
    let mut midi = Midi::new();
    midi.t.studio.connect_knob(Target::MainVolume);
    midi.t.key(Key::Escape);
    midi.turn(20);
    assert!(!midi.t.studio.is_knob_linked(&Target::MainVolume));
    midi.t.studio.connect_knob(Target::MainVolume);
    midi.t.down([2.0, 2.0]);
    midi.turn(20);
    assert!(!midi.t.studio.is_knob_linked(&Target::MainVolume));
}

#[test]
fn the_pedal_and_the_modulation_wheel_are_not_taken_for_knobs() {
    let mut midi = Midi::new();
    midi.t.studio.connect_knob(Target::MainVolume);
    for controller in [1, 64, 123] {
        midi.control_on(PIANO, controller, 100);
    }
    midi.t.studio.update();
    assert!(midi.t.studio.from_keyboard.prompt().is_some());
    assert!(!midi.t.studio.is_knob_linked(&Target::MainVolume));
}

#[test]
fn nothing_jumps_until_the_knob_passes_the_value() {
    let mut midi = Midi::new();
    midi.link(Target::MainVolume, 10);
    for value in [20, 60, 90] {
        midi.turn(value);
        assert_eq!(midi.main_volume(), 0.0);
    }
    midi.turn(115);
    assert!(midi.main_volume() > 0.0);
    midi.turn(0);
    assert_eq!(midi.main_volume(), -60.0);
}

#[test]
fn a_knob_does_nothing_while_something_is_asked() {
    let mut midi = Midi::new();
    midi.link(Target::MainVolume, 127);
    midi.turn(0);
    assert_eq!(midi.main_volume(), -60.0);
    midi.run(ActionId::Export);
    assert!(midi.t.studio.files.is_asking());
    midi.turn(127);
    assert_eq!(midi.main_volume(), -60.0);
}

#[test]
fn a_turn_made_before_connect_a_knob_is_not_the_one_connected() {
    let mut midi = Midi::new();
    // It arrives, and the window has not taken it in yet.
    midi.control_on(PIANO, KNOB, 5);
    midi.t.studio.connect_knob(Target::MainVolume);
    midi.t.studio.update();
    assert!(!midi.t.studio.is_knob_linked(&Target::MainVolume));
    midi.turn(6);
    assert!(midi.t.studio.is_knob_linked(&Target::MainVolume));
}

#[test]
fn one_turn_of_a_knob_is_one_undo_step() {
    let mut midi = Midi::new();
    let start = Instant::now();
    midi.t.studio.pretend_time = Some(start);
    midi.link(Target::MainVolume, 127);
    let turn = |midi: &mut Midi, at: Duration, values: [u8; 3]| {
        midi.t.studio.pretend_time = Some(start + at);
        for value in values {
            midi.turn(value);
        }
    };
    turn(&mut midi, Duration::ZERO, [110, 90, 70]);
    turn(&mut midi, Duration::from_millis(900), [60, 50, 40]);
    let first = midi.main_volume();
    turn(&mut midi, Duration::from_secs(5), [30, 20, 10]);
    let second = midi.main_volume();
    assert!(second < first && first < 0.0);
    midi.t.command_z(false);
    assert_eq!(midi.main_volume(), first);
    midi.t.command_z(false);
    assert_eq!(midi.main_volume(), 0.0);
    midi.t.command_z(true);
    assert_eq!(midi.main_volume(), first);
}

#[test]
fn the_same_knob_moves_the_same_control_on_another_synth_track() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowSound);
    let first = midi.t.studio.tracks.chosen;
    // The knob starts at the bottom, and passes whatever the sound has.
    midi.link(cutoff(), 0);
    midi.turn(127);
    let opened = midi.cutoff(first);
    assert!(opened > 0.0);
    midi.run(ActionId::AddTrack(fq_model::Track::SYNTH));
    let second = midi.t.studio.tracks.chosen;
    assert_ne!(second, first);
    midi.turn(0);
    midi.turn(127);
    midi.turn(40);
    assert!(midi.cutoff(second) > 0.0 && midi.cutoff(second) < opened);
    assert_eq!(midi.cutoff(first), opened);
}

#[test]
fn the_volume_of_a_track_follows_the_chosen_track() {
    let mut midi = Midi::new();
    let volume = |midi: &Midi, id| midi.t.studio.song().track(id).unwrap().info().volume_db;
    let chosen = midi.t.studio.tracks.chosen;
    midi.link(Target::TrackVolume, 127);
    midi.turn(0);
    assert_eq!(volume(&midi, chosen), -60.0);
    midi.run(ActionId::AddTrack(fq_model::Track::SYNTH));
    let other = midi.t.studio.tracks.chosen;
    midi.turn(127);
    midi.turn(0);
    assert_eq!(volume(&midi, other), -60.0);
    assert_eq!(volume(&midi, chosen), -60.0);
}

#[test]
fn a_dial_with_the_keyboard_is_connected_from_the_box_of_actions() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowSound);
    assert_eq!(
        midi.t.studio.refusal(ActionId::ConnectKnob),
        Some("Choose a dial or a slider first.")
    );
    let dial = midi.t.studio.knob_control(&cutoff()).unwrap();
    let mut services = Services {
        text: &mut midi.t.text,
        clipboard: &mut *midi.t.studio.clipboard,
    };
    midi.t.studio.tree.focus(dial, &mut services);
    assert_eq!(midi.t.studio.refusal(ActionId::ConnectKnob), None);
    assert_eq!(
        midi.t.studio.refusal(ActionId::DisconnectKnob),
        Some("No knob is connected to it.")
    );
    midi.run(ActionId::ConnectKnob);
    midi.turn(5);
    assert!(midi.t.studio.is_knob_linked(&cutoff()));
    midi.run(ActionId::DisconnectKnob);
    assert!(!midi.t.studio.is_knob_linked(&cutoff()));
}

#[test]
fn links_outlast_the_keyboard_and_the_app() {
    let folder = Folder::new();
    let mut midi = Midi::start(folder.start());
    midi.connect(PIANO, "Stage piano");
    midi.link(Target::MainVolume, 127);
    midi.disconnect(PIANO);
    midi.connect(PIANO, "Stage piano");
    midi.turn(127);
    midi.turn(0);
    assert_eq!(midi.main_volume(), -60.0);
    // It may have been turned while it was unplugged, so it must pass the value again.
    midi.disconnect(PIANO);
    midi.connect(PIANO, "Stage piano");
    midi.turn(100);
    assert_eq!(midi.main_volume(), -60.0, "nothing jumps");
    drop(midi);
    let mut midi = Midi::start(folder.launch());
    midi.connect(PIANO, "Stage piano");
    assert!(midi.t.studio.is_knob_linked(&Target::MainVolume));
    // Another keyboard's knob of the same number is another knob.
    midi.control_on(MidiSourceId(99), KNOB, 0);
    let before = midi.main_volume();
    midi.t.studio.update();
    assert_eq!(midi.main_volume(), before);
}

#[test]
fn a_knob_does_nothing_while_something_is_dragged() {
    let mut midi = Midi::new();
    midi.link(Target::MainVolume, 127);
    let grid = midi.t.grid();
    midi.t.down([grid.x + 20.0, grid.y + 20.0]);
    midi.turn(0);
    assert_eq!(midi.main_volume(), 0.0);
}

#[test]
fn a_knob_that_was_moved_during_a_drag_must_pass_the_value_again() {
    let mut midi = Midi::new();
    midi.link(Target::MainVolume, 127);
    midi.turn(0);
    midi.turn(100);
    let held = midi.main_volume();
    let grid = midi.t.grid();
    let point = [grid.x + 20.0, grid.y + 20.0];
    midi.t.down(point);
    midi.turn(0);
    midi.t.send(Event::PointerUp { point });
    midi.turn(5);
    assert_eq!(midi.main_volume(), held, "nothing jumps");
}

#[test]
fn notes_recorded_while_a_knob_turns_do_not_split_the_turn() {
    let mut midi = Midi::new();
    let start = Instant::now();
    midi.t.studio.pretend_time = Some(start);
    midi.link(Target::MainVolume, 127);
    let before = velocities(&midi.t).len();
    midi.run(ActionId::Record);
    for value in [0, 20, 40] {
        midi.turn(value);
        midi.down_on(PIANO, 0, 40, 30);
        midi.t.wait(STEP);
        midi.up_on(PIANO, 0, 40);
        midi.t.wait(STEP);
    }
    midi.run(ActionId::Record);
    midi.t.wait(STEP);
    assert_eq!(velocities(&midi.t).len(), before + 3, "they do not wait");
    let turned = midi.main_volume();
    for _ in 0..4 {
        midi.t.command_z(false);
        if midi.main_volume() != turned {
            break;
        }
    }
    assert_eq!(
        midi.main_volume(),
        0.0,
        "one step takes the whole turn back"
    );
}

#[test]
fn a_dial_of_an_effect_keeps_the_effects_menu_beside_the_knobs() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowSound);
    midi.run(ActionId::AddEffect(fq_devices::echo::ID));
    let repeats = Target::Effect {
        kind: fq_devices::echo::ID.into(),
        control: fq_devices::echo::REPEATS.0,
    };
    let point = midi.middle(&repeats);
    midi.right_click(point);
    let names = midi.menu_names();
    assert!(names.contains(&"Remove".to_owned()), "{names:?}");
    assert!(names.contains(&"Connect a knob".to_owned()), "{names:?}");
    midi.t.key(Key::End);
    midi.t.key(Key::Enter);
    midi.turn(64);
    assert!(midi.t.studio.is_knob_linked(&repeats));
}

#[test]
fn a_knob_turns_an_effects_dial_and_a_tracks_pan() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowSound);
    midi.run(ActionId::AddEffect(fq_devices::echo::ID));
    let track = midi.t.studio.tracks.chosen;
    let song = midi.t.studio.song();
    let sound_of = |t: &Midi| {
        let effects = t.t.studio.song().track(track).unwrap().effects();
        let (_, effect) = effects.last().unwrap();
        effect
            .sound()
            .control(ControlId(fq_devices::echo::REPEATS.0))
    };
    assert!(song.track(track).is_some() && sound_of(&midi).is_none());
    midi.link(
        Target::Effect {
            kind: fq_devices::echo::ID.into(),
            control: fq_devices::echo::REPEATS.0,
        },
        0,
    );
    midi.turn(127);
    assert!(sound_of(&midi).is_some());
    midi.link(Target::TrackPan, 64);
    midi.turn(0);
    let pan = midi.t.studio.song().track(track).unwrap().info().pan;
    assert_eq!(pan, -1.0);
    midi.turn(64);
    let pan = midi.t.studio.song().track(track).unwrap().info().pan;
    assert_eq!(pan, 0.0);
}

#[test]
fn a_knob_turns_a_dial_of_the_arpeggiator() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowSound);
    midi.run(ActionId::AddEffect(fq_devices::arpeggiator::ID));
    let dials = midi.t.studio.knob_controls().into_iter();
    let dial = dials
        .map(|(_, target, _)| target)
        .find(|target| {
            matches!(target, Target::Effect { kind, .. } if kind == fq_devices::arpeggiator::ID)
        })
        .expect("it has one");
    let before = midi.t.studio.song().clone();
    midi.link(dial, 0);
    midi.turn(127);
    midi.turn(0);
    midi.turn(127);
    assert_ne!(*midi.t.studio.song(), before);
}

#[test]
fn a_knob_does_nothing_for_a_wave_that_the_sound_no_longer_has() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowSound);
    midi.run(ActionId::AddWave);
    let level = Target::Instrument {
        kind: fq_devices::synth::ID.into(),
        control: fq_devices::controls::LEVEL_3.0,
    };
    midi.link(level.clone(), 0);
    midi.t.command_z(false);
    let without = midi.t.studio.song().clone();
    midi.turn(127);
    midi.turn(0);
    assert_eq!(*midi.t.studio.song(), without);
    assert!(midi.t.studio.knob_control(&level).is_none());
}

#[test]
fn a_knob_turns_the_preview_volume_without_a_step_to_undo() {
    let mut midi = Midi::new();
    midi.link(Target::PreviewVolume, 127);
    let before = midi.t.studio.history.can_undo();
    midi.turn(0);
    assert_eq!(midi.t.studio.sound.file_volume(), -60.0);
    assert_eq!(midi.t.studio.history.can_undo(), before);
}

#[test]
fn a_knob_turns_a_slider_of_reshape() {
    let mut midi = Midi::new();
    midi.t.click(60, 0);
    midi.t.click(62, 4);
    midi.run(ActionId::Note(NoteAction::ChooseAll));
    midi.run(ActionId::Reshape(crate::reshape::ToolKind::GraceNotes));
    midi.t.studio.layout(midi.t.size, &mut midi.t.text);
    let sliders: Vec<_> = midi
        .t
        .studio
        .knob_controls()
        .into_iter()
        .filter_map(|(id, target, _)| match target {
            Target::Reshape(name) => Some((id, name)),
            _ => None,
        })
        .collect();
    let (id, name) = sliders.first().expect("the tool has a slider").clone();
    let value = |midi: &Midi| {
        let slider = midi.t.studio.tree.get::<fq_ui::slider::Slider>(id);
        slider.unwrap().value()
    };
    let target = Target::Reshape(name);
    midi.link(target, 0);
    midi.turn(127);
    let top = value(&midi);
    midi.turn(0);
    assert!(value(&midi) < top);
}

impl Midi {
    /// Chooses "Type a value…" for the control that `target` means, and types into it.
    fn type_into(&mut self, target: &Target, words: &str) {
        let at = self.middle(target);
        self.right_click(at);
        assert_eq!(self.menu_names()[0], "Type a value…");
        self.t.key(Key::Down);
        self.t.key(Key::Enter);
        self.t.send(Event::Text(words.into()));
        self.t.key(Key::Enter);
    }
}

#[test]
fn values_are_typed_into_the_mixers_faders_and_pans() {
    let mut midi = Midi::new();
    midi.run(ActionId::ShowMixer);
    midi.type_into(&Target::MainVolume, "-6");
    assert_eq!(midi.main_volume(), -6.0);
    // Enter opens the one that has the keyboard.
    midi.t.key(Key::Enter);
    midi.t.send(Event::Text("-3 dB".into()));
    midi.t.key(Key::Enter);
    assert_eq!(midi.main_volume(), -3.0);
    let info = |midi: &Midi| {
        let track = midi.t.studio.tracks.chosen;
        let info = midi.t.studio.song().track(track).unwrap().info();
        (info.volume_db, info.pan)
    };
    midi.type_into(&Target::TrackVolume, "-9");
    assert_eq!(info(&midi).0, -9.0);
    midi.type_into(&Target::TrackPan, "L 30");
    assert_eq!(info(&midi).1, -0.3);
}
