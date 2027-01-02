//! The count-in, and how the metronome clicks.

use fq_platform::audio::AudioEvent;
use fq_time::bar_start;

use super::{file_tests::Folder, live_tests::STEP, tests::Test, *};

/// At 120 beats per minute, in samples.
const BEAT: usize = 4 * STEP;
const BAR: usize = 4 * BEAT;
/// One block of the pretend device.
const BLOCK: usize = 256;

impl Test {
    /// With a count-in of one bar, as it is the first time.
    fn counting() -> Self {
        let mut t = Self::with_keys();
        t.studio.change_clicks(Clicks::default());
        t
    }

    fn change_clicks(&mut self, change: impl FnOnce(&mut Clicks)) {
        let mut clicks = self.studio.sound.clicks();
        change(&mut clicks);
        self.studio.change_clicks(clicks);
    }

    fn position(&self) -> &str {
        let id = self.studio.ids.position;
        self.studio.tree.get::<Position>(id).unwrap().text()
    }

    fn set_cursor(&mut self, at: i64) {
        self.studio.tracks.list.timeline().set_cursor(at);
    }

    /// The start and length of each note, in ticks.
    fn times(&self) -> Vec<(i64, i64)> {
        let notes = self.all_notes().into_iter();
        notes.map(|note| (note.start, note.length)).collect()
    }

    /// Plays until something sounds, and returns after how many samples that was.
    fn first_sound(&mut self) -> usize {
        for blocks in 0..2_000 {
            let (left, _) = self.device.record(BLOCK);
            self.studio.update();
            if let Some(at) = left.iter().position(|sample| *sample != 0.0) {
                return blocks * BLOCK + at;
            }
        }
        panic!("it stays silent");
    }

    /// Opens the menu beside the metronome's button, and presses these keys in it.
    fn in_click_menu(&mut self, keys: &[Key]) {
        self.focus(self.studio.ids.click_menu);
        self.key(Key::Enter);
        self.key(Key::Home);
        for key in keys {
            self.key(*key);
        }
    }
}

#[test]
fn recording_starts_one_bar_after_record_is_pressed() {
    let mut t = Test::counting();
    t.click(60, 0);
    assert!(t.is_silent(), "the new note was heard");
    // So that only the song is heard.
    t.change_clicks(|clicks| clicks.level = 0.0);
    t.shortcut('r');
    assert!(t.is_recording() && t.studio.is_playing());
    let waited = t.first_sound();
    assert!(waited.abs_diff(BAR) <= BLOCK, "{waited}");
    // The song is at the same place as if it had just started without a count.
    t.play('a');
    t.wait(STEP);
    t.lift('a');
    t.wait(STEP);
    let (start, length) = t.times()[1];
    assert!(start <= 2 * BLOCK as i64 * 4, "{start}");
    assert!((length - TICKS_PER_SIXTEENTH).abs() < 1_000, "{length}");
}

#[test]
fn the_position_says_how_many_beats_are_left() {
    let mut t = Test::counting();
    t.set_cursor(bar_start(3));
    let before = t.position().to_owned();
    t.shortcut('r');
    let mut seen = vec![t.position().to_owned()];
    for _ in 0..4 {
        t.wait(BEAT / 2);
        seen.push(t.position().to_owned());
        assert!(t.studio.status().contains("after the count"));
        assert_eq!(t.studio.playhead(), None);
        t.wait(BEAT / 2);
    }
    assert_eq!(seen, ["4", "4", "3", "2", "1"], "after {before}");
    t.wait(BEAT / 2);
    assert_eq!(t.position(), "4.1.3");
    assert!(t.studio.status().starts_with("Recording."));
}

#[test]
fn the_count_is_heard_with_the_metronome_off_and_the_song_has_no_clicks_then() {
    for bars in 1..=2 {
        let mut t = Test::counting();
        t.change_clicks(|clicks| clicks.count_in = bars);
        t.shortcut('r');
        for beat in 0..4 * bars {
            assert!(t.listen(BEAT / 2) > 0.1, "{beat}");
            t.studio.update();
            assert_eq!(t.listen(BEAT / 2), 0.0, "{beat}");
            t.studio.update();
        }
        for _ in 0..4 {
            assert_eq!(t.listen(BEAT), 0.0);
            t.studio.update();
        }
        assert!(!t.studio.sound.has_metronome());
    }
}

#[test]
fn stopping_during_the_count_records_nothing_and_moves_nothing() {
    for with_record in [true, false] {
        let mut t = Test::counting();
        t.click(60, 0);
        // It has played before, so it has a place to carry on from.
        t.key(Key::Space);
        t.wait(BEAT);
        t.key(Key::Space);
        t.wait(BLOCK);
        let stopped = t.studio.sound.stopped_at();
        assert!(stopped.is_some());
        t.set_cursor(bar_start(1));
        let before = t.studio.song().clone();
        t.shortcut('r');
        t.wait(BEAT * 7 / 2 + STEP + BLOCK);
        // Early enough to be on the first beat, if there were one.
        t.play('a');
        t.wait(BLOCK);
        if with_record {
            t.shortcut('r');
        } else {
            t.key(Key::Space);
        }
        assert!(!t.is_recording() && !t.studio.is_playing());
        t.wait(BEAT);
        t.lift('a');
        t.wait(BAR);
        assert!(*t.studio.song() == before);
        assert_eq!(t.studio.sound.stopped_at(), stopped);
        assert_eq!(t.studio.tracks.list.timeline().cursor(), bar_start(1));
        assert_eq!(t.position(), "2.1.1");
        assert!(t.is_silent());
    }
}

#[test]
fn a_note_just_before_the_first_beat_is_on_it() {
    // How long before the beat, for how long, and the length it should have.
    for (before, held, length) in [
        (STEP * 7 / 8, STEP / 4, Some(STEP / 4)),
        (STEP * 7 / 8, STEP * 3 / 2, Some(STEP)),
        (STEP / 2, STEP * 3, Some(STEP * 5 / 2)),
        (STEP * 5 / 4, STEP / 2, None),
        (STEP * 5 / 4, STEP * 3, None),
    ] {
        let mut t = Test::counting();
        t.set_cursor(bar_start(2));
        t.shortcut('r');
        t.wait(BAR - before);
        t.play('a');
        assert_eq!(t.held().len(), 1);
        t.wait(held);
        t.lift('a');
        t.wait(BEAT);
        // The pretend device is faster than the clock, so only another note says that the song
        // has begun.
        t.tap('s');
        let mut times = t.times();
        times.retain(|(start, _)| *start < TICKS_PER_SIXTEENTH);
        let Some(length) = length else {
            assert_eq!(times, [], "{before} {held}");
            continue;
        };
        // The first note of a clip that starts there.
        let [(0, recorded)] = times[..] else {
            panic!("{times:?} for {before} {held}");
        };
        let (_, clip) = t
            .studio
            .song()
            .tracks()
            .next()
            .unwrap()
            .1
            .clips()
            .last()
            .unwrap();
        assert_eq!(clip.times().start, bar_start(2));
        let ticks = (length as f64 * TICKS_PER_SIXTEENTH as f64 / STEP as f64) as i64;
        let block = BLOCK as i64 * TICKS_PER_SIXTEENTH / STEP as i64;
        assert!((recorded - ticks).abs() <= 2 * block, "{recorded} {ticks}");
    }
}

#[test]
fn notes_before_the_count_ends_can_still_be_kept() {
    let mut t = Test::counting();
    t.shortcut('r');
    t.wait(BEAT);
    t.tap('a');
    t.key(Key::Space);
    assert_eq!(t.all_notes(), []);
    assert!(t.studio.live.can_keep());
}

#[test]
fn record_while_the_song_plays_starts_at_once() {
    let mut t = Test::counting();
    t.click(60, 0);
    t.key(Key::Space);
    t.wait(BEAT);
    t.shortcut('r');
    assert_eq!(t.studio.sound.count_left(), None);
    t.tap('a');
    assert_eq!(t.all_notes().len(), 2);
    // Record then stops only the recording.
    t.shortcut('r');
    assert!(t.studio.is_playing() && !t.is_recording());
    // Play never counts.
    t.key(Key::Space);
    t.key(Key::Space);
    assert_eq!(t.studio.sound.count_left(), None);
}

#[test]
fn moving_the_cursor_during_the_count_starts_it_again_from_there() {
    let mut t = Test::counting();
    t.shortcut('r');
    t.wait(3 * BEAT);
    // Past the end of the song, where Record may start too.
    t.studio.move_cursor(bar_start(8));
    t.wait(BLOCK);
    assert_eq!(t.position(), "4");
    t.wait(3 * BEAT + STEP);
    assert_eq!(t.position(), "1");
    t.wait(BEAT);
    assert!(t.position().starts_with("9.1."), "{}", t.position());
}

#[test]
fn the_count_waits_for_the_sound_device() {
    let mut t = Test::new();
    t.studio.change_clicks(Clicks::default());
    t.click(60, 0);
    t.studio.sound.forget_last_use();
    t.studio.update();
    t.change_clicks(|clicks| clicks.level = 0.0);
    t.set_slow(true);
    t.shortcut('r');
    t.wait(BEAT);
    assert_eq!(t.studio.sound.count_left(), Some(bar_start(1)));
    assert_eq!(t.position(), "4");
    t.set_slow(false);
    t.studio.update();
    let waited = t.first_sound();
    assert!(waited.abs_diff(BAR) <= BLOCK, "{waited}");
    // Another device starts it again, but only while it goes on.
    t.key(Key::Space);
    t.shortcut('r');
    t.wait(2 * BEAT);
    let changed = || AudioEvent::SampleRateChanged(44_100);
    t.device.0.borrow_mut().events.push_back(changed());
    t.studio.update();
    assert_eq!(t.studio.sound.count_left(), Some(bar_start(1)));
    t.wait(5 * BEAT);
    assert_eq!(t.studio.sound.count_left(), None);
    t.device.0.borrow_mut().events.push_back(changed());
    t.studio.update();
    assert!(t.is_recording());
    assert_eq!(t.studio.sound.count_left(), None);
}

#[test]
fn the_metronome_can_click_only_while_recording() {
    let mut t = Test::counting();
    t.change_clicks(|clicks| {
        clicks.count_in = 0;
        clicks.only_recording = true;
    });
    t.click_on(t.studio.ids.click);
    t.key(Key::Space);
    assert_eq!(t.listen(BAR), 0.0);
    t.shortcut('r');
    t.listen(BLOCK);
    assert!(t.listen(BAR) > 0.1);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.listen(BAR), 0.0);
    assert!(t.studio.sound.has_metronome(), "its button stays lit");
    // Without the tick, it is heard at once.
    t.change_clicks(|clicks| clicks.only_recording = false);
    t.listen(BLOCK);
    assert!(t.listen(BAR) > 0.1);
}

#[test]
fn the_menu_changes_the_clicks_and_they_are_remembered() {
    let folder = Folder::new();
    let mut t = folder.start();
    let song = t.studio.song().clone();
    let name = |t: &Test, index: usize| {
        let menu = t.studio.tree.get::<MenuButton>(t.studio.ids.click_menu);
        menu.unwrap().items()[index].clone()
    };
    assert_eq!(name(&t, 1), MenuItem::new("Count in 1 bar").ticked(true));
    t.in_click_menu(&[Key::Down, Key::Down, Key::Enter]);
    assert_eq!(name(&t, 1), MenuItem::new("Count in 1 bar"));
    assert_eq!(name(&t, 2), MenuItem::new("Count in 2 bars").ticked(true));
    t.in_click_menu(&[Key::Down, Key::Down, Key::Down, Key::Down, Key::Enter]);
    t.in_click_menu(&[Key::End, Key::Left, Key::Left]);
    assert!(t.studio.tree.popup().is_some(), "the level leaves it open");
    t.key(Key::Escape);
    let expected = Clicks {
        count_in: 2,
        level: 0.9,
        only_recording: true,
        ..Clicks::default()
    };
    assert_eq!(t.studio.sound.clicks(), expected);
    assert!(*t.studio.song() == song);
    assert!(!t.undo(), "there is nothing to undo");
    drop(t);
    let folder = folder.join("Data");
    assert_eq!(click_file::load(Some(&folder)), expected);
    let t = Test::as_opened(Some(&folder));
    let kept = t.studio.sound.clicks();
    assert_eq!((kept.level, kept.only_recording), (0.9, true));
    assert_eq!(name(&t, 2), MenuItem::new("Count in 2 bars").ticked(true));
    assert!(t.studio.sound.clicks().only_recording);
}

#[test]
fn an_export_is_the_same_whatever_the_clicks_are() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    let mut files = Vec::new();
    for (index, (on, clicks)) in [
        (false, Clicks::default()),
        (
            true,
            Clicks {
                count_in: 2,
                level: 2.0,
                only_recording: false,
                ..Clicks::default()
            },
        ),
        (
            true,
            Clicks {
                count_in: 0,
                level: 0.0,
                only_recording: true,
                ..Clicks::default()
            },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if t.studio.sound.has_metronome() != on {
            t.click_on(t.studio.ids.click);
        }
        t.studio.change_clicks(clicks);
        // Once during a count as well.
        if index == 1 {
            t.shortcut('r');
        }
        let file = folder.join(&format!("{index}.wav"));
        t.export();
        t.export_to(file.clone());
        t.finish();
        if index == 1 {
            t.key(Key::Space);
        }
        files.push(std::fs::read(file).unwrap());
    }
    assert!(files[0].len() > 1_000);
    assert!(files[0] == files[1] && files[0] == files[2]);
}
