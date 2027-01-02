//! Choosing several clips, and what can be done with them, by mouse and by keyboard.

use fq_devices::synth::Synth;
use fq_model::{Clip, ClipId, ClipTimes, MoveKind, Note, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const OPTION: Modifiers = Modifiers { word: true, ..NONE };
const COMMAND: Modifiers = Modifiers {
    command: true,
    ..NONE
};

/// Where each clip of a track starts and ends, in bars.
fn places(t: &Test, track: usize) -> Vec<(i64, i64)> {
    let id = t.studio.track_at(track).unwrap();
    let clips = t.studio.song().track(id).unwrap().clips();
    let bar = fq_time::bar_at;
    clips
        .map(|(_, clip)| (bar(clip.times().start), bar(clip.times().end())))
        .collect()
}

fn chosen(t: &Test) -> Vec<u64> {
    let ids = t.studio.tracks.list.timeline().selection();
    let mut ids: Vec<_> = ids.into_iter().map(ClipId::number).collect();
    ids.sort_unstable();
    ids
}

/// A point of a track's row, `along` points after the start of a bar.
fn point(t: &Test, track: usize, bar: i64, along: f32) -> [f32; 2] {
    let [x, y] = t.row_point(track, bar_start(bar));
    [x + along, y]
}

fn key(t: &mut Test, key: Key, modifiers: Modifiers) {
    t.send(Event::KeyDown {
        key,
        modifiers,
        repeat: false,
    });
}

fn press(t: &mut Test, from: [f32; 2], to: [f32; 2], modifiers: Modifiers) {
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers,
    });
    if from != to {
        t.send(Event::PointerMove { point: to });
    }
    t.send(Event::PointerUp { point: to });
}

fn click(t: &mut Test, at: [f32; 2], modifiers: Modifiers) {
    press(t, at, at, modifiers);
}

fn undoes(t: &mut Test, before: &Song) {
    assert!(t.undo());
    assert_eq!(*t.studio.song(), *before);
}

/// The first track has a clip in bars 1 to 2, with a note, and the second in bars 3 to 4. The
/// first is chosen, and the keyboard is in the timeline.
fn arranged() -> (Test, [u64; 2]) {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    let second = t.studio.track_at(1).unwrap();
    let empty = t.studio.song().first_clip(second).unwrap().0;
    t.studio.apply(Command::RemoveClip(empty));
    let other = t.add_clip(1, 2, 2, 64);
    let first = t.studio.track_at(0).unwrap();
    let first = t.studio.song().first_clip(first).unwrap().0.number();
    let at = point(&t, 0, 1, 0.0);
    click(&mut t, at, NONE);
    assert_eq!(chosen(&t), [first]);
    (t, [first, other])
}

fn both() -> (Test, [u64; 2]) {
    let (mut t, ids) = arranged();
    let at = point(&t, 1, 3, 0.0);
    click(&mut t, at, SHIFT);
    assert_eq!(chosen(&t), ids);
    (t, ids)
}

#[test]
fn shift_click_adds_a_clip_and_takes_it_out_again() {
    let (mut t, [first, _]) = both();
    let at = point(&t, 1, 3, 0.0);
    click(&mut t, at, SHIFT);
    assert_eq!(chosen(&t), [first]);
    assert_eq!(t.studio.tracks.clip.map(ClipId::number), Some(first));
}

#[test]
fn a_shift_drag_chooses_every_clip_that_the_box_touches() {
    let (mut t, ids) = arranged();
    let at = point(&t, 0, 7, 0.0);
    click(&mut t, at, NONE);
    assert!(chosen(&t).is_empty());
    let (from, to) = (point(&t, 0, 6, 0.0), point(&t, 1, 1, 0.0));
    press(&mut t, from, to, SHIFT);
    assert_eq!(chosen(&t), ids);
    // One that misses everything changes nothing.
    let (from, to) = (point(&t, 0, 6, 0.0), point(&t, 0, 7, 0.0));
    press(&mut t, from, to, SHIFT);
    assert_eq!(chosen(&t), ids);
}

#[test]
fn a_plain_drag_from_an_empty_place_chooses_what_the_box_touches() {
    let (mut t, ids) = arranged();
    let at = point(&t, 0, 7, 0.0);
    click(&mut t, at, NONE);
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 6, 0.0), point(&t, 1, 1, 0.0));
    press(&mut t, from, to, NONE);
    assert_eq!(chosen(&t), ids);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_shift_drag_adds_to_what_is_chosen_and_a_plain_one_does_not() {
    let (mut t, ids) = arranged();
    // Round the second clip only.
    let (from, to) = (point(&t, 1, 6, 0.0), point(&t, 1, 3, 20.0));
    press(&mut t, from, to, SHIFT);
    assert_eq!(chosen(&t), ids);
    press(&mut t, from, to, NONE);
    assert_eq!(chosen(&t), [ids[1]]);
    let (from, to) = (point(&t, 0, 6, 0.0), point(&t, 0, 7, 0.0));
    press(&mut t, from, to, NONE);
    assert!(chosen(&t).is_empty());
}

#[test]
fn escape_during_a_box_puts_back_what_was_chosen() {
    let (mut t, ids) = both();
    let (from, to) = (point(&t, 0, 7, 0.0), point(&t, 1, 6, 0.0));
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: NONE,
    });
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert_eq!(chosen(&t), ids);
}

#[test]
fn split_is_in_find_and_has_a_shortcut_that_can_be_changed() {
    let (mut t, _) = arranged();
    t.click_ruler(1);
    assert!(t.choose_in_box(ActionId::SplitClips));
    assert_eq!(places(&t, 0), [(0, 1), (1, 2)]);
    assert_eq!(ActionId::SplitClips.id().as_deref(), Some("clip.split"));
    assert!(ActionId::SplitClips.can_change_keys());
}

#[test]
fn a_paste_past_the_end_of_the_longest_song_changes_nothing_and_says_why() {
    let (mut t, _) = both();
    let track = t.studio.track_at(0).unwrap();
    let times = ClipTimes::new(Song::LONGEST - bar_start(1), bar_start(1));
    let id = t.studio.song().new_clip_id();
    let add = Command::AddClip(track, id, Box::new(Clip::new(times)));
    t.studio.history.apply(add).unwrap();
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    t.shortcut('c');
    t.studio.choose_place(0, &mut t.text);
    let cursor = Song::LONGEST - bar_start(2);
    t.studio.tracks.list.timeline().set_cursor(cursor);
    let before = t.studio.song().clone();
    t.shortcut('v');
    assert_eq!(*t.studio.song(), before);
    assert!(
        t.status().starts_with("That was not done"),
        "{}",
        t.status()
    );
}

#[test]
fn command_a_chooses_every_clip_and_escape_goes_back_to_one() {
    let (mut t, ids) = arranged();
    t.shortcut('a');
    assert_eq!(chosen(&t), ids);
    t.key(Key::Escape);
    assert_eq!(chosen(&t), [ids[0]]);
}

#[test]
fn shift_and_arrows_choose_more_from_the_cursor() {
    let (mut t, ids) = arranged();
    t.key(Key::Home);
    t.key(Key::Right);
    key(&mut t, Key::Down, SHIFT);
    assert_eq!(chosen(&t), [ids[0]]);
    for _ in 0..20 {
        key(&mut t, Key::Right, SHIFT);
    }
    assert_eq!(chosen(&t), ids);
}

#[test]
fn dragging_one_of_the_chosen_moves_them_all_and_stops_at_the_edges() {
    let (mut t, ids) = both();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 0, 5, 0.0));
    press(&mut t, from, to, NONE);
    assert_eq!(places(&t, 0), [(4, 6)]);
    assert_eq!(places(&t, 1), [(6, 8)]);
    assert_eq!(chosen(&t), ids);
    undoes(&mut t, &before);
    // Left and down, past both edges: the group keeps its shape.
    let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 1, 0, -200.0));
    press(&mut t, from, to, NONE);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_click_on_one_of_the_chosen_leaves_only_it() {
    let (mut t, [first, _]) = both();
    let at = point(&t, 0, 1, 0.0);
    click(&mut t, at, NONE);
    assert_eq!(chosen(&t), [first]);
}

#[test]
fn option_and_arrows_move_them_all() {
    let (mut t, ids) = both();
    let before = t.studio.song().clone();
    let grid = t.studio.tracks.list.timeline().grid().ticks();
    key(&mut t, Key::Right, OPTION);
    let start = |t: &Test, id| t.studio.song().clip(ClipId::new(id)).unwrap().times().start;
    assert_eq!(start(&t, ids[0]), grid);
    assert_eq!(start(&t, ids[1]), bar_start(2) + grid);
    undoes(&mut t, &before);
    key(&mut t, Key::Left, OPTION);
    assert_eq!(*t.studio.song(), before);
    // Down from the last track takes them all to a new one.
    key(&mut t, Key::Down, OPTION);
    assert_eq!(t.studio.song().tracks().count(), 3);
    assert_eq!(places(&t, 2), [(0, 2), (2, 4)]);
    assert_eq!(chosen(&t), ids);
    undoes(&mut t, &before);
}

#[test]
fn an_option_drag_leaves_the_originals_and_moves_copies() {
    let (mut t, ids) = both();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 0, 5, 0.0));
    press(&mut t, from, to, OPTION);
    assert_eq!(places(&t, 0), [(0, 2), (4, 6)]);
    assert_eq!(places(&t, 1), [(2, 4), (6, 8)]);
    assert!(chosen(&t).iter().all(|id| !ids.contains(id)));
    assert_eq!(chosen(&t).len(), 2);
    undoes(&mut t, &before);
}

#[test]
fn eight_bars_on_two_tracks_are_copied_to_bar_5_in_two_key_presses() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    t.shortcut('a');
    t.shortcut('d');
    assert_eq!(places(&t, 0), [(0, 2), (4, 6)]);
    assert_eq!(places(&t, 1), [(2, 4), (6, 8)]);
    undoes(&mut t, &before);
    assert!(t.redo());
    // Again makes a row.
    t.shortcut('d');
    assert_eq!(places(&t, 0), [(0, 2), (4, 6), (8, 10)]);
}

#[test]
fn copy_cut_and_paste_keep_the_places_between_the_clips() {
    let (mut t, _) = both();
    let before = t.studio.song().clone();
    t.shortcut('c');
    assert_eq!(*t.studio.song(), before);
    // The top one goes on the chosen track.
    t.studio.choose_place(0, &mut t.text);
    t.click_ruler(6);
    t.shortcut('v');
    assert_eq!(places(&t, 0), [(0, 2), (6, 8)]);
    assert_eq!(places(&t, 1), [(2, 4), (8, 10)]);
    undoes(&mut t, &before);
    // There is nothing below the last track.
    t.studio.choose_place(1, &mut t.text);
    let held = t.studio.song().clone();
    t.shortcut('v');
    assert_eq!(*t.studio.song(), held);
    assert_eq!(t.status(), "There are not enough tracks below this one.");
}

#[test]
fn cut_takes_them_away_and_undo_chooses_them_again() {
    let (mut t, ids) = both();
    let before = t.studio.song().clone();
    t.shortcut('x');
    assert_eq!(places(&t, 0), []);
    assert_eq!(places(&t, 1), []);
    assert!(chosen(&t).is_empty());
    undoes(&mut t, &before);
    assert_eq!(chosen(&t), ids);
}

#[test]
fn delete_removes_every_chosen_clip() {
    let (mut t, ids) = both();
    let before = t.studio.song().clone();
    t.key(Key::Delete);
    assert_eq!(places(&t, 0), []);
    assert_eq!(places(&t, 1), []);
    undoes(&mut t, &before);
    assert_eq!(chosen(&t), ids);
}

/// Every way to copy a clip, and splitting one.
#[test]
fn copies_and_both_halves_keep_the_pedal_and_the_wheels() {
    type Way = (&'static str, fn(&mut Test));
    let ways: [Way; 4] = [
        ("Option and drag", |t| {
            let (from, to) = (point(t, 0, 1, 0.0), point(t, 0, 5, 0.0));
            press(t, from, to, OPTION);
        }),
        ("Duplicate", |t| {
            t.shortcut('d');
        }),
        ("Copy and paste", |t| {
            t.shortcut('c');
            t.studio.choose_place(0, &mut t.text);
            t.click_ruler(6);
            t.shortcut('v');
        }),
        ("Split", |t| {
            t.click_ruler(1);
            key(t, Key::Character('t'), COMMAND);
        }),
    ];
    for (name, way) in ways {
        let (mut t, [first, _]) = both();
        for (kind, moves) in [
            (MoveKind::Pedal, vec![(0, 1), (500, 0)]),
            (MoveKind::Bend, vec![(100, -70), (bar_start(1) + 9, 80)]),
            (MoveKind::Wheel, vec![(7, 127)]),
        ] {
            let all = 0..bar_start(2);
            let set = Command::SetMoves(ClipId::new(first), kind, all, moves);
            t.studio.apply(set);
        }
        way(&mut t);
        let track = t.studio.track_at(0).unwrap();
        let clips = t.studio.song().track(track).unwrap().clips();
        let clips: Vec<_> = clips.map(|(_, clip)| clip).collect();
        assert_eq!(clips.len(), 2, "{name}");
        for kind in MoveKind::ALL {
            let [one, other] = [0, 1].map(|i| clips[i].moves(kind).collect::<Vec<_>>());
            assert!(!one.is_empty(), "{name}");
            assert_eq!(one, other, "{name}");
        }
    }
}

#[test]
fn command_t_splits_at_the_cursor() {
    let (mut t, [first, _]) = arranged();
    let before = t.studio.song().clone();
    // Not inside anything.
    t.click_ruler(5);
    key(&mut t, Key::Character('t'), COMMAND);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.status(), "Put the cursor inside a clip to split it.");
    t.click_ruler(1);
    key(&mut t, Key::Character('t'), COMMAND);
    assert_eq!(places(&t, 0), [(0, 1), (1, 2)]);
    let right = t.studio.track_at(0).unwrap();
    let clips = t.studio.song().track(right).unwrap().clips();
    let notes: Vec<_> = clips.map(|(_, clip)| clip.notes().count()).collect();
    assert_eq!(notes, [1, 1], "both halves keep the notes");
    assert_eq!(chosen(&t), [first]);
    undoes(&mut t, &before);
}

#[test]
fn a_thousand_random_splits_change_nothing_that_plays() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = move |limit: i64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as i64
    };
    let step = TICKS_PER_SIXTEENTH;
    let render = |song: &Song| {
        let synth = |_, _: &_| Box::new(Synth::new()) as _;
        let sounds = fq_compiler::Sounds::default();
        fq_compiler::render_offline(song, &sounds, 0, synth, 8_000, 256, 16_000).unwrap()
    };
    let mut t = Test::new();
    for round in 0..1_000 {
        let mut song = Song::default();
        let (track, _) = song.tracks().next().unwrap();
        let (clip, _) = song.first_clip(track).unwrap();
        let loop_length = (1 + below(8)) * step;
        let length = (2 + below(10)) * step;
        let times = ClipTimes {
            start: below(3) * step,
            length,
            offset: below(loop_length / step) * step,
            loop_start: 0,
            loop_length,
        };
        song.apply(Command::ChangeClip(clip, track, times)).unwrap();
        // Notes a step long on whole steps, so that none crosses a cut.
        let mut at = 0;
        while at < loop_length {
            let note = Note {
                pitch: 60 + below(12) as u8,
                velocity: 90,
                start: at,
                length: step,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(add).unwrap();
            at += (1 + below(4)) * step;
        }
        let heard = render(&song);
        let cut = times.start + (1 + below(length / step - 1)) * step;
        t.studio.replace_song(Some(song), &mut t.text);
        t.studio.tracks.list.timeline().set_cursor(cut);
        t.studio.split_clips(&[clip]);
        let split = t.studio.song();
        assert_eq!(split.track(track).unwrap().clips().count(), 2, "{round}");
        assert!(render(split) == heard, "{round}");
    }
}

/// Chooses the first clip of the first track, with `commands` done first.
fn crowded(commands: impl FnOnce(&Song, TrackId) -> Vec<Command>) -> (Test, Song) {
    let (mut t, _) = arranged();
    let track = t.studio.track_at(0).unwrap();
    for command in commands(t.studio.song(), track) {
        t.studio.history.apply(command).unwrap();
    }
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    let before = t.studio.song().clone();
    let at = point(&t, 0, 1, 0.0);
    click(&mut t, at, NONE);
    (t, before)
}

#[test]
fn a_paste_past_the_limit_on_clips_changes_nothing_and_says_why() {
    let (mut t, before) = crowded(|song, track| {
        let first = song.new_clip_id().number();
        // Short clips side by side, leaving room for no more.
        (0..Song::MOST_CLIPS as u64 - 2)
            .map(|number| {
                let start = bar_start(20) + number as i64 * ClipTimes::SHORTEST;
                let times = ClipTimes::new(start, ClipTimes::SHORTEST);
                let id = ClipId::new(first + number);
                Command::AddClip(track, id, Box::new(Clip::new(times)))
            })
            .collect()
    });
    t.shortcut('c');
    t.click_ruler(6);
    t.shortcut('v');
    assert_eq!(*t.studio.song(), before);
    assert!(
        t.status().starts_with("That was not done"),
        "{}",
        t.status()
    );
}

#[test]
fn a_copy_past_the_limit_on_notes_changes_nothing_and_says_why() {
    let (mut t, before) = crowded(|song, track| {
        let clip = song.first_clip(track).unwrap().0;
        let first = song.new_note_id().number();
        (0..Song::MOST_NOTES as u64 - 2)
            .map(|number| {
                let note = Note {
                    pitch: 72,
                    velocity: 90,
                    start: number as i64,
                    length: 1,
                };
                Command::AddNote(clip, fq_model::NoteId::new(first + number), note)
            })
            .collect()
    });
    t.shortcut('d');
    assert_eq!(*t.studio.song(), before);
    assert!(
        t.status().starts_with("That was not done"),
        "{}",
        t.status()
    );
}

#[test]
fn a_copy_past_the_end_of_the_longest_song_changes_nothing_and_says_why() {
    let (mut t, before) = crowded(|song, track| {
        let start = Song::LONGEST - bar_start(1);
        let times = ClipTimes::new(start, bar_start(1));
        let id = song.new_clip_id();
        vec![Command::AddClip(track, id, Box::new(Clip::new(times)))]
    });
    t.shortcut('a');
    t.shortcut('d');
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.status(), "There is no room after these to copy them to.");
}

#[test]
fn groups_move_over_each_other_and_onto_their_own_old_places() {
    let (mut t, _) = arranged();
    let third = t.add_clip(0, 3, 2, 67);
    let at = point(&t, 0, 3, 20.0);
    click(&mut t, at, SHIFT);
    let before = t.studio.song().clone();
    // One bar later, each onto part of its own old place, and the second onto nothing else.
    let (from, to) = (point(&t, 0, 3, 20.0), point(&t, 0, 4, 20.0));
    press(&mut t, from, to, NONE);
    assert_eq!(places(&t, 0), [(1, 3), (4, 6)]);
    undoes(&mut t, &before);
    // Onto the place of the other chosen one.
    let (from, to) = (point(&t, 0, 1, 20.0), point(&t, 0, 4, 20.0));
    press(&mut t, from, to, NONE);
    assert_eq!(places(&t, 0), [(3, 5), (6, 8)]);
    assert_eq!(chosen(&t).len(), 2);
    assert!(chosen(&t).contains(&third));
    undoes(&mut t, &before);
    // Down a track, over the clip that is there.
    let (from, to) = (point(&t, 0, 3, 20.0), point(&t, 1, 3, 20.0));
    press(&mut t, from, to, NONE);
    assert_eq!(places(&t, 0), []);
    assert_eq!(places(&t, 1), [(0, 2), (2, 3), (3, 5)]);
    undoes(&mut t, &before);
    // A held key stops at the last track, and makes no new one.
    key(&mut t, Key::Down, OPTION);
    let moved = t.studio.song().clone();
    t.send(Event::KeyDown {
        key: Key::Down,
        modifiers: OPTION,
        repeat: true,
    });
    assert_eq!(*t.studio.song(), moved);
}
