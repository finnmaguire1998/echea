//! Each check finds its problem, and stays quiet without it.

use fq_model::{Chain, Clip, ClipTimes, Command, Effect, LoopRange, Note, Song, Track, TrackInfo};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

use super::*;

/// The usual song, with a note in this bar, counted from 0.
fn song_with_a_note(bar: i64) -> (Song, TrackId) {
    let mut song = Song::default();
    let (track, clip) = {
        let (id, track) = song.tracks().next().unwrap();
        (id, track.clips().next().unwrap().0)
    };
    let note = Note {
        pitch: 60,
        start: bar_start(bar),
        length: TICKS_PER_SIXTEENTH,
        velocity: 100,
    };
    let id = song.new_note_id();
    song.apply(Command::AddNote(clip, id, note)).unwrap();
    (song, track)
}

fn change(song: &mut Song, track: TrackId, edit: impl FnOnce(&mut TrackInfo)) {
    let mut info = song.track(track).unwrap().info().clone();
    edit(&mut info);
    song.apply(Command::ChangeTrack(track, info)).unwrap();
}

fn add_effect(song: &mut Song, track: TrackId, kind: &str) -> DeviceId {
    let id = song.new_device_id();
    let effect = Box::new(Effect::new(kind));
    let add = Command::AddEffect(Chain::Track(track), id, 0, effect);
    song.apply(add).unwrap();
    id
}

#[test]
fn a_good_song_has_nothing_to_say() {
    let (song, _) = song_with_a_note(0);
    assert_eq!(check(&song, &Known::default()), []);
    assert_eq!(check(&Song::default(), &Known::default()), []);
    let starter = crate::starter::song();
    assert_eq!(check(&starter, &Known::default()), []);
}

#[test]
fn a_lost_sound_is_named() {
    assert_eq!(lost(&[]), []);
    let (_, track) = song_with_a_note(0);
    let gone = Lost {
        sound: "Kick 04".into(),
        trouble: "is missing",
        track,
        pad: None,
    };
    let found = lost(&[gone]);
    assert_eq!(found[0].words, "The sound of “Kick 04” is missing");
    assert_eq!(found[0].go, Go::Tracks(vec![track]));
}

#[test]
fn a_song_that_went_over_says_the_bar() {
    assert_eq!(too_loud(None), None);
    let found = too_loud(Some(bar_start(16) + 5)).unwrap();
    let words = "The song went over 0 dB at bar 17 when it was last played";
    assert_eq!(found.words, words);
    assert_eq!(found.go, Go::Place(bar_start(16)));
}

#[test]
fn a_solo_is_mentioned() {
    assert_eq!(solo(&BTreeSet::new()), None);
    let (_, track) = song_with_a_note(0);
    let found = solo(&BTreeSet::from([track])).unwrap();
    assert_eq!(found.words, "A solo is on. The file will have every track.");
}

#[test]
fn muted_tracks_are_named_if_they_have_sound() {
    let (mut song, track) = song_with_a_note(0);
    assert_eq!(muted_tracks(&song), None);
    change(&mut song, track, |info| info.muted = true);
    let found = muted_tracks(&song).unwrap();
    assert_eq!(found.words, "1 track is muted: Track 1");
    assert!(found.muted);
    let mut empty = Song::default();
    let track = empty.tracks().next().unwrap().0;
    change(&mut empty, track, |info| info.muted = true);
    assert_eq!(muted_tracks(&empty), None, "nothing is lost");
}

#[test]
fn effects_that_are_off_are_counted() {
    let (mut song, track) = song_with_a_note(0);
    let effect = add_effect(&mut song, track, fq_devices::echo::ID);
    assert_eq!(effects_off(&song), None);
    song.apply(Command::SwitchEffect(effect, false)).unwrap();
    let found = effects_off(&song).unwrap();
    assert_eq!(found.words, "1 effect is switched off, on Track 1");
    assert_eq!(found.go, Go::Effect(track, effect));
}

#[test]
fn an_effect_that_cannot_be_played_is_mentioned() {
    let (mut song, track) = song_with_a_note(0);
    add_effect(&mut song, track, fq_devices::echo::ID);
    assert_eq!(effects_unknown(&song), None);
    add_effect(&mut song, track, "from.the.future");
    let found = effects_unknown(&song).unwrap();
    assert_eq!(found.words, "This version cannot play 1 effect, on Track 1");
}

#[test]
fn empty_bars_at_the_start_are_counted_from_where_the_file_begins() {
    let (song, _) = song_with_a_note(0);
    assert_eq!(empty_start(&song), None);
    let (song, _) = song_with_a_note(1);
    assert_eq!(
        empty_start(&song).unwrap().words,
        "1 empty bar at the start"
    );
    // A clip that begins later takes the file with it, so there is no silence.
    let (mut song, track) = song_with_a_note(0);
    let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
    let times = ClipTimes::new(bar_start(4), bar_start(2));
    song.apply(Command::ChangeClip(clip, track, times)).unwrap();
    assert_eq!(empty_start(&song), None);
}

#[test]
fn a_track_that_ends_after_the_loop_is_named() {
    let (mut song, _) = song_with_a_note(1);
    assert_eq!(past_the_loop(&song), None);
    let short = LoopRange {
        start: 0,
        length: bar_start(1),
        on: true,
    };
    song.apply(Command::SetLoop(short)).unwrap();
    let found = past_the_loop(&song).unwrap();
    assert_eq!(found.words, "“Track 1” ends after the loop");
    assert_eq!(found.go, Go::Place(bar_start(1)));
    let off = LoopRange { on: false, ..short };
    song.apply(Command::SetLoop(off)).unwrap();
    assert_eq!(past_the_loop(&song), None);
}

#[test]
fn muted_drum_pads_with_notes_are_named() {
    let mut song = Song::default();
    let info = song.new_track_info();
    let drums = Track::new(info, song.new_device_id()).with_kind(Track::RACK);
    let track = song.new_track_id();
    song.apply(Command::AddTrack(track, usize::MAX, Box::new(drums)))
        .unwrap();
    let clip = song.new_clip_id();
    let new = Clip::new(ClipTimes::new(0, bar_start(1)));
    song.apply(Command::AddClip(track, clip, Box::new(new)))
        .unwrap();
    let note = Note {
        pitch: 36,
        start: 0,
        length: TICKS_PER_SIXTEENTH,
        velocity: 100,
    };
    let id = song.new_note_id();
    song.apply(Command::AddNote(clip, id, note)).unwrap();
    let pad = song.new_pad_id();
    let new = crate::rack::drum_pad(&song, 0, 36, 0, 0);
    let mut info = new.info().clone();
    song.apply(Command::AddPad(track, pad, Box::new(new)))
        .unwrap();
    assert_eq!(muted_pads(&song), None);
    info.muted = true;
    let name = info.name.clone();
    song.apply(Command::ChangePad(pad, info)).unwrap();
    let found = muted_pads(&song).expect("the pad is muted");
    assert_eq!(found.words, format!("1 drum pad is muted: {name}"));
    assert_eq!(found.go, Go::Pad(track, pad));
}
