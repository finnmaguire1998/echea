//! Chooses a swing as a person would, and plays, records and keeps with it.

use fq_compiler::track_notes;
use fq_model::{Clip, ClipTimes, LoopRange, SoundClip, SoundFile, SoundTimes};

use super::{
    file_tests::Folder,
    live_tests::{LOOP, STEP},
    tests::Test,
    *,
};
use crate::swing::{Amount, Choice};

const MEDIUM: Choice = Choice::Sixteenth(Amount::Medium);
const TRIPLET: Choice = Choice::Sixteenth(Amount::Triplet);
/// Where the swings start in the menu, after the count-in and click choices.
const FIRST: usize = 4;
/// The smallest window.
const LEAST: (f32, f32) = crate::SMALLEST_WINDOW;

impl Test {
    /// With one note on the sixth step, which has finished sounding since it was drawn.
    fn with_note_on_sixth() -> Self {
        let mut t = Self::new();
        t.click(60, 5);
        t.wait(LOOP);
        assert!(t.is_silent());
        t
    }

    fn swing(&self) -> Swing {
        self.studio.song().swing()
    }

    fn choose_swing(&mut self, choice: Choice) {
        self.studio
            .run(ActionId::Swing(choice), false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn swing_items(&self) -> Vec<MenuItem> {
        let menu = self
            .studio
            .tree
            .get::<MenuButton>(self.studio.ids.click_menu);
        menu.unwrap().items()[FIRST..].to_vec()
    }

    /// Which of the choices have a tick.
    fn ticked_swings(&self) -> Vec<Choice> {
        let items = self.swing_items();
        assert_eq!(items.len(), Choice::all().count());
        let choices = Choice::all().zip(items);
        let ticked = choices.filter(|(_, item)| item.is_ticked());
        ticked.map(|(choice, _)| choice).collect()
    }

    /// Opens the menu with the mouse, scrolls to an item if it has to, and clicks it.
    /// Returns whether it had to scroll.
    fn click_in_menu(&mut self, index: usize) -> bool {
        // The sizes of a menu's row, the line between two, and the space at its top.
        const ROW: f32 = 26.0;
        const LINE: f32 = 9.0;
        const INSET: f32 = 4.0;
        let id = self.studio.ids.click_menu;
        let items = self.studio.tree.get::<MenuButton>(id).unwrap().items();
        let lines = |to: usize| {
            items[..=to]
                .iter()
                .filter(|item| item.has_line_above())
                .count()
        };
        let top = index as f32 * ROW + lines(index) as f32 * LINE;
        // The last row is how loud the clicks are.
        let all = (items.len() + 1) as f32 * ROW + (lines(items.len() - 1) + 1) as f32 * LINE;
        self.click_on(id);
        let (owner, popup) = self.studio.tree.popup().expect("the menu is open");
        assert_eq!(owner, id);
        assert!(popup.y >= 0.0 && popup.y + popup.h <= self.size.h);
        let room = popup.h - 2.0 * INSET;
        let scrolls = top + ROW > room;
        if scrolls {
            let point = [popup.x + 20.0, popup.y + 20.0];
            let delta = [0.0, 10_000.0];
            self.send(Event::Scroll { point, delta });
        }
        let down = if scrolls { all - room } else { 0.0 };
        let y = popup.y + INSET + top - down + ROW / 2.0;
        self.down([popup.x + 20.0, y]);
        self.send(Event::PointerUp {
            point: [popup.x + 20.0, y],
        });
        assert!(self.studio.tree.popup().is_none(), "{index}");
        scrolls
    }

    /// The start and end of every note as it is heard, in order.
    fn heard_times(&self) -> Vec<(i64, i64)> {
        let notes = track_notes(self.studio.song(), self.studio.tracks.chosen);
        let mut notes: Vec<_> = notes
            .iter()
            .map(|note| (note.start, note.start + note.length))
            .collect();
        notes.sort_unstable();
        notes
    }
}

#[test]
fn every_swing_can_be_chosen_in_the_menu() {
    for size in [(1280.0, 800.0), LEAST] {
        let mut t = Test::new();
        t.click(60, 1);
        t.resize(size);
        let notes = t.all_notes();
        assert_eq!(t.ticked_swings(), [Choice::Straight]);
        for (place, choice) in Choice::all().enumerate().skip(1) {
            t.focus(t.studio.ids.click_menu);
            t.key(Key::Enter);
            t.key(Key::Home);
            (0..FIRST + place).for_each(|_| t.key(Key::Down));
            t.key(Key::Enter);
            assert_eq!(t.swing(), choice.swing());
            assert_eq!(t.ticked_swings(), [choice]);
            let expected = format!("Swing: {}. Your notes are not changed.", choice.name());
            assert_eq!(t.status(), expected);
            assert_eq!(t.all_notes(), notes);
        }
        // And back from the last to the first with the mouse.
        let mut scrolled = 0;
        for (place, choice) in Choice::all()
            .enumerate()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            scrolled += usize::from(t.click_in_menu(FIRST + place));
            assert_eq!(
                (t.swing(), t.ticked_swings()),
                (choice.swing(), vec![choice])
            );
            assert_eq!(t.all_notes(), notes);
        }
        assert_eq!(scrolled > 0, size == LEAST, "{size:?} {scrolled}");
        assert_eq!(t.status(), "The song now plays straight.");
    }
}

#[test]
fn the_menu_has_the_choices_in_groups() {
    let t = Test::new();
    let names = [
        "Straight",
        "1/16 light",
        "1/16 medium",
        "1/16 strong",
        "1/16 triplet",
        "1/8 light",
        "1/8 medium",
        "1/8 strong",
        "1/8 triplet",
    ];
    let expected = names.map(|name| {
        let item = MenuItem::new(name).ticked(name == "Straight");
        match name {
            "Straight" | "1/16 light" | "1/8 light" => item.line_above(),
            _ => item,
        }
    });
    assert_eq!(t.swing_items(), expected);
}

#[test]
fn a_swing_is_one_step_to_undo_and_the_tick_follows() {
    let mut t = Test::new();
    t.choose_swing(MEDIUM);
    t.choose_swing(TRIPLET);
    t.choose_swing(Choice::Straight);
    assert_eq!(t.status(), "The song now plays straight.");
    for expected in [TRIPLET, MEDIUM, Choice::Straight] {
        assert!(t.undo());
        assert_eq!(
            (t.swing(), t.ticked_swings()),
            (expected.swing(), vec![expected])
        );
    }
    assert!(!t.undo());
    for expected in [MEDIUM, TRIPLET, Choice::Straight] {
        assert!(t.redo());
        assert_eq!(
            (t.swing(), t.ticked_swings()),
            (expected.swing(), vec![expected])
        );
    }
}

#[test]
fn find_lists_every_swing() {
    let mut t = Test::new();
    let entries = t.studio.entries();
    let swings = entries.iter().filter_map(|entry| match entry.action {
        ActionId::Swing(choice) => Some((choice, entry.name.as_str(), entry.reason)),
        _ => None,
    });
    let swings: Vec<_> = swings.collect();
    assert!(swings.iter().map(|(choice, ..)| *choice).eq(Choice::all()));
    assert_eq!(swings[0], (Choice::Straight, "Swing: straight", None));
    assert_eq!(swings[2], (MEDIUM, "Swing: 1/16 medium", None));
    for choice in Choice::all().skip(1).chain([Choice::Straight]) {
        assert!(t.choose_in_box(ActionId::Swing(choice)));
        assert_eq!(
            (t.swing(), t.ticked_swings()),
            (choice.swing(), vec![choice])
        );
    }
}

#[test]
fn a_swing_that_is_not_in_the_menu_ticks_nothing_and_another_song_has_its_own() {
    let folder = Folder::new();
    let mut t = folder.start();
    let odd = Swing {
        grid: GridSize::Eighth,
        late: 1_000,
    };
    t.studio.apply(Command::SetSwing(odd));
    assert_eq!(t.ticked_swings(), []);
    t.save_as(folder.join("Odd.echea"));
    t.choose_swing(TRIPLET);
    t.save_as(folder.join("Triplet.echea"));
    t.open(folder.join("Odd.echea"));
    assert_eq!((t.swing(), t.ticked_swings()), (odd, vec![]));
    t.open(folder.join("Triplet.echea"));
    assert_eq!(
        (t.swing(), t.ticked_swings()),
        (TRIPLET.swing(), vec![TRIPLET])
    );
}

/// When the first sound comes after this many samples, in samples.
fn sounds_after(t: &mut Test, frames: usize) -> usize {
    let (left, _) = t.device.record(frames);
    left.iter().position(|sample| *sample != 0.0).unwrap()
}

#[test]
fn it_is_heard_at_once_while_the_song_plays() {
    let mut t = Test::with_note_on_sixth();
    t.key(Key::Space);
    t.wait(4 * STEP);
    t.choose_swing(TRIPLET);
    assert!(t.studio.is_playing());
    // A third of a step late.
    let waited = sounds_after(&mut t, 2 * STEP);
    assert!(waited.abs_diff(STEP * 4 / 3) <= 2, "{waited}");
}

#[test]
fn the_playhead_touches_each_note_when_it_sounds() {
    let mut t = Test::with_note_on_sixth();
    t.choose_swing(TRIPLET);
    t.key(Key::Space);
    let waited = sounds_after(&mut t, 7 * STEP);
    assert!(waited.abs_diff(STEP * 16 / 3) <= 2, "{waited}");
    // Seven steps have been played, and the seventh ends where a pair does not.
    t.studio.update();
    let expected = 7 * TICKS_PER_SIXTEENTH - TICKS_PER_SIXTEENTH / 4;
    let playhead = t.studio.playhead().unwrap();
    assert!((playhead - expected).abs() <= 2, "{playhead}");
    assert_eq!(t.studio.tracks.list.timeline().playhead(), Some(playhead));
    assert!((t.studio.shown_place() as f64 - playhead as f64).abs() <= 2.0);
}

#[test]
fn play_starts_with_the_note_at_the_cursor() {
    let mut t = Test::with_note_on_sixth();
    t.choose_swing(TRIPLET);
    t.studio
        .tracks
        .list
        .timeline()
        .set_cursor(5 * TICKS_PER_SIXTEENTH);
    t.key(Key::Space);
    assert!(sounds_after(&mut t, STEP) <= 1);
    // So does moving the cursor there while it plays.
    t.wait(20 * STEP);
    t.studio.move_cursor(5 * TICKS_PER_SIXTEENTH);
    t.wait(1);
    let playhead = t.studio.playhead().unwrap();
    assert!((playhead - 5 * TICKS_PER_SIXTEENTH).abs() < 200);
}

#[test]
fn swing_never_starts_the_song_past_its_loop() {
    let mut t = Test::new();
    let step = TICKS_PER_SIXTEENTH;
    // It ends in the middle of a pair.
    t.studio.apply(Command::SetLoop(LoopRange {
        start: 0,
        length: 5 * step + 100,
        on: true,
    }));
    t.choose_swing(TRIPLET);
    assert_eq!(t.studio.heard_from(5 * step), 5 * step);
    assert_eq!(t.studio.heard_from(3 * step), 3 * step + step / 3);
}

/// Plays a few notes between the steps, over a loop that plays, and adds them to the song.
/// Returns where they are heard after that.
fn played(choice: Choice, records: bool) -> Vec<(i64, i64)> {
    played_after(|t| t.choose_swing(choice), records)
}

/// As [`played`], with the swing chosen this way.
fn played_after(swing: impl FnOnce(&mut Test), records: bool) -> Vec<(i64, i64)> {
    let mut t = Test::with_keys();
    swing(&mut t);
    t.key(Key::Space);
    if records {
        t.shortcut('r');
    }
    for (letter, wait, hold) in [
        ('a', STEP * 5 / 4, STEP / 2),
        ('s', STEP * 2 / 3, STEP * 2),
        ('d', STEP * 7 / 3, STEP * 3 / 4),
        ('f', STEP / 5, STEP),
    ] {
        t.wait(wait);
        t.play(letter);
        t.wait(hold);
        t.lift(letter);
    }
    t.wait(STEP);
    if !records {
        t.click_on(t.studio.ids.keep);
    }
    assert!(t.studio.sound.is_playing());
    t.heard_times()
}

#[test]
fn what_is_recorded_or_kept_is_heard_back_where_it_was_played() {
    for records in [true, false] {
        let straight = played(Choice::Straight, records);
        assert_eq!(straight.len(), 4);
        for choice in Choice::all().skip(1) {
            let heard = played(choice, records);
            assert_eq!(heard.len(), 4);
            for (new, old) in heard.iter().zip(&straight) {
                let away = (new.0 - old.0).abs().max((new.1 - old.1).abs());
                assert!(away <= 2, "{choice:?} {records}: {new:?} for {old:?}");
            }
        }
    }
}

#[test]
fn what_is_recorded_or_kept_on_a_track_with_its_own_swing_is_heard_where_it_was_played() {
    let own = |t: &mut Test| {
        let id = t.studio.tracks.chosen;
        t.studio.choose_track_swing(id, Some(TRIPLET.swing()));
    };
    for records in [true, false] {
        let straight = played(Choice::Straight, records);
        let heard = played_after(own, records);
        assert_eq!(heard.len(), 4);
        for (new, old) in heard.iter().zip(&straight) {
            let away = (new.0 - old.0).abs().max((new.1 - old.1).abs());
            assert!(away <= 2, "{records}: {new:?} for {old:?}");
        }
    }
}

#[test]
fn a_tracks_swing_changes_what_is_heard_while_the_song_plays() {
    let mut t = Test::with_keys();
    t.click(60, 5);
    let id = t.studio.tracks.chosen;
    t.key(Key::Space);
    t.studio.choose_track_swing(id, Some(TRIPLET.swing()));
    assert!(t.studio.sound.is_playing());
    let written = 5 * TICKS_PER_SIXTEENTH;
    let heard = track_notes(t.studio.song(), id);
    assert_eq!(heard[0].start, TRIPLET.swing().heard(written));
}

#[test]
fn what_is_recorded_moves_with_the_rest_when_the_swing_changes() {
    let mut t = Test::with_keys();
    t.choose_swing(TRIPLET);
    t.key(Key::Space);
    t.shortcut('r');
    // On the second step as it is heard.
    t.wait(STEP * 4 / 3);
    t.tap('a');
    t.shortcut('r');
    t.wait(LOOP / 2);
    let start = t.all_notes()[0].start;
    assert!((start - TICKS_PER_SIXTEENTH).abs() < 200, "{start}");
    t.choose_swing(Choice::Straight);
    assert_eq!(t.heard_times()[0].0, start);
}

#[test]
fn kept_notes_from_a_stopped_song_start_at_the_cursor() {
    let mut t = Test::with_keys();
    t.choose_swing(TRIPLET);
    let at = 5 * TICKS_PER_SIXTEENTH;
    t.studio.tracks.list.timeline().set_cursor(at);
    t.tap('a');
    t.click_on(t.studio.ids.keep);
    assert!((t.all_notes()[0].start - at).abs() <= 1);
}

#[test]
fn crowded_low_notes_are_marked_the_same_with_swing() {
    let step = TICKS_PER_SIXTEENTH;
    let notes = [
        // One step is as long as they must be together, and swing makes this one shorter.
        (36, step, 2 * step),
        (38, step, 2 * step),
        (41, 5 * step, 7 * step),
        (42, 5 * step + 700, 7 * step),
        (60, 9 * step, 10 * step),
    ];
    let mut t = Test::with_notes(&notes);
    let marks = |t: &Test| {
        let (track, clip) = (t.studio.tracks.chosen, t.studio.tracks.clip);
        let crowding = crate::crowded::Crowding::of(t.studio.song(), track, clip);
        crowding.marked().clone()
    };
    let straight = marks(&t);
    assert_eq!(straight.len(), 4);
    for choice in Choice::all() {
        t.choose_swing(choice);
        assert_eq!(marks(&t), straight, "{choice:?}");
    }
    // A clip that starts in the middle of a pair and repeats.
    let id = t.studio.tracks.clip.unwrap();
    let track = t.studio.tracks.chosen;
    let times = ClipTimes::new(step, 8 * step).with_edges(step, 30 * step);
    t.studio
        .apply(Command::ChangeClip(id, track, times.unwrap()));
    let clip: &Clip = t.studio.song().clip(id).unwrap();
    assert!(clip.times().passes().count() > 3);
    t.choose_swing(Choice::Straight);
    let straight = marks(&t);
    assert_eq!(straight.len(), 4);
    for choice in Choice::all() {
        t.choose_swing(choice);
        assert_eq!(marks(&t), straight, "{choice:?}");
    }
}

#[test]
fn a_clip_saved_as_midi_keeps_the_notes_that_swing_plays_after_its_end() {
    let step = TICKS_PER_SIXTEENTH;
    let mut t = Test::with_notes(&[(60, 0, step), (62, 3 * step / 2, 2 * step)]);
    let (track, clip) = (t.studio.tracks.chosen, t.studio.tracks.clip);
    // It begins on a step that swing plays late.
    let times = ClipTimes::new(step, 2 * step);
    t.studio
        .apply(Command::ChangeClip(clip.unwrap(), track, times));
    for choice in Choice::all() {
        t.choose_swing(choice);
        let (_, part) = t.studio.chosen_part().unwrap();
        assert_eq!(part.notes.len(), 2, "{choice:?}");
        assert_eq!(part.notes[0].start, 0, "{choice:?}");
    }
}

#[test]
fn play_misses_nothing_of_a_sound_that_starts_at_the_cursor() {
    let step = TICKS_PER_SIXTEENTH;
    let mut t = Test::new();
    let sound = SoundFile {
        file: format!("{:016x}.wav", 1),
        name: "Loop.wav".into(),
        sample_rate: 48_000,
        frames: 96_000,
    };
    let times = SoundTimes::whole(3 * step, &sound);
    let song = t.studio.song();
    let (track, clip) = (song.new_track_id(), song.new_clip_id());
    let new = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
    for command in [
        Command::AddTrack(track, 1, Box::new(new)),
        Command::AddSoundClip(track, clip, Box::new(SoundClip { sound, times })),
    ] {
        t.studio.apply(command);
    }
    assert!(t.studio.song().track(track).unwrap().sound_clips().count() == 1);
    t.choose_swing(TRIPLET);
    // Sound files do not swing, so this starts where it is written.
    assert_eq!(t.studio.heard_from(3 * step), 3 * step);
    assert_eq!(t.studio.heard_from(5 * step), 5 * step + step / 3);
}

#[test]
fn rubbing_out_takes_the_notes_that_are_heard_while_the_key_is_down() {
    // The note on step 5 is heard a third of a step later.
    for (from, to, left) in [(51, 56, 0), (45, 52, 1), (51, 53, 1)] {
        let mut t = Test::with_keys();
        t.click(48, 5);
        t.choose_swing(TRIPLET);
        t.key(Key::Space);
        t.wait(STEP / 2);
        t.studio.run(ActionId::RubOut, false, &mut t.text);
        assert!(t.studio.is_rubbing());
        t.wait(from * STEP / 10 - STEP / 2);
        t.play('a');
        t.wait((to - from) * STEP / 10);
        t.lift('a');
        t.wait(3 * STEP);
        assert_eq!(t.all_notes().len(), left, "{from} to {to}");
    }
}

#[test]
fn a_set_number_of_bars_is_heard_back_where_it_was_played() {
    let played = |choice| {
        let mut t = Test::with_keys();
        t.studio.choose_record_length(1);
        t.choose_swing(choice);
        t.shortcut('r');
        for (letter, wait, hold) in [
            ('a', STEP * 5 / 4, STEP / 2),
            ('s', STEP * 2 / 3, STEP * 2),
            // Held past the end of the bar.
            ('d', STEP * 7 / 3, STEP * 12),
        ] {
            t.wait(wait);
            t.play(letter);
            t.wait(hold);
            t.lift(letter);
        }
        assert!(!t.is_recording());
        t.heard_times()
    };
    let straight = played(Choice::Straight);
    assert_eq!(straight.len(), 3);
    for choice in Choice::all().skip(1) {
        let heard = played(choice);
        assert_eq!(heard.len(), 3);
        for (new, old) in heard.iter().zip(&straight) {
            let away = (new.0 - old.0).abs().max((new.1 - old.1).abs());
            assert!(away <= 2, "{choice:?}: {new:?} for {old:?}");
        }
    }
}

impl Test {
    /// Right-clicks the name of the track at this place, then opens its list of swings.
    fn open_track_swings(&mut self, place: usize) {
        let [name, ..] = self.studio.tracks.list.controls(place);
        let area = self.studio.tree.rect(name);
        self.secondary([area.x + 30.0, area.y + 8.0]);
        self.choose_context("Swing…");
    }

    fn own_swing(&self, place: usize) -> Option<Swing> {
        let id = self.studio.track_at(place).unwrap();
        self.studio.song().track(id).unwrap().swing()
    }

    fn ticked_context(&self) -> Vec<String> {
        let items = self.context().into_iter();
        let ticked = items.filter(MenuItem::is_ticked);
        ticked.map(|item| item.label().to_owned()).collect()
    }
}

#[test]
fn a_track_takes_a_swing_of_its_own_from_its_menu_in_one_step() {
    let mut t = Test::new();
    t.studio.add_track(Track::SYNTH, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.open_track_swings(0);
    let names: Vec<_> = t.context().iter().map(|i| i.label().to_owned()).collect();
    assert_eq!(names[0], "Same as the song");
    assert_eq!(names.len(), 1 + Choice::all().count());
    assert_eq!(t.ticked_context(), ["Same as the song"]);
    t.choose_context("1/16 triplet");
    assert_eq!(t.own_swing(0), Some(TRIPLET.swing()));
    assert_eq!(t.own_swing(1), None, "only that one");
    assert_eq!(t.swing(), Swing::STRAIGHT);
    t.open_track_swings(0);
    assert_eq!(t.ticked_context(), ["1/16 triplet"]);
    // Escape changes nothing.
    t.key(Key::Escape);
    assert_eq!(t.own_swing(0), Some(TRIPLET.swing()));
    // The song's swing leaves it alone.
    t.choose_swing(MEDIUM);
    assert_eq!(t.own_swing(0), Some(TRIPLET.swing()));
    t.undo();
    t.undo();
    assert_eq!(t.own_swing(0), None);
    assert_eq!(t.swing(), Swing::STRAIGHT);
}

#[test]
fn the_row_menu_and_find_reach_the_swings_and_a_duplicate_copies_it() {
    let mut t = Test::new();
    t.studio.run(
        ActionId::Track(crate::track_list::Choice::Swing),
        false,
        &mut t.text,
    );
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.choose_context("Straight");
    assert_eq!(t.own_swing(0), Some(Swing::STRAIGHT));
    t.studio.run(
        ActionId::Track(crate::track_list::Choice::Duplicate),
        false,
        &mut t.text,
    );
    t.studio.refresh();
    assert_eq!(t.own_swing(1), Some(Swing::STRAIGHT));
    t.open_track_swings(0);
    t.choose_context("Same as the song");
    assert_eq!(t.own_swing(0), None);
}

#[test]
fn playing_starts_where_a_swung_track_is_heard() {
    let mut t = Test::new();
    t.open_track_swings(0);
    t.choose_context("1/16 triplet");
    let id = t.studio.track_at(0).unwrap();
    let swing = t.studio.song().swing_of(id);
    // The note on the sixth step is heard late, and playing starts before it.
    assert_eq!(swing, TRIPLET.swing());
    t.click(60, 5);
    let heard = track_notes(t.studio.song(), id);
    assert_eq!(
        heard[0].start,
        swing.heard(5 * fq_time::TICKS_PER_SIXTEENTH)
    );
    // It is the only track, so playing from there starts where its note is heard.
    let written = 5 * fq_time::TICKS_PER_SIXTEENTH;
    assert_eq!(t.studio.heard_from(written), swing.heard(written));
}

#[test]
fn help_on_the_name_of_a_swung_track_says_its_swing() {
    let mut t = Test::new();
    t.open_track_swings(0);
    t.choose_context("1/16 triplet");
    let [name, ..] = t.studio.tracks.list.controls(0);
    t.move_to(t.middle(name));
    t.rest();
    let help = t.help().expect("it has something to say");
    assert!(
        help.ends_with("Swing of this track: 1/16 triplet"),
        "{help}"
    );
}

#[test]
fn a_tracks_swing_can_be_chosen_from_find_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize(super::action_tests::SMALLEST);
    // There is no list of tracks at this size, so this goes by Find.
    let swing = ActionId::Track(crate::track_list::Choice::Swing);
    t.studio.run(swing, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.choose_context("1/16 triplet");
    assert_eq!(t.own_swing(0), Some(TRIPLET.swing()));
}
