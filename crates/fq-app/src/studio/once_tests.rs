//! Playing a part once.

use fq_model::{LoopRange, Song};
use fq_time::bar_start;
use fq_ui::tree::Key;

use super::{tests::Test, *};

/// Two bars at 120.
const PART: usize = 4 * 48_000;

fn play_once(t: &mut Test) {
    t.studio.run(ActionId::PlayOnce, false, &mut t.text);
    t.studio.refresh();
}

fn set_loop(t: &mut Test, on: bool) {
    let range = LoopRange {
        start: 0,
        length: bar_start(1),
        on,
    };
    t.studio.apply(Command::SetLoop(range));
}

/// A loop over bar 1 that is on, and a note at the start of the first clip.
fn looping() -> Test {
    let mut t = Test::new();
    t.click(60, 0);
    t.listen(20_000);
    set_loop(&mut t, true);
    t
}

fn play_out(t: &mut Test, frames: usize) {
    t.listen(frames);
    t.studio.update();
}

#[test]
fn it_stops_at_the_end_of_the_chosen_clip_and_leaves_the_loop_alone() {
    let mut t = looping();
    let before: Song = t.studio.song().clone();
    let undo = t.studio.history.can_redo();
    play_once(&mut t);
    assert!(t.studio.is_playing());
    // Past the end of the loop, which is not gone round.
    play_out(&mut t, PART - 4_800);
    assert!(t.studio.is_playing());
    assert!(t.studio.sound.position().unwrap() > bar_start(1));
    play_out(&mut t, 9_600);
    assert!(!t.studio.is_playing());
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.studio.history.can_redo(), undo);
    // Space goes round the loop again, as before.
    t.key(Key::Space);
    play_out(&mut t, 2 * PART);
    assert!(t.studio.is_playing());
    assert!(t.studio.sound.position().unwrap() < bar_start(1));
}

#[test]
fn with_nothing_chosen_it_plays_the_loop_once_even_when_it_is_off() {
    let mut t = looping();
    set_loop(&mut t, false);
    let (clip, _) = t.studio.song().first_clip(t.studio.tracks.chosen).unwrap();
    t.studio.apply(Command::RemoveClip(clip));
    play_once(&mut t);
    play_out(&mut t, PART / 2 - 4_800);
    assert!(t.studio.is_playing());
    play_out(&mut t, 9_600);
    assert!(!t.studio.is_playing());
}

#[test]
fn space_stops_it() {
    let mut t = looping();
    play_once(&mut t);
    play_out(&mut t, 4_800);
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
}

#[test]
fn it_is_refused_while_recording() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    assert!(t.is_recording());
    let why = t.studio.refusal(ActionId::PlayOnce);
    assert_eq!(why, Some("Stop recording first."));
    play_once(&mut t);
    assert!(t.is_recording());
}
