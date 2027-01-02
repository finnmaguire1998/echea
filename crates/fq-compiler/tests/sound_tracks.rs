//! Plays songs that have sound files on their timeline.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f32::consts::TAU;
use std::sync::Arc;

use fq_compiler::{Playback, Sides, Sounds, playback, render_offline, render_to_end};
use fq_devices::sound_track::{ID, prepare};
use fq_engine::device::{
    Device, DeviceDescriptor, DeviceEvent, DeviceKind, ProcessConfig, ProcessContext, Tail,
};
use fq_engine::sample::Side;
use fq_model::{
    Clip, ClipId, ClipTimes, Command, LoopRange, Note, Song, SoundClip, SoundFile, SoundTimes,
    Track, TrackId,
};
use fq_time::{TICKS_PER_QUARTER, Tempo, bar_start};

const RATE: u32 = 48_000;
/// A little over the time that a fade takes, in samples.
const FADED: usize = 240;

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
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

fn whole(samples: Vec<i16>) -> Side {
    Side::Whole(samples.into())
}

fn decimal(samples: Vec<f32>) -> Side {
    Side::Decimal(samples.into())
}

/// The main output softens what is louder than this.
const LOUD: f32 = 0.8;

/// Noise as loud as the main output leaves alone, in 24 bits.
fn noise(count: usize, seed: u64) -> Vec<f32> {
    let mut random = Random(seed);
    let most = (LOUD * 8_388_608.0) as i64;
    let mut sample = |_| (random.below(2 * most as u64) as i64 - most) as f32 / 8_388_608.0;
    (0..count).map(&mut sample).collect()
}

fn tone(count: usize, hertz: f32, rate: u32, peak: f32) -> Vec<f32> {
    let angle = |i| (f64::from(hertz) * i as f64 / f64::from(rate)).fract() as f32 * TAU;
    (0..count).map(|i| angle(i).sin() * peak).collect()
}

/// A song with one empty track, which holds sound.
struct Studio {
    song: Song,
    sounds: Sounds,
    track: TrackId,
    files: u64,
}

impl Studio {
    fn new(bpm: f64) -> Self {
        let mut song = Song::default();
        song.apply(Command::SetTempo(Tempo::new(bpm).unwrap()))
            .unwrap();
        let off = LoopRange {
            on: false,
            ..song.loop_range()
        };
        song.apply(Command::SetLoop(off)).unwrap();
        let old: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        let track = sound_track(&mut song);
        for old in old {
            song.apply(Command::RemoveTrack(old)).unwrap();
        }
        Self {
            song,
            sounds: Sounds::default(),
            track,
            files: 0,
        }
    }

    fn file(&mut self, sample_rate: u32, left: Side, right: Option<Side>) -> SoundFile {
        self.files += 1;
        let file = SoundFile {
            file: format!("{:016x}.wav", self.files),
            name: "Loop.wav".into(),
            sample_rate,
            frames: left.len() as u64,
        };
        let sound = prepare(sample_rate, left, right).unwrap();
        self.sounds.insert_long(file.file.clone(), sound);
        file
    }

    fn add(&mut self, sound: &SoundFile, times: SoundTimes) -> ClipId {
        add(&mut self.song, self.track, sound, times)
    }

    fn render(&self, from: i64, frames: usize) -> Sides {
        self.render_at(RATE, 256, from, frames)
    }

    fn render_at(&self, rate: u32, block: usize, from: i64, frames: usize) -> Sides {
        render_offline(&self.song, &self.sounds, from, device, rate, block, frames).unwrap()
    }

    fn export(&self) -> Sides {
        let all = render_to_end(&self.song, &self.sounds, device, RATE, &mut |_| true);
        all.unwrap().unwrap()
    }
}

fn sound_track(song: &mut Song) -> TrackId {
    let id = song.new_track_id();
    let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
    song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
        .unwrap();
    id
}

fn add(song: &mut Song, track: TrackId, sound: &SoundFile, times: SoundTimes) -> ClipId {
    let id = song.new_clip_id();
    let clip = SoundClip {
        sound: sound.clone(),
        times,
    };
    song.apply(Command::AddSoundClip(track, id, Box::new(clip)))
        .unwrap();
    id
}

fn device(_: TrackId, track: &Track) -> Box<dyn Device> {
    fq_devices::create(track.kind()).unwrap()
}

#[test]
fn songs_and_devices_call_it_the_same() {
    assert_eq!(Track::SOUND, ID);
}

#[test]
fn a_file_is_exported_with_every_sample_unchanged() {
    const COUNT: usize = 50_000;
    let sixteen = |seed| -> Vec<i16> {
        let mut random = Random(seed);
        let most = (LOUD * 32_768.0) as i64;
        let sample = |_| (random.below(2 * most as u64) as i64 - most) as i16;
        (0..COUNT).map(sample).collect()
    };
    let decimals = |samples: &[i16]| -> Vec<f32> {
        samples.iter().map(|s| f32::from(*s) / 32_768.0).collect()
    };
    for stereo in [false, true] {
        for bits in [16, 24] {
            let mut studio = Studio::new(127.0);
            let (left, right, expected) = if bits == 16 {
                let (left, right) = (sixteen(5), sixteen(6));
                let expected = (decimals(&left), decimals(&right));
                (whole(left), whole(right), expected)
            } else {
                let (left, right) = (noise(COUNT, 7), noise(COUNT, 8));
                (decimal(left.clone()), decimal(right.clone()), (left, right))
            };
            let sound = studio.file(RATE, left, stereo.then_some(right));
            studio.add(&sound, SoundTimes::whole(0, &sound));
            let (left, right) = studio.export();
            let other = if stereo { &expected.1 } else { &expected.0 };
            assert!(left[..COUNT] == expected.0, "{bits} bits, {stereo}");
            assert!(right[..COUNT] == *other, "{bits} bits, {stereo}");
            let after = left[COUNT..].iter().chain(&right[COUNT..]);
            assert!(after.into_iter().all(|sample| *sample == 0.0));
        }
    }
}

#[test]
fn cutting_a_file_into_pieces_changes_nothing() {
    for rate in [44_100, 48_000] {
        for bpm in [60.0, 97.3, 120.0, 133.7, 240.0] {
            let mut studio = Studio::new(bpm);
            let samples = noise(rate as usize * 4, 3);
            let sound = studio.file(rate, decimal(samples), None);
            let start = TICKS_PER_QUARTER / 3;
            let id = studio.add(&sound, SoundTimes::whole(start, &sound));
            let one = studio.export();
            studio.song.apply(Command::RemoveClip(id)).unwrap();
            // At places that are in no step with anything.
            let per_tick = Tempo::new(bpm).unwrap().samples_per_tick(rate.into());
            let ticks = (sound.frames as f64 / per_tick) as i64;
            let mut random = Random(9);
            let mut cuts: Vec<_> = (1..100)
                .map(|i| ticks * i / 100 + random.below(50) as i64)
                .collect();
            cuts.insert(0, 0);
            let from = |cut: i64| (cut as f64 * per_tick).round() as u64;
            for (i, cut) in cuts.iter().enumerate() {
                let to = cuts.get(i + 1).map_or(sound.frames, |next| from(*next));
                studio.add(
                    &sound,
                    SoundTimes {
                        start: start + cut,
                        from: from(*cut),
                        length: to - from(*cut),
                        level: 0,
                    },
                );
            }
            assert_eq!(
                studio.song.tracks().next().unwrap().1.sound_clips().count(),
                100
            );
            assert!(studio.export() == one, "{rate} at {bpm}");
        }
    }
}

/// Makes one loud sample for each note.
struct Ping;

impl Device for Ping {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            id: "test.ping".into(),
            name: "Ping".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }
    fn prepare(&mut self, _: &ProcessConfig) {}
    fn process(&mut self, context: ProcessContext<'_>) {
        context.output.left.fill(0.0);
        context.output.right.fill(0.0);
        for event in context.events {
            if let DeviceEvent::NoteOn { .. } = event.event {
                context.output.left[event.frame] = 0.5;
                context.output.right[event.frame] = 0.5;
            }
        }
    }
    fn reset(&mut self) {}
    fn latency_samples(&self) -> u32 {
        0
    }
    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }
}

/// Where a sound starts after at least 1,000 samples of silence.
fn starts(samples: &[f32]) -> Vec<usize> {
    let (mut starts, mut quiet) = (Vec::new(), 1_000);
    for (i, sample) in samples.iter().enumerate() {
        if sample.abs() > 1e-4 {
            if quiet >= 1_000 {
                starts.push(i);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    starts
}

#[test]
fn sounds_stay_in_time_with_notes_and_the_metronome_through_100_loops() {
    const LOOPS: usize = 100;
    // No beat falls on a whole sample.
    let mut studio = Studio::new(217.3);
    // Long enough to reach the next one only in part.
    let mut samples = vec![0.0; 400];
    samples[0] = 0.5;
    let sound = studio.file(RATE, decimal(samples), None);
    let notes = studio.song.new_track_id();
    let track = Track::new(studio.song.new_track_info(), studio.song.new_device_id());
    let clip = studio.song.new_clip_id();
    let track = track.with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(1))));
    studio
        .song
        .apply(Command::AddTrack(notes, usize::MAX, Box::new(track)))
        .unwrap();
    for beat in 0..4 {
        let start = beat * TICKS_PER_QUARTER;
        studio.add(&sound, SoundTimes::whole(start, &sound));
        let note = Note {
            pitch: 60,
            velocity: 100,
            start,
            length: 100,
        };
        let id = studio.song.new_note_id();
        studio.song.apply(Command::AddNote(clip, id, note)).unwrap();
    }
    let looped = LoopRange {
        start: 0,
        length: bar_start(1),
        on: true,
    };
    studio.song.apply(Command::SetLoop(looped)).unwrap();
    for (id, pan) in [(studio.track, -1.0), (notes, 1.0)] {
        let info = studio.song.track(id).unwrap().info().clone();
        let info = fq_model::TrackInfo { pan, ..info };
        studio.song.apply(Command::ChangeTrack(id, info)).unwrap();
    }
    let bar = 4.0 * 60.0 / 217.3 * f64::from(RATE);
    let frames = (bar * LOOPS as f64) as usize;
    let play = |song: &Song, metronome| {
        let make = |_: TrackId, track: &Track| match track.kind() {
            Track::SOUND => fq_devices::create(Track::SOUND).unwrap(),
            _ => Box::new(Ping),
        };
        let Playback {
            mut engine,
            mut band,
            clock: _clock,
        } = playback(RATE, 256, make);
        band.set_metronome(metronome);
        band.play_from(0);
        while !band.update(song, &studio.sounds).unwrap() {
            engine.render(&mut [0.0], &mut [0.0]);
        }
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            engine.render(left, right);
        }
        (starts(&left), starts(&right))
    };
    let (sounds, notes_heard) = play(&studio.song, false);
    let mut silent = studio.song.clone();
    sound_track(&mut silent);
    for id in [studio.track, notes] {
        silent.apply(Command::RemoveTrack(id)).unwrap();
    }
    let (clicks, _) = play(&silent, true);
    assert_eq!(sounds.len(), 4 * LOOPS);
    assert_eq!(notes_heard.len(), 4 * LOOPS);
    // The click takes a sample or so to become loud enough to find.
    let late = clicks[0] - notes_heard[0];
    for (i, sound) in sounds.iter().enumerate() {
        assert!(sound.abs_diff(notes_heard[i]) <= 1, "note {i}");
        assert!((sound + late).abs_diff(clicks[i]) <= 1, "click {i}");
        let exact = bar / 4.0 * i as f64;
        assert!(
            (*sound as f64 - exact).abs() <= 1.5,
            "{sound} is not {exact}"
        );
    }
}

#[test]
fn playing_from_any_place_sounds_like_playing_through_to_it() {
    for rate in [44_100, 48_000] {
        let mut studio = Studio::new(101.7);
        let sides = [1, 2].map(|seed| decimal(noise(3 * rate as usize, seed)));
        let [left, right] = sides;
        let sound = studio.file(rate, left, Some(right));
        studio.add(&sound, SoundTimes::whole(777, &sound));
        let cut = SoundTimes {
            start: bar_start(2) + 55,
            from: 1_234,
            length: 2 * u64::from(rate),
            level: 0,
        };
        studio.add(&sound, cut);
        let through = studio.render(0, 8 * RATE as usize);
        let per_tick = studio.song.tempo().samples_per_tick(RATE.into());
        let mut random = Random(4);
        for _ in 0..30 {
            let tick = random.below(bar_start(3) as u64) as i64;
            let at = (tick as f64 * per_tick).round() as usize;
            let here = studio.render(tick, 10_000);
            let same = |here: &[f32], through: &[f32]| {
                here[FADED..] == through[at + FADED..at + here.len()]
            };
            assert!(same(&here.0, &through.0), "{rate}, from {tick}");
            assert!(same(&here.1, &through.1), "{rate}, from {tick}");
        }
    }
}

#[test]
fn blocks_of_any_size_sound_the_same() {
    let mut studio = Studio::new(140.0);
    let sound = studio.file(44_100, decimal(noise(60_000, 2)), None);
    studio.add(&sound, SoundTimes::whole(0, &sound));
    let cut = SoundTimes {
        start: TICKS_PER_QUARTER,
        from: 5,
        length: 20_000,
        level: 0,
    };
    studio.add(&sound, cut);
    let looped = LoopRange {
        start: 100,
        length: bar_start(1),
        on: true,
    };
    studio.song.apply(Command::SetLoop(looped)).unwrap();
    let expected = studio.render_at(RATE, 256, 0, 200_000);
    for block in [1, 37, 64, 1_000] {
        assert!(
            studio.render_at(RATE, block, 0, 200_000) == expected,
            "{block}"
        );
    }
}

#[test]
fn past_its_end_a_file_plays_again_with_no_gap() {
    for rate in [44_100, 48_000] {
        let mut studio = Studio::new(97.3);
        let sound = studio.file(RATE, decimal(noise(10_001, 3)), None);
        let times = SoundTimes {
            start: 0,
            from: 4_000,
            length: 50_000,
            level: 0,
        };
        studio.add(&sound, times);
        let (left, _) = studio.render_at(rate, 256, 0, 60_000);
        if rate != RATE {
            // No silence where the file starts again.
            let end = 50_000 * 441 / 480;
            let quiet = left[200..end - 200]
                .windows(32)
                .any(|part| part.iter().all(|s| *s == 0.0));
            assert!(!quiet);
            continue;
        }
        let file = noise(10_001, 3);
        let expected = |i: usize| file[(4_000 + i) % 10_001];
        let wrong = (FADED..50_000 - FADED).find(|i| left[*i] != expected(*i));
        assert_eq!(wrong, None);
        assert!(left[50_000..].iter().all(|sample| *sample == 0.0));
    }
}

#[test]
fn cutting_a_repeating_clip_changes_nothing() {
    for (rate, bpm) in [(44_100, 97.3), (48_000, 133.7)] {
        let mut studio = Studio::new(bpm);
        let sound = studio.file(rate, decimal(noise(30_000, 5)), None);
        let whole = SoundTimes {
            start: 0,
            from: 7_000,
            length: 200_000,
            level: 0,
        };
        let id = studio.add(&sound, whole);
        let one = studio.export();
        studio.song.apply(Command::RemoveClip(id)).unwrap();
        let per_tick = Tempo::new(bpm).unwrap().samples_per_tick(rate.into());
        let at = |tick: i64| (tick as f64 * per_tick).round() as u64;
        let cuts = [0, 501, 1_777, 3_210];
        for (i, cut) in cuts.iter().enumerate() {
            let to = cuts.get(i + 1).map_or(whole.length, |next| at(*next));
            let piece = SoundTimes {
                start: *cut,
                from: whole.after(at(*cut) as i64, sound.frames),
                length: to - at(*cut),
                level: 0,
            };
            studio.add(&sound, piece);
        }
        // The song's last tick can round another way, which adds only silence.
        let two = studio.export();
        let both = one.0.len().min(two.0.len());
        assert!(two.0[..both] == one.0[..both], "{rate} at {bpm}");
        let mut after = one.0[both..].iter().chain(&two.0[both..]);
        assert!(after.all(|sample| *sample == 0.0), "{rate} at {bpm}");
    }
}

#[test]
fn a_level_makes_every_sample_that_much_louder_or_quieter() {
    let mut studio = Studio::new(120.0);
    let file = noise(48_000, 11);
    let sound = studio.file(RATE, decimal(file.clone()), None);
    let quiet = SoundTimes {
        level: -200,
        ..SoundTimes::whole(0, &sound)
    };
    studio.add(&sound, quiet);
    let (left, _) = studio.export();
    let expected = |i: usize| file[i] * quiet.gain();
    let wrong = (0..48_000).find(|i| (left[*i] - expected(*i)).abs() > 1e-7);
    assert_eq!(wrong, None);
}

#[test]
fn pieces_with_other_levels_fade_into_each_other() {
    let mut studio = Studio::new(120.0);
    let sound = studio.file(RATE, decimal(vec![0.5; 48_000]), None);
    let half = |level, start, from| SoundTimes {
        start,
        from,
        length: 24_000,
        level,
    };
    studio.add(&sound, half(0, 0, 0));
    studio.add(&sound, half(-200, TICKS_PER_QUARTER, 24_000));
    let (left, _) = studio.export();
    assert_eq!(left[23_000], 0.5);
    assert!((left[25_000] - 0.05).abs() < 1e-6, "{}", left[25_000]);
    for pair in left[23_700..24_300].windows(2) {
        assert!((pair[1] - pair[0]).abs() < 0.5 / 140.0, "{pair:?}");
    }
}

#[test]
fn a_cut_fades_and_an_end_does_not() {
    let steady = |count| decimal(vec![0.5; count]);
    let mut studio = Studio::new(120.0);
    let sound = studio.file(RATE, steady(48_000), None);
    // The next one cuts it short after a beat, which is 24,000 samples.
    studio.add(&sound, SoundTimes::whole(0, &sound));
    let second = SoundTimes {
        start: TICKS_PER_QUARTER,
        from: 20_000,
        length: 28_000,
        level: 0,
    };
    studio.add(&sound, second);
    let (left, _) = studio.render(0, 60_000);
    assert_eq!(left[0], 0.5);
    assert!(left[..23_800].iter().all(|sample| *sample == 0.5));
    let around = &left[23_700..24_300];
    for pair in around.windows(2) {
        assert!((pair[1] - pair[0]).abs() < 0.5 / 140.0, "{pair:?}");
    }
    assert_eq!(left[24_000], 0.0);
    assert!(left[24_300..52_000].iter().all(|sample| *sample == 0.5));
    // The file itself ends here.
    assert!(left[52_000..].iter().all(|sample| *sample == 0.0));
    // A loop of one file after another has no gap.
    let mut studio = Studio::new(120.0);
    let sound = studio.file(RATE, steady(24_000), None);
    for beat in 0..4 {
        studio.add(&sound, SoundTimes::whole(beat * TICKS_PER_QUARTER, &sound));
    }
    let (left, _) = studio.render(0, 96_000);
    assert!(left.iter().all(|sample| *sample == 0.5));
}

/// The level of a tone in the middle of a sound.
fn level_of(samples: &[f32], hertz: f32, rate: u32) -> f32 {
    let (mut real, mut other) = (0.0_f64, 0.0_f64);
    let angle = f64::from(hertz) * std::f64::consts::TAU / f64::from(rate);
    for (i, sample) in samples.iter().enumerate() {
        // A window, so that the tone need not fit a whole number of times.
        let window = 1.0 - (i as f64 / samples.len() as f64 * std::f64::consts::TAU).cos();
        real += f64::from(*sample) * window * (angle * i as f64).cos();
        other += f64::from(*sample) * window * (angle * i as f64).sin();
    }
    (real.hypot(other) * 2.0 / samples.len() as f64) as f32
}

#[test]
fn every_sample_rate_keeps_its_speed_and_pitch() {
    for file_rate in [8_000, 22_050, 44_100, 48_000, 88_200, 96_000, 192_000] {
        for rate in [8_000, 44_100, 48_000, 96_000] {
            let mut studio = Studio::new(120.0);
            let samples = tone(file_rate as usize, 1_000.0, file_rate, 0.5);
            let sound = studio.file(file_rate, decimal(samples), None);
            studio.add(&sound, SoundTimes::whole(0, &sound));
            let (left, _) = studio.render_at(rate, 128, 0, rate as usize * 3 / 2);
            let second = rate as usize;
            let level = level_of(&left[second / 4..second / 4 * 3], 1_000.0, rate);
            assert!((level - 0.5).abs() < 0.02, "{file_rate} at {rate}: {level}");
            // It lasts a second, whatever its rate is.
            assert!(left[second - 20..second].iter().any(|s| s.abs() > 0.1));
            assert!(left[second + 1..].iter().all(|s| *s == 0.0));
        }
    }
}

#[test]
fn what_the_speakers_cannot_hold_is_left_out() {
    // 30 kHz would come back as 14.1 or 18 kHz.
    for (file_rate, rate) in [(96_000, 44_100), (192_000, 44_100), (192_000, 48_000)] {
        let mut studio = Studio::new(120.0);
        let samples = tone(file_rate as usize, 30_000.0, file_rate, 0.5);
        let sound = studio.file(file_rate, decimal(samples), None);
        studio.add(&sound, SoundTimes::whole(0, &sound));
        let (left, _) = studio.render_at(rate, 128, 0, rate as usize);
        let middle = &left[rate as usize / 4..rate as usize / 4 * 3];
        let loudest = middle.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
        assert!(loudest < 0.5 * 0.001, "{file_rate} at {rate}: {loudest}");
    }
}

#[test]
fn a_missing_file_is_silent_and_the_rest_plays() {
    let mut studio = Studio::new(120.0);
    let here = studio.file(RATE, decimal(vec![0.25; 10_000]), None);
    let gone = SoundFile {
        file: "00000000000000ff.wav".into(),
        ..here.clone()
    };
    studio.add(&gone, SoundTimes::whole(0, &gone));
    studio.add(&here, SoundTimes::whole(TICKS_PER_QUARTER, &here));
    let (left, _) = studio.render(0, 40_000);
    assert!(left[..24_000].iter().all(|sample| *sample == 0.0));
    assert!(left[24_000..34_000].iter().all(|sample| *sample == 0.25));
    // It plays as soon as it is found.
    let sound = prepare(RATE, decimal(vec![0.5; 10_000]), None).unwrap();
    studio.sounds.insert_long(gone.file.clone(), sound);
    assert_eq!(studio.render(0, 10).0, [0.5; 10]);
}

#[test]
fn a_new_tempo_moves_the_clip_and_not_its_speed() {
    let mut studio = Studio::new(120.0);
    let samples = noise(30_000, 1);
    let sound = studio.file(RATE, decimal(samples.clone()), None);
    let times = SoundTimes::whole(4 * TICKS_PER_QUARTER, &sound);
    studio.add(&sound, times);
    for (bpm, start) in [(120.0, 96_000), (240.0, 48_000), (60.0, 192_000)] {
        let tempo = Tempo::new(bpm).unwrap();
        studio.song.apply(Command::SetTempo(tempo)).unwrap();
        let (left, _) = studio.render(0, start + 40_000);
        assert!(left[..start].iter().all(|sample| *sample == 0.0));
        assert!(left[start..start + 30_000] == samples, "{bpm}");
    }
}

#[test]
fn no_edit_ever_clicks_or_uses_the_heap_while_it_plays() {
    const CHANGES: usize = 4_000;
    const PEAK: f32 = 0.25;
    const HERTZ: f32 = 100.0;
    let mut studio = Studio::new(120.0);
    let files = [44_100, 48_000].map(|rate| {
        let samples = tone(20 * rate as usize, HERTZ, rate, PEAK);
        // It starts and ends at 0, as a file does that has no click of its own.
        let rest = samples.clone();
        studio.file(rate, decimal(samples), Some(decimal(rest)))
    });
    for (i, file) in files.iter().enumerate() {
        studio.add(file, SoundTimes::whole(bar_start(2 * i as i64), file));
    }
    let Playback {
        mut engine,
        mut band,
        clock: _clock,
    } = playback(RATE, 256, device);
    band.play_from(0);
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    let (mut last, mut largest, mut loudest) = (0.0_f32, 0.0_f32, 0.0_f32);
    let track = studio.track;
    for change in 0..CHANGES {
        let clips: Vec<_> = studio.song.track(track).unwrap().sound_clips().collect();
        let ids: Vec<_> = clips.iter().map(|(id, clip)| (*id, clip.times)).collect();
        let place = random.below(bar_start(8) as u64) as i64;
        let file = &files[random.below(2) as usize];
        let from = random.below(file.frames - 100);
        let times = SoundTimes {
            start: place,
            from,
            length: 64 + random.below(file.frames - from - 64),
            level: 0,
        };
        // Some are refused, such as two that start together.
        let command = match random.below(8) {
            0 if ids.len() < 30 => {
                let sound = file.clone();
                let clip = Box::new(SoundClip { sound, times });
                Command::AddSoundClip(track, studio.song.new_clip_id(), clip)
            }
            1 if ids.len() > 3 => {
                let (id, _) = ids[random.below(ids.len() as u64) as usize];
                Command::RemoveClip(id)
            }
            2 | 3 if !ids.is_empty() => {
                let (id, old) = ids[random.below(ids.len() as u64) as usize];
                let times = SoundTimes {
                    start: (old.start + random.below(400) as i64 - 200).max(0),
                    level: -(random.below(400) as i16),
                    ..old
                };
                Command::ChangeSoundClip(id, track, times)
            }
            4 => Command::SetTempo(Tempo::new(60.0 + random.below(180) as f64).unwrap()),
            5 => Command::SetLoop(LoopRange {
                start: place / 2,
                length: TICKS_PER_QUARTER / 4 + random.below(bar_start(2) as u64) as i64,
                on: random.below(3) > 0,
            }),
            6 => {
                if random.below(4) == 0 {
                    band.stop();
                } else {
                    band.play_from(place);
                }
                continue;
            }
            _ => Command::SetMainVolume(0.0),
        };
        let _ = studio.song.apply(command);
        let done = band.update(&studio.song, &studio.sounds);
        for _ in 0..1 + random.below(6) {
            let count = 1 + random.below(256) as usize;
            let before = HEAP_CALLS.get();
            engine.render(&mut left[..count], &mut right[..count]);
            assert_eq!(HEAP_CALLS.get(), before, "change {change}");
            assert_eq!(left[..count], right[..count]);
            for sample in &left[..count] {
                largest = largest.max((sample - last).abs());
                loudest = loudest.max(sample.abs());
                last = *sample;
            }
        }
        band.collect_garbage();
        done.unwrap();
        assert_eq!(band.fault(), None);
        // One that comes, and two that go: each moves as a tone does, and fades on top.
        let limit = 3.0 * (PEAK * TAU * HERTZ / RATE as f32 + PEAK / 144.0);
        assert!(
            largest <= limit,
            "change {change}: {largest} is over {limit}"
        );
    }
    assert!(
        loudest > 0.9 * PEAK,
        "{loudest} is too quiet to show anything"
    );
    println!("largest step {largest}");
}

#[test]
fn ten_minutes_play_to_the_end_without_a_gap_in_120_mb() {
    const COUNT: usize = 600 * RATE as usize;
    // None of them is 0, so that a gap would show.
    let side = |add: usize| -> Vec<i16> {
        (0..COUNT)
            .map(|i| ((i + add) % 26_003 + 1) as i16)
            .collect()
    };
    let (left, right) = (side(0), side(7));
    let mut studio = Studio::new(119.0);
    let sound = studio.file(RATE, whole(left.clone()), Some(whole(right.clone())));
    let bytes = studio.sounds.long(&sound.file).unwrap().bytes();
    assert!(bytes <= 120_000_000, "{bytes}");
    studio.add(&sound, SoundTimes::whole(0, &sound));
    let heard = studio.export();
    let same = |heard: &[f32], file: &[i16]| {
        let mut pairs = heard.iter().zip(file);
        heard.len() >= file.len() && pairs.all(|(a, b)| *a == f32::from(*b) / 32_768.0)
    };
    assert!(same(&heard.0, &left));
    assert!(same(&heard.1, &right));
}

#[test]
fn a_file_shorter_than_the_song_says_plays_no_more_than_the_most_times() {
    for from in [0, 999_999] {
        let mut studio = Studio::new(120.0);
        let mut sound = studio.file(RATE, decimal(vec![0.5; 2]), None);
        sound.frames = 1_000_000;
        let times = SoundTimes {
            start: 0,
            from,
            length: sound.frames * SoundTimes::MOST_REPEATS,
            level: 0,
        };
        studio.add(&sound, times);
        let most = 2 * SoundTimes::MOST_REPEATS as usize;
        let (left, _) = studio.render(0, most + 1_000);
        assert!(left[most..].iter().all(|sample| *sample == 0.0));
    }
}
