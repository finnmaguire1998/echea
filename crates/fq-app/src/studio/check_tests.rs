//! Exports a song with something wrong, as a person would.

use fq_model::{Chain, Command, Effect};

use super::{file_tests::Folder, tests::Test, *};
use crate::{
    check_window::{MOST, TICK, View},
    windows::Place,
};

/// Three tracks with a note on each, and no loop to end after.
fn song(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.click(60, 0);
    t
}

impl Test {
    fn mute_track(&mut self, place: usize) {
        self.studio.change_info(place, |info| info.muted = true);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn check_view(&self) -> Option<View> {
        let open = self
            .studio
            .tree
            .get::<crate::shell::Shell>(self.studio.tree.root())
            .unwrap()
            .is_check_open();
        open.then(|| self.studio.check_window.view(&self.studio.tree).clone())
    }

    fn asks_where(&mut self) -> bool {
        matches!(
            self.studio.next_request(),
            Some(Request::ChoosePlace { .. })
        )
    }
}

#[test]
fn a_song_with_nothing_wrong_exports_as_before() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.export();
    assert_eq!(t.check_view(), None);
    assert!(t.asks_where());
}

#[test]
fn a_muted_track_is_mentioned_first_and_export_anyway_carries_on() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.mute_track(0);
    t.export();
    let view = t.check_view().expect("the list opens");
    assert_eq!(view.lines, ["1 track is muted: Track 1"]);
    assert!(!t.asks_where(), "not yet");
    let [export, ..] = t.studio.check_window.buttons();
    assert_eq!(t.focused(), Some(export));
    t.click_on(export);
    assert_eq!(t.check_view(), None);
    assert!(t.asks_where());
}

#[test]
fn cancel_and_escape_export_nothing() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.mute_track(0);
    t.export();
    let [_, cancel, _] = t.studio.check_window.buttons();
    t.click_on(cancel);
    assert_eq!(t.check_view(), None);
    t.export();
    t.key(Key::Escape);
    assert_eq!(t.check_view(), None);
    assert!(!t.asks_where());
}

#[test]
fn shortcuts_do_nothing_behind_the_list() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.mute_track(0);
    t.export();
    t.shortcut('3');
    assert_ne!(t.studio.shell().shown_panel(), MIXER);
}

#[test]
fn a_song_can_be_told_not_to_mention_muted_tracks() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.mute_track(0);
    t.export();
    let [_, cancel, tick] = t.studio.check_window.buttons();
    assert_eq!(t.check_view().unwrap().quiet_about_muted, Some(false));
    t.click_on(tick);
    let view = t.check_view().unwrap();
    assert_eq!(view.quiet_about_muted, Some(true), "{TICK}");
    assert!(view.lines.is_empty());
    // The words beside the dot take it off and put it on again.
    let dot = t.studio.tree.rect(tick);
    let words = [dot.x + dot.w + 20.0, dot.y + dot.h / 2.0];
    t.drag(words, words);
    assert_eq!(t.check_view().unwrap().quiet_about_muted, Some(false));
    t.drag(words, words);
    assert_eq!(t.check_view().unwrap().quiet_about_muted, Some(true));
    t.click_on(cancel);
    t.export();
    assert_eq!(t.check_view(), None, "and it is remembered");
    assert!(t.asks_where());
}

#[test]
fn a_press_on_a_line_goes_there() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.studio.run(
        ActionId::AddTrack(fq_model::Track::SYNTH),
        false,
        &mut t.text,
    );
    t.studio.refresh();
    assert_eq!(t.chosen_track(), 1);
    t.mute_track(0);
    t.export();
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.check_view(), None);
    assert_eq!(t.chosen_track(), 0);
    assert!(!t.asks_where());
}

#[test]
fn only_six_lines_show_at_once() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.mute_track(0);
    t.export();
    let mut view = t.check_view().unwrap();
    view.lines = (1..=9).map(|n| format!("Line {n}")).collect();
    t.studio
        .check_window
        .show(&mut t.studio.tree, view, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.is_visible(t.studio.check_window.line(MOST - 1)));
}

#[test]
fn find_opens_it_even_when_nothing_is_wrong() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.studio.run(ActionId::CheckSong, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let view = t.check_view().expect("it opens");
    assert!(view.lines.is_empty() && !view.exporting);
    let [export, close, _] = t.studio.check_window.buttons();
    assert!(!t.is_visible(export));
    assert_eq!(t.focused(), Some(close));
}

#[test]
fn a_solo_is_mentioned_before_an_export() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.studio.toggle_solo(0);
    t.export();
    let lines = t.check_view().unwrap().lines;
    assert_eq!(lines, ["A solo is on. The file will have every track."]);
}

#[test]
fn a_level_over_full_is_remembered_until_the_next_play() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.studio.note_level([1.2, 0.0]);
    assert_eq!(t.studio.over_at, None, "not while stopped");
    let play_on = |t: &mut Test| {
        t.listen(6_000);
        t.studio.update();
        t.studio.layout(t.size, &mut t.text);
    };
    t.key(Key::Space);
    play_on(&mut t);
    t.studio.note_level([0.5, 0.5]);
    assert_eq!(t.studio.over_at, None, "not over");
    t.studio.note_level([1.2, 0.0]);
    let at = t.studio.over_at.expect("it went over");
    t.key(Key::Space);
    play_on(&mut t);
    assert_eq!(t.studio.over_at, Some(at), "kept after stopping");
    t.export();
    let lines = t.check_view().unwrap().lines;
    assert!(lines[0].starts_with("The song went over 0 dB at bar 1 "));
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.check_view(), None);
    t.key(Key::Space);
    play_on(&mut t);
    assert_eq!(t.studio.over_at, None, "a new play starts again");
}

#[test]
fn a_line_about_an_effect_opens_its_card() {
    let folder = Folder::new();
    let mut t = song(&folder);
    let track = t.studio.song().tracks().next().unwrap().0;
    let id = t.studio.song().new_device_id();
    let effect = Box::new(Effect::new(fq_devices::echo::ID));
    let add = Command::AddEffect(Chain::Track(track), id, 0, effect);
    assert!(t.studio.change_sound(vec![add]));
    assert!(
        t.studio
            .change_sound(vec![Command::SwitchEffect(id, false)])
    );
    t.studio.refresh();
    t.export();
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.check_view(), None);
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.resize(crate::SMALLEST_WINDOW);
    t.mute_track(0);
    t.studio.toggle_solo(0);
    t.export();
    let [export, cancel, tick] = t.studio.check_window.buttons();
    for id in [
        t.studio.check_window.line(0),
        t.studio.check_window.line(1),
        export,
        cancel,
        tick,
    ] {
        let rect = t.studio.tree.rect(id);
        assert!(t.is_visible(id));
        assert!(rect.x >= 0.0 && rect.x + rect.w <= t.size.w);
        assert!(rect.y >= 0.0 && rect.y + rect.h <= t.size.h);
    }
}

#[test]
fn the_starter_loop_exports_with_no_list() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.export();
    assert_eq!(t.check_view(), None);
}

/// Run with `cargo test --release -p fq-app -- --ignored --nocapture time_of_the_check`.
#[test]
#[ignore = "it measures time"]
fn time_of_the_check_opening() {
    let folder = Folder::new();
    let mut t = song(&folder);
    while t.studio.song().tracks().count() < fq_model::Song::MOST_TRACKS {
        t.studio.run(
            ActionId::AddTrack(fq_model::Track::SYNTH),
            false,
            &mut t.text,
        );
    }
    let clip = t
        .studio
        .song()
        .tracks()
        .next()
        .unwrap()
        .1
        .clips()
        .next()
        .unwrap()
        .0;
    let mut edits = Vec::new();
    let mut song = t.studio.song().clone();
    for i in 0..20_000 {
        let note = fq_model::Note {
            pitch: (i % 120) as u8,
            start: i % 32 * fq_time::TICKS_PER_SIXTEENTH,
            length: 100,
            velocity: 100,
        };
        let add = Command::AddNote(clip, song.new_note_id(), note);
        if song.apply(add.clone()).is_ok() {
            edits.push(add);
        }
    }
    println!("{} notes", edits.len());
    assert!(t.studio.change_sound(edits));
    t.mute_track(1);
    t.studio.toggle_solo(0);
    let started = std::time::Instant::now();
    t.export();
    let took = started.elapsed();
    println!("opened in {took:?}");
    assert!(t.check_view().is_some());
    assert!(took.as_millis() < 50);
}

#[test]
fn a_line_about_an_effect_brings_the_sounds_own_window_forward() {
    let folder = Folder::new();
    let mut t = song(&folder);
    let track = t.studio.song().tracks().next().unwrap().0;
    let id = t.studio.song().new_device_id();
    let effect = Box::new(Effect::new(fq_devices::echo::ID));
    let add = Command::AddEffect(Chain::Track(track), id, 0, effect);
    let off = Command::SwitchEffect(id, false);
    assert!(t.studio.change_sound(vec![add]));
    assert!(t.studio.change_sound(vec![off]));
    t.studio.refresh();
    t.studio.toggle_window(Place::Sound, &mut t.text);
    t.studio.take_to_front();
    t.studio.layout(t.size, &mut t.text);
    t.export();
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.studio.take_to_front(), Some(Place::Sound));
}

#[test]
fn tab_stays_in_the_list() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.mute_track(0);
    t.export();
    let [export, cancel, tick] = t.studio.check_window.buttons();
    let inside = [t.studio.check_window.line(0), tick, export, cancel];
    for _ in 0..8 {
        t.key(Key::Tab);
        let on = t.focused().expect("something has the keyboard");
        assert!(inside.contains(&on), "Tab left the list");
    }
    // A click on the card itself, then Tab again.
    let line = t.studio.tree.rect(t.studio.check_window.line(0));
    t.drag([line.x, line.y - 20.0], [line.x, line.y - 20.0]);
    t.key(Key::Tab);
    assert!(inside.contains(&t.focused().expect("back in the list")));
    t.key(Key::Escape);
    assert_eq!(t.check_view(), None);
}

#[test]
fn a_line_about_a_drum_pad_shows_that_pad() {
    let mut t = super::pad_tests::rack();
    let track = t.studio.tracks.chosen;
    let (pad, mut info) = {
        let mut pads = t.studio.song().track(track).unwrap().pads();
        let (id, pad) = pads.find(|(_, pad)| pad.info().note == 38).unwrap();
        (id, pad.info().clone())
    };
    t.put(38, 0, 240);
    info.muted = true;
    t.studio.apply(Command::ChangePad(pad, info));
    t.studio.refresh();
    t.studio.choose_place(0, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.export();
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.check_view(), None);
    assert_eq!(t.studio.tracks.chosen, track);
    assert_eq!(t.studio.sound_panel.pad(), Some(pad));
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
}

#[test]
fn a_line_about_a_place_moves_the_cursor_there() {
    let folder = Folder::new();
    let mut t = song(&folder);
    t.studio.over_at = Some(fq_time::bar_start(2) + 5);
    t.export();
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.check_view(), None);
    let cursor = t.studio.tracks.list.timeline().cursor();
    assert_eq!(cursor, fq_time::bar_start(2));
}

#[test]
fn the_muted_line_opens_the_mixer_and_marks_every_muted_track_for_two_seconds() {
    let mut t = Test::with_three();
    for place in 0..3 {
        t.mute_track(place);
    }
    t.export();
    t.click_on(t.studio.check_window.line(0));
    assert_eq!(t.studio.shell().shown_panel(), MIXER);
    assert_eq!(t.chosen_track(), 0, "the first of them");
    let marked = |t: &Test| {
        let mixer = &t.studio.mixer;
        [0, 1, 2].map(|place| mixer.is_marked(&t.studio.tree, place))
    };
    assert_eq!(marked(&t), [true; 3]);
    let now = std::time::Instant::now();
    let end = t.studio.mixer.marks_end().unwrap();
    assert!(end > now && end <= now + std::time::Duration::from_secs(2));
    assert!(!t.studio.mixer.end_marks(&mut t.studio.tree, now));
    assert_eq!(marked(&t), [true; 3]);
    assert!(t.studio.mixer.end_marks(&mut t.studio.tree, end));
    assert_eq!(marked(&t), [false; 3]);
    assert_eq!(t.studio.mixer.marks_end(), None);
}
