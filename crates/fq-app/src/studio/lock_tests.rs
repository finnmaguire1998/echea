//! Locked tracks and clips, and a copy of a track without its clips.

use fq_devices::drum_kit;
use fq_model::{Clip, ClipId, Command, Song, SoundClip, SoundFile, SoundTimes, Track, TrackId};
use fq_time::bar_start;

use super::{context_tests::names, live_tests::STEP, tests::Test, *};
use crate::{actions::ActionId, track_list::Choice};

const LOCK: ActionId = ActionId::Track(Choice::Lock);
const EMPTY: ActionId = ActionId::Track(Choice::DuplicateEmpty);
const LOCKED: &str = "“Track 1” is locked. Right-click it to unlock it.";

fn run(t: &mut Test, action: ActionId) {
    t.studio.run(action, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

fn first(t: &Test) -> TrackId {
    t.studio.track_at(0).unwrap()
}

fn clip(t: &Test) -> ClipId {
    let track = t.studio.song().track(first(t)).unwrap();
    track.clips().next().unwrap().0
}

/// What a lock protects: the locked track's name, colour and clips, or else the locked clip.
fn protected(song: &Song, whole_track: bool) -> (String, u8, Vec<(ClipId, Clip)>) {
    let (_, track) = song
        .tracks()
        .find(|(id, _)| *id == TrackId::new(0))
        .expect("the locked track is still there");
    let info = track.info();
    let clips = track
        .clips()
        .filter(|(id, _)| whole_track || *id == ClipId::new(0))
        .map(|(id, clip)| (id, clip.clone().with_lock(false)));
    let clips = clips.collect();
    match whole_track {
        true => (info.name.clone(), info.color, clips),
        false => (String::new(), 0, clips),
    }
}

/// Two notes on a track, and another track below.
fn two_tracks() -> Test {
    let mut t = Test::new();
    t.click(60, 0);
    t.click(64, 4);
    run(&mut t, ActionId::AddTrack(drum_kit::ID));
    t.studio.choose_place(0, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t
}

#[test]
fn no_action_changes_a_locked_track_or_clip() {
    for whole_track in [true, false] {
        for on_timeline in [true, false] {
            for action in crate::actions::all() {
                // These replace the song, take the lock off or take back what was done before it.
                // Sounds can still change, and there are a great many of them.
                if matches!(
                    action,
                    ActionId::Preset(_)
                        | ActionId::Undo
                        | ActionId::Redo
                        | ActionId::New
                        | ActionId::Open
                        | ActionId::StartBlank
                        | ActionId::LockClips
                        | LOCK
                ) {
                    continue;
                }
                let mut t = two_tracks();
                let (track, clip) = (first(&t), clip(&t));
                assert_eq!(clip, ClipId::new(0));
                run(&mut t, ActionId::Note(NoteAction::ChooseAll));
                run(&mut t, ActionId::Note(NoteAction::Copy));
                let lock = match whole_track {
                    true => Command::LockTrack(track, true),
                    false => Command::LockClip(clip, true),
                };
                t.studio.apply(lock);
                t.studio.history.end_step();
                let before = protected(t.studio.song(), whole_track);
                if on_timeline {
                    t.studio.select_clips(Some(clip), vec![clip], &mut t.text);
                    let timeline = t.studio.tracks.list.chosen_clips(&t.studio.tree);
                    t.studio.focus(timeline, &mut t.text);
                } else {
                    t.studio.focus(t.studio.ids.roll, &mut t.text);
                }
                run(&mut t, action);
                let now = protected(t.studio.song(), whole_track);
                assert_eq!(now, before, "{action:?} {whole_track} {on_timeline}");
            }
        }
    }
}

#[test]
fn the_status_line_says_what_is_locked_and_the_mix_still_works() {
    let mut t = two_tracks();
    run(&mut t, LOCK);
    assert!(t.studio.song().track(first(&t)).unwrap().is_locked());
    run(&mut t, ActionId::Track(Choice::Delete));
    assert_eq!(t.status(), LOCKED);
    assert_eq!(t.studio.song().tracks().count(), 2);
    run(&mut t, ActionId::MuteTrack);
    assert!(t.studio.song().track(first(&t)).unwrap().info().muted);
    run(&mut t, LOCK);
    assert!(!t.studio.song().track(first(&t)).unwrap().is_locked());
    run(&mut t, ActionId::Track(Choice::Delete));
    assert_eq!(t.studio.song().tracks().count(), 1);
}

#[test]
fn clips_are_locked_from_their_menu_and_by_name() {
    let mut t = two_tracks();
    let clip = clip(&t);
    let point = t.row_point(0, bar_start(1));
    t.secondary(point);
    t.choose_context("Lock");
    assert!(t.studio.song().clip(clip).unwrap().is_locked());
    t.secondary(point);
    t.choose_context("Delete");
    assert_eq!(t.status(), LOCKED);
    assert!(t.studio.song().clip(clip).is_some());
    t.secondary(point);
    t.choose_context("Unlock");
    assert!(!t.studio.song().clip(clip).unwrap().is_locked());
    run(&mut t, ActionId::LockClips);
    assert!(t.studio.song().clip(clip).unwrap().is_locked());
    run(&mut t, ActionId::Undo);
    assert!(!t.studio.song().clip(clip).unwrap().is_locked());
}

#[test]
fn several_clips_of_which_some_are_locked_stay_where_they_are() {
    let mut t = two_tracks();
    let one = clip(&t);
    let drums = t.studio.track_at(1).unwrap();
    let other = t
        .studio
        .song()
        .track(drums)
        .unwrap()
        .clips()
        .next()
        .unwrap()
        .0;
    t.studio.apply(Command::LockClip(one, true));
    let before = t.studio.song().clone();
    t.studio
        .select_clips(Some(other), vec![one, other], &mut t.text);
    t.studio.clip_action(NoteAction::Delete, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(
        t.status(),
        "1 of the chosen clips is locked, so nothing changed."
    );
}

#[test]
fn recording_does_not_start_on_a_locked_track() {
    let mut t = two_tracks();
    run(&mut t, LOCK);
    run(&mut t, ActionId::Record);
    assert!(!t.studio.live.is_recording());
    assert_eq!(t.status(), LOCKED);
}

#[test]
fn both_ways_to_duplicate_are_offered_and_the_menu_says_lock_or_unlock() {
    let mut t = two_tracks();
    let [x, y] = t.row_point(0, 0);
    let _ = x;
    let name = t.studio.tree.rect(t.studio.tracks.list.controls(0)[0]);
    let point = [name.x + name.w / 2.0, y];
    t.secondary(point);
    assert_eq!(
        names(&t),
        [
            "Rename",
            "Duplicate track",
            "Duplicate without clips",
            "Export as a sound file…",
            "-",
            "Mute",
            "Lock",
            "-",
            "(Move up)",
            "Move down",
            "-",
            "Delete"
        ]
    );
    t.choose_context("Lock");
    t.secondary(point);
    assert!(names(&t).contains(&"Unlock".to_owned()));
}

#[test]
fn a_copy_without_parts_is_ready_to_play_over() {
    let mut t = two_tracks();
    run(&mut t, ActionId::MuteTrack);
    run(&mut t, LOCK);
    let before = t.studio.song().clone();
    run(&mut t, EMPTY);
    let song = t.studio.song();
    assert_eq!(song.tracks().count(), 3);
    assert_eq!(t.studio.chosen_place(), 1);
    let (_, copy) = song.tracks().nth(1).unwrap();
    assert_eq!(copy.info().name, "Track 2");
    assert!(!copy.info().muted && !copy.is_locked());
    let clips: Vec<_> = copy.clips().collect();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].1.times().length, bar_start(2));
    assert_eq!(clips[0].1.notes().count(), 0);
    assert_eq!(t.studio.tracks.clip, Some(clips[0].0));
    run(&mut t, ActionId::Undo);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_mouse_cannot_move_a_locked_clip_or_change_its_notes() {
    let mut t = two_tracks();
    let clip = clip(&t);
    t.studio.apply(Command::LockClip(clip, true));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    let (from, to) = (t.row_point(0, bar_start(1)), t.row_point(0, bar_start(3)));
    t.drag(from, to);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.status(), LOCKED);
    // A new note, and an old one dragged along.
    t.click(67, 8);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.status(), LOCKED);
    let (from, to) = (t.point(60, 0, 2.0), t.point(62, 4, 2.0));
    t.drag(from, to);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_smallest_window_has_the_menu_of_the_track_on_its_name() {
    let mut t = two_tracks();
    let (w, h) = crate::SMALLEST_WINDOW;
    t.size = Size::new(w, h);
    t.studio.layout(t.size, &mut t.text);
    let [strip, _] = t.studio.tracks.list.strip();
    let name = t.studio.tree.rect(strip);
    let point = [name.x + name.w / 2.0, name.y + name.h / 2.0];
    t.secondary(point);
    assert!(
        names(&t).contains(&"(Rename)".to_owned()),
        "no list to type in"
    );
    t.choose_context("Lock");
    assert!(t.studio.song().track(first(&t)).unwrap().is_locked());
    t.secondary(point);
    t.choose_context("Unlock");
    assert!(!t.studio.song().track(first(&t)).unwrap().is_locked());
}

#[test]
fn the_notes_of_a_locked_clip_can_be_chosen_and_copied() {
    let mut t = two_tracks();
    let clip = clip(&t);
    t.studio.apply(Command::LockClip(clip, true));
    t.studio.focus(t.studio.ids.roll, &mut t.text);
    run(&mut t, ActionId::Note(NoteAction::ChooseAll));
    assert!(t.studio.roll().has_chosen());
    run(&mut t, ActionId::Note(NoteAction::Copy));
    // They go into the clip of an unlocked copy of the track.
    run(&mut t, EMPTY);
    t.studio.focus(t.studio.ids.roll, &mut t.text);
    run(&mut t, ActionId::Note(NoteAction::Paste));
    assert_eq!(t.studio.song().notes().count(), 4);
}

#[test]
fn recording_and_keep_leave_a_locked_clip_as_it_was() {
    let mut t = Test::with_keys();
    let clip = clip(&t);
    t.studio.apply(Command::LockClip(clip, true));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    t.shortcut('r');
    t.wait(4 * STEP);
    t.tap('a');
    t.wait(STEP);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.status(), LOCKED);
    t.shortcut('r');
    t.wait(STEP);

    t.key(Key::Space);
    t.key(Key::Space);
    t.wait(4 * STEP);
    t.tap('s');
    t.click_on(t.studio.ids.keep);
    assert_eq!(*t.studio.song(), before);
    assert!(t.status().contains("locked"), "{}", t.status());
}

#[test]
fn moving_several_clips_of_which_one_is_locked_moves_none() {
    let mut t = two_tracks();
    let one = clip(&t);
    let drums = t.studio.track_at(1).unwrap();
    let (other, times) = {
        let track = t.studio.song().track(drums).unwrap();
        let (id, clip) = track.clips().next().unwrap();
        (id, clip.times())
    };
    t.studio.apply(Command::LockClip(one, true));
    let before = t.studio.song().clone();
    t.studio
        .select_clips(Some(other), vec![one, other], &mut t.text);
    let later = fq_model::ClipTimes {
        start: bar_start(4),
        ..times
    };
    let first = first(&t);
    let moves = [(one, first, later), (other, drums, later)];
    t.studio.move_clips(&moves, false);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(
        t.status(),
        "1 of the chosen clips is locked, so nothing changed."
    );
}

#[test]
fn a_drum_track_is_duplicated_without_clips_with_its_pads() {
    let mut t = two_tracks();
    t.studio.choose_place(1, &mut t.text);
    run(&mut t, EMPTY);
    let song = t.studio.song();
    let track = |place| song.tracks().nth(place).unwrap().1;
    assert_eq!(track(2).kind(), track(1).kind());
    assert!(track(1).pads().count() > 0);
    let pads = |place| {
        let pads = track(place).pads();
        pads.map(|(_, pad)| pad.info().clone().note)
            .collect::<Vec<_>>()
    };
    assert_eq!(pads(2), pads(1));
}

#[test]
fn solo_is_not_copied_without_clips() {
    let mut t = Test::new();
    run(&mut t, ActionId::Solo);
    let solo = t.studio.solo.clone();
    assert_eq!(solo.len(), 1);
    run(&mut t, EMPTY);
    assert_eq!(t.studio.solo, solo, "only the original is soloed");
}

#[test]
fn a_copy_without_clips_of_a_muted_track_plays_from_the_keys_at_once() {
    let mut t = Test::with_keys();
    run(&mut t, ActionId::MuteTrack);
    run(&mut t, EMPTY);
    t.play('a');
    assert_eq!(t.held(), [48]);
    assert!(t.listen(4_800) > 0.05);
}

#[test]
fn a_full_song_says_why_there_is_no_copy_without_clips() {
    let mut t = Test::new();
    for _ in 1..Song::MOST_TRACKS {
        run(&mut t, EMPTY);
    }
    assert_eq!(t.studio.song().tracks().count(), Song::MOST_TRACKS);
    assert_eq!(t.studio.refusal(EMPTY), Some("A song can have 16 tracks."));
}

#[test]
fn start_empty_leaves_a_song_with_a_lock_as_it_was() {
    for whole_track in [true, false] {
        let mut t = two_tracks();
        let lock = match whole_track {
            true => Command::LockTrack(first(&t), true),
            false => Command::LockClip(clip(&t), true),
        };
        t.studio.apply(lock);
        let before = t.studio.song().clone();
        t.studio.start_empty(&mut t.text);
        assert_eq!(t.studio.song(), &before, "{whole_track}");
    }
}

#[test]
fn rubbing_out_leaves_a_locked_clip_as_it_was_and_says_so() {
    let mut t = Test::with_keys();
    t.click(48, 0);
    t.click(48, 4);
    t.rest();
    let clip = clip(&t);
    t.studio.apply(Command::LockClip(clip, true));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    t.studio.toggle_playing();
    t.wait(STEP / 2);
    let rub = t.studio.ids.rub;
    t.click_on(rub);
    t.play('a');
    t.wait(8 * STEP);
    assert_eq!(t.status(), LOCKED);
    t.lift('a');
    t.wait(STEP);
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_take_of_set_length_clears_away_empty_clips_beside_a_locked_one() {
    let mut t = Test::with_keys();
    let (track, first_clip) = (first(&t), clip(&t));
    t.studio.apply(Command::RemoveClip(first_clip));
    let add = |t: &mut Test, start: i64, length: i64| {
        let id = t.studio.song().new_clip_id();
        let new = Box::new(Clip::new(fq_model::ClipTimes::new(start, length)));
        t.studio.apply(Command::AddClip(track, id, new));
        id
    };
    let short = add(&mut t, 0, bar_start(1) / 2);
    let held = add(&mut t, bar_start(1), bar_start(1));
    t.studio.apply(Command::LockClip(held, true));
    t.studio.history.end_step();
    t.studio.show_song();
    t.studio.choose_record_length(2);
    t.shortcut('r');
    t.wait(STEP);
    t.play('a');
    t.wait(STEP);
    t.lift('a');
    t.wait(40 * STEP);
    let song = t.studio.song();
    assert!(song.clip(short).is_none(), "the empty clip made way");
    assert_eq!(song.clip(held).unwrap().notes().count(), 0);
    assert!(song.clip(held).unwrap().is_locked());
    assert_eq!(song.notes().count(), 1);
}

/// One look can take in the end of a locked clip and the start of the next one.
#[test]
fn rubbing_across_a_locked_clip_takes_the_notes_of_the_next_one() {
    let mut t = Test::with_keys();
    let (track, whole) = (first(&t), clip(&t));
    t.studio.apply(Command::RemoveClip(whole));
    let mut ids = Vec::new();
    for at in 0..2 {
        let id = t.studio.song().new_clip_id();
        let times = fq_model::ClipTimes::new(bar_start(at), bar_start(1));
        let new = Box::new(Clip::new(times));
        t.studio.apply(Command::AddClip(track, id, new));
        let note = fq_model::Note {
            pitch: 48,
            start: if at == 0 { bar_start(1) / 2 } else { 0 },
            length: bar_start(1) / 16,
            velocity: 100,
        };
        let note_id = t.studio.song().new_note_id();
        t.studio.apply(Command::AddNote(id, note_id, note));
        ids.push(id);
    }
    t.studio.apply(Command::LockClip(ids[0], true));
    t.studio.history.end_step();
    t.studio.show_song();
    t.studio.toggle_playing();
    t.wait(STEP / 2);
    let rub = t.studio.ids.rub;
    t.click_on(rub);
    t.play('a');
    // The playhead goes past both notes before the app looks again.
    t.listen(20 * STEP);
    t.studio.update();
    t.lift('a');
    t.wait(STEP);
    let notes = |id| t.studio.song().clip(id).unwrap().notes().count();
    assert_eq!((notes(ids[0]), notes(ids[1])), (1, 0));
}

#[test]
fn a_clip_of_sound_is_not_offered_a_lock_of_its_own() {
    let mut t = two_tracks();
    let sound = SoundFile {
        file: format!("{:016x}.wav", 1),
        name: "Loop.wav".into(),
        sample_rate: 48_000,
        frames: 96_000,
    };
    let times = SoundTimes::whole(0, &sound);
    let song = t.studio.song();
    let (track, loose) = (song.new_track_id(), song.new_clip_id());
    let new = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
    for command in [
        Command::AddTrack(track, 2, Box::new(new)),
        Command::AddSoundClip(track, loose, Box::new(SoundClip { sound, times })),
    ] {
        t.studio.apply(command);
    }
    // Both kinds chosen: the clip of notes is still locked.
    let notes = clip(&t);
    t.studio.tracks.list.timeline().set_others([loose]);
    run(&mut t, ActionId::LockClips);
    assert!(t.studio.song().clip_is_locked(notes));
    // The clip of sound alone: nothing to lock, and it says why.
    t.studio.tracks.list.timeline().set_others([]);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let point = t.row_point(2, bar_start(0) + 1);
    t.secondary(point);
    assert_eq!(t.studio.chosen_for_lock(), []);
    let refused = t.studio.refusal(ActionId::LockClips);
    assert_eq!(refused, Some("A clip of sound is locked with its track."));
}
