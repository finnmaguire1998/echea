use super::*;
use crate::sound_clip::tests::{add, sound_track};
use crate::tests::random_numbers;
use crate::zone::tests::sound;
use crate::{History, PlacedSound, TrackId, WhatSound};

const RATE: u32 = 44_100;
/// How long each pass of the loop in [`looped`] is, in samples.
const PASS: u64 = 40_000;
/// What was recorded before the loop began.
const BEFORE: u64 = 10_000;

fn take(number: u64, frames: u64, at: i64, shown: Range<u64>) -> Take {
    Take {
        sound: sound(number, frames),
        at,
        from: shown.start,
        length: shown.end - shown.start,
        captured: None,
        info: TakeInfo::default(),
    }
}

/// Three passes of a loop in one file, of which the last stopped halfway. The newest whole one
/// is heard.
fn looped() -> SoundClip {
    let frames = BEFORE + PASS * 5 / 2;
    let pass = |pass: u64, length| {
        let first = BEFORE + pass * PASS;
        take(1, frames, -((pass * PASS) as i64), first..first + length)
    };
    let takes = Takes::new(RATE, TakeId(0), pass(0, PASS))
        .with_saved(TakeId(1), pass(1, PASS))
        .with_saved(TakeId(2), pass(2, PASS / 2))
        .with_heard(Heard::Take(TakeId(1)));
    let times = SoundTimes {
        start: 0,
        from: BEFORE,
        length: PASS,
    };
    SoundClip::with_takes(takes, times).unwrap()
}

/// A song with this clip, and the track and id of it.
fn song_with(clip: SoundClip) -> (Song, TrackId, ClipId) {
    let mut song = Song::default();
    let track = sound_track(&mut song);
    let id = add(&mut song, track, clip).unwrap();
    (song, track, id)
}

/// Where each part is from the start of the clip, its take, and its place in the file.
fn heard(clip: &SoundClip) -> Vec<(Range<u64>, u64, u64)> {
    let parts = clip.parts(None).into_iter().map(|part| {
        let range = part.content.start - BEFORE..part.content.end - BEFORE;
        (range, part.take.unwrap().0, part.from)
    });
    parts.collect()
}

/// The regions of a comp, as starts and takes.
fn regions(comp: &Comp) -> Vec<(u64, u64)> {
    comp.regions.iter().map(|r| (r.start, r.take.0)).collect()
}

fn comp(regions: &[(u64, u64)]) -> Comp {
    let region = |(start, take): &(u64, u64)| Region {
        start: *start,
        take: TakeId(*take),
        shift: 0,
        gain_db: 0.0,
        fade: if *start == 0 { 0 } else { 441 },
    };
    Comp {
        name: "Comp".into(),
        regions: regions.iter().map(region).collect(),
    }
}

fn apply(song: &mut Song, commands: Vec<Command>) {
    for command in commands {
        song.apply(command).unwrap();
    }
}

#[test]
fn a_clip_without_takes_plays_its_part_of_the_file() {
    let times = SoundTimes {
        start: 0,
        from: 100,
        length: 500,
    };
    let clip = SoundClip::new(sound(1, 1_000), times);
    let [part] = &clip.parts(None)[..] else {
        panic!("one part");
    };
    assert_eq!((part.content.clone(), part.from), (100..600, 100));
    assert_eq!((part.take, part.gain_db, part.fade), (None, 0.0, 0));
}

#[test]
fn a_clip_plays_the_take_that_was_chosen() {
    let (mut song, _, id) = song_with(looped());
    let now = |song: &Song| heard(song.sound_clip(id).unwrap());
    assert_eq!(now(&song), [(0..PASS, 1, BEFORE + PASS)]);
    song.apply(Command::Hear(id, Heard::Take(TakeId(0))))
        .unwrap();
    assert_eq!(now(&song), [(0..PASS, 0, BEFORE)]);
    // This one stopped early.
    song.apply(Command::Hear(id, Heard::Take(TakeId(2))))
        .unwrap();
    assert_eq!(now(&song), [(0..PASS / 2, 2, BEFORE + 2 * PASS)]);
}

#[test]
fn one_take_can_be_heard_alone_without_changing_the_song() {
    let clip = looped();
    let alone = clip.parts(Some(TakeId(0)));
    assert_eq!((alone.len(), alone[0].from), (1, BEFORE));
    assert_eq!(heard(&clip)[0].1, 1);
    assert_eq!(clip.parts(Some(TakeId(9))), []);
}

#[test]
fn what_was_recorded_around_a_take_can_be_drawn_out() {
    let mut clip = looped();
    clip.times.from = 0;
    clip.times.length = BEFORE + PASS + 300;
    let [part] = &clip.parts(Some(TakeId(0)))[..] else {
        panic!("one part");
    };
    // What came before the loop, and how it went on.
    assert_eq!(
        (part.content.clone(), part.from),
        (0..BEFORE + PASS + 300, 0)
    );
    // A take from the middle of the song has only what belongs to it, because the others are
    // there.
    let (punched, id) = (clip.as_takes()).with_new(take(2, 90_000, 0, 30_000..40_000));
    clip.takes = Some(Arc::new(punched));
    let [part] = &clip.parts(Some(id))[..] else {
        panic!("one part");
    };
    assert_eq!(part.content, 30_000..40_000);
}

#[test]
fn choosing_a_part_of_a_take_leaves_the_rest_as_it_was() {
    let (mut song, _, id) = song_with(looped());
    let choose = |song: &mut Song, range: Range<u64>, take| {
        let range = BEFORE + range.start..BEFORE + range.end;
        let commands = song.choose_take(id, range, TakeId(take)).unwrap();
        apply(song, commands);
        let clip = song.sound_clip(id).unwrap();
        heard(clip)
            .into_iter()
            .map(|(r, take, _)| (r, take))
            .collect::<Vec<_>>()
    };
    let (a, b) = (5_000, 9_000);
    let now = choose(&mut song, a..b, 0);
    assert_eq!(now, [(0..a, 1), (a..b, 0), (b..PASS, 1)]);
    // The comp has a name, and the next choice changes the same one.
    let now = choose(&mut song, 7_000..20_000, 2);
    assert_eq!(
        now,
        [
            (0..a, 1),
            (a..7_000, 0),
            (7_000..20_000, 2),
            (20_000..PASS, 1)
        ]
    );
    let takes = song.sound_clip(id).unwrap().takes.clone().unwrap();
    assert_eq!((takes.count(), takes.comps().count()), (3, 1));
    assert_eq!(takes.comps().next().unwrap().1.name, "Best parts 1");
    // Where a take stopped early, the one before goes on, so there is no gap.
    let now = choose(&mut song, 0..PASS, 2);
    assert_eq!(now, [(0..PASS / 2, 2), (PASS / 2..PASS, 1)]);
    // There is nothing of it here.
    let nothing = song.choose_take(id, BEFORE + 30_000..BEFORE + 35_000, TakeId(2));
    assert_eq!(nothing, Err(EditError::MissingTake));
    // All of one take is one region.
    assert_eq!(choose(&mut song, 0..PASS, 1), [(0..PASS, 1)]);
}

#[test]
fn regions_join_when_a_choice_makes_them_the_same() {
    let start = comp(&[(0, 0), (1_000, 1), (2_000, 0), (3_000, 2)]);
    let chosen = |range, take| regions(&start.with_choice(range, TakeId(take), 441));
    assert_eq!(chosen(1_000..2_000, 0), [(0, 0), (3_000, 2)]);
    assert_eq!(
        chosen(500..2_500, 1),
        [(0, 0), (500, 1), (2_500, 0), (3_000, 2)]
    );
    assert_eq!(chosen(0..u64::MAX, 2), [(0, 2)]);
    assert_eq!(chosen(1_200..1_800, 1), regions(&start));
    // Hardly beside an edge that is there, it takes that one.
    assert_eq!(
        chosen(1_010..1_990, 2),
        [(0, 0), (1_000, 2), (2_000, 0), (3_000, 2)]
    );
    // Nothing is chosen, or next to nothing.
    assert_eq!(chosen(1_500..1_500, 2), regions(&start));
    let least = chosen(1_500..1_501, 2);
    assert_eq!(
        least,
        [
            (0, 0),
            (1_000, 1),
            (1_500, 2),
            (1_564, 1),
            (2_000, 0),
            (3_000, 2)
        ]
    );
}

#[test]
fn a_boundary_moves_both_of_its_regions_and_stops_at_the_next() {
    let start = comp(&[(0, 0), (1_000, 1), (2_000, 0)]);
    let moved = |region, to| regions(&start.with_boundary(region, to));
    assert_eq!(moved(1, 1_500), [(0, 0), (1_500, 1), (2_000, 0)]);
    assert_eq!(moved(1, 9_000), [(0, 0), (1_936, 1), (2_000, 0)]);
    assert_eq!(moved(1, 0), [(0, 0), (64, 1), (2_000, 0)]);
    assert_eq!(moved(2, 9_000), [(0, 0), (1_000, 1), (9_000, 0)]);
    assert_eq!(moved(0, 500), regions(&start));
    assert_eq!(moved(3, 500), regions(&start));
}

#[test]
fn a_take_slides_beneath_edges_that_stay() {
    let mut clip = looped();
    let mut takes = clip.as_takes();
    let slid = comp(&[(0, 0), (BEFORE + 1_000, 1)]).with_shift(1, 300);
    takes = takes.with_comp(CompId(0), slid);
    clip.takes = Some(Arc::new(takes.with_heard(Heard::Comp(CompId(0)))));
    let now = heard(&clip);
    assert_eq!(now[1], (1_000..PASS, 1, BEFORE + PASS + 1_000 - 300));
    assert_eq!(now[0], (0..1_000, 0, BEFORE));
}

#[test]
fn another_take_in_a_region_keeps_its_edges() {
    let start = comp(&[(0, 0), (1_000, 1), (2_000, 0)]).with_shift(1, 50);
    let other = start.with_take(1, TakeId(2));
    assert_eq!(regions(&other), [(0, 0), (1_000, 2), (2_000, 0)]);
    assert_eq!(other.regions[1].shift, 0);
    assert_eq!(start.range_of(1), Some(1_000..2_000));
    assert_eq!((start.region_at(999), start.region_at(1_000)), (0, 1));
}

#[test]
fn fades_never_run_into_each_other() {
    let mut clip = looped();
    let short = comp(&[(0, 0), (BEFORE + 1_000, 1), (BEFORE + 1_100, 0)]);
    let takes = clip.as_takes().with_comp(CompId(0), short);
    clip.takes = Some(Arc::new(takes.with_heard(Heard::Comp(CompId(0)))));
    let fades: Vec<_> = clip.parts(None).iter().map(|part| part.fade).collect();
    assert_eq!(fades, [0, 100, 100]);
    // At the edge of the clip there is nothing to fade from.
    clip.times.from = BEFORE + 1_000;
    clip.times.length = 5_000;
    let fades: Vec<_> = clip.parts(None).iter().map(|part| part.fade).collect();
    assert_eq!(fades, [0, 100]);
}

/// Files with another rate still line up.
#[test]
fn a_take_with_another_sample_rate_plays_at_the_same_time() {
    let mut other = take(2, 96_000, 0, 48_000..96_000);
    other.sound.sample_rate = 48_000;
    let (takes, id) = Takes::new(24_000, TakeId(0), {
        let mut first = take(1, 48_000, 0, 0..48_000);
        first.sound.sample_rate = 24_000;
        first
    })
    .with_new(other);
    assert_eq!(takes.place_of(takes.take(id).unwrap()), 24_000..48_000);
    let times = SoundTimes {
        start: 0,
        from: 0,
        length: 48_000,
    };
    let clip = SoundClip::with_takes(takes, times).unwrap();
    assert!(clip.check().is_ok());
    let alone = clip.parts(Some(id));
    // It is the last to begin, so only its end is open.
    assert_eq!(
        (alone[0].content.clone(), alone[0].from),
        (24_000..48_000, 48_000)
    );
}

#[test]
fn a_take_goes_without_leaving_a_gap() {
    let takes = looped().as_takes();
    let takes = takes
        .with_comp(CompId(0), comp(&[(0, 0), (20_000, 1), (30_000, 2)]))
        .with_comp(CompId(1), comp(&[(0, 1)]))
        .with_heard(Heard::Take(TakeId(1)));
    let left = takes.without(TakeId(1)).unwrap();
    assert_eq!(left.heard(), Heard::Take(TakeId(2)));
    let comps: Vec<_> = left.comps().map(|(_, comp)| regions(comp)).collect();
    assert_eq!(comps, [vec![(0, 0), (30_000, 2)], vec![(0, 2)]]);
    let left = takes.without(TakeId(0)).unwrap();
    assert_eq!(
        regions(left.comp(CompId(0)).unwrap()),
        [(0, 1), (30_000, 2)]
    );
    assert!(left.check().is_ok());
    assert_eq!(takes.without(TakeId(7)), None);
    let only = takes
        .without(TakeId(0))
        .unwrap()
        .without(TakeId(1))
        .unwrap();
    assert_eq!(only.without(TakeId(2)), None);
}

#[test]
fn tidying_keeps_what_is_used_or_has_a_star() {
    let mut takes = looped().as_takes();
    for number in 3..6 {
        takes = takes.with_new(take(number, 90_000, 0, 0..90_000)).0;
    }
    takes = takes.with_comp(CompId(0), comp(&[(0, 0), (20_000, 3)]));
    takes.all[4].1.info.stars = 1;
    let (tidy, spare) = takes.tidied();
    assert_eq!(spare, [TakeId(2), TakeId(5)]);
    let left: Vec<_> = tidy.all().map(|(id, _)| id.0).collect();
    assert_eq!(left, [0, 1, 3, 4]);
    assert!(tidy.check().is_ok());
}

#[test]
fn a_take_can_have_a_clip_of_its_own() {
    let clip = looped();
    let own = clip.with_only(TakeId(2)).unwrap();
    assert!(own.check().is_ok());
    assert_eq!(own.takes.as_ref().unwrap().count(), 1);
    assert_eq!(heard(&own)[0].2, BEFORE + 2 * PASS);
    assert_eq!(clip.with_only(TakeId(7)), None);
}

#[test]
fn each_command_returns_its_opposite() {
    let (mut song, _, id) = song_with(looped());
    let info = TakeInfo {
        stars: 3,
        remark: "Good start".into(),
    };
    let (more, _) = looped().as_takes().with_new(take(5, 50_000, 0, 0..50_000));
    let more = SoundClip::with_takes(more, looped().times).unwrap();
    for command in [
        Command::SetComp(id, CompId(4), Some(Box::new(comp(&[(0, 1)])))),
        Command::SetComp(id, CompId(2), Some(Box::new(comp(&[(0, 0), (900, 1)])))),
        Command::SetComp(id, CompId(2), Some(Box::new(comp(&[(0, 2)])))),
        Command::Hear(id, Heard::Comp(CompId(2))),
        Command::SetComp(id, CompId(4), None),
        Command::Hear(id, Heard::Take(TakeId(0))),
        Command::ChangeTake(id, TakeId(1), info),
        Command::SetSoundClip(id, Box::new(more)),
        Command::SetSoundClip(id, Box::new(crate::sound_clip::tests::clip(9, 3, 900))),
    ] {
        let before = song.clone();
        let back = song.apply(command.clone()).unwrap();
        assert_ne!(song, before, "{command:?}");
        assert_eq!(song.apply(back).unwrap(), command);
        assert_eq!(song, before);
        song.apply(command).unwrap();
    }
}

#[test]
fn bad_commands_change_nothing() {
    use EditError::*;
    let (mut song, track, id) = song_with(looped());
    let plain = add(&mut song, track, crate::sound_clip::tests::clip(9, 30, 900)).unwrap();
    let before = song.clone();
    let set = |comp| Command::SetComp(id, CompId(0), Some(Box::new(comp)));
    let with = |change: &dyn Fn(&mut Region)| {
        let mut bad = comp(&[(0, 0), (900, 1)]);
        change(&mut bad.regions[1]);
        set(bad)
    };
    let replace = |change: &dyn Fn(&mut Takes)| {
        let mut takes = looped().as_takes();
        change(&mut takes);
        let clip = SoundClip {
            takes: Some(Arc::new(takes)),
            ..looped()
        };
        Command::SetSoundClip(id, Box::new(clip))
    };
    let named = |name: &str| Comp {
        name: name.into(),
        ..comp(&[(0, 0)])
    };
    let info = |stars, remark: &str| TakeInfo {
        stars,
        remark: remark.into(),
    };
    let missing = ClipId(99);
    for (command, error) in [
        (Command::Hear(missing, Heard::Take(TakeId(0))), MissingClip),
        (Command::Hear(plain, Heard::Take(TakeId(0))), MissingTake),
        (Command::Hear(id, Heard::Take(TakeId(9))), MissingTake),
        (Command::Hear(id, Heard::Comp(CompId(0))), MissingTake),
        (Command::SetComp(id, CompId(0), None), MissingTake),
        (set(comp(&[])), BadTakes),
        (set(comp(&[(5, 0)])), BadTakes),
        (set(comp(&[(0, 0), (63, 1)])), BadTakes),
        (set(comp(&[(0, 0), (900, 9)])), BadTakes),
        (set(comp(&[(0, 0), (u64::MAX, 1)])), BadTakes),
        (set(named("")), BadTakes),
        (with(&|r| r.gain_db = f32::NAN), BadTakes),
        (with(&|r| r.gain_db = 40.0), BadTakes),
        (with(&|r| r.shift = i64::MIN), BadTakes),
        (with(&|r| r.fade = u64::MAX), BadTakes),
        (Command::ChangeTake(id, TakeId(9), info(0, "")), MissingTake),
        (Command::ChangeTake(id, TakeId(0), info(6, "")), BadTakes),
        (
            Command::ChangeTake(id, TakeId(0), info(0, "a\nb")),
            BadTakes,
        ),
        (replace(&|t| t.all.clear()), BadTakes),
        (replace(&|t| t.all[0].1.length = 0), BadTakes),
        (replace(&|t| t.all[0].1.from = u64::MAX), BadTakes),
        (replace(&|t| t.all[0].1.at = i64::MIN), BadTakes),
        (replace(&|t| t.all[1].0 = TakeId(0)), BadTakes),
        (replace(&|t| t.all[2].0 = TakeId(u64::MAX)), BadTakes),
        (replace(&|t| t.sample_rate = 0), BadTakes),
        (replace(&|t| t.heard = Heard::Comp(CompId(3))), BadTakes),
        (
            replace(&|t| t.all[0].1.sound.file = "../a.wav".into()),
            BadTakes,
        ),
        // The window goes past the end.
        (
            replace(&|t| t.all.iter_mut().for_each(|t| t.1.at -= 90_000)),
            BadSoundClip,
        ),
        (
            replace(&|t| t.all[1].1.sound = sound(2, Song::LONGEST_SOUND + 1)),
            SoundTooLong,
        ),
        (
            replace(&|t| {
                let more = (3..300).map(|n| (TakeId(n), t.all[0].1.clone()));
                t.all.extend(more.collect::<Vec<_>>());
            }),
            TooManyTakes,
        ),
    ] {
        assert_eq!(song.apply(command.clone()), Err(error), "{command:?}");
        assert_eq!(song, before);
    }
    // One that is heard cannot go.
    song.apply(set(comp(&[(0, 0)]))).unwrap();
    song.apply(Command::Hear(id, Heard::Comp(CompId(0))))
        .unwrap();
    let remove = song.apply(Command::SetComp(id, CompId(0), None));
    assert_eq!(remove, Err(BadTakes));
}

#[test]
fn a_song_has_a_limit_of_takes() {
    let mut takes = looped().as_takes();
    for _ in 3..Takes::MOST {
        takes = takes.with_new(take(1, 110_000, 0, 0..90_000)).0;
    }
    let clip = SoundClip::with_takes(takes, looped().times).unwrap();
    let (mut song, track, _) = song_with(clip.clone());
    let mut more = |beat| {
        let mut clip = clip.clone();
        clip.times.start = beat * fq_time::TICKS_PER_QUARTER;
        add(&mut song, track, clip).map(drop)
    };
    let most = (Song::MOST_TAKES / Takes::MOST) as i64;
    for beat in 1..most {
        more(beat).unwrap();
    }
    assert_eq!(more(most), Err(EditError::TooManyTakes));
}

#[test]
fn the_song_has_the_files_of_every_take() {
    let (takes, _) = looped().as_takes().with_new(take(7, 90_000, 0, 0..90_000));
    let (song, ..) = song_with(SoundClip::with_takes(takes, looped().times).unwrap());
    let files: Vec<_> = song.sound_files().map(|sound| &sound.file).collect();
    assert_eq!(files, [&sound(1, 0).file, &sound(7, 0).file]);
    assert_eq!(song.timeline_files().count(), 2);
    // It takes as much room as both.
    let (mut song, ..) = (song, ());
    let track = song.tracks().last().unwrap().0;
    let long = |number| crate::sound_clip::tests::clip(number, number as i64, Song::LONGEST_SOUND);
    add(&mut song, track, long(20)).unwrap();
    add(&mut song, track, long(21)).unwrap();
    assert_eq!(
        add(&mut song, track, long(22)),
        Err(EditError::TooMuchSound)
    );
}

#[test]
fn splitting_copying_and_trimming_a_clip_keep_its_takes() {
    let (mut song, track, id) = song_with(looped());
    let takes = looped().takes;
    // A sound that lands in the middle splits it.
    let small = sound(3, 5_000);
    let times = SoundTimes::whole(20_000, &small);
    let what = WhatSound::Add(small);
    let split = song.place_all(&[], &[PlacedSound { track, times, what }]);
    apply(&mut song, split.unwrap());
    let all: Vec<_> = song.track(track).unwrap().sound_clips().collect();
    assert_eq!(all.len(), 3);
    assert!(all[0].1.takes == takes && all[2].1.takes == takes);
    let (right_id, right) = (all[2].0, all[2].1.clone());
    assert!(right.times.from > BEFORE);
    assert!(Arc::ptr_eq(
        all[0].1.takes.as_ref().unwrap(),
        right.takes.as_ref().unwrap()
    ));
    // So does a copy, and each of them can now be changed without the other.
    let times = SoundTimes {
        start: 900_000,
        ..right.times
    };
    let what = WhatSound::Copy(Box::new(right.clone()));
    let copy = song.place_all(&[], &[PlacedSound { track, times, what }]);
    apply(&mut song, copy.unwrap());
    let (copied, clip) = song.track(track).unwrap().sound_clips().last().unwrap();
    assert!(copied != right_id && clip.takes == takes && clip.times == times);
    song.apply(Command::Hear(copied, Heard::Take(TakeId(0))))
        .unwrap();
    for other in [id, right_id] {
        assert_eq!(song.sound_clip(other).unwrap().takes, takes);
    }
}

#[test]
fn one_drag_of_a_boundary_is_undone_at_once() {
    let (song, _, id) = song_with(looped());
    let mut history = History::new(song.clone());
    for command in song
        .choose_take(id, BEFORE + 900..BEFORE + 9_000, TakeId(0))
        .unwrap()
    {
        history.apply(command).unwrap();
    }
    history.end_step();
    let chosen = history.song().clone();
    for to in 0..50 {
        let clip = history.song().sound_clip(id).unwrap();
        let now = clip.takes.as_ref().unwrap().comp(CompId(0)).unwrap();
        let new = now.with_boundary(1, BEFORE + 1_000 + to);
        history
            .apply(Command::SetComp(id, CompId(0), Some(Box::new(new))))
            .unwrap();
    }
    assert!(history.undo());
    assert_eq!(history.song(), &chosen);
    assert!(history.undo());
    assert_eq!(history.song(), &song);
    assert!(history.redo() && history.redo());
}

#[test]
fn a_lost_file_can_be_replaced_in_every_take() {
    let clip = looped();
    let old = clip.sound.file.clone();
    let new = sound(8, clip.sound.frames);
    let found = clip.with_file(&old, &new).unwrap();
    assert!(found.files().all(|sound| *sound == new));
    assert_eq!(found.sound, new);
    assert_eq!(clip.with_file("0000000000000099.wav", &new), None);
    assert_eq!(clip.with_file(&old, &sound(8, 1_000)), None);
}

/// Whatever people do, something plays everywhere that it did, and it all fits together.
#[test]
fn random_choices_never_leave_a_gap() {
    let mut below = random_numbers(0x5DEE_CE66);
    for _ in 0..200 {
        let (mut song, _, id) = song_with(looped());
        for _ in 0..30 {
            let clip = song.sound_clip(id).unwrap().clone();
            let takes = clip.takes.clone().unwrap();
            let commands = match (below(4), takes.heard()) {
                (1, Heard::Comp(comp)) => {
                    let now = takes.comp(comp).unwrap();
                    let region = below(now.regions.len() as u64) as usize;
                    let new = now.with_boundary(region, below(60_000));
                    vec![Command::SetComp(id, comp, Some(Box::new(new)))]
                }
                _ => {
                    let from = below(70_000);
                    let range = from..from + below(40_000);
                    song.choose_take(id, range, TakeId(below(2)))
                        .unwrap_or_default()
                }
            };
            apply(&mut song, commands);
            let parts = heard(song.sound_clip(id).unwrap());
            assert_eq!((parts[0].0.start, parts.last().unwrap().0.end), (0, PASS));
            for pair in parts.windows(2) {
                assert_eq!(pair[0].0.end, pair[1].0.start, "{parts:?}");
            }
            // Each plays what was recorded there.
            for (range, take, from) in parts {
                assert_eq!(from, BEFORE + take * PASS + range.start);
            }
        }
    }
}

#[test]
fn what_is_left_of_damaged_takes_can_be_used() {
    let whole = looped().as_takes();
    let whole = whole
        .with_comp(CompId(0), comp(&[(0, 0), (900, 1), (2_000, 2)]))
        .with_comp(CompId(1), comp(&[(0, 1)]))
        .with_heard(Heard::Comp(CompId(0)));
    let mend = |takes: &Takes| {
        Takes::mended(
            RATE,
            takes.all.clone(),
            takes.comps.clone(),
            Some(takes.heard),
        )
    };
    assert_eq!(mend(&whole), Some(whole.clone()));
    // A take is gone, or cannot be used.
    let mut bad = whole.clone();
    bad.all[1].1.length = 0;
    let left = mend(&bad).unwrap();
    assert_eq!(left.count(), 2);
    assert_eq!(left.comps.len(), 1);
    assert_eq!(regions(&left.comps[0].1), [(0, 0), (2_000, 2)]);
    assert!(left.check().is_ok());
    // What was heard is.
    bad.comps.remove(0);
    assert_eq!(mend(&bad).unwrap().heard(), Heard::Take(TakeId(2)));
    bad.all.clear();
    assert_eq!(mend(&bad), None);
}

#[test]
fn the_details_of_all_takes_together_have_a_limit() {
    let many: Vec<_> = (0..Comp::MOST_REGIONS as u64)
        .map(|n| (n * 64, n % 2))
        .collect();
    let many = comp(&many);
    let mut takes = looped().as_takes();
    for id in 0..Takes::MOST_COMPS as u64 {
        takes = takes.with_comp(CompId(id), many.clone());
    }
    let clip = SoundClip::with_takes(takes, looped().times).unwrap();
    let (mut song, track, id) = song_with(clip.clone());
    for beat in 1..3 {
        let mut clip = clip.clone();
        clip.times.start = beat * fq_time::TICKS_PER_QUARTER;
        add(&mut song, track, clip).unwrap();
    }
    let mut last = clip;
    last.times.start = 9 * fq_time::TICKS_PER_QUARTER;
    assert_eq!(add(&mut song, track, last), Err(EditError::TooManyTakes));
    // There is room for 4,000 more.
    let mut small = looped();
    small.times.start = 9 * fq_time::TICKS_PER_QUARTER;
    let small = add(&mut song, track, small).unwrap();
    for comp in 0..4 {
        song.apply(Command::SetComp(
            small,
            CompId(comp),
            Some(Box::new(many.clone())),
        ))
        .unwrap();
    }
    let more = Command::SetComp(small, CompId(4), Some(Box::new(many.clone())));
    assert_eq!(song.apply(more), Err(EditError::TooManyTakes));
    // What is there can still change.
    let same = Command::SetComp(id, CompId(4), Some(Box::new(many.with_boundary(1, 70))));
    assert!(song.apply(same).is_ok());
}
