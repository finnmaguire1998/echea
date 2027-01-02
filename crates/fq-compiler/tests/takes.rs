//! Plays clips with takes: the chosen take or comp, without gaps or clicks.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::sync::Arc;

use fq_compiler::{Playback, Sides, Sounds, playback, render_offline};
use fq_devices::sound_track::prepare;
use fq_engine::device::Device;
use fq_engine::sample::Side;
use fq_model::{
    ClipId, Command, Comp, CompId, Heard, LoopRange, Note, Region, Song, SoundClip, SoundFile,
    SoundTimes, Take, TakeId, TakeInfo, Takes, Track, TrackId, Version, VersionId,
};
use fq_time::{TICKS_PER_QUARTER, bar_start};

const RATE: u32 = 48_000;
/// A little over the time that a short fade takes, in samples.
const FADED: usize = 240;
/// How long each pass of the loop is: one bar at 120 beats per minute.
const PASS: usize = 2 * RATE as usize;
/// What was recorded before the loop.
const BEFORE: usize = 5_000;

/// Counts how often each thread uses the heap.
struct CountingAllocator;

thread_local! {
    static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
}

fn count_heap_call() {
    // Fails only while a thread is closing, when no test is counting.
    let _ = HEAP_CALLS.try_with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: every call goes to `System` unchanged, and counting does not allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_heap_call();
        // SAFETY: the caller keeps the promises that `alloc` asks for.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_heap_call();
        // SAFETY: `ptr` came from `System` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// The same numbers each time.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

fn device(_: TrackId, track: &Track) -> Box<dyn Device> {
    fq_devices::create(track.kind()).unwrap()
}

/// Something different on every sample.
fn noise(count: usize) -> Vec<f32> {
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let sample = |_| (random.below(1 << 24) as i64 - (1 << 23)) as f32 / (1 << 24) as f32;
    (0..count).map(sample).collect()
}

fn tone(count: usize, hertz: f32, peak: f32) -> Vec<f32> {
    let angle = |i| (f64::from(hertz) * i as f64 / f64::from(RATE)).fract() as f32 * TAU;
    (0..count).map(|i| angle(i).sin() * peak).collect()
}

struct Studio {
    song: Song,
    sounds: Sounds,
    track: TrackId,
}

/// The clip with takes.
fn clip_id() -> ClipId {
    ClipId::new(7)
}

impl Studio {
    /// A song with one clip at its start, whose takes are the passes of a loop in one file.
    fn new(samples: Vec<f32>, passes: usize) -> Self {
        let frames = samples.len() as u64;
        let sound = SoundFile {
            file: "0000000000000001.wav".into(),
            name: "Voice".into(),
            sample_rate: RATE,
            frames,
        };
        let take = |pass: usize| Take {
            sound: sound.clone(),
            at: -((pass * PASS) as i64),
            from: (BEFORE + pass * PASS) as u64,
            length: (PASS as u64).min(frames - (BEFORE + pass * PASS) as u64),
            // Somebody recorded it, so its file ends in the middle of the sound.
            captured: Some(Arc::default()),
            info: TakeInfo::default(),
        };
        let mut takes = Takes::new(RATE, TakeId::new(0), take(0));
        for pass in 1..passes {
            takes = takes.with_saved(TakeId::new(pass as u64), take(pass));
        }
        let times = SoundTimes {
            start: 0,
            from: BEFORE as u64,
            length: (PASS as u64).min(frames - BEFORE as u64),
        };
        let clip = SoundClip::with_takes(takes, times).unwrap();
        let mut song = Song::default();
        let off = LoopRange {
            on: false,
            ..song.loop_range()
        };
        let track = song.new_track_id();
        let new = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
        for command in [
            Command::SetLoop(off),
            Command::AddTrack(track, 1, Box::new(new)),
            Command::AddSoundClip(track, clip_id(), Box::new(clip)),
        ] {
            song.apply(command).unwrap();
        }
        let mut sounds = Sounds::default();
        let sound = prepare(RATE, Side::Decimal(samples.into()), None).unwrap();
        sounds.insert_long("0000000000000001.wav".into(), sound);
        Self {
            song,
            sounds,
            track,
        }
    }

    fn apply(&mut self, command: Command) {
        self.song.apply(command).unwrap();
    }

    /// Plays this comp: where each region starts from the start of the clip, its take and how
    /// long it takes to come in.
    fn hear(&mut self, regions: &[(usize, u64, u64)]) {
        let region = |(start, take, fade): &(usize, u64, u64)| Region {
            start: if *start == 0 {
                0
            } else {
                (BEFORE + start) as u64
            },
            take: TakeId::new(*take),
            shift: 0,
            gain_db: 0.0,
            fade: *fade,
        };
        self.hear_comp(Comp {
            name: "Best".into(),
            regions: regions.iter().map(region).collect(),
        });
    }

    fn hear_comp(&mut self, comp: Comp) {
        let id = CompId::new(0);
        self.apply(Command::SetComp(clip_id(), id, Some(Box::new(comp))));
        self.apply(Command::Hear(clip_id(), Heard::Comp(id)));
    }

    fn render(&self, from: i64, frames: usize) -> Vec<f32> {
        let (left, _) = self.render_blocks(256, from, frames);
        left
    }

    fn render_blocks(&self, block: usize, from: i64, frames: usize) -> Sides {
        render_offline(&self.song, &self.sounds, from, device, RATE, block, frames).unwrap()
    }
}

fn largest_step(samples: &[f32]) -> f32 {
    let steps = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn a_take_plays_on_the_exact_sample() {
    let samples = noise(BEFORE + 3 * PASS);
    let mut studio = Studio::new(samples.clone(), 3);
    for take in 0..3 {
        studio.apply(Command::Hear(clip_id(), Heard::Take(TakeId::new(take))));
        let left = studio.render(0, PASS + 1_000);
        let start = BEFORE + take as usize * PASS;
        let inside = FADED..PASS - FADED;
        assert!(left[inside.clone()] == samples[start..][inside], "{take}");
        assert!(left[PASS..].iter().all(|sample| *sample == 0.0), "{take}");
    }
}

/// Nobody stops singing just because the recording does.
#[test]
fn a_recording_fades_where_its_file_begins_and_ends() {
    let mut studio = Studio::new(vec![0.25; BEFORE + PASS], 1);
    let change = |start, from, length| SoundTimes {
        start,
        from,
        length,
    };
    let all = change(TICKS_PER_QUARTER, 0, (BEFORE + PASS) as u64);
    studio.apply(Command::ChangeSoundClip(clip_id(), studio.track, all));
    let left = studio.render(0, 2 * PASS);
    assert!(left.contains(&0.25));
    assert!(largest_step(&left) < 0.25 / 100.0);
}

#[test]
fn a_comp_plays_each_region_on_the_exact_sample() {
    let samples = noise(BEFORE + 3 * PASS);
    let mut studio = Studio::new(samples.clone(), 3);
    let places = [(0, 2), (20_000, 0), (20_500, 1), (61_234, 2)];
    let regions = places.map(|(start, take)| (start, take, if start == 0 { 0 } else { 480 }));
    studio.hear(&regions);
    let left = studio.render(0, PASS);
    for (i, (start, take)) in places.iter().enumerate() {
        let end = places.get(i + 1).map_or(PASS, |next| next.0);
        let inside = start + FADED..end - FADED;
        let file = &samples[BEFORE + *take as usize * PASS..];
        assert!(left[inside.clone()] == file[inside], "region {i}");
    }
}

#[test]
fn a_boundary_has_no_gap_and_no_click() {
    const PEAK: f32 = 0.25;
    for hertz in [0.0, 110.0] {
        // At 0 Hz, this is one steady level, in which any gap shows.
        let samples = match hertz {
            0.0 => vec![PEAK; BEFORE + 2 * PASS],
            _ => tone(BEFORE + 2 * PASS, hertz, PEAK),
        };
        for fade in [480, 4_800, 0] {
            let mut studio = Studio::new(samples.clone(), 2);
            studio.hear(&[(0, 0, 0), (30_000, 1, fade), (60_000, 0, fade)]);
            let left = studio.render(0, PASS);
            let inside = &left[FADED..PASS - FADED];
            let most = PEAK * TAU * hertz / RATE as f32 + PEAK / 140.0;
            let step = largest_step(inside);
            assert!(
                step < most,
                "{hertz} Hz, fade {fade}: {step} is over {most}"
            );
            if fade > 0 && hertz == 0.0 {
                let quietest = inside.iter().copied().fold(1.0, f32::min);
                assert!(quietest > 0.999 * PEAK, "fade {fade}: {quietest}");
            }
        }
    }
}

/// Two different sounds together are as loud as each of them, if their powers add up to one.
#[test]
fn different_takes_cross_at_an_even_power() {
    let samples = noise(BEFORE + 2 * PASS);
    let mut studio = Studio::new(samples, 2);
    studio.hear(&[(0, 0, 0), (48_000, 1, 19_200)]);
    let left = studio.render(0, PASS);
    let power = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
    let (around, usual) = (power(&left[44_000..52_000]), power(&left[2_000..30_000]));
    assert!((around / usual - 1.0).abs() < 0.05, "{around} {usual}");
}

#[test]
fn a_region_has_its_own_volume_and_shift() {
    let samples = noise(BEFORE + 2 * PASS);
    let mut studio = Studio::new(samples.clone(), 2);
    let mut comp = Comp::of("Best", TakeId::new(0));
    let start = (BEFORE + 40_000) as u64;
    comp = comp.with_choice(start..u64::MAX, TakeId::new(1), 480);
    comp.regions[1].shift = 300;
    comp.regions[1].gain_db = -6.0;
    studio.hear_comp(comp);
    let left = studio.render(0, PASS);
    let gain = 10_f32.powf(-0.3);
    for at in (41_000..PASS - FADED).step_by(97) {
        let expected = samples[BEFORE + PASS + at - 300] * gain;
        assert!((left[at] - expected).abs() < 1e-5, "{at}");
    }
}

#[test]
fn playing_from_any_place_sounds_like_playing_through_to_it() {
    let mut studio = Studio::new(noise(BEFORE + 3 * PASS), 3);
    studio.hear(&[(0, 0, 0), (30_000, 1, 9_600), (60_000, 2, 9_600)]);
    let through = studio.render(0, PASS);
    let per_tick = studio.song.tempo().samples_per_tick(RATE.into());
    let mut random = Random(4);
    for _ in 0..40 {
        let tick = random.below(bar_start(1) as u64 * 3 / 4) as i64;
        let at = (tick as f64 * per_tick).round() as usize;
        let here = studio.render(tick, 8_000);
        for (i, sample) in here.iter().enumerate().skip(FADED) {
            assert!((sample - through[at + i]).abs() < 1e-6, "{tick} + {i}");
        }
    }
}

#[test]
fn blocks_of_any_size_sound_the_same() {
    let mut studio = Studio::new(noise(BEFORE + 3 * PASS), 3);
    studio.hear(&[(0, 0, 0), (1_000, 1, 480), (1_700, 2, 480), (60_000, 0, 77)]);
    let expected = studio.render_blocks(256, 0, PASS);
    for block in [1, 37, 1_000] {
        assert!(studio.render_blocks(block, 0, PASS) == expected, "{block}");
    }
}

#[test]
fn another_clip_cuts_a_comp_where_it_starts() {
    let mut studio = Studio::new(vec![0.25; BEFORE + 2 * PASS], 2);
    studio.hear(&[(0, 0, 0), (24_100, 1, 4_800), (48_000, 0, 480)]);
    // One beat is 24,000 samples, so this starts within the fade.
    let clip = studio.song.sound_clip(clip_id()).unwrap();
    let mut short = SoundClip::new(clip.sound.clone(), clip.times);
    (short.times.start, short.times.length) = (TICKS_PER_QUARTER, 10_000);
    let add = Command::AddSoundClip(studio.track, ClipId::new(9), Box::new(short));
    studio.apply(add);
    let left = studio.render(0, PASS);
    assert!(largest_step(&left[FADED..]) < 0.25 / 100.0);
    assert!(left[24_000 + FADED..33_700].iter().all(|s| *s == 0.25));
    assert!(left[34_001..].iter().all(|sample| *sample == 0.0));
}

#[test]
fn a_recording_in_two_files_goes_on_without_a_break() {
    let samples = vec![0.25; 30_000];
    for (name, is_one) in [("Voice", true), ("Other", false)] {
        let mut studio = Studio::new(samples.clone(), 0);
        let first = studio.song.sound_clip(clip_id()).unwrap().clone();
        let take = |file: &str, name: &str| Take {
            sound: SoundFile {
                file: file.into(),
                name: name.into(),
                ..first.sound.clone()
            },
            at: 0,
            from: 0,
            length: 30_000,
            captured: Some(Arc::default()),
            info: TakeInfo::default(),
        };
        let clip = |take: Take, tick| {
            let times = SoundTimes::whole(tick, &take.sound);
            let takes = Takes::new(RATE, TakeId::new(0), take);
            Box::new(SoundClip::with_takes(takes, times).unwrap())
        };
        let file = "0000000000000002.wav";
        let sound = prepare(RATE, Side::Decimal(samples.clone().into()), None).unwrap();
        studio.sounds.insert_long(file.into(), sound);
        // 30,000 samples are a beat and a quarter.
        let next = TICKS_PER_QUARTER * 5 / 4;
        let one = clip(take("0000000000000001.wav", "Voice"), 0);
        studio.apply(Command::SetSoundClip(clip_id(), one));
        let two = clip(take(file, name), next);
        studio.apply(Command::AddSoundClip(studio.track, ClipId::new(9), two));
        let left = studio.render(0, 60_000);
        let quietest = left[FADED..60_000 - FADED]
            .iter()
            .copied()
            .fold(1.0, f32::min);
        assert_eq!(quietest == 0.25, is_one, "{name}: {quietest}");
        assert!(largest_step(&left[..59_999]) < 0.25 / 100.0);
    }
}

#[test]
fn a_cut_in_a_comp_that_changes_nothing_is_never_heard() {
    let mut studio = Studio::new(noise(BEFORE + 2 * PASS), 2);
    studio.hear(&[(0, 0, 0), (30_000, 1, 480), (70_000, 0, 480)]);
    let whole = studio.render(0, PASS);
    let clip = studio.song.sound_clip(clip_id()).unwrap().clone();
    let (mut left, mut right) = (clip.clone(), clip);
    left.times.length = 24_000;
    right.times.start = TICKS_PER_QUARTER;
    right.times.from += 24_000;
    right.times.length -= 24_000;
    studio.apply(Command::SetSoundClip(clip_id(), Box::new(left)));
    let add = Command::AddSoundClip(studio.track, ClipId::new(9), Box::new(right));
    studio.apply(add);
    assert!(studio.render(0, PASS) == whole);
}

#[test]
fn one_take_is_heard_alone_until_that_ends() {
    let samples = noise(BEFORE + 3 * PASS);
    let mut studio = Studio::new(samples.clone(), 3);
    studio.hear(&[(0, 0, 0), (30_000, 1, 480)]);
    let Playback {
        mut engine,
        mut band,
        clock: _clock,
    } = playback(RATE, 256, device);
    let mut play = |alone: Option<(ClipId, TakeId)>| {
        band.set_alone(alone);
        band.play_from(0);
        band.update(&studio.song, &studio.sounds).unwrap();
        let (mut left, mut right) = (vec![0.0; PASS], vec![0.0; PASS]);
        for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            engine.render(left, right);
        }
        band.stop();
        band.update(&studio.song, &studio.sounds).unwrap();
        let (mut rest, mut other) = ([0.0; 256], [0.0; 256]);
        engine.render(&mut rest, &mut other);
        engine.render(&mut rest, &mut other);
        left
    };
    let take = |number: usize| &samples[BEFORE + number * PASS..];
    let inside = FADED..PASS - FADED;
    let both = play(None);
    let alone = play(Some((clip_id(), TakeId::new(2))));
    assert!(alone[inside.clone()] == take(2)[inside.clone()]);
    // A take or clip that is not there changes nothing.
    for (clip, number) in [(clip_id(), 9), (ClipId::new(50), 2)] {
        assert!(play(Some((clip, TakeId::new(number)))) == both);
    }
    assert!(play(None) == both);
    // The song itself never changed.
    assert_eq!(studio.render(0, PASS)[inside.clone()], both[inside]);
}

/// Everything that people do with takes while the song plays.
#[test]
fn no_choice_ever_clicks_or_uses_the_heap_while_it_plays() {
    const PEAK: f32 = 0.25;
    const HERTZ: f32 = 100.0;
    let mut studio = Studio::new(tone(BEFORE + 4 * PASS, HERTZ, PEAK), 4);
    let whole = LoopRange {
        start: 0,
        length: bar_start(1),
        on: true,
    };
    studio.apply(Command::SetLoop(whole));
    let other = Box::new(Version::new("Empty"));
    let id = studio.song.track(studio.track).unwrap().new_version_id();
    studio.apply(Command::AddVersion(studio.track, id, other));
    let Playback {
        mut engine,
        mut band,
        clock: _clock,
    } = playback(RATE, 256, device);
    band.play_from(0);
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    let (mut last, mut largest, mut loudest) = (0.0_f32, 0.0_f32, 0.0_f32);
    for change in 0..4_000 {
        let some = TakeId::new(random.below(4));
        let commands = match random.below(8) {
            0..4 => {
                let from = BEFORE as u64 + random.below(PASS as u64);
                let range = from..from + random.below(40_000);
                let chosen = studio.song.choose_take(clip_id(), range, some);
                chosen.unwrap_or_default()
            }
            4 => {
                let clip = studio.song.sound_clip(clip_id());
                let takes = clip.and_then(|clip| clip.takes.clone());
                let comp = takes.and_then(|takes| {
                    let (id, comp) = takes.comps().next()?;
                    let region = random.below(comp.regions.len() as u64) as usize;
                    let to = BEFORE as u64 + random.below(PASS as u64);
                    Some((id, comp.with_boundary(region, to)))
                });
                let set =
                    comp.map(|(id, comp)| Command::SetComp(clip_id(), id, Some(Box::new(comp))));
                set.into_iter().collect()
            }
            5 => vec![Command::Hear(clip_id(), Heard::Take(some))],
            6 => {
                let track = studio.song.track(studio.track).unwrap();
                let (other, _) = track.other_versions().next().unwrap();
                vec![Command::SwitchVersion(studio.track, other)]
            }
            _ => {
                let alone = (random.below(2) == 0).then_some((clip_id(), some));
                band.set_alone(alone);
                Vec::new()
            }
        };
        for command in commands {
            let _ = studio.song.apply(command);
        }
        band.update(&studio.song, &studio.sounds).unwrap();
        for _ in 0..1 + random.below(6) {
            let count = 1 + random.below(256) as usize;
            let before = HEAP_CALLS.get();
            engine.render(&mut left[..count], &mut right[..count]);
            assert_eq!(HEAP_CALLS.get(), before, "change {change}");
            for sample in &left[..count] {
                largest = largest.max((sample - last).abs());
                loudest = loudest.max(sample.abs());
                last = *sample;
            }
        }
        band.collect_garbage();
        assert_eq!(band.fault(), None);
        // Two that come and two that go: each moves as a tone does, and fades on top.
        let limit = 4.0 * (PEAK * TAU * HERTZ / RATE as f32 + PEAK / 144.0);
        assert!(
            largest <= limit,
            "change {change}: {largest} is over {limit}"
        );
    }
    assert!(loudest > 0.9 * PEAK, "{loudest} is too quiet");
    println!("largest step {largest}");
}

#[test]
fn a_note_that_is_held_ends_when_another_version_plays() {
    let mut song = Song::default();
    let (track, clip) = {
        let (id, track) = song.tracks().next().unwrap();
        (id, track.clips().next().unwrap().0)
    };
    let note = Note {
        pitch: 60,
        start: 0,
        length: bar_start(2),
        velocity: 100,
    };
    let empty = Box::new(Version::new("Empty"));
    let (first, other) = (VersionId::new(0), VersionId::new(1));
    for command in [
        Command::AddNote(clip, song.new_note_id(), note),
        Command::AddVersion(track, other, empty),
    ] {
        song.apply(command).unwrap();
    }
    let Playback {
        mut engine,
        mut band,
        clock: _clock,
    } = playback(RATE, 256, device);
    band.play_from(0);
    let mut loudest = |song: &Song, blocks: usize| {
        band.update(song, &Sounds::default()).unwrap();
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        let mut loudest = 0.0_f32;
        for _ in 0..blocks {
            engine.render(&mut left, &mut right);
            loudest = left.iter().fold(0.0, |most, sample| sample.abs().max(most));
        }
        loudest
    };
    assert!(loudest(&song, 50) > 0.01);
    song.apply(Command::SwitchVersion(track, other)).unwrap();
    // The bars that it was to last are not over by then.
    assert!(loudest(&song, 300) < 1e-4);
    song.apply(Command::SwitchVersion(track, first)).unwrap();
    band.play_from(0);
    let mut again = |blocks| {
        band.update(&song, &Sounds::default()).unwrap();
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        (0..blocks).for_each(|_| engine.render(&mut left, &mut right));
        left.iter()
            .fold(0.0, |most: f32, sample| sample.abs().max(most))
    };
    assert!(again(50) > 0.01);
}
