//! Starting on the first note, playing slower and choosing the clicks, as a person would.

use fq_model::{ClipId, Command, Note};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};
use fq_ui::{menu::MenuButton, tree::Key};

use super::{file_tests::Folder, live_tests::STEP, tests::Test, *};

/// At 120 beats per minute, in samples.
const BEAT: usize = 4 * STEP;
/// One block of the pretend device.
const BLOCK: usize = 256;

impl Test {
    /// With the keys showing, so that letters play notes.
    fn on_note() -> Self {
        let mut t = Self::with_keys();
        t.do_it(ActionId::StartOnNote);
        t
    }

    /// Where each note is in the song.
    fn click_places(&self) -> Vec<i64> {
        let (_, track) = self.studio.song().tracks().next().unwrap();
        let notes = track.clips().flat_map(|(_, clip)| {
            let start = clip.times().start;
            clip.notes().map(move |(_, note)| start + note.start)
        });
        notes.collect()
    }

    fn cursor_at(&mut self, at: i64) {
        self.studio.tracks.list.timeline().set_cursor(at);
    }

    fn note_starts(&self) -> Vec<i64> {
        self.all_notes().iter().map(|note| note.start).collect()
    }

    /// Opens the menu of this button, and presses these keys in it.
    fn keys_in_menu(&mut self, button: WidgetId, keys: &[Key]) {
        self.focus(button);
        self.key(Key::Enter);
        self.key(Key::Home);
        for key in keys {
            self.key(*key);
        }
    }

    fn ticks_in(&self, button: WidgetId) -> Vec<String> {
        let menu = self.studio.tree.get::<MenuButton>(button).unwrap();
        let ticked = menu.items().iter().filter(|item| item.is_ticked());
        ticked.map(|item| item.label().to_owned()).collect()
    }
}

/// How long a sixteenth lasts at this speed, in samples.
fn step_at(percent: u8) -> usize {
    STEP * 100 / usize::from(percent)
}

#[test]
fn a_recording_that_waits_starts_with_the_first_note_on_the_cursor() {
    let mut t = Test::on_note();
    t.cursor_at(bar_start(1));
    t.shortcut('r');
    t.wait(BEAT * 3);
    assert!(t.studio.sound.is_waiting() && t.is_recording());
    assert_eq!(t.studio.status(), "Waiting for you to play.");
    t.play('a');
    assert!(
        t.listen(BLOCK) > 0.0,
        "heard as quickly as when nothing plays"
    );
    t.wait(STEP);
    t.lift('a');
    t.wait(STEP);
    assert!(!t.studio.sound.is_waiting());
    assert_eq!(t.note_starts(), [bar_start(1)], "on the cursor");
}

#[test]
fn record_or_space_while_waiting_ends_the_wait_and_records_nothing() {
    for with_record in [true, false] {
        let mut t = Test::on_note();
        let before = t.studio.song().clone();
        t.shortcut('r');
        t.wait(BEAT);
        if with_record {
            t.shortcut('r');
        } else {
            t.key(Key::Space);
        }
        assert!(!t.is_recording() && !t.studio.is_playing());
        t.tap('a');
        assert!(*t.studio.song() == before, "a note or a part was added");
    }
}

#[test]
fn with_the_metronome_on_nothing_clicks_until_the_first_note() {
    let mut t = Test::on_note();
    t.do_it(ActionId::Metronome);
    t.shortcut('r');
    assert_eq!(t.listen(BEAT * 2), 0.0);
    t.studio.update();
    t.play('a');
    assert!(t.listen(BLOCK) > 0.0);
}

#[test]
fn start_when_i_play_replaces_the_count_in_and_is_remembered() {
    let folder = Folder::new();
    let mut t = folder.start();
    let menu = t.studio.ids.click_menu;
    // The fourth item.
    t.keys_in_menu(menu, &[Key::Down, Key::Down, Key::Down, Key::Enter]);
    assert_eq!(
        t.ticks_in(menu),
        ["Start when I play", "Nothing", "Straight"]
    );
    t.studio.close(&mut t.text);
    let mut t = folder.launch();
    assert!(t.studio.sound.clicks().start_on_note);
    // Choosing a count-in again takes it away.
    t.do_it(ActionId::CountIn(1));
    assert!(!t.studio.sound.clicks().start_on_note);
    t.shortcut('r');
    assert!(!t.studio.sound.is_waiting());
    assert!(t.studio.sound.count_left().is_some());
}

#[test]
fn a_recording_of_set_length_that_waits_begins_with_the_first_note() {
    let mut t = Test::on_note();
    t.do_it(ActionId::RecordFor(1));
    t.shortcut('r');
    t.wait(BEAT * 6);
    assert!(t.is_recording(), "it waits longer than its length");
    t.play('a');
    t.wait(STEP);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.note_starts(), [0]);
}

#[test]
fn what_is_recorded_slowly_is_on_the_same_beats() {
    for percent in [100, 90, 75, 50] {
        let mut t = Test::with_keys();
        t.do_it(ActionId::Speed(percent));
        t.shortcut('r');
        let sixteenth = step_at(percent);
        // A sixteenth on the second beat, and on two more places five sixteenths apart.
        for gap in [4, 4, 4] {
            t.wait(gap * sixteenth);
            t.play('a');
            t.wait(sixteenth);
            t.lift('a');
        }
        t.wait(sixteenth);
        t.key(Key::Space);
        let block = (BLOCK * usize::from(percent) / 100) as i64 * TICKS_PER_SIXTEENTH / STEP as i64;
        let expected = [4, 9, 14].map(|steps| steps * TICKS_PER_SIXTEENTH);
        let starts = t.note_starts();
        assert_eq!(starts.len(), 3, "{percent}: {starts:?}");
        for (start, expected) in starts.iter().zip(expected) {
            assert!(
                (start - expected).abs() <= 2 * block,
                "{percent}%: {starts:?}"
            );
        }
        assert_eq!(t.studio.song().tempo().bpm(), 120.0);
    }
}

#[test]
fn the_speed_is_not_an_edit_and_shows_beside_the_tempo() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().clone();
    let title = t.title();
    let (menu, slow) = (t.studio.ids.speed_menu, t.studio.ids.slow);
    assert!(!t.is_visible(slow));
    // The third choice.
    t.keys_in_menu(menu, &[Key::Down, Key::Down, Key::Enter]);
    assert_eq!(t.studio.sound.speed(), 75);
    assert_eq!(t.ticks_in(menu), ["75%"]);
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    assert!(t.is_visible(slow));
    assert!(*t.studio.song() == before);
    assert_eq!(t.title(), title);
    assert!(!t.studio.history.can_undo());
    t.click_on(slow);
    assert_eq!(t.studio.sound.speed(), 100);
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.is_visible(slow));
}

#[test]
fn another_song_opens_at_full_speed() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.do_it(ActionId::Speed(50));
    t.command('n', false);
    t.studio.update();
    assert_eq!(t.studio.sound.speed(), 100);
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window_while_slow() {
    let mut t = Test::new();
    t.do_it(ActionId::Speed(75));
    for (w, h) in [
        (640.0, 420.0),
        (760.0, 500.0),
        (1000.0, 700.0),
        (1280.0, 800.0),
    ] {
        t.resize((w, h));
        t.studio.update();
        t.studio.layout(t.size, &mut t.text);
        let tree = &t.studio.tree;
        let ids = tree.children(tree.root()).iter().copied();
        let shown: Vec<_> = ids
            .filter(|id| t.is_visible(*id))
            .map(|id| tree.rect(id))
            .collect();
        assert!(t.is_visible(t.studio.ids.slow), "{w} × {h}");
        for (i, a) in shown.iter().enumerate() {
            let inside = a.x >= 0.0 && a.x + a.w <= w && a.y + a.h <= h;
            assert!(inside, "{a:?} in {w} × {h}");
            for b in &shown[i + 1..] {
                let beside = a.x + a.w <= b.x || b.x + b.w <= a.x;
                let apart = beside || a.y + a.h <= b.y || b.y + b.h <= a.y;
                assert!(apart, "{a:?} and {b:?} in {w} × {h}");
            }
        }
    }
}

#[test]
fn the_click_menu_chooses_parts_of_a_beat_and_strong_beats() {
    let folder = Folder::new();
    let mut t = folder.start();
    let menu = t.studio.ids.click_menu;
    // Past the four choices above and the box for recording only, to "Halves".
    let mut keys = vec![Key::Down; 6];
    keys.push(Key::Enter);
    t.keys_in_menu(menu, &keys);
    assert_eq!(t.studio.sound.clicks().pattern.parts, 2);
    // The boxes are under the items. The first is lit, and each press goes on.
    // Past the nine clicks and the nine swings.
    let mut keys = vec![Key::Down; 18];
    keys.extend([Key::Enter, Key::Right, Key::Enter, Key::Enter]);
    t.keys_in_menu(menu, &keys);
    let beats = t.studio.sound.clicks().pattern.beats;
    assert_eq!(
        beats,
        [Kind::Ordinary, Kind::Strong, Kind::Ordinary, Kind::Ordinary]
    );
    t.studio.close(&mut t.text);
    let t = folder.launch();
    let pattern = t.studio.sound.clicks().pattern;
    assert_eq!((pattern.parts, pattern.beats), (2, beats));
}

#[test]
fn the_record_light_goes_on_and_off_while_it_waits() {
    let mut t = Test::on_note();
    t.shortcut('r');
    assert!(t.studio.pulse_is_lit());
    t.studio.pulse_began -= super::PULSE;
    assert!(!t.studio.pulse_is_lit());
}

#[test]
fn a_new_speed_is_heard_from_the_next_beat_and_no_note_hangs() {
    let mut t = Test::new();
    t.click(60, 0);
    t.click(64, 6);
    t.key(Key::Space);
    t.wait(STEP);
    t.do_it(ActionId::Speed(50));
    assert_eq!(t.studio.sound.speed(), 50);
    assert_eq!(t.studio.sound.applied_speed(), 100, "not before the beat");
    t.wait(BEAT);
    assert_eq!(t.studio.sound.applied_speed(), 50);
    for percent in [75, 100, 90, 50] {
        t.do_it(ActionId::Speed(percent));
        t.wait(BEAT / 2 + STEP);
    }
    t.key(Key::Space);
    assert!(t.is_silent());
}

#[test]
fn a_note_sounds_at_the_same_pitch_at_every_speed() {
    let start = |percent| {
        let mut t = Test::new();
        t.click(60, 0);
        t.is_silent();
        t.do_it(ActionId::Speed(percent));
        t.key(Key::Space);
        // Within the sixteenth that the note lasts.
        t.device.record(STEP / 2)
    };
    let full = start(100);
    assert!(full.0.iter().any(|sample| *sample != 0.0));
    for percent in [90, 75, 50] {
        assert!(start(percent) == full, "{percent}%");
    }
}

#[test]
fn changing_speed_while_it_plays_does_not_click_and_leaves_no_note_hanging() {
    let mut t = Test::new();
    // Held for a beat and a half, with silence after it.
    let note = Note {
        pitch: 60,
        start: 0,
        length: 6 * TICKS_PER_SIXTEENTH,
        velocity: 100,
    };
    let id = t.studio.song().clone().new_note_id();
    t.studio.apply(Command::AddNote(ClipId::new(0), id, note));
    t.is_silent();
    let steepest = |samples: &[f32]| {
        let steps = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0_f32, f32::max)
    };
    let play = |t: &mut Test, change: bool| {
        t.key(Key::Space);
        let mut heard = Vec::new();
        for block in 0..3 * BEAT / BLOCK {
            if change && block % 16 == 1 {
                let percent = [50, 100, 75, 90][block / 16 % 4];
                t.do_it(ActionId::Speed(percent));
            }
            heard.extend(t.device.record(BLOCK).0);
            t.studio.update();
        }
        t.key(Key::Space);
        t.is_silent();
        t.do_it(ActionId::Speed(100));
        heard
    };
    let steady = play(&mut t, false);
    let changed = play(&mut t, true);
    assert!(steepest(&steady) > 0.0);
    assert!(
        steepest(&changed) <= steepest(&steady) * 1.1,
        "{} against {}",
        steepest(&changed),
        steepest(&steady)
    );
    // The note has ended while the song still plays.
    t.key(Key::Space);
    for percent in [50, 100, 75, 50] {
        t.do_it(ActionId::Speed(percent));
        t.wait(BEAT / 4);
    }
    // At half speed, this is past the note's end and well before the loop goes round.
    t.wait(3 * BEAT);
    assert_eq!(t.listen(BEAT / 4), 0.0, "a note hangs");
    assert!(t.studio.is_playing());
}

#[test]
fn the_percentage_is_pressed_by_keys_too() {
    let mut t = Test::new();
    t.do_it(ActionId::Speed(90));
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    t.focus(t.studio.ids.slow);
    t.key(Key::Enter);
    assert_eq!(t.studio.sound.speed(), 100);
}

#[test]
fn in_the_smallest_window_the_speeds_are_beside_record() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    assert!(!t.is_visible(t.studio.ids.speed_menu));
    let menu = t.studio.ids.record_menu;
    t.studio.update();
    let items = t.studio.tree.get::<MenuButton>(menu).unwrap().items();
    let item = items.iter().position(|item| item.label() == "Speed: 50%");
    assert!(item.is_some(), "{items:?}");
    // Keys skip nothing here, as every item can be chosen but Rub out while stopped.
    t.keys_in_menu(menu, &[Key::End, Key::Enter]);
    assert_eq!(t.studio.sound.speed(), 50);
}

#[test]
fn moving_the_cursor_while_waiting_moves_where_the_recording_starts() {
    for bars in [0, 1] {
        let mut t = Test::on_note();
        t.do_it(ActionId::RecordFor(bars));
        t.shortcut('r');
        t.wait(BEAT);
        t.studio.move_cursor(bar_start(2));
        t.wait(BEAT);
        assert!(t.studio.sound.is_waiting() && t.is_recording(), "{bars}");
        t.play('a');
        t.wait(STEP);
        t.lift('a');
        t.wait(STEP);
        assert_eq!(t.click_places(), [bar_start(2)], "{bars}");
    }
}

#[test]
fn rub_out_cannot_be_chosen_while_waiting() {
    let mut t = Test::on_note();
    t.shortcut('r');
    t.wait(BEAT);
    t.do_it(ActionId::RubOut);
    t.studio.update();
    assert!(!t.studio.live.rub.is_on());
    assert!(t.studio.sound.is_waiting() && t.is_recording());
}

#[test]
fn a_wait_ends_with_its_recording() {
    let mut t = Test::on_note();
    t.shortcut('r');
    // As when another instrument is chosen.
    t.studio.stop_recording();
    assert!(!t.studio.is_playing());
    t.tap('a');
    assert!(!t.studio.is_playing());
}

#[test]
fn ending_a_wait_with_a_set_length_records_nothing_and_keeps_the_loop() {
    let mut t = Test::on_note();
    t.do_it(ActionId::RecordFor(1));
    let before = t.studio.song().clone();
    t.shortcut('r');
    t.wait(BEAT);
    assert!(t.studio.sound.is_waiting());
    t.key(Key::Space);
    assert!(!t.is_recording() && !t.studio.is_playing());
    t.tap('a');
    assert!(*t.studio.song() == before);
    assert!(!t.studio.history.can_undo());
}
