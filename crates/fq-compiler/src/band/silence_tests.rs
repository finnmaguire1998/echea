//! Stopping all sound at once.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use fq_devices::presets::PRESETS;
use fq_devices::{arpeggiator, drum_kit, echo, one_drum, reverb, sampler, sound_track};
use fq_engine::device::{DeviceDescriptor, DeviceEvent, ProcessConfig, ProcessContext, Tail};
use fq_engine::player::{LiveKey, Movement};
use fq_engine::sample::{Side, SoundData};
use fq_model::{
    Chain, Clip, ClipTimes, Command, ControlId, Effect, Note, Pad, PadInfo, SoundClip, SoundFile,
    SoundTimes, Zone,
};

use super::*;
use crate::file::FileStart;

const RATE: u32 = 48_000;
/// 50 ms.
const SOON: usize = 2_400;
const BLOCK: usize = 256;
const EFFECTS: [&str; 9] = [
    echo::ID,
    reverb::ID,
    fq_devices::filter::ID,
    fq_devices::utility::ID,
    fq_devices::tone::ID,
    fq_devices::equaliser::ID,
    fq_devices::drive::ID,
    fq_devices::compressor::ID,
    fq_devices::crush::ID,
];

fn real(_: TrackId, track: &Track) -> Box<dyn Device> {
    fq_devices::create(track.kind()).unwrap()
}

fn first(song: &Song) -> TrackId {
    song.tracks().next().unwrap().0
}

/// One track with this instrument, and a long note at the start.
fn song_with(kind: &str) -> Song {
    let empty = Song::default();
    let track = Track::new(empty.new_track_info(), empty.new_device_id()).with_kind(kind);
    let clip = Clip::new(ClipTimes::new(0, bar_start(2)));
    let track = track.with_clip(empty.new_clip_id(), clip);
    let mut song = Song::with_track(first(&empty), track).unwrap();
    let clip = song.track(first(&song)).unwrap().clips().next().unwrap().0;
    let note = Note {
        pitch: 36,
        velocity: 100,
        start: 0,
        length: bar_start(1),
    };
    let id = song.new_note_id();
    song.apply(Command::AddNote(clip, id, note)).unwrap();
    song
}

fn add_effect(song: &mut Song, chain: Chain, kind: &str) -> DeviceId {
    let id = song.new_device_id();
    let effect = Box::new(Effect::new(kind));
    song.apply(Command::AddEffect(chain, id, 0, effect))
        .unwrap();
    id
}

fn set(song: &mut Song, device: DeviceId, control: u32, value: f32) {
    let command = Command::SetControl(device, ControlId(control), Some(value));
    song.apply(command).unwrap();
}

const TONE: &str = "0000000000000001.wav";

/// The sound of a sampler.
fn sounds() -> Sounds {
    let mut sounds = Sounds::default();
    sounds.insert(TONE.into(), tone());
    sounds
}

/// Plays as the app does, and gives the left and then the right.
fn listen(playback: &mut Playback, song: &Song, frames: usize, block: usize) -> Vec<[f32; 2]> {
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
        playback.band.remove_failed();
        playback.band.update(song, &sounds()).unwrap();
        playback.engine.render(left, right);
        playback.band.collect_garbage();
    }
    left.into_iter().zip(right).map(<[f32; 2]>::from).collect()
}

fn peak(sound: &[[f32; 2]]) -> f32 {
    let samples = sound.iter().flatten();
    samples.fold(0.0, |most, sample| most.max(sample.abs()))
}

fn live(key: u64, action: LiveAction) -> LiveNote {
    LiveNote {
        key: LiveKey(key),
        time_nanos: 0,
        action,
    }
}

const PRESS: LiveAction = LiveAction::Start {
    pitch: 60,
    velocity: 110,
};

/// A sine at full level, a second long.
fn tone() -> SoundData {
    static SOUND: LazyLock<SoundData> = LazyLock::new(|| {
        let sample = |i| (TAU * 220.0 * i as f32 / RATE as f32).sin();
        sampler::prepare(RATE, (0..RATE).map(sample).collect(), None).unwrap()
    });
    SOUND.clone()
}

fn file(through: Option<TrackId>) -> FilePlay {
    FilePlay {
        sound: tone(),
        start: FileStart::Now,
        through,
        tune: 0.0,
    }
}

/// A synth with many echoes and the longest reverb.
fn howling() -> Song {
    let mut song = song_with(Track::SYNTH);
    let chain = Chain::Track(first(&song));
    let echo = add_effect(&mut song, chain, echo::ID);
    set(&mut song, echo, echo::REPEATS.0, 80.0);
    let reverb = add_effect(&mut song, chain, reverb::ID);
    let descriptor = fq_devices::create(reverb::ID).unwrap().descriptor();
    let length = descriptor
        .parameters
        .iter()
        .find(|p| p.id == reverb::LENGTH);
    let longest = length.unwrap().limit(f32::MAX).unwrap();
    set(&mut song, reverb, reverb::LENGTH.0, longest);
    set(&mut song, reverb, reverb::AMOUNT.0, 100.0);
    song
}

#[test]
fn after_50_ms_everything_is_exactly_silent_and_stays_so() {
    for block in [1, 64, BLOCK, 1_024] {
        for through in [false, true] {
            let mut song = howling();
            let track = first(&song);
            let mut playback = playback(RATE, block, real);
            playback.band.set_metronome(true);
            playback.band.play_from(0);
            listen(&mut playback, &song, block, block);
            playback.band.play_live(track, live(1, PRESS)).unwrap();
            playback.band.play_file(file(through.then_some(track)));
            listen(&mut playback, &song, 20_480, block);
            // From here on, the echo repeats the same for ever.
            let effects = song.track(track).unwrap().effects();
            let ids = effects.filter(|(_, effect)| effect.kind() == echo::ID);
            let echo = ids.map(|(id, _)| id).next().unwrap();
            set(&mut song, echo, echo::HOLD.0, 1.0);
            let before = listen(&mut playback, &song, 24_576, block);
            assert!(peak(&before[20_000..]) > 0.1);

            playback.band.silence();
            let after = listen(&mut playback, &song, 48_000, block);
            assert_eq!(peak(&after[SOON..]), 0.0, "blocks of {block}");
            assert_eq!(playback.band.position(), None);
            assert!(!playback.band.has_file());
            // Nobody asked for more, so the engine has everything.
            assert_eq!(playback.band.update(&song, &Sounds::default()), Ok(true));
        }
    }
}

#[test]
fn it_also_ends_what_rings_while_the_song_is_stopped() {
    let song = howling();
    let mut playback = playback(RATE, BLOCK, real);
    playback.band.play_from(0);
    listen(&mut playback, &song, 24_000, BLOCK);
    playback.band.stop();
    let rings = listen(&mut playback, &song, 96_000, BLOCK);
    assert!(peak(&rings[90_000..]) > 0.01, "stopping leaves it ringing");
    playback.band.silence();
    let after = listen(&mut playback, &song, 48_000, BLOCK);
    assert_eq!(peak(&after[SOON..]), 0.0);
}

#[test]
fn stopping_and_starting_again_never_cuts_an_echo() {
    let song = howling();
    let mut playback = playback(RATE, BLOCK, real);
    playback.band.play_from(0);
    listen(&mut playback, &song, 48_000, BLOCK);
    playback.band.stop();
    listen(&mut playback, &song, BLOCK, BLOCK);
    // From a place without notes.
    playback.band.play_from(bar_start(1));
    let after = listen(&mut playback, &song, 48_000, BLOCK);
    assert!(peak(&after[40_000..]) > 0.01);
}

/// Holds one level while it exists, and loses it when it is reset.
struct Steady(f32);

impl Device for Steady {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            id: "test".into(),
            name: "Steady".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, _: &ProcessConfig) {}

    fn process(&mut self, context: ProcessContext<'_>) {
        for event in context.events {
            if let DeviceEvent::NoteOn { .. } = event.event {
                self.0 = 0.5;
            }
        }
        context.output.left.fill(self.0);
        context.output.right.fill(-self.0);
    }

    fn reset(&mut self) {
        self.0 = 0.0;
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Infinite
    }
}

#[test]
fn the_fade_has_no_click() {
    let song = song_with(Track::SYNTH);
    // Also in blocks that are longer than the fade.
    for block in [1, 100, BLOCK, 1_024] {
        let mut playback = playback(RATE, block, |_, _| Box::new(Steady(0.0)));
        playback.band.play_from(0);
        let before = listen(&mut playback, &song, 4_096, block);
        playback.band.silence();
        // Asking again in the middle changes nothing.
        let mut sound = vec![*before.last().unwrap()];
        sound.extend(listen(&mut playback, &song, block, block));
        playback.band.silence();
        sound.extend(listen(&mut playback, &song, SOON, block));
        assert_eq!(sound[0], [0.5, -0.5]);
        for side in [0, 1] {
            let steps = sound.windows(2);
            let steps = steps.map(|pair| (pair[1][side] - pair[0][side]).abs());
            let steepest = steps.fold(0.0, f32::max);
            // A straight line of 10 ms. A little more is for rounding.
            assert!(steepest <= 0.5 / 480.0 * 1.01, "{steepest} in {block}");
        }
        assert_eq!(peak(&sound[SOON..]), 0.0);
    }
}

/// How much is played before everything is empty: the whole blocks of the fade.
const FADE: usize = 2 * BLOCK;

/// What one short note sounds like.
fn note(playback: &mut Playback, song: &Song, pitch: u8) -> Vec<[f32; 2]> {
    playback.band.preview(first(song), pitch, 100).unwrap();
    listen(playback, song, 36_000, BLOCK)
}

fn fresh(song: &Song) -> Playback {
    let mut playback = playback(RATE, BLOCK, real);
    listen(&mut playback, song, 4_096, BLOCK);
    playback
}

/// Plays all sorts of things, then silences them. Then a note must sound as in a new engine.
fn assert_empties(song: &Song, pitch: u8, what: &str) {
    let expected = note(&mut fresh(song), song, pitch);
    assert!(peak(&expected) > 0.01, "{what} is heard");

    let track = first(song);
    let mut playback = fresh(song);
    playback.band.play_from(0);
    listen(&mut playback, song, 7_777, BLOCK);
    for (key, pitch) in [(1, 60), (2, 38), (3, 42)] {
        let action = LiveAction::Start {
            pitch,
            velocity: 127,
        };
        playback.band.play_live(track, live(key, action)).unwrap();
    }
    // Both wheels and the pedal are held, and nobody ever lets go.
    for movement in [
        Movement::Pedal(true),
        Movement::Bend(8_000),
        Movement::Wheel(127),
    ] {
        let moved = live(1, LiveAction::Move(movement));
        playback.band.play_live(track, moved).unwrap();
    }
    playback.band.play_file(file(Some(track)));
    listen(&mut playback, song, 33_333, BLOCK);
    playback.band.silence();
    listen(&mut playback, song, FADE, BLOCK);
    // As long as in the new engine, because some effects waver by themselves from the start.
    listen(&mut playback, song, 4_096, BLOCK);
    let heard = note(&mut playback, song, pitch);
    let differs = heard.iter().zip(&expected).position(|(a, b)| a != b);
    assert_eq!(differs, None, "{what}");
}

#[test]
fn every_effect_is_empty_afterwards() {
    for kind in EFFECTS {
        let mut song = song_with(Track::SYNTH);
        let chain = Chain::Track(first(&song));
        let effect = add_effect(&mut song, chain, kind);
        if kind == echo::ID {
            set(&mut song, effect, echo::WOW.0, 50.0);
            set(&mut song, effect, echo::REPEATS.0, 80.0);
        }
        assert_empties(&song, 60, kind);
    }
}

#[test]
fn every_instrument_is_as_new_afterwards() {
    assert_empties(&song_with(Track::SYNTH), 60, "the synth");
    for pitch in [36, 38, 42, 46] {
        assert_empties(&song_with(drum_kit::ID), pitch, "the drum kit");
    }
    let mut song = song_with(sampler::ID);
    let zone = Zone::whole(SoundFile {
        file: TONE.into(),
        name: "Tone.wav".into(),
        sample_rate: RATE,
        frames: RATE.into(),
    });
    let track = song.track(first(&song)).unwrap();
    let zone = Command::SetZone(track.instrument().0, Some(Box::new(zone)));
    song.apply(zone).unwrap();
    assert_empties(&song, 60, "the sampler");
}

#[test]
fn the_sounds_of_the_synth_are_as_new_afterwards() {
    for preset in PRESETS.iter() {
        let mut song = song_with(Track::SYNTH);
        let synth = song.track(first(&song)).unwrap().instrument().0;
        for (id, value) in preset.values {
            set(&mut song, synth, id.0, *value);
        }
        assert_empties(&song, 48, preset.name);
    }
}

/// It keeps going without any keys, so nothing but this or a new chord ends it.
#[test]
fn an_arpeggio_ends_and_then_starts_as_in_a_new_engine() {
    for playing in [false, true] {
        let mut song = song_with(Track::SYNTH);
        let track = first(&song);
        let effect = add_effect(&mut song, Chain::Track(track), arpeggiator::ID);
        set(&mut song, effect, arpeggiator::KEEP_GOING.0, 1.0);
        let chord = |playback: &mut Playback, frames| {
            for (key, pitch) in [(1, 60), (2, 64), (3, 67)] {
                let action = LiveAction::Start {
                    pitch,
                    velocity: 100,
                };
                playback.band.play_live(track, live(key, action)).unwrap();
            }
            listen(playback, &song, frames, BLOCK)
        };
        let expected = chord(&mut fresh(&song), 48_000);

        let mut playback = fresh(&song);
        if playing {
            playback.band.play_from(0);
        }
        chord(&mut playback, 24_000);
        for key in [1, 2] {
            let end = live(key, LiveAction::End);
            playback.band.play_live(track, end).unwrap();
        }
        let before = listen(&mut playback, &song, 96_000, BLOCK);
        assert!(peak(&before[72_000..]) > 0.05, "it keeps going");
        playback.band.silence();
        let after = listen(&mut playback, &song, 96_000, BLOCK);
        assert_eq!(peak(&after[SOON..]), 0.0, "playing: {playing}");
        let heard = chord(&mut playback, 48_000);
        assert!(heard == expected, "playing: {playing}");
    }
}

#[test]
fn a_sound_on_the_timeline_ends_and_plays_again_from_the_start() {
    let mut song = song_with(Track::SYNTH);
    let old = first(&song);
    let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
    let id = song.new_track_id();
    song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
        .unwrap();
    song.apply(Command::RemoveTrack(old)).unwrap();
    let sound = SoundFile {
        file: TONE.into(),
        name: "Tone.wav".into(),
        sample_rate: RATE,
        frames: RATE.into(),
    };
    let times = SoundTimes::whole(0, &sound);
    let clip = Box::new(SoundClip { sound, times });
    song.apply(Command::AddSoundClip(id, song.new_clip_id(), clip))
        .unwrap();
    let samples: Vec<_> = (0..RATE)
        .map(|i| (TAU * 220.0 * i as f32 / RATE as f32).sin() * 0.5)
        .collect();
    let long = sound_track::prepare(RATE, Side::Decimal(samples.into()), None).unwrap();
    let mut sounds = Sounds::default();
    sounds.insert_long(TONE.into(), long);

    let mut playback = playback(RATE, BLOCK, real);
    let mut play = |frames: usize, silence: bool| {
        if silence {
            playback.band.silence();
        } else {
            playback.band.play_from(0);
        }
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        for (left, right) in left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK)) {
            playback.band.update(&song, &sounds).unwrap();
            playback.engine.render(left, right);
        }
        left
    };
    let level = |sound: &[f32]| sound.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
    let once = play(20 * BLOCK, false);
    assert!(level(&once) > 0.1);
    let after = play(200 * BLOCK, true);
    assert_eq!(level(&after[SOON..]), 0.0);
    assert!(play(20 * BLOCK, false) == once);
}

fn add_pad(song: &mut Song, track: TrackId, pitch: u8, kind: &str) -> PadId {
    let id = song.new_pad_id();
    let info = PadInfo {
        note: pitch,
        name: "Pad".into(),
        color: 0,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: [].into(),
    };
    let pad = Pad::new(info, song.new_device_id()).with_kind(kind);
    song.apply(Command::AddPad(track, id, Box::new(pad)))
        .unwrap();
    id
}

/// A rack with a snare that has an echo, and an open hat.
fn rack_song() -> Song {
    let mut song = song_with(Track::RACK);
    let track = first(&song);
    for (place, pitch) in [(2, 36), (5, 38)] {
        let id = add_pad(&mut song, track, pitch, one_drum::IDS[place].1);
        add_effect(&mut song, Chain::Pad(id), echo::ID);
    }
    song
}

#[test]
fn the_pads_of_a_rack_are_empty_afterwards() {
    for pitch in [36, 38] {
        assert_empties(&rack_song(), pitch, "the rack");
    }
}

#[test]
fn a_track_that_waits_for_others_is_empty_afterwards() {
    // Drive is late, so the other track waits for it.
    let mut song = song_with(drum_kit::ID);
    let mut late = Track::new(song.new_track_info(), song.new_device_id());
    late = late.with_kind(drum_kit::ID);
    let id = song.new_track_id();
    song.apply(Command::AddTrack(id, usize::MAX, Box::new(late)))
        .unwrap();
    add_effect(&mut song, Chain::Track(id), fq_devices::drive::ID);
    assert_empties(&song, 36, "the wait");
}

#[test]
fn play_waits_for_silence_and_then_sounds_as_in_a_new_engine() {
    let song = howling();
    for block in [64, BLOCK, 1_024] {
        let after = |frames: usize| {
            let mut playback = playback(RATE, block, real);
            listen(&mut playback, &song, frames, block);
            playback
        };
        let mut playback = after(4_096);
        playback.band.play_from(0);
        listen(&mut playback, &song, 40_960, block);
        playback.band.silence();
        playback.band.play_from(0);
        let heard = listen(&mut playback, &song, 48_000, block);
        assert!(playback.band.position().is_some_and(|tick| tick > 0));
        assert!(peak(&heard[24_000..]) > 0.01);

        let empty = 480_usize.next_multiple_of(block);
        assert_eq!(peak(&heard[480..empty]), 0.0);
        // It waits for a block or so after that. Some effects waver from the start, so the new
        // engine has to have run for as long.
        let as_new = (0..3).any(|wait| {
            let mut playback = after(wait * block);
            playback.band.play_from(0);
            let expected = listen(&mut playback, &song, 40_000, block);
            heard[empty + wait * block..][..40_000] == expected
        });
        assert!(as_new, "blocks of {block}");
    }
}

#[test]
fn a_key_that_is_down_is_silent_until_it_is_pressed_again() {
    let song = song_with(Track::SYNTH);
    let track = first(&song);
    let mut playback = fresh(&song);
    playback.band.play_live(track, live(1, PRESS)).unwrap();
    assert!(peak(&listen(&mut playback, &song, 9_600, BLOCK)) > 0.1);
    while playback.band.next_played().is_some() {}
    playback.band.silence();
    let after = listen(&mut playback, &song, 48_000, BLOCK);
    assert_eq!(peak(&after[SOON..]), 0.0);
    // Whoever records hears that it ended.
    let Some((_, Played::Note { note, .. })) = playback.band.next_played() else {
        panic!("no news of the note");
    };
    assert_eq!((note.key, note.action), (LiveKey(1), LiveAction::End));
    // The key comes up later, which is no news, and is pressed again.
    playback
        .band
        .play_live(track, live(1, LiveAction::End))
        .unwrap();
    assert_eq!(peak(&listen(&mut playback, &song, 4_800, BLOCK)), 0.0);
    assert_eq!(playback.band.next_played(), None);
    playback.band.play_live(track, live(2, PRESS)).unwrap();
    assert!(peak(&listen(&mut playback, &song, 9_600, BLOCK)) > 0.1);
}

#[test]
fn whoever_records_hears_that_the_song_stopped() {
    let song = song_with(Track::SYNTH);
    let track = first(&song);
    let mut playback = fresh(&song);
    playback.band.play_from(0);
    playback.band.play_live(track, live(1, PRESS)).unwrap();
    listen(&mut playback, &song, 24_000, BLOCK);
    while playback.band.next_played().is_some() {}
    playback.band.silence();
    listen(&mut playback, &song, SOON, BLOCK);
    let news: Vec<_> = std::iter::from_fn(|| playback.band.next_played()).collect();
    let [
        (_, Played::Note { note, place }),
        (_, Played::Stopped { place: end }),
    ] = news[..]
    else {
        panic!("{news:?}");
    };
    assert_eq!(note.action, LiveAction::End);
    // Half a second at 120 beats a minute is a quarter note. The fade comes on top.
    let (place, ticks) = (place.unwrap(), TICKS_PER_QUARTER);
    assert!(
        (ticks..ticks + ticks / 10).contains(&place.tick),
        "{place:?}"
    );
    assert_eq!(place, end);
}

/// Plays like another, until it is told to panic. It also panics if it is reset after that.
struct Fragile(Steady, Arc<AtomicBool>, bool);

impl Device for Fragile {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        self.0.descriptor()
    }

    fn prepare(&mut self, _: &ProcessConfig) {}

    fn process(&mut self, context: ProcessContext<'_>) {
        let broken = self.2 && self.1.load(Ordering::Relaxed);
        assert!(!broken, "a deliberate fault");
        self.0.process(context);
    }

    fn reset(&mut self) {
        assert!(!self.1.load(Ordering::Relaxed), "a deliberate fault");
        self.0.reset();
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Infinite
    }
}

#[test]
fn it_works_when_a_device_has_failed_or_fails_right_then() {
    // The device breaks before, or only when it has to fall silent.
    for before in [true, false] {
        let mut song = howling();
        let bad = first(&song);
        let good = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id());
        song.apply(Command::AddTrack(good, usize::MAX, Box::new(track)))
            .unwrap();
        let broken = Arc::<AtomicBool>::default();
        let flag = Arc::clone(&broken);
        let make = move |id, track: &Track| {
            if id == bad {
                Box::new(Fragile(Steady(0.0), Arc::clone(&flag), before)) as Box<dyn Device>
            } else {
                real(id, track)
            }
        };
        let mut playback = playback(RATE, BLOCK, make);
        playback.band.play_from(0);
        listen(&mut playback, &song, BLOCK, BLOCK);
        playback.band.play_live(good, live(1, PRESS)).unwrap();
        listen(&mut playback, &song, 9_600, BLOCK);
        broken.store(true, Ordering::Relaxed);
        if before {
            let heard = listen(&mut playback, &song, 9_600, BLOCK);
            assert!(playback.band.has_failed(bad));
            assert!(peak(&heard[4_800..]) > 0.05, "the other track plays on");
        }
        playback.band.silence();
        let after = listen(&mut playback, &song, 48_000, BLOCK);
        assert_eq!(peak(&after[SOON..]), 0.0);
        assert!(playback.band.has_failed(bad) && !playback.band.has_failed(good));
        // The rest works as before.
        playback.band.play_live(good, live(2, PRESS)).unwrap();
        assert!(peak(&listen(&mut playback, &song, 9_600, BLOCK)) > 0.1);
    }
}

#[test]
fn a_tried_sound_and_a_phrase_end_too() {
    let song = song_with(Track::SYNTH);
    let other = Track::new(song.new_track_info(), song.new_device_id());
    let phrase = fq_devices::phrases::phrase(fq_devices::presets::Category::Pad);
    for waits in [false, true] {
        let mut playback = fresh(&song);
        let id = song.new_track_id();
        playback.band.audition_phrase(id, other.clone(), phrase, 0);
        if !waits {
            assert!(peak(&listen(&mut playback, &song, 9_600, BLOCK)) > 0.01);
        }
        playback.band.silence();
        let after = listen(&mut playback, &song, 96_000, BLOCK);
        assert_eq!(peak(&after[SOON..]), 0.0, "waits: {waits}");
        assert_eq!(playback.band.phrase_place(), None);
        // One that is tried right after it is heard.
        playback.band.silence();
        playback.band.audition(id, other.clone(), 60, 100);
        assert!(peak(&listen(&mut playback, &song, 9_600, BLOCK)) > 0.01);
    }
}

#[test]
fn a_note_that_waits_in_a_new_track_is_never_heard() {
    let mut song = song_with(Track::SYNTH);
    // Each block is longer than the fade.
    let mut playback = playback(RATE, 1_024, real);
    listen(&mut playback, &song, 4_096, 1_024);
    // The engine has no time, so the list of its nodes does not reach it at once.
    let mut full = false;
    while !full {
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id());
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        playback.band.update(&song, &Sounds::default()).unwrap();
        full = playback.band.plan_unsent;
        playback
            .band
            .play_live(id, live(id.number(), PRESS))
            .unwrap();
    }
    playback.band.silence();
    let after = listen(&mut playback, &song, 48_000, 1_024);
    assert_eq!(peak(&after[SOON..]), 0.0);
    assert!(!playback.band.is_silencing());
}

#[test]
fn solos_stay() {
    let mut song = song_with(Track::SYNTH);
    let quiet = first(&song);
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let soloed = song.new_track_id();
    song.apply(Command::AddTrack(soloed, usize::MAX, Box::new(track)))
        .unwrap();
    let mut playback = playback(RATE, BLOCK, real);
    playback.band.set_solo([soloed].into());
    listen(&mut playback, &song, 4_096, BLOCK);
    playback.band.silence();
    listen(&mut playback, &song, SOON, BLOCK);
    playback.band.preview(quiet, 60, 100).unwrap();
    assert_eq!(peak(&listen(&mut playback, &song, 9_600, BLOCK)), 0.0);
    playback.band.preview(soloed, 60, 100).unwrap();
    assert!(peak(&listen(&mut playback, &song, 9_600, BLOCK)) > 0.1);
}

/// A track with every effect there is room for, 15 times, beside a plain one.
fn full_song() -> Song {
    let mut song = song_with(Track::SYNTH);
    for i in 0..Song::MOST_TRACKS - 1 {
        let id = song.new_track_id();
        let kind = [drum_kit::ID, Track::SYNTH][i % 2];
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        for kind in EFFECTS.into_iter().take(Track::MOST_EFFECTS) {
            add_effect(&mut song, Chain::Track(id), kind);
        }
    }
    song
}

/// As many pads as a song can have, all hit at once.
fn full_racks() -> Song {
    let mut song = song_with(Track::SYNTH);
    for _ in 0..Song::MOST_PADS / Track::MOST_PADS {
        let (id, clip) = (song.new_track_id(), song.new_clip_id());
        let track = Track::new(song.new_track_info(), song.new_device_id())
            .with_kind(Track::RACK)
            .with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(1))));
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        for pitch in 0..Track::MOST_PADS as u8 {
            add_pad(&mut song, id, pitch, one_drum::IDS[4].1);
            let note = Note {
                pitch,
                velocity: 100,
                start: 0,
                length: 240,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
    }
    song
}

/// Run with `cargo test --release -p fq-compiler emptying -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, which needs a release build"]
fn emptying_a_full_song_takes_about_as_long_as_playing_it() {
    measure("effects", &full_song());
    measure("pads", &full_racks());
}

fn measure(what: &str, song: &Song) {
    let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    for block in [64, BLOCK] {
        let mut playback = playback(RATE, block, real);
        let (mut playing, mut emptying) = (Vec::new(), Vec::new());
        let (mut left, mut right) = (vec![0.0; block], vec![0.0; block]);
        for _ in 0..40 {
            playback.band.play_from(0);
            listen(&mut playback, song, 1_024, block);
            for (track, key) in tracks.iter().zip(0..) {
                playback.band.play_live(*track, live(key, PRESS)).unwrap();
            }
            listen(&mut playback, song, 16_384, block);
            playback.band.silence();
            while playback.band.is_silencing() {
                let began = Instant::now();
                playback.engine.render(&mut left, &mut right);
                let micros = began.elapsed().as_secs_f64() * 1e6;
                let times = if playback.band.is_silencing() {
                    &mut playing
                } else {
                    &mut emptying
                };
                times.push(micros);
            }
            while playback.band.next_played().is_some() {}
        }
        for (name, mut times) in [("playing", playing), ("emptying", emptying)] {
            times.sort_by(f64::total_cmp);
            let (middle, worst) = (times[times.len() / 2], times[times.len() - 1]);
            println!("{what}, {block} samples, {name}: middle {middle:.0} µs, worst {worst:.0} µs");
        }
    }
}
