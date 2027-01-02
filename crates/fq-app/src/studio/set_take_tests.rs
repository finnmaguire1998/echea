//! Recording a set number of bars, which then go round.

use fq_model::{LoopRange, MoveKind, Note};
use fq_platform::midi::{MidiEvent, MidiInput, MidiMessage, MidiNews, MidiSource, MidiSourceId};
use fq_time::bar_start;

use super::{
    file_tests::Folder,
    live_tests::STEP,
    tests::{FakeMidi, Test},
    *,
};

const BAR: usize = 16 * STEP;
const STEP_TICKS: i64 = TICKS_PER_SIXTEENTH;

impl Test {
    fn set_to(bars: u8) -> Self {
        let mut t = Self::with_keys();
        t.studio.choose_record_length(bars);
        t
    }

    /// The start and length of every part of the chosen track.
    fn part_times(&self) -> Vec<(i64, i64)> {
        let song = self.studio.song();
        let track = song.track(self.studio.tracks.chosen).unwrap();
        let mut parts: Vec<_> = track
            .clips()
            .map(|(_, clip)| (clip.times().start, clip.times().length))
            .collect();
        parts.sort_unstable();
        parts
    }

    fn loop_now(&self) -> LoopRange {
        self.studio.song().loop_range()
    }

    fn bars_shown(&self) -> String {
        let id = self.studio.ids.position;
        self.studio.tree.get::<Position>(id).unwrap().text().into()
    }

    /// The start and length of each note, to the nearest step.
    fn in_steps(&self) -> Vec<(i64, i64)> {
        let near = |ticks: i64| (ticks + STEP_TICKS / 2) / STEP_TICKS;
        let mut notes: Vec<_> = self
            .all_notes()
            .iter()
            .map(|note| (near(note.start), near(note.length)))
            .collect();
        notes.sort_unstable();
        notes
    }

    /// Empties the part that a new song starts with, so that a take has to make its own.
    fn with_no_part(mut self) -> Self {
        let clips: Vec<_> = self
            .studio
            .song()
            .tracks()
            .flat_map(|(_, track)| track.clips().map(|(id, _)| id))
            .collect();
        for clip in clips {
            self.studio.apply(Command::RemoveClip(clip));
        }
        self.studio.history.end_step();
        self.studio.show_song();
        self
    }
}

fn whole(bars: u8) -> LoopRange {
    LoopRange {
        start: 0,
        length: bar_start(bars.into()),
        on: true,
    }
}

#[test]
fn each_length_records_exactly_that_many_bars_and_then_goes_round_them() {
    for bars in [1, 2, 4, 8] {
        let mut t = Test::set_to(bars).with_no_part();
        t.shortcut('r');
        t.wait(STEP);
        // Held past the end.
        t.play('a');
        t.wait(usize::from(bars) * BAR);
        assert!(!t.is_recording(), "{bars}");
        assert!(t.studio.is_playing(), "the song plays on");
        t.lift('a');
        t.wait(STEP);
        let length = bar_start(bars.into());
        assert_eq!(t.part_times(), [(0, length)], "{bars}");
        assert_eq!(t.in_steps(), [(1, i64::from(bars) * 16 - 1)], "{bars}");
        let note = t.all_notes()[0];
        assert_eq!(note.start + note.length, length, "cut at the end");
        assert_eq!(t.loop_now(), whole(bars));
        // It goes round without recording any more.
        t.tap('s');
        assert_eq!(t.all_notes().len(), 1);
    }
}

#[test]
fn with_a_count_in_an_early_note_is_kept_on_the_first_beat() {
    for bars in [1, 2, 4, 8] {
        let mut t = Test::set_to(bars).with_no_part();
        t.studio.change_clicks(Clicks::default());
        t.shortcut('r');
        t.wait(BAR - STEP / 2);
        t.play('a');
        t.wait(STEP);
        t.lift('a');
        t.wait(usize::from(bars) * BAR);
        assert!(!t.is_recording(), "{bars}");
        let note = t.all_notes()[0];
        assert_eq!(note.start, 0, "{bars}");
        assert_eq!(t.part_times(), [(0, bar_start(bars.into()))]);
        assert_eq!(t.loop_now(), whole(bars));
    }
}

#[test]
fn while_the_song_plays_it_records_from_the_next_bar_line() {
    let mut t = Test::set_to(1).with_no_part();
    // Off, so that the song goes on to the next bar line.
    t.studio.apply(Command::SetLoop(LoopRange {
        on: false,
        ..t.loop_now()
    }));
    t.studio.history.end_step();
    t.studio.apply(Command::SetLoop(LoopRange {
        start: 0,
        length: bar_start(1),
        on: false,
    }));
    t.studio.history.end_step();
    t.studio.toggle_playing();
    t.wait(STEP);
    t.shortcut('r');
    // Too soon to be recorded.
    t.tap('s');
    t.wait(BAR - 4 * STEP);
    // Just before the bar line, which keeps it.
    t.play('a');
    t.wait(2 * STEP);
    t.lift('a');
    t.wait(BAR);
    assert!(!t.is_recording());
    let bar = bar_start(1);
    assert_eq!(t.part_times(), [(bar, bar)]);
    let notes = t.all_notes();
    assert_eq!(notes.len(), 1);
    // From the start of its part.
    assert_eq!(notes[0].start, 0);
    let looped = LoopRange {
        start: bar,
        length: bar,
        on: true,
    };
    assert_eq!(t.loop_now(), looped);
}

#[test]
fn in_a_loop_that_ends_at_the_next_bar_line_it_records_from_the_loops_start() {
    let mut t = Test::set_to(2).with_no_part();
    t.studio.apply(Command::SetLoop(whole(2)));
    t.studio.history.end_step();
    t.studio.toggle_playing();
    t.wait(BAR + STEP);
    t.shortcut('r');
    t.wait(BAR);
    t.play('a');
    t.wait(STEP);
    t.lift('a');
    t.wait(2 * BAR);
    assert!(!t.is_recording());
    assert_eq!(t.loop_now(), whole(2));
    assert_eq!(t.part_times(), [(0, bar_start(2))]);
    assert_eq!(t.in_steps(), [(1, 1)]);
}

#[test]
fn stopping_early_keeps_what_was_played_and_leaves_the_loop_as_it_was() {
    let mut t = Test::set_to(4).with_no_part();
    let before = t.loop_now();
    t.shortcut('r');
    t.wait(STEP);
    t.play('a');
    t.wait(2 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert!(!t.is_recording());
    assert_eq!(t.in_steps(), [(1, 2)]);
    assert_eq!(t.loop_now(), before);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.all_notes().len(), 1);
}

#[test]
fn stopping_with_nothing_played_leaves_nothing_to_undo() {
    for stop in [true, false] {
        let mut t = Test::set_to(4);
        let before = t.loop_now();
        let could_undo = t.studio.history.can_undo();
        t.shortcut('r');
        t.wait(2 * STEP);
        if stop {
            t.studio.toggle_playing();
        } else {
            t.shortcut('r');
        }
        t.wait(STEP);
        assert_eq!(t.loop_now(), before);
        assert_eq!(t.studio.history.can_undo(), could_undo);
    }
}

#[test]
fn one_undo_takes_back_the_notes_the_part_and_the_loop() {
    let mut t = Test::set_to(1).with_no_part();
    let before = t.studio.song().clone();
    t.shortcut('r');
    t.wait(STEP);
    t.tap('a');
    t.tap('s');
    t.wait(BAR);
    assert_eq!(t.all_notes().len(), 2);
    t.undo();
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_part_that_is_there_already_gets_the_new_notes() {
    let mut t = Test::set_to(2);
    let had = t.part_times();
    t.click(60, 8);
    t.shortcut('r');
    t.wait(STEP);
    t.tap('a');
    t.wait(2 * BAR);
    assert_eq!(t.part_times(), had);
    assert_eq!(t.all_notes().len(), 2);
}

#[test]
fn the_position_counts_down_the_bars_that_are_left() {
    let mut t = Test::set_to(4);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.bars_shown(), "4 bars");
    t.wait(2 * BAR);
    assert_eq!(t.bars_shown(), "2 bars");
    t.wait(BAR);
    assert_eq!(t.bars_shown(), "1 bar");
    t.wait(BAR);
    assert_eq!(t.bars_shown().split('.').count(), 3);
}

#[test]
fn a_midi_keyboard_and_its_pedal_are_recorded_to_the_end() {
    let mut t = Test::set_to(1).with_no_part();
    let mut input = FakeMidi::default();
    let receive = t.studio.take_midi_receiver().expect("the first time");
    input.start(receive).unwrap();
    t.studio.midi_started(Ok(Box::new(input.clone())));
    let source = MidiSourceId(1);
    input.report(MidiNews::Connected(MidiSource {
        id: source,
        name: "Keys".into(),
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
    t.shortcut('r');
    t.wait(STEP);
    let pedal = MidiMessage::ControlChange {
        channel: 0,
        controller: 64,
        value: 127,
    };
    send(&mut t, pedal);
    let wheel = MidiMessage::ControlChange {
        channel: 0,
        controller: 1,
        value: 90,
    };
    send(&mut t, wheel);
    let on = MidiMessage::NoteOn {
        channel: 0,
        note: 48,
        velocity: 100,
    };
    send(&mut t, on);
    t.wait(2 * BAR);
    assert!(!t.is_recording());
    let notes: Vec<Note> = t.all_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].start + notes[0].length, bar_start(1));
    let song = t.studio.song();
    let track = song.track(t.studio.tracks.chosen).unwrap();
    let moves = track
        .clips()
        .any(|(_, clip)| clip.moves(MoveKind::Pedal).next().is_some());
    assert!(moves, "the pedal was recorded");
    let wheeled = track
        .clips()
        .any(|(_, clip)| clip.moves(MoveKind::Wheel).next().is_some());
    assert!(wheeled, "the wheel was recorded");
}

#[test]
fn the_length_is_chosen_from_the_menu_by_keyboard_and_remembered() {
    let folder = Folder::new();
    let mut t = Test::with_folder(Some(&folder.join("Data")));
    t.rest();
    t.focus(t.studio.ids.record_menu);
    for key in [
        Key::Enter,
        Key::Home,
        Key::Down,
        Key::Down,
        Key::Down,
        Key::Enter,
    ] {
        t.key(key);
    }
    assert_eq!(t.studio.record_bars, 4);
    t.studio.close(&mut t.text);
    let t = Test::with_folder(Some(&folder.join("Data")));
    assert_eq!(t.studio.record_bars, 4);
}

#[test]
fn until_i_stop_records_as_before() {
    let mut t = Test::set_to(0);
    let before = t.loop_now();
    t.shortcut('r');
    t.wait(5 * BAR);
    assert!(t.is_recording());
    assert_eq!(t.loop_now(), before);
}

#[test]
fn it_goes_round_without_a_gap_or_a_stuck_note() {
    // From stopped, and while playing, where the loop is set as the song runs.
    for playing in [false, true] {
        let mut t = Test::set_to(1).with_no_part();
        if playing {
            t.studio.toggle_playing();
            t.wait(STEP);
        }
        t.shortcut('r');
        t.wait(STEP);
        let mut last = t.studio.sound.position().unwrap();
        let mut wraps = 0;
        // The take begins at once from stopped, and at the next bar line while playing.
        let down = if playing { 20 } else { 8 };
        for step in 0..4 * BAR / STEP {
            // Down inside the take, and still held as it first goes round.
            if step == down {
                t.play('a');
            }
            if step == down + 20 {
                assert!(!t.is_recording(), "{playing}");
                t.lift('a');
            }
            t.wait(STEP);
            let now = t.studio.sound.position().unwrap();
            let passed = (now - last).rem_euclid(bar_start(1));
            assert!(
                (passed - STEP_TICKS).abs() <= 2,
                "{playing}: {last} to {now}"
            );
            wraps += i32::from(now < last);
            last = now;
        }
        assert!(wraps >= 2, "{playing}");
        assert_eq!(t.all_notes().len(), 1, "{playing}");
        // With the notes taken out, nothing is left sounding.
        t.shortcut('z');
        t.wait(2 * BAR);
        assert!(t.listen(STEP) < 1e-4, "{playing}: nothing still sounds");
    }
}

#[test]
fn a_take_that_ends_under_a_held_pointer_still_has_its_whole_part() {
    let mut t = Test::set_to(4).with_no_part();
    t.shortcut('r');
    t.wait(2 * BAR + STEP);
    t.play('a');
    let point = t.middle(t.studio.ids.time);
    t.down(point);
    t.wait(2 * BAR);
    assert!(!t.is_recording());
    t.send(Event::PointerCancel);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.all_notes().len(), 1);
    assert_eq!(t.part_times(), [(0, bar_start(4))]);
    assert_eq!(t.loop_now(), whole(4));
}

#[test]
fn a_jump_while_it_records_ends_the_take() {
    let mut t = Test::set_to(2).with_no_part();
    let before = t.loop_now();
    t.studio.apply(Command::SetLoop(whole(3)));
    t.studio.history.end_step();
    let before = LoopRange {
        length: whole(3).length,
        ..before
    };
    t.shortcut('r');
    t.wait(STEP);
    t.tap('a');
    t.studio.move_cursor(bar_start(1));
    assert!(!t.is_recording());
    t.wait(STEP);
    assert_eq!(t.all_notes().len(), 1);
    assert_eq!(t.loop_now(), before, "the loop is as it was");
}

#[test]
fn a_hit_just_before_the_loop_goes_round_is_short_and_on_the_first_beat() {
    let mut t = Test::set_to(2).with_no_part();
    t.studio.apply(Command::SetLoop(LoopRange {
        start: 0,
        length: bar_start(1),
        on: true,
    }));
    t.studio.history.end_step();
    t.studio.toggle_playing();
    t.wait(STEP);
    t.shortcut('r');
    t.wait(BAR - STEP - STEP / 2);
    t.play('a');
    t.wait(STEP / 4);
    t.lift('a');
    t.wait(3 * BAR);
    assert!(!t.is_recording());
    let note = t.all_notes()[0];
    assert_eq!(note.start, 0);
    assert!(note.length < STEP_TICKS, "{}", note.length);
}

#[test]
fn stopping_early_keeps_the_pedal_when_no_note_was_played() {
    let mut t = Test::set_to(4);
    let mut input = FakeMidi::default();
    let receive = t.studio.take_midi_receiver().expect("the first time");
    input.start(receive).unwrap();
    t.studio.midi_started(Ok(Box::new(input.clone())));
    let source = MidiSourceId(1);
    input.report(MidiNews::Connected(MidiSource {
        id: source,
        name: "Keys".into(),
    }));
    t.studio.update();
    t.shortcut('r');
    t.wait(STEP);
    for value in [127, 0] {
        input.send(MidiEvent {
            source,
            time_nanos: fq_platform::clock::now_nanos(),
            message: MidiMessage::ControlChange {
                channel: 0,
                controller: 64,
                value,
            },
        });
        t.studio.update();
        t.wait(STEP);
    }
    t.shortcut('r');
    t.wait(STEP);
    let song = t.studio.song();
    let track = song.track(t.studio.tracks.chosen).unwrap();
    let moves = track
        .clips()
        .any(|(_, clip)| clip.moves(MoveKind::Pedal).next().is_some());
    assert!(moves, "the pedal was kept");
}

#[test]
fn a_note_played_just_before_the_end_is_kept_however_late_the_studio_looks() {
    let mut t = Test::set_to(1).with_no_part();
    t.shortcut('r');
    t.wait(BAR - STEP);
    t.play('a');
    // The song passes the end of the take before the studio looks again.
    t.listen(2 * STEP);
    t.studio.update();
    assert!(!t.is_recording());
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.all_notes().len(), 1);
    assert!(!t.studio.live.can_keep());
}

#[test]
fn on_a_new_track_the_empty_part_makes_way_for_one_of_the_full_length() {
    let mut t = Test::set_to(4);
    assert_eq!(t.part_times(), [(0, bar_start(2))], "what a new song has");
    t.shortcut('r');
    // Held from late in the second bar into the third.
    t.wait(28 * STEP);
    t.play('a');
    t.wait(8 * STEP);
    t.lift('a');
    t.wait(2 * BAR);
    assert!(!t.is_recording());
    assert_eq!(t.part_times(), [(0, bar_start(4))]);
    assert_eq!(t.in_steps(), [(28, 8)]);
    t.shortcut('z');
    assert_eq!(t.part_times(), [(0, bar_start(2))], "one undo");
    assert!(t.all_notes().is_empty());
}

#[test]
fn the_pressure_on_a_key_is_recorded_with_its_note() {
    let mut t = Test::set_to(1).with_no_part();
    let mut input = FakeMidi::default();
    let receive = t.studio.take_midi_receiver().expect("the first time");
    input.start(receive).unwrap();
    t.studio.midi_started(Ok(Box::new(input.clone())));
    let source = MidiSourceId(1);
    input.report(MidiNews::Connected(MidiSource {
        id: source,
        name: "Keys".into(),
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
    t.shortcut('r');
    t.wait(STEP);
    let on = MidiMessage::NoteOn {
        channel: 0,
        note: 48,
        velocity: 100,
    };
    send(&mut t, on);
    t.wait(STEP);
    let press = MidiMessage::KeyPressure {
        channel: 0,
        note: 48,
        value: 70,
    };
    send(&mut t, press);
    t.wait(2 * BAR);
    assert!(!t.is_recording());
    let song = t.studio.song();
    let track = song.track(t.studio.tracks.chosen).unwrap();
    let clip = track.clips().next().unwrap().1;
    let (id, _) = clip.notes().next().unwrap();
    let own = clip.note_moves(id).expect("its own pressure");
    let points = own.points(fq_model::NoteMoveKind::Pressure);
    assert_eq!(points.first().map(|point| point.1), Some(0), "{points:?}");
    assert_eq!(points.last().map(|point| point.1), Some(70), "{points:?}");
}
