//! Playing tracks from keyboards of their own.

use fq_devices::{drum_kit, sampler};
use fq_model::{Command, Track, TrackId};
use fq_platform::midi::MidiSourceId;
use fq_time::TICKS_PER_SIXTEENTH;

use super::{
    context_tests::names,
    file_tests::{Folder, two_bars},
    midi_tests::{Midi, PIANO, notes_by_track},
    tests::Test,
};
use crate::{
    actions::{ActionId, KeyChoice},
    track_list::Choice as TrackChoice,
};

const ORGAN: MidiSourceId = MidiSourceId(-1_000);
const STEPS: usize = 6_000;

/// Two keyboards and two tracks, with the first track chosen.
fn two() -> (Midi, [TrackId; 2]) {
    let mut t = Test::new();
    t.add_track();
    let mut midi = Midi::start(t);
    midi.connect(PIANO, "Stage piano");
    midi.connect(ORGAN, "Organ");
    let ids: [TrackId; 2] = midi.t.ids().try_into().unwrap();
    midi.t.studio.choose_place(0, &mut midi.t.text);
    midi.t.studio.refresh();
    (midi, ids)
}

/// What `pick_keyboard` does, followed by what the window does next.
fn pick(midi: &mut Midi, track: TrackId, source: MidiSourceId, channel: Option<u8>) {
    midi.t.studio.pick_keyboard(track, Some((source, channel)));
    midi.t.studio.update();
    midi.t.wait(1_024);
}

/// A note on each keyboard at once, on this channel of each.
fn both(midi: &mut Midi, channel: u8, pitches: [u8; 2]) {
    midi.down_on(PIANO, channel, pitches[0], 100);
    midi.down_on(ORGAN, channel, pitches[1], 100);
    midi.t.wait(STEPS);
    midi.up_on(PIANO, channel, pitches[0]);
    midi.up_on(ORGAN, channel, pitches[1]);
    midi.t.wait(STEPS);
}

/// Records what `play` plays, and returns the pitches of each track.
fn record(midi: &mut Midi, play: impl FnOnce(&mut Midi)) -> Vec<Vec<u8>> {
    midi.t.shortcut('r');
    midi.t.wait(2 * STEPS);
    play(midi);
    midi.t.shortcut('r');
    midi.t.wait(1_024);
    let pitches = |track: Vec<(u8, i64, i64)>| {
        let mut pitches: Vec<u8> = track.into_iter().map(|note| note.0).collect();
        pitches.sort();
        pitches
    };
    notes_by_track(&midi.t).into_iter().map(pitches).collect()
}

#[test]
fn each_track_records_its_own_keyboard_as_one_undo_step() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[1], ORGAN, None);
    let notes = record(&mut midi, |midi| both(midi, 0, [60, 40]));
    assert_eq!(notes, [vec![60], vec![40]]);
    midi.t.undo();
    assert_eq!(notes_by_track(&midi.t), [vec![], vec![]]);
}

#[test]
fn a_chosen_keyboard_plays_its_track_whichever_is_chosen() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[0], ORGAN, None);
    // The second track is chosen, which the organ no longer plays.
    midi.t.studio.choose_place(1, &mut midi.t.text);
    midi.t.studio.refresh();
    midi.t.wait(1_024);
    let notes = record(&mut midi, |midi| both(midi, 0, [60, 40]));
    assert_eq!(notes, [vec![40], vec![60]]);
}

#[test]
fn the_chosen_track_hears_its_own_keyboard_and_the_others() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[0], ORGAN, None);
    let notes = record(&mut midi, |midi| both(midi, 0, [60, 40]));
    assert_eq!(notes, [vec![40, 60], vec![]]);
}

#[test]
fn two_tracks_can_choose_the_same_keyboard() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[0], ORGAN, None);
    pick(&mut midi, ids[1], ORGAN, None);
    let notes = record(&mut midi, |midi| {
        midi.down_on(ORGAN, 0, 40, 100);
        midi.t.wait(STEPS);
        midi.up_on(ORGAN, 0, 40);
        midi.t.wait(STEPS);
    });
    assert_eq!(notes, [vec![40], vec![40]]);
}

#[test]
fn a_track_can_choose_one_channel() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[1], ORGAN, Some(2));
    let notes = record(&mut midi, |midi| {
        both(midi, 2, [60, 40]);
        both(midi, 3, [62, 42]);
    });
    assert_eq!(notes, [vec![42, 60, 62], vec![40]]);
}

#[test]
fn no_note_hangs_when_the_choice_changes_or_the_track_or_keyboard_goes() {
    for change in 0..4 {
        let (mut midi, ids) = two();
        pick(&mut midi, ids[1], ORGAN, None);
        midi.down_on(ORGAN, 0, 40, 100);
        midi.down_on(PIANO, 0, 60, 100);
        midi.t.wait(STEPS);
        assert_eq!(midi.t.held(), [40, 60]);
        let still: &[u8] = match change {
            // The organ plays the chosen track again.
            0 => {
                midi.t.studio.pick_keyboard(ids[1], None);
                &[60]
            }
            // The piano moves to the second track, and no longer plays the first.
            1 => {
                midi.t.studio.pick_keyboard(ids[1], Some((PIANO, None)));
                &[]
            }
            2 => {
                midi.disconnect(ORGAN);
                &[60]
            }
            // Choosing that track to delete it moves the piano there, as ever.
            _ => {
                midi.t.studio.choose_place(1, &mut midi.t.text);
                midi.t.act_on_track(TrackChoice::Delete);
                &[]
            }
        };
        midi.t.studio.update();
        midi.t.wait(STEPS);
        assert_eq!(midi.t.held(), still, "change {change}");
        midi.up_on(ORGAN, 0, 40);
        midi.up_on(PIANO, 0, 60);
        midi.t.wait(STEPS);
        assert!(midi.t.held().is_empty(), "change {change}");
        // Everything has died away.
        midi.t.listen(4 * 48_000);
        assert_eq!(midi.t.listen(4_800), 0.0, "change {change}");
    }
}

#[test]
fn a_pedal_holds_only_the_track_of_its_keyboard() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[1], ORGAN, None);
    midi.control_on(ORGAN, 64, 127);
    midi.down_on(ORGAN, 0, 40, 100);
    midi.down_on(PIANO, 0, 60, 100);
    midi.t.wait(STEPS);
    midi.up_on(ORGAN, 0, 40);
    midi.up_on(PIANO, 0, 60);
    midi.t.wait(STEPS);
    // The piano's note is over, and the pedal holds the organ's.
    assert!(midi.t.listen(4_800) > 0.01);
    midi.control_on(ORGAN, 64, 0);
    midi.t.wait(STEPS);
    midi.t.listen(4 * 48_000);
    assert_eq!(midi.t.listen(4_800), 0.0);
}

#[test]
fn letters_always_play_the_chosen_track() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[1], ORGAN, None);
    midi.t.command_shift_k();
    let notes = record(&mut midi, |midi| {
        midi.t.play('a');
        midi.t.wait(STEPS);
        midi.t.lift('a');
        midi.t.wait(STEPS);
    });
    assert_eq!((notes[0].len(), notes[1].len()), (1, 0));
}

#[test]
fn the_choice_is_remembered_here_and_is_not_part_of_the_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_as(folder.join("Song"));
    let mut midi = Midi::start(t);
    midi.connect(ORGAN, "Organ");
    let id = midi.t.ids()[0];
    let before = midi.t.studio.song().clone();
    pick(&mut midi, id, ORGAN, Some(4));
    assert_eq!(*midi.t.studio.song(), before);
    let ticked = |midi: &Midi| {
        let (items, _) = midi.t.studio.played_by_items(id);
        let ticked = items.iter().filter(|item| item.is_ticked());
        ticked
            .map(|item| item.label().to_owned())
            .collect::<Vec<_>>()
    };
    // A copy has the choice too, and another song does not.
    midi.t.save_as(folder.join("Copy"));
    assert_eq!(ticked(&midi), ["Channel 5"]);
    midi.t.quit();
    drop(midi);
    // The app starts again, and the system gives the keyboard another number.
    let mut midi = Midi::start(folder.launch());
    midi.connect(PIANO, "Organ");
    assert_eq!(ticked(&midi), ["Channel 5"]);
    midi.t.command('n', false);
    assert_eq!(ticked(&midi), ["Any keyboard, while this track is chosen"]);
}

#[test]
fn the_menu_of_a_track_lists_the_keyboards_and_their_channels() {
    let (mut midi, ids) = two();
    midi.t.act_on_track(TrackChoice::PlayedBy);
    let items = names(&midi.t);
    let expected = [
        "Any keyboard, while this track is chosen",
        "-",
        "(Stage piano)",
        "Every channel",
        "Channel 1",
    ];
    assert_eq!(items[..5], expected);
    assert_eq!(items.len(), 1 + 2 * (2 + 17));
    midi.t.choose_context("Channel 3");
    let (items, _) = midi.t.studio.played_by_items(ids[0]);
    let ticked: Vec<&str> = items
        .iter()
        .filter(|item| item.is_ticked())
        .map(|item| item.label())
        .collect();
    assert_eq!(ticked, ["Channel 3"]);
    // The keyboard is unplugged, and the track keeps the choice.
    midi.disconnect(PIANO);
    midi.t.act_on_track(TrackChoice::PlayedBy);
    let items = names(&midi.t);
    assert_eq!(
        items[items.len() - 3..],
        ["-", "(Stage piano)", "(Not connected, channel 3)"]
    );
}

#[test]
fn a_note_on_a_chosen_keyboard_starts_a_recording_that_waits() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[1], ORGAN, None);
    midi.t.do_it(ActionId::StartOnNote);
    midi.t.shortcut('r');
    midi.t.wait(2 * STEPS);
    assert!(midi.t.studio.sound.is_waiting());
    midi.down_on(ORGAN, 0, 40, 100);
    midi.t.wait(STEPS);
    assert!(!midi.t.studio.sound.is_waiting());
}

#[test]
fn two_tracks_with_one_keyboard_each_end_their_note_in_a_take_of_set_length() {
    let (mut midi, ids) = two();
    pick(&mut midi, ids[0], ORGAN, None);
    pick(&mut midi, ids[1], ORGAN, None);
    midi.t.studio.choose_record_length(1);
    midi.t.shortcut('r');
    midi.t.wait(STEPS);
    midi.down_on(ORGAN, 0, 40, 100);
    midi.t.wait(STEPS);
    midi.up_on(ORGAN, 0, 40);
    midi.t.wait(20 * STEPS);
    assert!(!midi.t.is_recording());
    let lengths: Vec<Vec<i64>> = notes_by_track(&midi.t)
        .into_iter()
        .map(|notes| notes.into_iter().map(|note| note.2).collect())
        .collect();
    assert_eq!(lengths.len(), 2);
    assert!(
        lengths[0].len() == 1 && lengths[1].len() == 1,
        "{lengths:?}"
    );
    assert_eq!(lengths[0], lengths[1]);
    // Neither went on to the end of the take.
    assert!(lengths[0][0] < 2 * TICKS_PER_SIXTEENTH * 2, "{lengths:?}");
}

#[test]
fn samplers_recorded_instruments_and_drums_take_a_keyboard_of_their_own() {
    for kind in [sampler::ID, Track::RECORDED, drum_kit::ID] {
        let mut song = Test::new().studio.song().clone();
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id())
            .with_clip(song.new_clip_id(), two_bars());
        song.apply(Command::AddTrack(id, 1, Box::new(track.with_kind(kind))))
            .unwrap();
        let mut t = Test::new();
        t.studio.replace_song(Some(song), &mut t.text);
        t.studio.refresh();
        let mut midi = Midi::start(t);
        midi.connect(PIANO, "Stage piano");
        midi.connect(ORGAN, "Organ");
        midi.t.studio.choose_place(0, &mut midi.t.text);
        midi.t.studio.refresh();
        pick(&mut midi, id, ORGAN, None);
        let notes = record(&mut midi, |midi| both(midi, 0, [60, 36]));
        assert_eq!(notes, [vec![60], vec![36]], "{kind}");
    }
}

#[test]
fn drums_keep_their_own_notes_while_another_keyboard_plays_chords() {
    let mut t = Test::new();
    t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut t.text);
    let mut midi = Midi::start(t);
    midi.connect(PIANO, "Stage piano");
    midi.connect(ORGAN, "Organ");
    let ids: [TrackId; 2] = midi.t.ids().try_into().unwrap();
    midi.t.studio.choose_place(0, &mut midi.t.text);
    midi.t.studio.refresh();
    for choice in [KeyChoice::Root(0), KeyChoice::Chords] {
        midi.t
            .studio
            .run(ActionId::Key(choice), false, &mut midi.t.text);
    }
    pick(&mut midi, ids[1], ORGAN, None);
    let notes = record(&mut midi, |midi| both(midi, 0, [60, 38]));
    // The chord sits where chords are voiced, and the drum hit is the key that was pressed.
    assert_eq!(notes, [vec![48, 52, 55], vec![38]]);
}
