use super::*;
use crate::sound_clip::tests::{add, clip, sound_track};
use crate::zone::tests::sound;
use crate::{Heard, InputSettings, SoundPart, TakeId};

const RATE: u64 = 44_100;
/// A bar at 120 beats per minute, in samples and in ticks.
const BAR: u64 = 2 * RATE;
const TICKS: i64 = 4 * fq_time::TICKS_PER_QUARTER;

fn track(replaces: bool) -> (Song, TrackId) {
    let mut song = Song::default();
    let id = sound_track(&mut song);
    let input = InputSettings {
        replaces,
        ..InputSettings::default()
    };
    song.apply(Command::SetInput(id, Box::new(input))).unwrap();
    (song, id)
}

/// One file with this many samples, and no takes yet.
fn recording(frames: u64) -> Performance {
    Performance {
        files: vec![sound(50, frames)],
        passes: Vec::new(),
        gaps: Vec::new(),
        too_loud: Vec::new(),
    }
}

fn pass(shown: Range<u64>, bar: i64) -> PlayedPass {
    PlayedPass {
        captured: shown.start as i64 - 441,
        correction: 441,
        shown,
        tick: Some(bar * TICKS),
        skipped: 0,
    }
}

/// Three passes of bar 2, after one bar of run-up. The last one stops halfway.
fn looped() -> Performance {
    let take = |n: u64, length| pass(BAR * (n + 1)..BAR * (n + 1) + length, 1);
    Performance {
        passes: vec![take(0, BAR), take(1, BAR), take(2, BAR / 2)],
        ..recording(BAR * 7 / 2)
    }
}

fn record(song: &mut Song, track: TrackId, recording: &Performance) -> Vec<ClipId> {
    let commands = song.record(track, recording, 0).unwrap();
    for command in commands {
        song.apply(command).unwrap();
    }
    let clips = song.track(track).unwrap().sound_clips();
    clips.map(|(id, _)| id).collect()
}

/// What a track plays: where in the song, from which take, and where in the file, in samples.
fn plays(song: &Song, track: TrackId) -> Vec<(i64, i64, u64, u64)> {
    let per_tick = song.tempo().samples_per_tick(RATE as f64);
    let clips = song.track(track).unwrap().sound_clips();
    let parts = clips.flat_map(|(_, clip)| {
        let start = (clip.times.start as f64 * per_tick).round() as i64;
        let place = move |at: u64| start + (at - clip.times.from) as i64;
        let part = move |part: SoundPart<'_>| {
            let take = part.take.map_or(99, TakeId::number);
            let (start, end) = (place(part.content.start), place(part.content.end));
            (start, end, take, part.from)
        };
        clip.parts(None).into_iter().map(part)
    });
    parts.collect()
}

#[test]
fn a_recording_lands_on_the_exact_sample() {
    let (song, id) = track(false);
    for (bpm, tick, skipped) in [
        (120.0, 0, 0),
        (120.0, TICKS, 7),
        (20.0, 12_345, 1_234),
        (97.3, 777, 3),
    ] {
        let mut song = song.clone();
        song.apply(Command::SetTempo(fq_time::Tempo::new(bpm).unwrap()))
            .unwrap();
        let take = PlayedPass {
            tick: Some(tick),
            skipped,
            ..pass(500..90_000, 0)
        };
        let recording = Performance {
            passes: vec![take],
            ..recording(100_000)
        };
        record(&mut song, id, &recording);
        let per_tick = song.tempo().samples_per_tick(RATE as f64);
        let wanted = (tick as f64 * per_tick).round() as i64 + skipped as i64;
        let (start, end, _, from) = plays(&song, id)[0];
        assert_eq!(start - from as i64, wanted - 500, "{bpm} {tick}");
        // A few samples before it are heard too, where a tick is longer than a sample.
        assert!(wanted - start <= per_tick as i64 + 1 && start <= wanted);
        assert_eq!(end, wanted + 89_500);
    }
}

#[test]
fn passes_of_a_loop_become_takes_of_one_clip() {
    let (mut song, id) = track(false);
    let clips = record(&mut song, id, &looped());
    let [clip] = clips[..] else {
        panic!("one clip")
    };
    let takes = song.sound_clip(clip).unwrap().takes.clone().unwrap();
    assert_eq!(takes.count(), 3);
    // The newest is heard as far as it goes, and then the one before it.
    let (bar, half) = (BAR as i64, BAR as i64 / 2);
    assert_eq!(
        plays(&song, id),
        [
            (bar, bar + half, 2, 3 * BAR),
            (bar + half, 2 * bar, 1, 2 * BAR + BAR / 2)
        ]
    );
    let captured = takes.take(TakeId(1)).unwrap().captured.clone().unwrap();
    assert_eq!(
        (captured.place, captured.correction),
        (2 * BAR as i64 - 441, 441)
    );
    // A whole last pass is heard alone.
    let (mut song, id) = track(false);
    let mut whole = looped();
    whole.passes.pop();
    let clips = record(&mut song, id, &whole);
    let clip = song.sound_clip(clips[0]).unwrap();
    let takes = clip.takes.as_ref().unwrap();
    assert_eq!(takes.heard(), Heard::Take(TakeId(1)));
    assert_eq!((takes.comps().count(), clip.times.start), (0, TICKS));
}

#[test]
fn one_line_sung_again_goes_into_the_clip_that_is_there() {
    let (mut song, id) = track(false);
    // Four bars of a file that was dropped here.
    let old = add(&mut song, id, clip(1, 0, 4 * BAR)).unwrap();
    let before = song.clone();
    // The second bar again, with what was heard of the song before it.
    let again = Performance {
        passes: vec![pass(BAR..2 * BAR, 1)],
        ..recording(3 * BAR)
    };
    let commands = song.record(id, &again, 0).unwrap();
    assert_eq!(commands.len(), 1);
    let back = song.apply(commands[0].clone()).unwrap();
    let bar = BAR as i64;
    assert_eq!(
        plays(&song, id),
        [
            (0, bar, 0, 0),
            (bar, 2 * bar, 1, BAR),
            (2 * bar, 4 * bar, 0, 2 * BAR)
        ]
    );
    assert_eq!(
        song.sound_clip(old).unwrap().times,
        clip(1, 0, 4 * BAR).times
    );
    song.apply(back).unwrap();
    assert_eq!(song, before);
}

#[test]
fn a_take_that_goes_past_a_clip_makes_it_longer() {
    let (mut song, id) = track(false);
    // Bars 2 and 5.
    for bar in [1, 4] {
        add(&mut song, id, clip(bar as u64, 4 * bar, BAR)).unwrap();
    }
    // From the middle of bar 1 to the middle of bar 5.
    let mut take = pass(BAR..5 * BAR, 0);
    take.tick = Some(TICKS / 2);
    let long = Performance {
        passes: vec![take],
        ..recording(6 * BAR)
    };
    let clips = record(&mut song, id, &long);
    assert_eq!(clips.len(), 2);
    let half = BAR as i64 / 2;
    assert_eq!(
        plays(&song, id),
        [
            (half, 8 * half, 1, BAR),
            (8 * half, 9 * half, 1, BAR * 9 / 2),
            (9 * half, 10 * half, 0, BAR / 2)
        ]
    );
    // What was there is still a take of each.
    for clip in clips {
        let takes = song.sound_clip(clip).unwrap().takes.clone().unwrap();
        assert_eq!(takes.count(), 2);
    }
}

#[test]
fn what_was_recorded_before_a_take_can_be_drawn_out() {
    let (mut song, id) = track(false);
    let clips = record(&mut song, id, &looped());
    let now = song.sound_clip(clips[0]).unwrap().times;
    let longer = SoundTimes {
        start: 0,
        from: now.from - BAR,
        length: now.length + BAR,
    };
    song.apply(Command::ChangeSoundClip(clips[0], id, longer))
        .unwrap();
    // All of the run-up is there, in the first take. The others have the end of the pass
    // before them, where someone may have breathed in.
    let clip = song.sound_clip(clips[0]).unwrap();
    let first = clip.parts(Some(TakeId(0)));
    assert_eq!((first[0].content.start, first[0].from), (longer.from, 0));
    let third = clip.parts(Some(TakeId(2)));
    assert_eq!(third[0].from, 2 * BAR);
}

#[test]
fn a_track_that_replaces_keeps_only_what_is_heard() {
    let (mut song, id) = track(true);
    add(&mut song, id, clip(1, 0, 4 * BAR)).unwrap();
    record(&mut song, id, &looped());
    let bar = BAR as i64;
    assert_eq!(
        plays(&song, id),
        [
            (0, bar, 99, 0),
            (bar, bar + bar / 2, 1, 3 * BAR),
            (bar + bar / 2, 2 * bar, 0, BAR * 5 / 2),
            (2 * bar, 4 * bar, 99, 2 * BAR)
        ]
    );
    let mut whole = looped();
    whole.passes.pop();
    let clips = record(&mut song, id, &whole);
    let clip = song.sound_clip(clips[1]).unwrap();
    assert_eq!(clip.takes.as_ref().unwrap().count(), 1);
}

#[test]
fn playing_while_the_song_was_stopped_goes_where_it_is_wanted() {
    let (mut song, id) = track(false);
    let free = Performance {
        passes: vec![PlayedPass {
            tick: None,
            skipped: 900,
            ..pass(900..50_000, 0)
        }],
        ..recording(60_000)
    };
    let commands = song.record(id, &free, 3 * TICKS).unwrap();
    for command in commands {
        song.apply(command).unwrap();
    }
    let bars = 3 * BAR as i64;
    assert_eq!(plays(&song, id), [(bars, bars + 49_100, 0, 900)]);
}

#[test]
fn lost_input_is_remembered_by_the_take_that_has_it() {
    let (mut song, id) = track(false);
    let gap = |at| Gap {
        at,
        silent: 64,
        cut: 0,
    };
    let recording = Performance {
        gaps: vec![gap(100), gap(BAR + 5), gap(2 * BAR + 5)],
        too_loud: vec![3 * BAR + 1, 3 * BAR + BAR / 2 - 1],
        ..looped()
    };
    let clips = record(&mut song, id, &recording);
    let takes = song.sound_clip(clips[0]).unwrap().takes.clone().unwrap();
    let all = takes.all().map(|(_, take)| {
        let captured = take.captured.as_ref().unwrap();
        (captured.gaps.len(), captured.too_loud.len())
    });
    assert_eq!(all.collect::<Vec<_>>(), [(2, 0), (1, 0), (0, 2)]);
}

#[test]
fn a_long_recording_in_several_files_plays_on() {
    let (mut song, id) = track(false);
    let long = Performance {
        files: vec![sound(50, 2 * BAR), sound(51, 2 * BAR)],
        passes: vec![pass(BAR..4 * BAR, 0)],
        gaps: vec![Gap {
            at: 3 * BAR,
            silent: 9,
            cut: 0,
        }],
        too_loud: Vec::new(),
    };
    let clips = record(&mut song, id, &long);
    assert_eq!(clips.len(), 2);
    let bar = BAR as i64;
    assert_eq!(plays(&song, id), [(0, bar, 0, BAR), (bar, 3 * bar, 0, 0)]);
    let second = song.sound_clip(clips[1]).unwrap();
    let take = second.takes.as_ref().unwrap().take(TakeId(0)).unwrap();
    let captured = take.captured.as_ref().unwrap();
    assert_eq!(
        (take.sound.file.clone(), captured.gaps[0].at),
        (sound(51, 1).file, BAR)
    );
    assert_eq!(captured.place, -(BAR as i64) - 441);
}

#[test]
fn old_takes_make_room_for_new_ones() {
    let (mut song, id) = track(false);
    let passes = Takes::MOST as u64 + 40;
    let takes = (0..passes).map(|n| pass(n * 9_000..(n + 1) * 9_000, 0));
    let many = Performance {
        passes: takes.collect(),
        ..recording(passes * 9_000)
    };
    let clips = record(&mut song, id, &many);
    let takes = song.sound_clip(clips[0]).unwrap().takes.clone().unwrap();
    assert_eq!(takes.count(), Takes::MOST);
    assert_eq!(takes.heard(), Heard::Take(TakeId(passes - 1)));
}

#[test]
fn what_cannot_be_recorded_changes_nothing() {
    let (song, id) = track(false);
    let notes = song.tracks().next().unwrap().0;
    let missing = TrackId::new(9);
    assert_eq!(
        song.record(notes, &looped(), 0),
        Err(EditError::NotesOrSound)
    );
    assert_eq!(
        song.record(missing, &looped(), 0),
        Err(EditError::MissingTrack)
    );
    assert_eq!(song.record(id, &recording(900), 0), Ok(Vec::new()));
    let mut long = looped();
    long.files[0].frames = Song::LONGEST_SOUND + 1;
    assert_eq!(song.record(id, &long, 0), Err(EditError::SoundTooLong));
}

/// Performances anywhere, over anything.
#[test]
fn random_recordings_always_fit_and_the_newest_is_heard() {
    let mut below = crate::tests::random_numbers(0x1234_5678);
    for _ in 0..60 {
        let (mut song, id) = track(below(4) == 0);
        let bpm = 40.0 + below(200) as f64 / 1.7;
        song.apply(Command::SetTempo(fq_time::Tempo::new(bpm).unwrap()))
            .unwrap();
        for n in 0..8 {
            let length = 1_000 + below(3 * BAR);
            let before = below(50_000);
            let take = PlayedPass {
                tick: Some(below(4 * TICKS as u64) as i64),
                skipped: below(900),
                ..pass(before..before + length, 0)
            };
            let wanted = take.clone();
            let new = Performance {
                files: vec![sound(100 + n, before + length + below(9_000))],
                passes: vec![take],
                ..recording(1)
            };
            record(&mut song, id, &new);
            // Every sample of it that no later clip cuts is heard where it belongs.
            let per_tick = song.tempo().samples_per_tick(RATE as f64);
            let start = (wanted.tick.unwrap() as f64 * per_tick).round() as i64;
            let start = start + wanted.skipped as i64;
            let middle = start + length as i64 / 2;
            let all: Vec<_> = plays(&song, id)
                .into_iter()
                .filter(|(from, to, ..)| (*from..*to).contains(&middle))
                .collect();
            let (at, _, _, from) = all.last().unwrap();
            assert_eq!(from + (middle - at) as u64, before + length / 2);
        }
    }
}
