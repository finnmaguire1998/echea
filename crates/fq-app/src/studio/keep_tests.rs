//! Uses Keep as a person would.

use fq_model::{Clip, ClipId, ClipTimes};
use fq_time::bar_start;

use super::{
    file_tests::Folder,
    live_tests::{LOOP, STEP},
    tests::Test,
    *,
};

impl Test {
    fn keep(&mut self) {
        self.click_on(self.studio.ids.keep);
    }

    fn keep_is_usable(&self) -> bool {
        self.studio.shows_keep
    }
}

fn shift_command_r() -> Event {
    Event::KeyDown {
        key: Key::Character('r'),
        modifiers: fq_ui::tree::Modifiers {
            command: true,
            shift: true,
            ..Default::default()
        },
        repeat: false,
    }
}

/// Playing, with the loop on, and Record off.
fn playing() -> Test {
    let mut t = Test::with_keys();
    t.key(Key::Space);
    t.wait(4 * STEP);
    t
}

#[test]
fn keep_adds_the_last_time_round_and_then_the_one_before() {
    let mut t = playing();
    t.tap('a');
    t.wait(LOOP);
    t.tap('s');
    assert_eq!(t.notes(), [], "nothing was recorded");
    t.keep();
    assert_eq!(t.notes(), [(50, 6, 1)]);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Kept 1 note. Press Keep again for what you played before that.")
    );
    assert!(t.undo());
    assert_eq!(t.notes(), []);
    t.keep();
    assert_eq!(t.notes(), [(48, 4, 1)]);
    assert_eq!(t.studio.note_message.as_deref(), Some("Kept 1 note."));
}

#[test]
fn keep_is_faint_with_nothing_to_keep_and_the_shortcut_says_why() {
    let mut t = Test::with_keys();
    assert!(!t.keep_is_usable());
    assert_eq!(
        t.studio.refusal(ActionId::Keep),
        Some("Play something first.")
    );
    t.send(shift_command_r());
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("There is nothing to keep yet. Play something first.")
    );
    t.tap('a');
    assert!(t.keep_is_usable());
}

#[test]
fn keep_is_faint_while_recording_and_recorded_notes_are_not_remembered() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(4 * STEP);
    assert!(!t.keep_is_usable());
    assert_eq!(
        t.studio.refusal(ActionId::Keep),
        Some("Your notes are being recorded.")
    );
    t.tap('a');
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.notes().len(), 1);
    assert!(!t.keep_is_usable());
}

#[test]
fn keep_works_while_the_song_is_stopped_and_starts_at_the_cursor() {
    let mut t = Test::with_keys();
    t.tap('a');
    t.tap('s');
    assert!(!t.studio.is_playing());
    t.keep();
    let notes = t.notes();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert_eq!((notes[0].0, notes[0].1), (48, 0));
    assert_eq!(notes[1].0, 50);
    assert!(!t.studio.is_playing(), "Keep starts nothing");
    assert!(t.undo());
    assert_eq!(t.notes(), [], "one step");
}

#[test]
fn another_song_forgets_what_was_played() {
    let mut t = playing();
    t.tap('a');
    assert!(t.keep_is_usable());
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.wait(512);
    assert!(!t.keep_is_usable());
}

#[test]
fn notes_from_before_record_stay_remembered() {
    let mut t = playing();
    t.tap('a');
    t.shortcut('r');
    t.wait(2 * STEP);
    t.tap('s');
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.notes().len(), 1);
    t.keep();
    assert_eq!(t.notes().len(), 2);
}

#[test]
fn keeping_the_same_notes_twice_says_they_are_there() {
    let mut t = playing();
    t.tap('a');
    t.keep();
    assert_eq!(t.notes().len(), 1);
    t.wait(LOOP - 2 * STEP);
    t.tap('a');
    t.keep();
    assert_eq!(t.notes().len(), 1);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Those notes are in the song already.")
    );
}

#[test]
fn the_notes_go_to_the_track_they_were_played_on() {
    let mut t = playing();
    t.tap('a');
    let first = t.studio.tracks.chosen;
    t.add_track();
    assert_ne!(t.studio.tracks.chosen, first);
    t.keep();
    assert_eq!(t.studio.tracks.chosen, first, "its clip is chosen");
    let track = t.studio.song().track(first).unwrap();
    assert_eq!(
        track.clips().map(|(_, c)| c.notes().count()).sum::<usize>(),
        1
    );
}

#[test]
fn a_track_that_is_gone_drops_its_notes() {
    let mut t = playing();
    t.tap('a');
    t.add_track();
    t.wait(STEP);
    t.tap('s');
    let delete = ActionId::Track(crate::track_list::Choice::Delete);
    t.studio.run(delete, false, &mut t.text);
    t.wait(STEP);
    t.keep();
    assert_eq!(t.notes().len(), 1);
    assert_eq!(t.notes()[0].0, 48);
}

#[test]
fn keep_is_shift_command_r_and_is_found() {
    let mut t = playing();
    t.tap('a');
    t.send(shift_command_r());
    assert_eq!(t.notes().len(), 1);
    assert_eq!(
        t.studio.name_of(ActionId::Keep),
        "Keep what you just played"
    );
}

#[test]
fn keep_goes_from_the_cursor_while_stopped() {
    let mut t = Test::with_keys();
    t.click_ruler(1);
    t.tap('a');
    t.keep();
    let notes = t.all_notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].start, fq_time::bar_start(1));
}

#[test]
fn keep_works_with_the_loop_off() {
    let mut t = Test::with_keys();
    t.studio.run(ActionId::Loop, false, &mut t.text);
    t.tap('s');
    t.key(Key::Space);
    t.wait(4 * STEP);
    t.tap('a');
    t.keep();
    assert_eq!(t.notes().len(), 1);
}

#[test]
fn a_full_song_keeps_nothing_and_forgets_nothing() {
    let mut t = playing();
    for i in 0..Song::MOST_NOTES as i64 {
        let note = fq_model::Note {
            pitch: 72 + (i % 40) as u8,
            start: i / 40 * 10,
            length: 5,
            velocity: 1,
        };
        let id = t.studio.song().new_note_id();
        let add = Command::AddNote(fq_model::ClipId::new(0), id, note);
        t.studio.history.apply(add).unwrap();
    }
    t.studio.show_song();
    t.tap('a');
    t.keep();
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("The song has no room for these notes.")
    );
    assert_eq!(t.notes().len(), Song::MOST_NOTES);
    assert!(t.keep_is_usable());
    t.undo();
    t.keep();
    assert!(t.notes().contains(&(48, 4, 1)), "once there is room");
}

#[test]
fn notes_played_while_stopped_keep_their_distances() {
    const SECOND: u64 = 1_000_000_000;
    let mut t = Test::with_keys();
    for (letter, at) in [('a', 10 * SECOND), ('s', 11 * SECOND)] {
        t.studio.set_input_time(at);
        t.play(letter);
        t.wait(STEP);
        t.studio.set_input_time(at + SECOND / 4);
        t.lift(letter);
        t.wait(STEP);
    }
    t.studio.set_input_time(12 * SECOND);
    t.keep();
    // At 120 beats a minute, a second is eight sixteenths.
    assert_eq!(t.notes(), [(48, 0, 2), (50, 8, 2)]);
}

/// Takes out the first clip and puts this one on the first track instead.
fn with_clip(t: &mut Test, times: ClipTimes) {
    let song = t.studio.song();
    let track = song.tracks().next().unwrap().0;
    t.studio.apply(Command::RemoveClip(ClipId::new(0)));
    let clip = Box::new(Clip::new(times));
    t.studio
        .apply(Command::AddClip(track, ClipId::new(1), clip));
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

/// Stopped at this bar with the loop off, then playing for this long before a note.
fn play_from_bar(t: &mut Test, bar: i64, steps: usize) {
    t.studio.run(ActionId::Loop, false, &mut t.text);
    t.click_ruler(bar);
    t.key(Key::Space);
    t.wait(steps * STEP);
    t.tap('a');
}

#[test]
fn keep_writes_into_a_clip_that_starts_at_bar_5() {
    let mut t = Test::with_keys();
    let length = 16 * fq_time::TICKS_PER_SIXTEENTH;
    with_clip(&mut t, ClipTimes::new(bar_start(4), length));
    play_from_bar(&mut t, 4, 4);
    t.keep();
    assert_eq!(clip_count(&t), 1);
    assert_eq!(t.notes(), [(48, 4, 1)], "from the start of the clip");
}

#[test]
fn keep_in_the_second_repeat_of_a_clip_writes_where_it_repeats() {
    let mut t = Test::with_keys();
    let length = 16 * fq_time::TICKS_PER_SIXTEENTH;
    let times = ClipTimes::new(0, length);
    with_clip(&mut t, times.with_edges(0, 2 * length).unwrap());
    play_from_bar(&mut t, 0, 20);
    t.keep();
    assert_eq!(clip_count(&t), 1);
    assert_eq!(t.notes(), [(48, 4, 1)]);
}

#[test]
fn keep_where_there_is_no_clip_makes_one() {
    let mut t = Test::with_keys();
    let length = 16 * fq_time::TICKS_PER_SIXTEENTH;
    with_clip(&mut t, ClipTimes::new(bar_start(4), length));
    play_from_bar(&mut t, 0, 4);
    t.keep();
    assert_eq!(clip_count(&t), 2);
    let track = t.studio.song().tracks().next().unwrap().1;
    let starts: Vec<_> = (track.clips())
        .flat_map(|(_, clip)| {
            let start = clip.times().start;
            clip.notes().map(move |(_, note)| start + note.start)
        })
        .collect();
    assert_eq!(starts.len(), 1);
    assert!(starts[0] < bar_start(4), "{starts:?}");
}

#[test]
fn keep_survives_a_crash() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.command_shift_k();
    t.save_as(folder.join("Tune.echea"));
    t.tap('a');
    t.keep();
    assert_eq!(t.notes().len(), 1);
    let song = t.studio.song().clone();
    folder.crash(t);
    let mut t = folder.start();
    t.press("“Tune”", "Restore");
    assert_eq!(*t.studio.song(), song);
}

fn clip_count(t: &Test) -> usize {
    let tracks = t.studio.song().tracks();
    tracks.map(|(_, track)| track.clips().count()).sum()
}

#[test]
fn keep_does_nothing_in_the_middle_of_a_drag() {
    let mut t = playing();
    t.tap('a');
    t.studio.show_mixer();
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    let fader = t.studio.tree.rect(t.studio.mixer.strip(0).fader);
    let from = [fader.x + fader.w / 2.0, fader.y + fader.h / 2.0];
    t.down(from);
    let to = [from[0], from[1] + 20.0];
    t.send(Event::PointerMove { point: to });
    t.send(shift_command_r());
    assert_eq!(t.notes(), []);
    assert!(t.studio.shows_mixer_panel(), "the Mixer stays");
    t.send(Event::PointerUp { point: to });
    t.send(shift_command_r());
    assert_eq!(t.notes().len(), 1, "once the drag ends");
}
