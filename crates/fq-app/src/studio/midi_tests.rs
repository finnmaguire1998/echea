//! Playing and recording with MIDI keyboards.

use fq_devices::synth::Synth;
use fq_model::{ClipId, MoveKind, Note};
use fq_platform::{
    audio::AudioEvent,
    clock::now_nanos,
    midi::{MidiError, MidiEvent, MidiInput, MidiMessage, MidiNews, MidiSource, MidiSourceId},
};

use super::{
    file_tests::Folder,
    live_tests::{LOOP, STEP},
    tests::{FakeMidi, Test},
    *,
};

pub(super) const PIANO: MidiSourceId = MidiSourceId(7);
/// Real ones can be negative.
const ORGAN: MidiSourceId = MidiSourceId(-1_000);
const SPARE_TIME: Duration = Duration::from_secs(60);

/// The studio, with a pretend MIDI input that has started.
pub(super) struct Midi {
    pub t: Test,
    pub input: FakeMidi,
}

impl Midi {
    /// With no keyboard yet.
    pub(super) fn start(mut t: Test) -> Self {
        let mut input = FakeMidi::default();
        let receive = t.studio.take_midi_receiver().expect("the first time");
        input.start(receive).unwrap();
        t.studio.midi_started(Ok(Box::new(input.clone())));
        Self { t, input }
    }

    /// With one keyboard.
    pub(super) fn new() -> Self {
        let mut midi = Self::start(Test::new());
        midi.connect(PIANO, "Stage piano");
        midi
    }

    pub(super) fn connect(&mut self, id: MidiSourceId, name: &str) {
        self.input.report(connected(id, name));
        self.t.studio.update();
    }

    pub(super) fn disconnect(&mut self, id: MidiSourceId) {
        self.input.report(MidiNews::Disconnected(id));
        self.t.studio.update();
    }

    fn event(&self, source: MidiSourceId, time_nanos: u64, message: MidiMessage) {
        self.input.send(MidiEvent {
            source,
            time_nanos,
            message,
        });
    }

    pub(super) fn down_on(&self, source: MidiSourceId, channel: u8, note: u8, velocity: u8) {
        let message = MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        };
        self.event(source, now_nanos(), message);
    }

    pub(super) fn up_on(&self, source: MidiSourceId, channel: u8, note: u8) {
        self.event(source, now_nanos(), MidiMessage::NoteOff { channel, note });
    }

    fn down(&self, note: u8) {
        self.down_on(PIANO, 0, note, 100);
    }

    fn up(&self, note: u8) {
        self.up_on(PIANO, 0, note);
    }

    pub(super) fn control_on(&self, source: MidiSourceId, controller: u8, value: u8) {
        let message = MidiMessage::ControlChange {
            channel: 0,
            controller,
            value,
        };
        self.event(source, now_nanos(), message);
    }

    fn pedal(&self, down: bool) {
        self.control_on(PIANO, 64, if down { 127 } else { 0 });
    }

    fn wheel(&self, value: u8) {
        self.control_on(PIANO, 1, value);
    }

    fn bend_on(&self, source: MidiSourceId, value: i16) {
        let message = MidiMessage::PitchBend { channel: 0, value };
        self.event(source, now_nanos(), message);
    }

    /// Plays a note that only the pedal holds, with both wheels moved.
    fn hold_with_the_pedal(&mut self) {
        self.pedal(true);
        self.bend_on(PIANO, 8_191);
        self.wheel(127);
        self.down(60);
        // Whole steps of the synth, so that the next note sounds the same as at the start.
        self.t.wait(1_024);
        self.up(60);
        self.t.wait(20_000);
        assert!(self.t.held().is_empty());
        assert!(self.t.listen(4_800) > 0.01, "the pedal holds it");
    }

    /// Whether everything is silent, and the next note sounds as if nothing was ever moved.
    fn is_at_rest(&mut self) -> bool {
        self.t.wait(20_480);
        let silent = self.t.is_silent();
        self.down(48);
        let heard = self.t.device.record(STEP);
        self.up(48);
        silent && heard == alone(48, 100, STEP)
    }

    /// Plays a note for one step, and waits for another.
    fn tap(&mut self, note: u8) {
        self.down(note);
        self.t.wait(STEP);
        self.up(note);
        self.t.wait(STEP);
    }

    /// Whether the sound device is still open when nobody has done anything for this long.
    fn stays_open_for(&mut self, time: Duration) -> bool {
        self.t.studio.sound.pretend_unused_for(time);
        self.t.studio.update();
        self.t.studio.sound.is_open()
    }

    /// Sends so much that the player has no room left. A block makes room again.
    fn fill_player(&mut self) {
        let song = self.t.studio.history.song().clone();
        for _ in 0..100 {
            self.t.studio.sound.preview(60, 1, &song);
        }
    }

    /// Whether every note has ended. Notes in the song are stopped first, without the cure
    /// that Stop is for MIDI notes.
    fn nothing_sticks(&mut self) -> bool {
        // Long enough to send what had to wait, play it and hear of it.
        self.t.wait(10_000);
        let held = self.t.held();
        let song = self.t.studio.history.song().clone();
        self.t.studio.sound.set_playing(None, &song);
        self.t.studio.sound.stay_ready(&song);
        held.is_empty() && self.t.is_silent()
    }
}

fn connected(id: MidiSourceId, name: &str) -> MidiNews {
    let name = name.into();
    MidiNews::Connected(MidiSource { id, name })
}

/// How a note sounds by itself, from its first sample.
fn alone(pitch: u8, velocity: u8, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut song = Song::default();
    let note = Note {
        pitch,
        start: 0,
        length: song.loop_length(),
        velocity,
    };
    let add = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
    song.apply(add).unwrap();
    let synth = |_, _: &_| Box::new(Synth::new()) as _;
    fq_compiler::render_offline(
        &song,
        &fq_compiler::Sounds::default(),
        0,
        synth,
        48_000,
        256,
        frames,
    )
    .unwrap()
}

// How it behaves.

#[test]
fn every_keyboard_and_channel_plays_the_instrument_that_letters_play() {
    for (source, channel) in [(PIANO, 0), (PIANO, 15), (ORGAN, 3)] {
        let mut midi = Midi::new();
        midi.connect(ORGAN, "Organ");
        midi.down_on(source, channel, 48, 100);
        // It begins on the first sample of the next block.
        let heard = midi.t.device.record(STEP);
        assert!(heard == alone(48, 100, STEP), "{source:?} {channel}");
    }
    // This is also the loudness, and the instrument, of a letter.
    let mut t = Test::with_keys();
    t.play('a');
    assert!(t.device.record(STEP) == alone(48, 100, STEP));
}

#[test]
fn how_hard_a_key_is_pressed_is_heard_and_recorded() {
    let mut midi = Midi::new();
    midi.t.shortcut('r');
    midi.t.wait(256);
    for velocity in 1..=127 {
        midi.down_on(PIANO, 0, velocity, velocity);
        midi.t.wait(256);
        midi.up(velocity);
        midi.t.wait(256);
    }
    let velocities: Vec<_> = midi.t.all_notes().iter().map(|n| n.velocity).collect();
    assert!(velocities.into_iter().eq(1..=127));
    let midi = Midi::new();
    midi.down_on(PIANO, 0, 60, 20);
    assert!(midi.t.device.record(STEP) == alone(60, 20, STEP));
}

#[test]
fn every_pitch_is_recorded_saved_and_opened_again() {
    let folder = Folder::new();
    let mut midi = Midi::start(folder.start());
    midi.connect(PIANO, "Stage piano");
    midi.t.shortcut('r');
    midi.t.wait(2 * STEP);
    midi.tap(0);
    midi.tap(127);
    let expected = [(0, 2, 1), (127, 4, 1)];
    assert_eq!(midi.t.notes(), expected);
    midi.t.shortcut('r');
    midi.t.key(Key::Space);
    midi.t.save_as(folder.join("Wide.echea"));
    midi.t.quit();
    drop(midi);
    let mut t = folder.start();
    t.open(folder.join("Wide.echea"));
    assert_eq!(t.notes(), expected);
}

#[test]
fn midi_notes_go_on_when_letters_can_no_longer_be_heard() {
    let folder = Folder::new();
    let ways: [fn(&mut Test); 4] = [
        |t| t.studio.set_window_active(false),
        // This is what the window does when Command goes down.
        |t| _ = t.studio.release_keys(),
        |t| _ = t.command_shift_k(),
        |t| {
            t.shortcut('o');
            assert!(t.studio.next_request().is_some());
        },
    ];
    for (i, way) in ways.iter().enumerate() {
        let mut midi = Midi::start(folder.start());
        midi.connect(PIANO, "Stage piano");
        midi.t.command_shift_k();
        midi.t.play('a');
        midi.down(60);
        midi.t.wait(1_000);
        assert_eq!(midi.t.held(), [48, 60]);
        way(&mut midi.t);
        midi.t.wait(30_000);
        assert_eq!(midi.t.held(), [60], "{i}");
        assert!(midi.t.listen(4_800) > 0.01, "{i}");
        midi.up(60);
        assert!(midi.nothing_sticks(), "{i}");
    }
}

#[test]
fn stopping_all_sound_ends_keys_and_what_the_pedal_holds_until_they_are_pressed_again() {
    let mut midi = Midi::new();
    midi.hold_with_the_pedal();
    midi.down(64);
    midi.t.wait(4_096);
    assert_eq!(midi.t.held(), [64]);
    // Not even the studio has heard of this one yet.
    midi.down(67);
    midi.t.shortcut('.');
    assert_eq!(midi.t.status(), "All sound stopped.");
    midi.t.wait(2_400);
    assert_eq!(midi.t.listen(4_800), 0.0);
    assert!(midi.t.is_silent() && midi.t.held().is_empty());
    // The fingers and the foot come up later.
    midi.up(64);
    midi.up(67);
    midi.pedal(false);
    assert!(midi.t.is_silent());
    // Both wheels are at rest again, and the pedal holds nothing.
    midi.down(60);
    assert!(midi.t.device.record(STEP) == alone(60, 100, STEP));
    midi.up(60);
    assert!(midi.nothing_sticks());
}

#[test]
fn stop_ends_midi_notes_but_not_letters() {
    let mut midi = Midi::new();
    midi.t.command_shift_k();
    midi.t.key(Key::Space);
    midi.t.play('a');
    midi.down(60);
    midi.down_on(ORGAN, 5, 64, 100);
    midi.t.wait(1_000);
    // Not even the studio has heard of this one yet.
    midi.down(67);
    midi.t.key(Key::Space);
    midi.t.wait(1_000);
    assert_eq!(midi.t.held(), [48]);
    midi.t.lift('a');
    assert!(midi.t.is_silent());
    // The release that comes later changes nothing, and the next note plays.
    midi.up(60);
    midi.down(60);
    midi.t.wait(1_000);
    assert_eq!(midi.t.held(), [60]);
}

/// Many keyboards have pads that send these pitches. Keys that no drum has are kept too.
#[test]
fn a_midi_keyboard_plays_and_records_the_drums() {
    let mut midi = Midi::start(Test::with_drums());
    midi.connect(PIANO, "Stage piano");
    midi.t.shortcut('r');
    midi.t.wait(STEP);
    for place in drum_kit::PLACES {
        midi.down(place.pitch);
        midi.t.wait(3 * STEP);
        assert_eq!(midi.t.held(), [place.pitch]);
        midi.up(place.pitch);
        midi.t.wait(STEP);
    }
    midi.tap(61);
    midi.t.key(Key::Space);
    let (_, track) = midi.t.studio.song().tracks().nth(1).unwrap();
    let (_, clip) = track.clips().next().unwrap();
    let notes: Vec<_> = clip.notes().map(|(_, note)| note).collect();
    let pitches = notes.iter().map(|note| note.pitch);
    let played = drum_kit::PLACES.iter().map(|place| place.pitch);
    assert!(pitches.eq(played.chain([61])));
    assert!(notes.iter().all(|note| note.length <= TICKS_PER_SIXTEENTH));
    assert_eq!(midi.t.studio.roll().hidden(), 1);
}

#[test]
fn another_song_gets_no_midi_notes_from_the_old_one() {
    let folder = Folder::new();
    let mut midi = Midi::start(folder.start());
    midi.connect(PIANO, "Stage piano");
    midi.t.shortcut('r');
    midi.tap(60);
    midi.down(62);
    midi.t.wait(STEP);
    midi.t.shortcut('n');
    midi.t.press("Untitled", "Don’t Save");
    assert_eq!(midi.t.notes(), []);
    assert!(midi.t.held().is_empty());
    assert!(midi.nothing_sticks());
    midi.up(62);
    midi.t.wait(STEP);
    assert_eq!(midi.t.notes(), []);
    assert!(!midi.t.undo());
}

#[test]
fn the_device_opens_for_a_keyboard_while_the_window_is_in_front() {
    let mut midi = Midi::start(Test::new());
    assert_eq!(midi.t.device_starts(), 0);
    midi.connect(PIANO, "Stage piano");
    assert_eq!(midi.t.device_starts(), 1);
    assert!(midi.stays_open_for(SPARE_TIME));
    // Half a minute after the last note, it closes behind other windows.
    midi.t.studio.set_window_active(false);
    midi.t.studio.update();
    assert!(midi.t.studio.sound.is_open());
    assert!(!midi.stays_open_for(SPARE_TIME));
    midi.connect(ORGAN, "Organ");
    assert!(!midi.t.studio.sound.is_open(), "it can wait");
    midi.t.studio.set_window_active(true);
    assert!(midi.t.studio.sound.is_open());
    // Nor does it stay open without any keyboard.
    midi.disconnect(PIANO);
    assert!(midi.stays_open_for(SPARE_TIME));
    midi.disconnect(ORGAN);
    assert!(!midi.stays_open_for(SPARE_TIME));
}

#[test]
fn the_device_closes_after_ten_minutes_without_any_use() {
    const NEARLY: Duration = Duration::from_secs(9 * 60);
    const LONG: Duration = Duration::from_secs(11 * 60);
    let uses: [fn(&mut Midi); 5] = [
        |midi| midi.t.down([1.0, 1.0]),
        |midi| midi.t.key(Key::Escape),
        // The device opens, although this note is lost.
        |midi| midi.down(60),
        |midi| midi.connect(ORGAN, "Organ"),
        |midi| {
            midi.t.studio.set_window_active(false);
            midi.t.studio.set_window_active(true);
        },
    ];
    for (i, by_use) in uses.iter().enumerate() {
        for keys in [false, true] {
            let mut midi = Midi::new();
            if keys {
                midi.t.command_shift_k();
            }
            assert!(midi.stays_open_for(NEARLY));
            by_use(&mut midi);
            midi.t.wait(256);
            assert!(midi.stays_open_for(NEARLY));
            midi.up(60);
            midi.t.wait(256);
            assert!(!midi.stays_open_for(LONG), "{i}");
            midi.t.studio.update();
            assert!(!midi.t.studio.sound.is_open(), "{i}");
            by_use(&mut midi);
            midi.t.studio.update();
            assert!(midi.t.studio.sound.is_open(), "{i}");
        }
    }
}

#[test]
fn a_held_or_recent_midi_note_keeps_the_device_open() {
    let mut midi = Midi::new();
    midi.t.studio.set_window_active(false);
    midi.down(60);
    midi.t.wait(256);
    assert!(midi.stays_open_for(SPARE_TIME));
    midi.up(60);
    // The studio has not heard that it ended.
    midi.t.listen(256);
    assert!(midi.stays_open_for(SPARE_TIME));
    assert!(!midi.stays_open_for(SPARE_TIME));
}

#[test]
fn a_note_while_the_device_is_closed_opens_it_and_is_never_heard_late() {
    let mut midi = Midi::new();
    midi.t.studio.set_window_active(false);
    assert!(!midi.stays_open_for(SPARE_TIME));
    midi.down(60);
    midi.t.studio.update();
    assert!(midi.t.studio.sound.is_open());
    assert_eq!(midi.t.listen(4_800), 0.0);
    midi.up(60);
    midi.down(62);
    assert!(midi.t.listen(4_800) > 0.01);
    midi.t.studio.update();
    assert_eq!(midi.t.held(), [62]);
    // An end alone is no reason to open it.
    midi.up(62);
    midi.t.wait(256);
    assert!(!midi.stays_open_for(SPARE_TIME));
    midi.up(62);
    midi.t.studio.update();
    assert!(!midi.t.studio.sound.is_open());
}

#[test]
fn what_was_played_before_the_device_opened_is_not_heard() {
    let opens: [fn(&mut Test); 2] = [
        |t| t.studio.set_window_active(true),
        |t| t.studio.toggle_playing(),
    ];
    for open in opens {
        let mut midi = Midi::new();
        midi.t.studio.set_window_active(false);
        assert!(!midi.stays_open_for(SPARE_TIME));
        midi.down(60);
        open(&mut midi.t);
        assert!(midi.t.studio.sound.is_open());
        assert_eq!(midi.t.listen(4_800), 0.0);
        midi.down(62);
        assert!(midi.t.listen(4_800) > 0.01);
    }
}

#[test]
fn midi_starts_once_and_stops_with_the_app() {
    let mut midi = Midi::new();
    assert!(midi.t.studio.take_midi_receiver().is_none());
    let count = |midi: &Midi| std::rc::Rc::strong_count(&midi.input.0);
    assert_eq!(count(&midi), 2);
    midi.t.studio.close(&mut midi.t.text);
    assert_eq!(count(&midi), 1);
}

#[test]
fn midi_notes_light_the_keys() {
    let mut midi = Midi::new();
    midi.t.command_shift_k();
    let lit = |midi: &mut Midi| midi.t.studio.update();
    midi.t.wait(256);
    assert!(!lit(&mut midi), "nothing changed");
    midi.down(60);
    midi.t.listen(256);
    assert!(lit(&mut midi));
    assert!(!lit(&mut midi));
    assert_eq!(midi.t.held(), [60]);
    midi.up(60);
    midi.t.listen(256);
    assert!(lit(&mut midi));
    assert!(midi.t.held().is_empty());
}

#[test]
fn the_studio_looks_only_as_often_as_it_must() {
    let after = |ms| Wake::After(Duration::from_millis(ms));
    let quiet = |t: &mut Test| {
        t.studio.keyboards.finish_notice();
        t.studio.update();
        t.studio.wake()
    };
    let mut t = Test::new();
    assert_eq!(quiet(&mut t), Wake::Never);
    let mut midi = Midi::start(t);
    assert_eq!(quiet(&mut midi.t), after(500));
    midi.connect(PIANO, "Stage piano");
    assert_eq!(quiet(&mut midi.t), after(100));
    midi.t.command_shift_k();
    assert_eq!(quiet(&mut midi.t), after(30));
    midi.t.studio.set_window_active(false);
    assert_eq!(quiet(&mut midi.t), after(100));
    midi.disconnect(PIANO);
    assert_eq!(quiet(&mut midi.t), after(500));
}

// No note may stick.

#[test]
fn unplugging_ends_only_the_notes_of_that_keyboard() {
    let mut midi = Midi::new();
    midi.connect(ORGAN, "Organ");
    midi.t.shortcut('r');
    midi.t.wait(STEP);
    // Both hold the same pitch.
    midi.down(60);
    midi.down_on(PIANO, 9, 64, 100);
    midi.down_on(ORGAN, 0, 60, 100);
    midi.t.wait(STEP);
    midi.disconnect(PIANO);
    midi.t.wait(STEP);
    assert_eq!(midi.t.held(), [60]);
    // The recorder heard of it too.
    assert!(midi.t.notes().contains(&(64, 1, 1)));
    midi.disconnect(ORGAN);
    assert!(midi.nothing_sticks());
}

#[test]
fn a_dropout_that_nobody_saw_ends_the_note() {
    let mut midi = Midi::new();
    midi.down(60);
    midi.t.wait(1_000);
    midi.input.report(MidiNews::Disconnected(PIANO));
    midi.input.report(connected(PIANO, "Stage piano"));
    midi.t.studio.update();
    midi.t.wait(1_000);
    assert!(midi.t.held().is_empty());
    assert!(midi.t.is_silent());
    assert!(midi.t.status().contains("Stage piano is ready to play."));
    midi.down(60);
    midi.t.wait(1_000);
    assert_eq!(midi.t.held(), [60]);
}

#[test]
fn without_any_news_the_same_key_or_stop_ends_a_note() {
    let mut midi = Midi::new();
    midi.down(60);
    midi.t.wait(1_000);
    // Its release was lost, and so was this keyboard.
    midi.down(60);
    midi.up(60);
    assert!(midi.nothing_sticks());
    midi.t.key(Key::Space);
    midi.down(60);
    midi.t.wait(1_000);
    midi.t.key(Key::Space);
    midi.t.wait(1_000);
    assert!(midi.t.held().is_empty() && midi.t.is_silent());
}

#[test]
fn an_end_that_does_not_fit_in_the_queue_ends_everything() {
    let mut midi = Midi::new();
    midi.down(60);
    midi.t.wait(1_000);
    // Far more than the queue holds, while no block is made.
    for _ in 0..500 {
        midi.down(62);
        midi.up(62);
    }
    midi.up(60);
    midi.t.studio.update();
    assert!(midi.nothing_sticks());
    midi.down(60);
    midi.t.wait(1_000);
    assert_eq!(midi.t.held(), [60]);
}

#[test]
fn a_note_ends_with_the_device_or_its_rate() {
    for event in [
        AudioEvent::SampleRateChanged(44_100),
        AudioEvent::RenderPanicked,
    ] {
        let mut midi = Midi::new();
        midi.t.shortcut('r');
        midi.tap(64);
        midi.down(60);
        midi.t.wait(STEP);
        // Its length goes up to the last thing that the player reported.
        midi.down(65);
        midi.up(65);
        midi.t.listen(256);
        midi.t.news(event.clone());
        assert!(midi.t.held().is_empty());
        assert!(midi.t.notes().contains(&(60, 2, 1)), "{event:?}");
        // This end has nothing left to end, and the keyboard plays on.
        midi.up(60);
        midi.t.studio.update();
        midi.t.wait(1_000);
        midi.t.key(Key::Escape);
        midi.t.studio.sound.midi_used();
        midi.down(62);
        midi.t.studio.update();
        midi.down(62);
        midi.t.wait(1_000);
        assert_eq!(midi.t.held(), [62]);
        midi.up(62);
        assert!(midi.nothing_sticks());
    }
}

#[test]
fn the_pedal_holds_notes_until_it_comes_up() {
    let mut midi = Midi::new();
    midi.t.command_shift_k();
    midi.pedal(true);
    midi.down(60);
    midi.t.play('a');
    midi.t.wait(1_024);
    midi.up(60);
    midi.t.lift('a');
    midi.t.wait(30_000);
    assert!(midi.t.held().is_empty());
    assert!(midi.t.listen(4_800) > 0.01);
    midi.pedal(false);
    assert!(midi.is_at_rest());
}

#[test]
fn whatever_ends_midi_notes_puts_the_pedal_and_the_wheels_back() {
    type Way = (&'static str, fn(&mut Midi));
    let ways: [Way; 4] = [
        ("unplugging", |midi| {
            midi.disconnect(PIANO);
            midi.connect(PIANO, "Stage piano");
        }),
        ("Stop", |midi| midi.t.key(Key::Space)),
        ("changing track", |midi| {
            midi.t.click_clip(1);
            midi.t.wait(1_024);
            midi.t.click_clip(0);
        }),
        ("a full queue", |midi| {
            for i in 0..500 {
                midi.wheel(1 + (i % 100) as u8);
            }
            midi.pedal(false);
            midi.bend_on(PIANO, 0);
            midi.wheel(0);
            midi.t.studio.update();
        }),
    ];
    for (name, way) in ways {
        let mut midi = Midi::new();
        midi.t.add_track();
        midi.t.click_clip(0);
        midi.t.key(Key::Space);
        // The keyboard moves to this track first.
        midi.t.wait(1_024);
        midi.hold_with_the_pedal();
        way(&mut midi);
        assert!(midi.is_at_rest(), "{name}");
        // They follow again from their next message.
        midi.hold_with_the_pedal();
        midi.pedal(false);
        midi.bend_on(PIANO, 0);
        midi.wheel(0);
        assert!(midi.is_at_rest(), "{name}");
    }
}

#[test]
fn unplugging_one_keyboard_leaves_what_another_moved() {
    let mut midi = Midi::new();
    midi.connect(ORGAN, "Organ");
    midi.hold_with_the_pedal();
    midi.down_on(ORGAN, 0, 64, 100);
    midi.disconnect(ORGAN);
    midi.t.wait(20_000);
    assert!(
        midi.t.listen(4_800) > 0.01,
        "the piano's pedal is still down"
    );
    midi.disconnect(PIANO);
    assert!(midi.nothing_sticks());
}

#[test]
fn a_moving_wheel_changes_neither_the_lit_keys_nor_the_notes() {
    let mut midi = Midi::new();
    midi.t.shortcut('r');
    midi.t.wait(2 * STEP);
    // News of a movement has the key of this note.
    midi.down(0);
    midi.pedal(true);
    midi.t.wait(STEP / 2);
    midi.bend_on(PIANO, 100);
    midi.wheel(3);
    midi.t.wait(STEP / 2);
    assert_eq!(midi.t.held(), [0]);
    midi.up(0);
    midi.t.wait(STEP);
    // It ends with its key, and not with the pedal.
    assert_eq!(midi.t.notes(), [(0, 2, 1)]);
    midi.pedal(false);
    midi.t.wait(STEP);
    assert_eq!(midi.t.notes(), [(0, 2, 1)]);
}

#[test]
fn a_full_player_ends_the_notes_later() {
    let ways: [fn(&mut Midi); 2] = [|midi| midi.disconnect(PIANO), |midi| midi.t.key(Key::Space)];
    for way in ways {
        let mut midi = Midi::new();
        midi.t.key(Key::Space);
        midi.down(60);
        midi.t.wait(1_000);
        midi.fill_player();
        way(&mut midi);
        assert!(midi.t.studio.sound.owes_an_end());
        assert_eq!(midi.t.held(), [60]);
        assert!(midi.t.studio.wake() != Wake::Never);
        assert!(midi.nothing_sticks());
        assert!(!midi.t.studio.sound.owes_an_end());
    }
}

// The rest.

#[test]
fn a_note_can_come_before_its_keyboard() {
    let mut midi = Midi::start(Test::with_keys());
    midi.down(60);
    midi.t.wait(1_000);
    assert_eq!(midi.t.held(), [60]);
    midi.connect(PIANO, "Stage piano");
    midi.t.wait(1_000);
    assert_eq!(midi.t.held(), [60]);
    midi.disconnect(PIANO);
    assert!(midi.nothing_sticks());
}

#[test]
fn a_device_that_wants_another_rate_still_hears_midi() {
    let t = Test::new();
    t.device.0.borrow_mut().rate = Some(44_100);
    let mut midi = Midi::start(t);
    midi.connect(PIANO, "Stage piano");
    assert_eq!(midi.t.device_starts(), 2);
    midi.down(60);
    assert!(midi.t.listen(4_800) > 0.01);
}

#[test]
fn passes_from_midi_and_letters_are_undone_one_at_a_time() {
    let mut midi = Midi::start(Test::with_keys());
    midi.connect(PIANO, "Stage piano");
    midi.t.shortcut('r');
    midi.t.wait(4 * STEP);
    midi.tap(72);
    midi.t.tap('a');
    let first = midi.t.notes();
    assert_eq!(first, [(72, 4, 1), (48, 6, 1)]);
    midi.t.wait(LOOP - 8 * STEP + 2 * STEP);
    midi.t.tap('d');
    midi.tap(100);
    assert_eq!(midi.t.notes().len(), 4);
    midi.t.key(Key::Space);
    assert!(midi.t.undo());
    assert_eq!(midi.t.notes(), first);
    assert!(midi.t.undo());
    assert_eq!(midi.t.notes(), []);
    assert!(!midi.t.undo());
}

/// Some systems count from the start of the tests, so this may have to wait.
fn half_a_second_ago() -> u64 {
    const HALF: u64 = 500_000_000;
    std::thread::sleep(Duration::from_nanos(HALF.saturating_sub(now_nanos())));
    now_nanos() - HALF
}

#[test]
fn recorded_notes_keep_the_time_at_which_they_were_played() {
    const TICKS_PER_SAMPLE: f64 = fq_time::TICKS_PER_QUARTER as f64 / 24_000.0;
    // Sounds are heard this long after they are made.
    const LATER: u64 = 12_345_678;
    for (start, end) in [
        (2_000, 4_001),
        (3_333, 3_334),
        (2_561, 6_007),
        (5_119, 6_100),
    ] {
        let mut midi = Midi::new();
        // Times more than a second ago are not believed, so this uses the real clock.
        let began = half_a_second_ago();
        midi.t.device.0.borrow_mut().time = began;
        let time = |sample: u64| began + sample * 1_000_000_000 / 48_000;
        midi.t.shortcut('r');
        midi.t.wait(5_120);
        let (channel, note, velocity) = (0, 60, 90);
        let down = MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        };
        midi.event(PIANO, time(start) + LATER, down);
        midi.t.wait(2_560);
        let up = MidiMessage::NoteOff { channel, note };
        midi.event(PIANO, time(end) + LATER, up);
        midi.t.wait(256);
        let late = LATER as f64 * 48_000.0 / 1e9;
        let recorded = midi.t.all_notes()[0];
        let near = |ticks: i64, samples: f64| {
            (ticks as f64 - samples * TICKS_PER_SAMPLE).abs() <= TICKS_PER_SAMPLE
        };
        assert!(near(recorded.start, start as f64 + late), "{recorded:?}");
        assert!(near(recorded.length, (end - start) as f64), "{recorded:?}");
        assert_eq!((recorded.pitch, recorded.velocity), (60, 90));
    }
}

/// Where a control goes on the first track, in ticks from the start of the song.
fn moves(t: &Test, kind: MoveKind) -> Vec<(i64, i16)> {
    let clips = t.studio.song().tracks().next().unwrap().1.clips();
    let all = clips.flat_map(|(_, clip)| {
        let start = clip.times().start;
        clip.moves(kind).map(move |(at, value)| (start + at, value))
    });
    all.collect()
}

/// Records a chord with the pedal, and a bend, both into a clip and where there is none yet.
#[test]
fn a_performance_plays_back_as_it_was_played() {
    const TICKS_PER_SAMPLE: f64 = fq_time::TICKS_PER_QUARTER as f64 / 24_000.0;
    let pedal = |down| MidiMessage::ControlChange {
        channel: 0,
        controller: 64,
        value: if down { 127 } else { 0 },
    };
    let bend = |value| MidiMessage::PitchBend { channel: 0, value };
    let on = |note| MidiMessage::NoteOn {
        channel: 0,
        note,
        velocity: 90,
    };
    let off = |note| MidiMessage::NoteOff { channel: 0, note };
    let played = [
        (1_003, pedal(true)),
        (2_000, on(60)),
        (2_500, on(64)),
        (4_001, off(60)),
        (5_555, off(64)),
        (9_999, pedal(false)),
        (12_000, on(67)),
        // The key is still down when this is over.
        (13_000, bend(4_000)),
        (15_000, bend(-8_192)),
        (17_501, bend(0)),
        (20_000, off(67)),
    ];
    for has_clip in [true, false] {
        let mut midi = Midi::new();
        if !has_clip {
            midi.t.studio.apply(Command::RemoveClip(ClipId::new(0)));
        }
        let before = midi.t.studio.song().clone();
        // Times more than a second ago are not believed, so this uses the real clock.
        let began = half_a_second_ago();
        midi.t.device.0.borrow_mut().time = began;
        midi.t.shortcut('r');
        // Everything comes in the block after it was played, as from a real keyboard.
        for block in 0..100 {
            midi.t.wait(256);
            let block = block * 256..(block + 1) * 256;
            for (at, message) in played.iter().filter(|(at, _)| block.contains(at)) {
                midi.event(PIANO, began + at * 1_000_000_000 / 48_000, *message);
            }
        }
        midi.t.key(Key::Space);
        midi.t.wait(512);

        let near = |tick: i64, sample: i64| {
            let away = tick as f64 / TICKS_PER_SAMPLE - sample as f64;
            assert!(away.abs() <= 1.0, "{tick} is {away} samples from {sample}");
        };
        let song = midi.t.studio.song();
        let track = song.tracks().next().unwrap().0;
        let mut heard = fq_compiler::track_notes(song, track);
        heard.sort_by_key(|note| note.start);
        // The first two sound until the pedal comes up.
        let expected = [(60, 2_000, 9_999), (64, 2_500, 9_999), (67, 12_000, 20_000)];
        assert_eq!(heard.len(), expected.len(), "{has_clip}");
        for (note, (pitch, start, end)) in heard.iter().zip(expected) {
            assert_eq!(note.pitch, pitch);
            near(note.start, start);
            near(note.start + note.length, end);
        }
        let heard = fq_compiler::track_moves(song, track);
        let expected = [(13_000, 4_000), (15_000, -8_192), (17_501, 0)];
        assert_eq!(heard.len(), expected.len(), "{has_clip}");
        for (new, (at, value)) in heard.iter().zip(expected) {
            assert_eq!(new.movement, fq_engine::player::Movement::Bend(value));
            near(new.tick, at);
        }
        // All of it is one step.
        assert!(midi.t.undo());
        assert_eq!(*midi.t.studio.song(), before);
        assert!(!has_clip || !midi.t.undo());
    }
}

/// A wheel is back at rest before its note ends, and only that note adds a clip.
#[test]
fn a_bend_waits_for_the_clip_that_its_note_adds() {
    let mut midi = Midi::new();
    midi.t.studio.apply(Command::RemoveClip(ClipId::new(0)));
    let before = midi.t.studio.song().clone();
    midi.t.shortcut('r');
    midi.t.wait(STEP);
    midi.down(60);
    midi.t.wait(STEP);
    midi.bend_on(PIANO, 300);
    midi.t.wait(STEP);
    midi.bend_on(PIANO, 0);
    midi.t.wait(STEP);
    assert_eq!(*midi.t.studio.song(), before, "a bend adds no clip");
    // It is played again after the end of the clip, which the next note makes longer.
    midi.up(60);
    midi.t.wait(15 * STEP);
    midi.bend_on(PIANO, 400);
    midi.t.wait(STEP);
    midi.bend_on(PIANO, 0);
    midi.t.wait(STEP);
    assert_eq!(moves(&midi.t, MoveKind::Bend).len(), 2);
    midi.tap(62);
    let values = moves(&midi.t, MoveKind::Bend).into_iter().map(|m| m.1);
    assert_eq!(values.collect::<Vec<_>>(), [300, 0, 400, 0]);
    midi.t.key(Key::Space);
    midi.t.wait(STEP);
    assert!(midi.t.undo());
    assert_eq!(*midi.t.studio.song(), before);
}

#[test]
fn a_second_pass_replaces_only_what_moved() {
    let mut midi = Midi::new();
    midi.t.shortcut('r');
    midi.t.wait(4 * STEP);
    midi.pedal(true);
    midi.t.wait(STEP);
    midi.wheel(50);
    midi.t.wait(STEP);
    midi.wheel(0);
    midi.t.wait(STEP);
    midi.pedal(false);
    midi.t.wait(LOOP - 7 * STEP);
    let first = midi.t.studio.song().clone();
    let [pedal, wheel] = [MoveKind::Pedal, MoveKind::Wheel].map(|kind| moves(&midi.t, kind));
    assert_eq!((pedal.len(), wheel.len()), (2, 2));
    midi.t.wait(8 * STEP);
    midi.wheel(90);
    midi.t.wait(STEP);
    midi.wheel(0);
    midi.t.wait(STEP);
    assert_eq!(moves(&midi.t, MoveKind::Pedal), pedal);
    let both = moves(&midi.t, MoveKind::Wheel);
    assert_eq!(both.len(), 4);
    assert_eq!(both[..2], wheel);
    midi.t.key(Key::Space);
    assert!(midi.t.undo());
    assert_eq!(*midi.t.studio.song(), first);
    assert!(midi.t.undo());
    assert_eq!(moves(&midi.t, MoveKind::Pedal), []);
    assert!(!midi.t.undo());
}

#[test]
fn a_song_with_no_room_for_movements_still_gets_the_notes() {
    let mut midi = Midi::new();
    let many = (0..Song::MOST_MOVES as i64 - 1).map(|i| (i * 2, 1 + (i % 2) as i16));
    let all = 0..midi.t.studio.song().loop_length();
    let fill = Command::SetMoves(ClipId::new(0), MoveKind::Bend, all, many.collect());
    midi.t.studio.apply(fill);
    midi.t.shortcut('r');
    midi.t.wait(8 * STEP);
    midi.pedal(true);
    midi.tap(60);
    midi.pedal(false);
    midi.t.wait(STEP);
    assert_eq!(midi.t.status(), live::NO_ROOM_FOR_MOVES);
    assert!(midi.t.is_recording());
    midi.tap(62);
    assert_eq!(midi.t.notes().len(), 2);
    assert_eq!(moves(&midi.t, MoveKind::Pedal), []);
    // It stays until recording starts again.
    midi.t.shortcut('r');
    midi.t.wait(STEP);
    assert_eq!(midi.t.status(), live::NO_ROOM_FOR_MOVES);
    midi.t.shortcut('r');
    assert_ne!(midi.t.status(), live::NO_ROOM_FOR_MOVES);
}

#[test]
fn news_of_keyboards_shows_for_a_while() {
    let mut midi = Midi::start(Test::new());
    let hint = midi.t.status().to_owned();
    midi.connect(PIANO, "Stage piano");
    assert_eq!(midi.t.status(), "Stage piano is ready to play.");
    midi.disconnect(PIANO);
    assert_eq!(midi.t.status(), "Stage piano was disconnected.");
    midi.t.studio.keyboards.finish_notice();
    assert!(midi.t.studio.update());
    assert_eq!(midi.t.status(), hint);
    let long = "Sixty characters is far too long for the name of a keyboard.";
    midi.connect(ORGAN, long);
    assert_eq!(
        midi.t.status(),
        "Sixty characters is far too lon… is ready to play."
    );
    // News of the sound device comes first, and hints come last.
    midi.t.command_shift_k();
    assert!(midi.t.status().ends_with("is ready to play."));
    midi.t.news(AudioEvent::DeviceLost);
    assert!(midi.t.status().contains("sound device"));
}

/// One step of the grid.
const STEP_TICKS: i64 = fq_time::TICKS_PER_SIXTEENTH;

/// The pitch, first step and length in steps of each note, by track.
pub(super) fn notes_by_track(t: &Test) -> Vec<Vec<(u8, i64, i64)>> {
    let step = |ticks: i64| (ticks + STEP_TICKS / 2).div_euclid(STEP_TICKS);
    let tracks = t.studio.song().tracks();
    tracks
        .map(|(_, track)| {
            let notes = track.clips().flat_map(|(_, clip)| clip.notes());
            notes
                .map(|(_, note)| (note.pitch, step(note.start), step(note.length)))
                .collect()
        })
        .collect()
}

#[test]
fn midi_plays_and_records_on_the_track_that_is_chosen() {
    for metronome in [false, true] {
        let mut midi = Midi::new();
        midi.t.add_track();
        midi.t.click_clip(0);
        if metronome {
            midi.t.click_on(midi.t.studio.ids.click);
        }
        midi.t.shortcut('r');
        midi.t.wait(2 * STEP);
        midi.tap(60);
        midi.down(62);
        midi.t.wait(STEP);
        // The note that is held ends here, on its own track.
        midi.t.click_clip(1);
        midi.t.wait(STEP);
        assert!(midi.t.held().is_empty(), "{metronome}");
        midi.up(62);
        midi.tap(64);
        // Back again, without a held note.
        midi.t.click_clip(0);
        midi.t.wait(STEP);
        midi.tap(65);
        midi.t.shortcut('r');
        midi.t.key(Key::Space);
        midi.t.wait(STEP);
        assert_eq!(
            notes_by_track(&midi.t),
            [vec![(60, 2, 1), (62, 4, 1), (65, 9, 1)], vec![(64, 6, 1)],],
            "{metronome}"
        );

        // What is heard is the chosen track as well.
        let mute = midi.t.row(0)[1];
        midi.t.click_on(mute);
        midi.t.wait(20_000);
        for (track, heard) in [(0, false), (1, true)] {
            midi.t.click_clip(track);
            midi.t.wait(20_000);
            midi.down(60);
            assert_eq!(midi.t.listen(4_800) > 0.01, heard, "{metronome}");
            midi.up(60);
            midi.t.wait(20_000);
        }
        assert!(midi.nothing_sticks());
    }
}

#[test]
fn a_long_name_fits_beside_everything_else() {
    let mut midi = Midi::start(Test::new());
    // The widest letter there is.
    midi.connect(PIANO, &"W".repeat(60));
    midi.disconnect(PIANO);
    for size in [(640.0, 420.0), (1280.0, 800.0)] {
        let t = &mut midi.t;
        t.studio.layout(Size::new(size.0, size.1), &mut t.text);
        let text = t.studio.status().to_owned();
        let text = t.text.layout(&text, fq_ui::look::SMALL_TEXT, None);
        let Ids {
            status, show_keys, ..
        } = t.studio.ids;
        let [status, keys] = [status, show_keys].map(|id| t.studio.tree.rect(id));
        assert!(text.width() <= status.w, "{} {}", text.width(), status.w);
        assert!(keys.x + keys.w <= status.x);
        assert!(status.x + status.w <= size.0);
    }
}

#[test]
fn midi_that_cannot_start_says_so_only_if_a_restart_may_help() {
    let mut t = Test::new();
    let hint = t.status().to_owned();
    t.studio.midi_started(Err(MidiError::Unsupported));
    assert_eq!(t.status(), hint);
    // macOS gives this one to a program that starts at a bad moment.
    let refused = MidiError::System {
        operation: "connect to the MIDI system",
        status: -304,
    };
    assert!(t.studio.midi_started(Err(refused)));
    let message = "MIDI keyboards cannot be used. Restart Echea to try again.";
    assert_eq!(t.status(), message);
    assert_ne!(t.studio.wake(), Wake::Never, "it goes away by itself");
    t.studio.keyboards.finish_notice();
    t.studio.update();
    assert_eq!(t.status(), hint);
    assert_eq!(t.studio.wake(), Wake::Never);
}

#[test]
fn nothing_sticks_after_random_use() {
    let mut random = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = |limit: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random % limit
    };
    let folder = Folder::new();
    let mut midi = Midi::start(folder.start());
    midi.connect(PIANO, "Stage piano");
    midi.connect(ORGAN, "Organ");
    midi.t.command_shift_k();
    let (mut most_held, mut songs) = (0, 0);
    for _ in 0..10_000 {
        let source = [PIANO, ORGAN][below(2) as usize];
        let (channel, note) = (below(3) as u8, 58 + below(6) as u8);
        match below(64) {
            0..18 => midi.down_on(source, channel, note, 1 + below(127) as u8),
            18..36 => midi.up_on(source, channel, note),
            36 | 37 => {
                midi.input.report(MidiNews::Disconnected(source));
                midi.input.report(connected(source, "Back again"));
            }
            38 => {
                for _ in 0..200 {
                    midi.down_on(source, channel, note, 100);
                    midi.up_on(source, channel, note);
                }
            }
            39 => midi.fill_player(),
            40 => {
                let rate = [44_100, 48_000][below(2) as usize];
                midi.t.news(AudioEvent::SampleRateChanged(rate));
            }
            41 if below(5) == 0 => drop(midi.t.news(AudioEvent::RenderPanicked)),
            42 if below(3) == 0 => {
                midi.t.shortcut('n');
                if midi.t.studio.next_request().is_some() {
                    midi.t.reply(Reply::Button(2));
                }
                assert_eq!(midi.t.notes(), []);
                songs += 1;
            }
            43 => midi.t.key(Key::Space),
            44 => drop(midi.t.shortcut('r')),
            45 => {
                midi.t.studio.set_window_active(false);
                midi.stays_open_for(SPARE_TIME);
                midi.t.studio.set_window_active(true);
            }
            46 => midi.t.play('a'),
            47 => midi.t.lift('a'),
            60 => midi.control_on(source, 64, below(128) as u8),
            61 => midi.control_on(source, 1, below(128) as u8),
            62 => midi.bend_on(source, below(16_384) as i16 - 8_192),
            // Sometimes nothing is rendered for so long that a queue fills up.
            _ => midi.t.wait(below(3) as usize * 700),
        }
        // The pretend device takes a long list of starts for a fault.
        midi.t.device.0.borrow_mut().starts.clear();
        most_held = most_held.max(midi.t.held().len());
    }
    assert!(most_held > 4 && songs > 10, "{most_held}, {songs}");
    midi.t.lift('a');
    // Neither a new device nor Stop may hide a note that sticks from here on.
    if !midi.t.studio.sound.is_open() {
        midi.t.key(Key::Escape);
        midi.down(1);
        midi.t.studio.update();
    }
    assert!(midi.t.studio.sound.is_open());
    midi.disconnect(PIANO);
    midi.disconnect(ORGAN);
    assert!(midi.nothing_sticks());
}

#[test]
fn keep_takes_the_pedal_and_the_wheels_with_the_notes() {
    let mut midi = Midi::new();
    midi.t.key(Key::Space);
    midi.t.wait(4 * STEP);
    midi.down(60);
    midi.t.wait(STEP);
    midi.pedal(true);
    midi.wheel(100);
    midi.bend_on(PIANO, 2_000);
    midi.t.wait(STEP);
    midi.bend_on(PIANO, 0);
    midi.wheel(0);
    midi.pedal(false);
    midi.t.wait(STEP);
    midi.up(60);
    midi.t.wait(STEP);
    let before = midi.t.studio.song().clone();
    assert_eq!(midi.t.notes(), []);
    midi.t.click_on(midi.t.studio.ids.keep);
    assert_eq!(midi.t.notes().len(), 1);
    let [pedal, wheel, bend] =
        [MoveKind::Pedal, MoveKind::Wheel, MoveKind::Bend].map(|kind| moves(&midi.t, kind).len());
    assert_eq!((pedal, wheel, bend), (2, 2, 2));
    assert!(midi.t.undo());
    assert_eq!(*midi.t.studio.song(), before);
}

#[test]
fn keep_takes_letters_and_a_midi_keyboard_together_while_stopped() {
    let mut midi = Midi::new();
    midi.t.command_shift_k();
    midi.down(60);
    midi.t.wait(STEP);
    midi.t.studio.set_input_time(now_nanos());
    midi.t.tap('a');
    midi.up(60);
    midi.t.wait(STEP);
    midi.t.click_on(midi.t.studio.ids.keep);
    let mut pitches: Vec<_> = midi.t.notes().iter().map(|note| note.0).collect();
    pitches.sort_unstable();
    assert_eq!(pitches, [48, 60]);
}

/// A wheel moved across a locked clip and one that is not still reaches the second.
#[test]
fn a_bend_across_a_locked_clip_reaches_the_one_that_is_not_locked() {
    let step = fq_time::TICKS_PER_SIXTEENTH;
    let mut midi = Midi::new();
    let song = midi.t.studio.song();
    let track = song.tracks().next().unwrap().0;
    let locked = song.new_clip_id();
    let first = fq_model::ClipTimes::new(0, 2 * step);
    let rest = fq_model::ClipTimes::new(2 * step, 30 * step);
    midi.t.studio.apply(Command::RemoveClip(ClipId::new(0)));
    let add = Command::AddClip(track, locked, Box::new(fq_model::Clip::new(first)));
    midi.t.studio.apply(add);
    let open = midi.t.studio.song().new_clip_id();
    let add = Command::AddClip(track, open, Box::new(fq_model::Clip::new(rest)));
    midi.t.studio.apply(add);
    midi.t.studio.apply(Command::LockClip(locked, true));
    let before = midi.t.studio.song().clip(locked).unwrap().clone();

    let began = half_a_second_ago();
    midi.t.device.0.borrow_mut().time = began;
    midi.t.shortcut('r');
    let bend = |value| MidiMessage::PitchBend { channel: 0, value };
    let played = [(9_000, bend(4_000)), (17_000, bend(0))];
    for block in 0..100 {
        midi.t.wait(256);
        let block = block * 256..(block + 1) * 256;
        for (at, message) in played.iter().filter(|(at, _)| block.contains(at)) {
            midi.event(PIANO, began + at * 1_000_000_000 / 48_000, *message);
        }
    }
    assert!(midi.t.status().contains("is locked"), "{}", midi.t.status());
    midi.t.key(Key::Space);
    midi.t.wait(512);

    let song = midi.t.studio.song();
    assert_eq!(*song.clip(locked).unwrap(), before);
    let heard = fq_compiler::track_moves(song, track);
    assert!(!heard.is_empty(), "the other clip has the rest of it");
    assert!(heard.iter().all(|new| new.tick >= 2 * step));
}

#[test]
fn a_wheel_or_the_pedal_does_not_start_a_recording_that_waits() {
    let mut midi = Midi::new();
    midi.t.do_it(ActionId::StartOnNote);
    midi.t.shortcut('r');
    midi.pedal(true);
    midi.wheel(127);
    midi.bend_on(PIANO, 8_191);
    midi.t.wait(20_000);
    assert!(midi.t.studio.sound.is_waiting() && midi.t.is_recording());
    // The pedal is still down when the first note comes, so the note is held by it.
    midi.tap(60);
    assert!(!midi.t.studio.sound.is_waiting());
    assert!(midi.t.listen(4_800) > 0.01, "the pedal holds it");
    midi.pedal(false);
    midi.t.wait(STEP);
    midi.t.key(Key::Space);
    midi.t.wait(STEP);
    let pedal = moves(&midi.t, MoveKind::Pedal);
    assert_eq!(
        pedal.first(),
        Some(&(0, 1)),
        "the pedal was recorded from the start"
    );
}

// Pressure and the volume pedals.

impl Midi {
    fn press(&self, value: u8) {
        let message = MidiMessage::ChannelPressure { channel: 0, value };
        self.event(PIANO, now_nanos(), message);
    }

    fn press_key(&self, note: u8, value: u8) {
        let message = MidiMessage::KeyPressure {
            channel: 0,
            note,
            value,
        };
        self.event(PIANO, now_nanos(), message);
    }

    fn swell(&self, value: u8) {
        self.control_on(PIANO, 11, value);
    }
}

#[test]
fn a_midi_keyboard_gives_its_pitch_to_the_chosen_notes() {
    let mut midi = Midi::new();
    midi.t.click(48, 0);
    let id = midi.t.studio.song().notes().next().unwrap().0;
    midi.t.studio.roll().choose_these(&[id]);
    let action = ActionId::Note(crate::piano_roll::NoteAction::PitchFromKeys);
    midi.t.studio.run(action, false, &mut midi.t.text);
    midi.down(64);
    midi.t.wait(1_024);
    midi.up(64);
    midi.t.wait(1_024);
    assert_eq!(midi.t.notes(), [(64, 0, 1)]);
}

/// With an arpeggiator that keeps going.
fn going() -> Midi {
    let mut midi = Midi::new();
    let add = ActionId::AddEffect(fq_devices::arpeggiator::ID);
    midi.t.studio.run(add, false, &mut midi.t.text);
    let song = midi.t.studio.song();
    let (_, track) = song.tracks().next().unwrap();
    let id = track.effects().next().unwrap().0;
    let keep = fq_model::ControlId(fq_devices::arpeggiator::KEEP_GOING.0);
    let set = fq_model::Command::SetControl(id, keep, Some(1.0));
    midi.t.studio.apply(set);
    midi.t.studio.refresh();
    midi
}

impl Midi {
    fn tap_key(&mut self, note: u8) {
        self.down(note);
        self.t.wait(STEP);
        self.up(note);
        self.t.wait(STEP);
    }

    /// Whether anything is still heard after a second.
    fn goes_on(&mut self) -> bool {
        self.t.wait(48_000);
        self.t.listen(24_000) > 0.001
    }
}

#[test]
fn pressing_harder_is_heard_and_goes_with_the_key() {
    let ways: [fn(&Midi, u8); 2] = [Midi::press, |midi, value| midi.press_key(48, value)];
    for way in ways {
        let heard = |pressed| {
            let mut midi = Midi::new();
            midi.t.command_shift_k();
            midi.t.wait(1_024);
            midi.down(48);
            midi.t.wait(1_024);
            way(&midi, pressed);
            midi.t.wait(1_024);
            let heard = midi.t.device.record(STEP);
            (midi, heard)
        };
        let (_, light) = heard(0);
        let (mut midi, hard) = heard(127);
        assert_ne!(light, hard);
        midi.up(48);
        assert!(midi.is_at_rest(), "pressure ends with its key");
    }
}

#[test]
fn pressure_and_swells_are_recorded_and_played_back() {
    let mut midi = Midi::new();
    let info = |t: &Test| t.studio.song().tracks().next().unwrap().1.info().clone();
    let before = info(&midi.t);
    midi.t.shortcut('r');
    midi.t.wait(2 * STEP);
    midi.swell(40);
    midi.down(60);
    midi.t.wait(STEP);
    midi.press(90);
    midi.press_key(60, 70);
    midi.t.wait(STEP);
    midi.press(0);
    midi.swell(127);
    midi.t.wait(STEP);
    midi.up(60);
    midi.t.wait(STEP);
    midi.t.key(Key::Space);
    midi.t.wait(STEP);
    let pressure = moves(&midi.t, MoveKind::Pressure);
    let values: Vec<_> = pressure.iter().map(|point| point.1).collect();
    assert_eq!(values, [90, 0]);
    let swells = moves(&midi.t, MoveKind::Swell);
    assert_eq!(swells[0].1, 40 * 127);
    assert_eq!(swells.last().unwrap().1, MoveKind::FULL_SWELL);
    let song = midi.t.studio.song();
    let track = song.tracks().next().unwrap().1;
    let clip = track.clips().next().unwrap().1;
    let (id, _) = clip.notes().next().unwrap();
    let own = clip.note_moves(id).expect("its own pressure");
    let own = own.points(fq_model::NoteMoveKind::Pressure);
    assert_eq!(own.last().unwrap().1, 70);
    assert_eq!(info(&midi.t), before, "the volume slider does not move");
}

#[test]
fn the_sound_stays_where_the_pedal_left_it_until_the_pedal_moves() {
    type Way = (&'static str, fn(&mut Midi));
    let ways: [Way; 4] = [
        ("nothing", |_| ()),
        ("unplugging", |midi| midi.disconnect(PIANO)),
        ("another track", |midi| {
            midi.t.click_clip(1);
            midi.t.wait(1_024);
            midi.t.click_clip(0);
            midi.t.wait(1_024);
        }),
        ("the sound device closing", |midi| {
            midi.disconnect(PIANO);
            midi.t.studio.set_window_active(false);
            assert!(!midi.stays_open_for(SPARE_TIME));
            midi.t.studio.set_window_active(true);
            midi.t.wait(1_024);
        }),
    ];
    for (name, way) in ways {
        let level = |swell: Option<u8>| {
            let mut midi = Midi::new();
            midi.t.add_track();
            midi.t.click_clip(0);
            midi.t.command_shift_k();
            midi.t.wait(1_024);
            if let Some(swell) = swell {
                midi.swell(swell);
            }
            midi.t.wait(4_800);
            way(&mut midi);
            midi.t.play('a');
            midi.t.wait(2_400);
            midi.t.listen(4_800)
        };
        let full = level(None);
        assert!(full > 0.01, "{name}: {full}");
        assert_eq!(level(Some(0)), 0.0, "{name}");
        let half = level(Some(64)) / full;
        assert!((0.1..0.5).contains(&half), "{name}: {half}");
    }
}

#[test]
fn another_song_starts_at_full() {
    for closes in [false, true] {
        let mut midi = Midi::new();
        midi.swell(0);
        midi.t.wait(4_800);
        if closes {
            midi.disconnect(PIANO);
            midi.t.studio.set_window_active(false);
            assert!(!midi.stays_open_for(SPARE_TIME));
        }
        midi.t
            .studio
            .replace_song(Some(Song::default()), &mut midi.t.text);
        midi.t.studio.set_window_active(true);
        midi.t.command_shift_k();
        midi.t.wait(1_024);
        midi.t.play('a');
        midi.t.wait(2_400);
        assert!(midi.t.listen(4_800) > 0.01, "{closes}");
    }
}

#[test]
fn the_pedal_adds_and_takes_away_notes_of_an_arpeggio() {
    let mut midi = going();
    midi.tap_key(60);
    assert!(midi.goes_on());
    midi.pedal(true);
    midi.tap_key(64);
    // Both notes leave, and with the last of them the arpeggio stops.
    midi.tap_key(60);
    assert!(midi.goes_on(), "the E is left");
    midi.tap_key(64);
    midi.pedal(false);
    assert!(!midi.goes_on());
}

#[test]
fn an_arpeggio_stops_when_its_keyboard_is_unplugged() {
    let mut midi = going();
    midi.tap_key(60);
    assert!(midi.goes_on());
    midi.disconnect(PIANO);
    assert!(!midi.goes_on());
}

#[test]
fn choosing_another_track_leaves_an_arpeggio_going_until_the_keyboard_is_unplugged() {
    let mut midi = going();
    midi.tap_key(60);
    let add = ActionId::AddTrack(fq_model::Track::SYNTH);
    midi.t.studio.run(add, false, &mut midi.t.text);
    midi.t.studio.refresh();
    midi.t.studio.update();
    assert!(midi.goes_on(), "the keyboard is still there");
    midi.disconnect(PIANO);
    assert!(!midi.goes_on());
}

#[test]
fn unplugging_a_keyboard_leaves_an_arpeggio_that_the_letters_started() {
    let mut midi = going();
    midi.t.command_shift_k();
    midi.t.play('a');
    midi.t.wait(STEP);
    midi.t.lift('a');
    midi.t.wait(STEP);
    assert!(midi.goes_on(), "before");
    midi.disconnect(PIANO);
    assert!(midi.goes_on());
}
