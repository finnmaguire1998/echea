//! Checks that an effect that listens to another track or pad hears exactly that, in time,
//! however the song is played.

use std::collections::BTreeSet;

use fq_devices::compressor;
use fq_engine::device::{
    Device, DeviceDescriptor, DeviceKind, ProcessConfig, ProcessContext, Tail,
};
use fq_model::{
    Chain, Clip, ClipTimes, Command, ControlId, DeviceId, Effect, Note, NoteId, Pad, PadId,
    PadInfo, Song, Track, TrackId,
};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH};

use crate::band::{Playback, playback_with};
use crate::row::MakeEffect;
use crate::{Sides, Sounds, render_frames, render_to_end, start};

const RATE: u32 = 48_000;
/// A little more than the two beats that have notes.
const FRAMES: usize = 60_000;

/// Passes the sound through, late.
struct Late(Vec<[f32; 2]>, usize);

impl Device for Late {
    fn descriptor(&self) -> std::sync::Arc<DeviceDescriptor> {
        std::sync::Arc::new(DeviceDescriptor {
            id: "late".into(),
            name: "Late".into(),
            kind: DeviceKind::Effect,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, _: &ProcessConfig) {}

    fn process(&mut self, context: ProcessContext<'_>) {
        let input = context.inputs[0];
        let output = context.output;
        for (i, (left, right)) in output.left.iter_mut().zip(output.right).enumerate() {
            let mut sample = [input.left[i], input.right[i]];
            std::mem::swap(&mut sample, &mut self.0[self.1]);
            self.1 = (self.1 + 1) % self.0.len();
            [*left, *right] = sample;
        }
    }

    fn reset(&mut self) {
        self.0.fill([0.0; 2]);
    }

    fn latency_samples(&self) -> u32 {
        self.0.len() as u32
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.0.len() as u64)
    }
}

/// The built-in effects, and `"late 72"` for one that delays the sound by 72 samples.
fn effects() -> MakeEffect {
    Box::new(|kind| match kind.strip_prefix("late ") {
        Some(samples) => {
            let late = vec![[0.0; 2]; samples.parse().unwrap()];
            Some(Box::new(Late(late, 0)) as Box<dyn Device>)
        }
        None => fq_devices::create(kind),
    })
}

fn playing(block: usize) -> Playback {
    let make = |_: TrackId, _: &Track| fq_devices::create(Track::SYNTH).unwrap();
    playback_with(RATE, block, make, effects())
}

fn render(song: &Song, solo: &[TrackId], block: usize) -> Sides {
    let mut playback = playing(block);
    playback.band.set_solo(solo.iter().copied().collect());
    let playback = start(song, &Sounds::default(), 0, playback).unwrap();
    render_frames(playback, block, FRAMES)
}

fn add_effect(song: &mut Song, chain: Chain, kind: &str) -> DeviceId {
    let id = song.new_device_id();
    let effect = Box::new(Effect::new(kind));
    song.apply(Command::AddEffect(chain, id, usize::MAX, effect))
        .unwrap();
    id
}

/// A compressor that any sound sets off, and that lets go quickly.
fn add_compressor(song: &mut Song, chain: Chain) -> DeviceId {
    let id = add_effect(song, chain, compressor::ID);
    for (control, value) in [
        (compressor::STARTS_AT, -50.0),
        (compressor::STRENGTH, 20.0),
        (compressor::ATTACK, 1.0),
        (compressor::RELEASE, 50.0),
        (compressor::AUTO_RELEASE, 0.0),
    ] {
        let control = ControlId(control.0);
        song.apply(Command::SetControl(id, control, Some(value)))
            .unwrap();
    }
    id
}

fn listen(song: &mut Song, effect: DeviceId, to: Option<Chain>) {
    song.apply(Command::SetListens(effect, to)).unwrap();
}

/// Adds a track with notes on these beats, each this long.
fn add_track(song: &mut Song, pitch: u8, beats: &[i64], length: i64) -> TrackId {
    let id = song.new_track_id();
    let first = song.new_note_id().number();
    let notes = beats.iter().zip(first..).map(|(beat, number)| {
        let note = Note {
            pitch,
            velocity: 127,
            start: beat * TICKS_PER_QUARTER,
            length,
        };
        (NoteId::new(number), note)
    });
    let clip = Clip::new(ClipTimes::new(0, song.loop_length())).with_notes(notes);
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let track = track.with_clip(song.new_clip_id(), clip);
    song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
        .unwrap();
    id
}

/// A long bass note, and a short kick on the second beat. The bass has a compressor.
fn song() -> (Song, TrackId, TrackId, DeviceId) {
    let mut song = Song::default();
    let first = song.tracks().next().unwrap().0;
    let bass = add_track(&mut song, 36, &[0], 2 * TICKS_PER_QUARTER);
    let kick = add_track(&mut song, 72, &[1], TICKS_PER_SIXTEENTH);
    song.apply(Command::RemoveTrack(first)).unwrap();
    let compressor = add_compressor(&mut song, Chain::Track(bass));
    (song, bass, kick, compressor)
}

/// The song's bass alone, with no compressor.
fn untouched(song: &Song, bass: TrackId, compressor: DeviceId) -> Sides {
    let mut song = song.clone();
    song.apply(Command::RemoveEffect(compressor)).unwrap();
    render(&song, &[bass], 256)
}

/// The sum of the squares while the kick plays.
fn under_the_kick(sound: &Sides) -> f32 {
    sound.0[24_500..29_000].iter().map(|x| x * x).sum()
}

fn apart(a: &Sides, b: &Sides) -> f32 {
    let sides = [(&a.0, &b.0), (&a.1, &b.1)];
    let all = sides.into_iter().flat_map(|(a, b)| a.iter().zip(b));
    all.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
}

#[test]
fn the_bass_dips_when_the_kick_plays() {
    let (mut song, bass, kick, compressor) = song();
    let plain = untouched(&song, bass, compressor);
    let on_its_own = render(&song, &[bass], 256);
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    let ducked = render(&song, &[bass], 256);
    assert!(under_the_kick(&ducked) < 0.3 * under_the_kick(&plain));
    // Before the kick, the bass is left alone, which the compressor on its own is not.
    let level = |sound: &Sides| sound.0[12_000..20_000].iter().map(|x| x * x).sum::<f32>();
    assert!(level(&ducked) > 0.99 * level(&plain));
    assert!(level(&on_its_own) < 0.5 * level(&plain));
}

#[test]
fn it_sounds_the_same_in_the_mix_in_solo_muted_and_in_an_export() {
    let (mut song, bass, kick, compressor) = song();
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    let mix = render(&song, &[], 256);
    let bass_alone = render(&song, &[bass], 256);
    let kick_alone = render(&song, &[kick], 256);
    let sum = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a + b).collect::<Vec<_>>();
    let both = (
        sum(&bass_alone.0, &kick_alone.0),
        sum(&bass_alone.1, &kick_alone.1),
    );
    assert!(apart(&mix, &both) < 1e-6);
    // A muted kick still sets it off.
    let mut info = song.track(kick).unwrap().info().clone();
    info.muted = true;
    song.apply(Command::ChangeTrack(kick, info.clone()))
        .unwrap();
    assert!(render(&song, &[], 256) == bass_alone);
    info.muted = false;
    song.apply(Command::ChangeTrack(kick, info)).unwrap();
    let make = |_: TrackId, _: &Track| fq_devices::create(Track::SYNTH).unwrap();
    let export = render_to_end(&song, &Sounds::default(), make, RATE, &mut |_| true)
        .unwrap()
        .unwrap();
    let start = (export.0[..FRAMES].to_vec(), export.1[..FRAMES].to_vec());
    assert!(apart(&mix, &start) < 1e-6);
}

#[test]
fn a_song_whose_link_is_gone_gives_the_same_samples_as_before() {
    let (mut song, _, kick, compressor) = song();
    let before = render(&song, &[], 256);
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    assert!(render(&song, &[], 256) != before);
    listen(&mut song, compressor, None);
    assert!(render(&song, &[], 256) == before);
}

#[test]
fn both_tracks_stay_in_time_when_either_has_a_delaying_effect() {
    let (mut song, bass, kick, compressor) = song();
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    let expected = [render(&song, &[], 256), render(&song, &[bass], 256)];
    // On the kick, before the compressor, and after it.
    for (chain, place) in [
        (Chain::Track(kick), 0),
        (Chain::Track(bass), 0),
        (Chain::Track(bass), 1),
    ] {
        for block in [64, 256] {
            let mut late = song.clone();
            let id = late.new_device_id();
            let effect = Box::new(Effect::new("late 72"));
            late.apply(Command::AddEffect(chain, id, place, effect))
                .unwrap();
            let heard = [render(&late, &[], block), render(&late, &[bass], block)];
            for (heard, expected) in heard.iter().zip(&expected) {
                let apart = apart(heard, expected);
                assert!(apart < 1e-5, "{chain:?} {place} at {block}: {apart}");
            }
        }
    }
}

/// A bass, and a drum rack with two pads. These of the pads have a note, by their places.
fn kit(notes: &[i64]) -> (Song, TrackId, Vec<PadId>) {
    let mut song = Song::default();
    let first = song.tracks().next().unwrap().0;
    let bass = add_track(&mut song, 36, &[0], 2 * TICKS_PER_QUARTER);
    let drums = add_track(&mut song, 40, notes, TICKS_PER_SIXTEENTH);
    song.apply(Command::RemoveTrack(first)).unwrap();
    // Turn it into a rack with two pads. Only the second has a note.
    let track = song.track(drums).unwrap().clone().with_kind(Track::RACK);
    song.apply(Command::RemoveTrack(drums)).unwrap();
    song.apply(Command::AddTrack(drums, 1, Box::new(track)))
        .unwrap();
    let pads: Vec<PadId> = [36, 40]
        .into_iter()
        .map(|note| {
            let id = song.new_pad_id();
            let info = PadInfo {
                note,
                name: "Pad".into(),
                color: 1,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                cut_by: BTreeSet::new(),
            };
            let pad = Box::new(Pad::new(info, song.new_device_id()));
            song.apply(Command::AddPad(drums, id, pad)).unwrap();
            id
        })
        .collect();
    (song, bass, pads)
}

#[test]
fn it_listens_to_one_drum_pad() {
    let (mut song, bass, pads) = kit(&[1]);
    let compressor = add_compressor(&mut song, Chain::Track(bass));
    let plain = untouched(&song, bass, compressor);
    listen(&mut song, compressor, Some(Chain::Pad(pads[0])));
    let silent_pad = render(&song, &[bass], 256);
    listen(&mut song, compressor, Some(Chain::Pad(pads[1])));
    let ducked = render(&song, &[bass], 256);
    assert!(under_the_kick(&ducked) < 0.3 * under_the_kick(&plain));
    assert!(silent_pad == plain, "a pad with no notes sets nothing off");
    // A delaying effect on the pad changes nothing.
    add_effect(&mut song, Chain::Pad(pads[1]), "late 500");
    assert!(apart(&render(&song, &[bass], 256), &ducked) < 1e-5);
}

#[test]
fn a_pad_that_a_solo_leaves_out_still_sets_it_off() {
    let (mut song, _, pads) = kit(&[0, 1]);
    let compressor = add_compressor(&mut song, Chain::Pad(pads[1]));
    let alone = |song: &Song| {
        let mut playback = playing(256);
        playback.band.set_solo_pads([pads[1]].into());
        let playback = start(song, &Sounds::default(), 0, playback).unwrap();
        render_frames(playback, 256, FRAMES)
    };
    let plain = alone(&song);
    listen(&mut song, compressor, Some(Chain::Pad(pads[0])));
    assert!(apart(&alone(&song), &plain) > 1e-3);
}

#[test]
fn edits_while_it_plays_never_fail() {
    let (mut song, bass, kick, compressor) = song();
    let on_kick = add_compressor(&mut song, Chain::Track(kick));
    add_effect(&mut song, Chain::Track(kick), "late 72");
    let mut playback = playing(256);
    playback.band.play_from(0);
    let mut play = |song: &Song| {
        for _ in 0..40 {
            playback.band.update(song, &Sounds::default()).unwrap();
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            playback.engine.render(&mut left, &mut right);
            assert!(left.iter().all(|sample| sample.is_finite()));
        }
        assert_eq!(playback.band.fault(), None);
        playback.band.latency_samples()
    };
    assert_eq!(play(&song), 72);
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    assert_eq!(play(&song), 72);
    // Swapped round at once.
    listen(&mut song, compressor, None);
    listen(&mut song, on_kick, Some(Chain::Track(bass)));
    play(&song);
    listen(&mut song, on_kick, None);
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    play(&song);
    let removed = song.apply(Command::RemoveTrack(kick)).unwrap();
    assert_eq!(play(&song), 0);
    song.apply(removed).unwrap();
    assert_eq!(play(&song), 72);
}

/// A steady, smooth tone, so that a jump in it shows.
struct Tone(usize);

impl Device for Tone {
    fn descriptor(&self) -> std::sync::Arc<DeviceDescriptor> {
        std::sync::Arc::new(DeviceDescriptor {
            id: "tone".into(),
            name: "Tone".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, _: &ProcessConfig) {}

    fn process(&mut self, context: ProcessContext<'_>) {
        let output = context.output;
        for (left, right) in output.left.iter_mut().zip(output.right) {
            let turns = (self.0 % 480) as f32 / 480.0;
            *left = 0.1 * (std::f32::consts::TAU * turns).sin();
            *right = *left;
            self.0 += 1;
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

#[test]
fn choosing_and_dropping_a_link_while_it_plays_never_clicks() {
    let (mut song, bass, kick, compressor) = song();
    // It changes nothing at 1:1, so only a jump in time can show.
    let strength = ControlId(compressor::STRENGTH.0);
    song.apply(Command::SetControl(compressor, strength, Some(1.0)))
        .unwrap();
    // The kick is late, so the bass must wait for it while the link is there.
    add_effect(&mut song, Chain::Track(kick), "late 72");
    // A turn-down after the compressor, which it will move past.
    let quieter = add_effect(&mut song, Chain::Track(bass), "freequency.utility");
    let level = ControlId(fq_devices::utility::LEVEL.0);
    song.apply(Command::SetControl(quieter, level, Some(-18.0)))
        .unwrap();
    let make = |_: TrackId, _: &Track| Box::new(Tone(0)) as Box<dyn Device>;
    let mut playback = playback_with(RATE, 256, make, effects());
    playback.band.set_solo([bass].into());
    playback.band.play_from(0);
    let mut sound = Vec::new();
    let mut play = |song: &Song| {
        for _ in 0..80 {
            playback.band.update(song, &Sounds::default()).unwrap();
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            playback.engine.render(&mut left, &mut right);
            sound.extend(left);
        }
    };
    play(&song);
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    play(&song);
    listen(&mut song, compressor, None);
    play(&song);
    listen(&mut song, compressor, Some(Chain::Track(kick)));
    play(&song);
    // The compressor itself goes and comes back.
    let back = song.apply(Command::RemoveEffect(compressor)).unwrap();
    play(&song);
    song.apply(back).unwrap();
    play(&song);
    // It moves after the turn-down, and back.
    for to in [1, 0] {
        song.apply(Command::MoveEffect(compressor, to)).unwrap();
        play(&song);
    }
    song.apply(Command::RemoveTrack(kick)).unwrap();
    play(&song);
    let steps = sound[4_800..]
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs());
    // A smooth tone never moves further than this in one sample, even while it is turned
    // down or up.
    let largest = steps.fold(0.0, f32::max);
    assert!(largest < 0.005, "{largest}");
}
