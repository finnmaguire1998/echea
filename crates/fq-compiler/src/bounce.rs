//! Renders one track by itself, as bouncing and freezing do.

use std::collections::BTreeSet;

use fq_devices::arpeggiator;
use fq_engine::device::Device;
use fq_engine::player::PatternError;
use fq_model::{ClipId, Command, Song, Track, TrackId};

use crate::{Sounds, export, playback};

/// The track is turned down by this much while it renders, and turned up again afterwards,
/// so that the main output's safety net does not bend its peaks. Sound up to 6.4 times full
/// level passes untouched.
const HEADROOM_DB: f32 = -18.0;
/// The end has faded once it stays below this, which is −100 dB of what the file holds.
const FADED: f32 = 0.000_01;

/// What to render.
#[derive(Clone, Debug)]
pub struct Part {
    pub track: TrackId,
    /// Whether the effects of the track are heard. The arpeggiator, which only changes
    /// notes, always is.
    pub effects: bool,
    /// The clips that are rendered, or every one.
    pub clips: Option<BTreeSet<ClipId>>,
}

/// The sound of a track after its effects and before its volume and pan, from its first clip
/// until it has faded.
#[derive(Clone, Debug, PartialEq)]
pub struct Bounce {
    /// Where the sound starts, in ticks of the song.
    pub start: i64,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

/// Renders part of the song on its own. A frozen track is rendered as it sounds, from its
/// frozen file. Returns `None` if `carry_on` says to stop, which it is asked at least once for
/// every 4,096 samples, and if the part has no clips.
///
/// # Panics
///
/// Panics if an instrument does.
pub fn bounce(
    song: &Song,
    sounds: &Sounds,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    sample_rate: u32,
    part: &Part,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Bounce>, PatternError> {
    if sample_rate == 0 {
        return Err(PatternError::BadTiming);
    }
    let Some(song) = alone(song, part) else {
        return Ok(None);
    };
    let Some(track) = song.track(part.track) else {
        return Ok(None);
    };
    let notes = track.clips().map(|(_, clip)| clip.times().start);
    let sounds_of_clips = track.sound_clips().map(|(_, clip)| clip.times.start);
    let Some(start) = notes.chain(sounds_of_clips).min() else {
        return Ok(None);
    };
    let playback = playback(sample_rate, crate::BLOCK, make_device);
    let faded = FADED * gain(HEADROOM_DB);
    let sides = export(&song, sounds, playback, sample_rate, faded, carry_on)?;
    let back = gain(-HEADROOM_DB);
    Ok(sides.map(|(mut left, mut right)| {
        for sample in left.iter_mut().chain(&mut right) {
            *sample *= back;
        }
        Bounce { start, left, right }
    }))
}

fn gain(decibels: f32) -> f32 {
    10_f32.powf(decibels / 20.0)
}

/// A copy of the song that holds only this track, with nothing that changes what it is heard
/// as apart from itself. `None` if there is no such track.
fn alone(song: &Song, part: &Part) -> Option<Song> {
    // A frozen file has the effects in it and all of the parts, so less than that is
    // rendered from the notes.
    let song = if part.effects && part.clips.is_none() {
        std::borrow::Cow::Borrowed(song)
    } else {
        song.thawed(part.track)
    };
    let mut song = song.playable().into_owned();
    let track = song.track(part.track)?;
    let mut info = track.info().clone();
    let effects: Vec<_> = track
        .effects()
        .filter(|(_, effect)| !part.effects && effect.kind() != arpeggiator::ID)
        .map(|(id, _)| Command::RemoveEffect(id))
        .collect();
    let others: Vec<_> = song
        .tracks()
        .filter(|(id, _)| *id != part.track)
        .map(|(id, _)| Command::RemoveTrack(id))
        .collect();
    let kept = part.clips.as_ref();
    let dropped: Vec<_> = (track.clips().map(|(id, _)| id))
        .chain(track.sound_clips().map(|(id, _)| id))
        .filter(|id| kept.is_some_and(|kept| !kept.contains(id)))
        .map(Command::RemoveClip)
        .collect();
    info.volume_db = HEADROOM_DB;
    info.pan = 0.0;
    info.muted = false;
    let mix = [
        Command::ChangeTrack(part.track, info),
        Command::SetMainVolume(0.0),
    ];
    for command in others.into_iter().chain(effects).chain(dropped).chain(mix) {
        // Each only takes away or turns down, which a song never refuses.
        let made = song.apply(command);
        debug_assert!(made.is_ok(), "{made:?}");
    }
    Some(song)
}

#[cfg(test)]
mod tests {
    use fq_devices::{
        arpeggiator, cloud, compressor, crush, drive, drum_kit, echo, equaliser, filter, halo,
        limiter, reverb, sampler, smear, soften_s, sound_track, synth::Synth, tone, utility,
    };
    use fq_engine::sample::Side;
    use fq_model::{
        Chain, ControlId, Effect, Frozen, Note, Pad, PadInfo, SoundFile, TrackInfo, Zone,
    };
    use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start};

    use super::*;
    use crate::render_offline;

    const RATE: u32 = 48_000;
    const FILE: &str = "0123456789abcdef.wav";
    const FRAMES: usize = 5 * RATE as usize;
    /// −90 dB, the most that the ticket's suggestion lets a bounce differ from live playback.
    const AGREED: f32 = 0.000_031_6;

    fn synth(_: TrackId, track: &Track) -> Box<dyn Device> {
        match track.kind() {
            Track::SOUND => fq_devices::create(sound_track::ID).unwrap(),
            _ => Box::new(Synth::new()),
        }
    }

    /// Two notes on a loud track with a pan and effects, starting on the second bar, at a
    /// tempo where ticks do not fall on whole samples.
    fn song() -> (Song, TrackId) {
        let mut song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        let clip = track.clips().next().unwrap().0;
        let info = TrackInfo {
            volume_db: 3.0,
            pan: 0.4,
            ..track.info().clone()
        };
        song.apply(Command::ChangeTrack(id, info)).unwrap();
        song.apply(Command::SetTempo(Tempo::new(173.0).unwrap()))
            .unwrap();
        for (pitch, start) in [(48, 16), (60, 20)] {
            let note = Note {
                pitch,
                start: start * TICKS_PER_SIXTEENTH,
                length: 6 * TICKS_PER_SIXTEENTH,
                velocity: 127,
            };
            let note_id = song.new_note_id();
            song.apply(Command::AddNote(clip, note_id, note)).unwrap();
        }
        for (place, kind) in [drive::ID, echo::ID, reverb::ID].into_iter().enumerate() {
            let device = song.new_device_id();
            let effect = Box::new(Effect::new(kind));
            let add = Command::AddEffect(Chain::Track(id), device, place, effect);
            song.apply(add).unwrap();
        }
        (song, id)
    }

    fn whole(id: TrackId) -> Part {
        Part {
            track: id,
            effects: true,
            clips: None,
        }
    }

    fn rendered(song: &Song, part: &Part) -> Bounce {
        let sounds = Sounds::default();
        let bounced = bounce(song, &sounds, synth, RATE, part, &mut |_| true);
        bounced.unwrap().unwrap()
    }

    /// The song with the track frozen to this sound.
    fn frozen(song: &Song, id: TrackId, bounce: &Bounce) -> (Song, Sounds) {
        let sound = SoundFile {
            file: FILE.into(),
            name: "Bounce".into(),
            sample_rate: RATE,
            frames: bounce.left.len() as u64,
        };
        let frozen = Frozen {
            sound,
            start: bounce.start,
            fingerprint: song.fingerprint(id),
        };
        let track = song.track(id).unwrap().clone().with_frozen(Some(frozen));
        let mut song = song.clone();
        // A song keeps at least one track, so another one stands in meanwhile.
        let other = song.new_track_id();
        let stand_in = Track::new(song.new_track_info(), song.new_device_id());
        for command in [
            Command::AddTrack(other, 1, Box::new(stand_in)),
            Command::RemoveTrack(id),
            Command::AddTrack(id, 0, Box::new(track)),
            Command::RemoveTrack(other),
        ] {
            song.apply(command).unwrap();
        }
        let side = |samples: &[f32]| Side::Decimal(samples.into());
        let long = sound_track::prepare(RATE, side(&bounce.left), Some(side(&bounce.right)));
        let mut sounds = Sounds::default();
        sounds.insert_long(FILE.into(), long.unwrap());
        (song, sounds)
    }

    fn heard(song: &Song, sounds: &Sounds) -> (Vec<f32>, Vec<f32>) {
        render_offline(song, sounds, 0, synth, RATE, 256, FRAMES).unwrap()
    }

    #[test]
    fn a_bounced_track_differs_from_live_playback_by_less_than_the_agreed_level() {
        let (mut song, id) = song();
        song.apply(Command::SetLoop(fq_model::LoopRange {
            on: false,
            ..song.loop_range()
        }))
        .unwrap();
        let bounced = rendered(&song, &whole(id));
        assert_eq!(bounced.start, 0);
        let (frozen, sounds) = frozen(&song, id, &bounced);
        let live = heard(&song, &Sounds::default());
        let replay = heard(&frozen, &sounds);
        let peak = live.0.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
        assert!(peak > 0.2, "too quiet to tell: {peak}");
        for (live, replay) in [(&live.0, &replay.0), (&live.1, &replay.1)] {
            let worst = live.iter().zip(replay).map(|(a, b)| (a - b).abs());
            let worst = worst.fold(0.0, f32::max);
            assert!(worst <= AGREED, "{worst}");
        }
    }

    #[test]
    fn a_track_louder_than_full_level_keeps_its_peaks() {
        let (song, id) = song();
        let mut loud = song.clone();
        let device = loud.new_device_id();
        let gain = Box::new(Effect::new(utility::ID));
        let add = Command::AddEffect(Chain::Track(id), device, 3, gain);
        loud.apply(add).unwrap();
        let level = ControlId(utility::LEVEL.0);
        loud.apply(Command::SetControl(device, level, Some(24.0)))
            .unwrap();
        let quiet = rendered(&song, &whole(id));
        let bounced = rendered(&loud, &whole(id));
        let peak = |b: &Bounce| b.left.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
        assert!(peak(&bounced) > peak(&quiet));
        assert!(peak(&bounced) > 1.0, "{}", peak(&bounced));
    }

    #[test]
    fn without_effects_and_with_some_clips_only() {
        let (mut song, id) = song();
        let dry = Part {
            effects: false,
            ..whole(id)
        };
        let dry = rendered(&song, &dry);
        let wet = rendered(&song, &whole(id));
        assert!(dry.left.len() < wet.left.len(), "no tail without effects");
        let clip = fq_model::Clip::new(fq_model::ClipTimes::new(bar_start(4), bar_start(1)));
        let later = song.new_clip_id();
        song.apply(Command::AddClip(id, later, Box::new(clip)))
            .unwrap();
        let only = Part {
            clips: Some([later].into()),
            ..whole(id)
        };
        let only = rendered(&song, &only);
        assert_eq!(only.start, bar_start(4));
        assert!(
            only.left.iter().all(|s| s.abs() < 1e-4),
            "it holds no notes"
        );
    }

    #[test]
    fn a_render_stops_when_it_is_told_to() {
        let (song, id) = song();
        let sounds = Sounds::default();
        let mut asked = 0;
        let mut stop = |_| {
            asked += 1;
            asked < 3
        };
        let stopped = bounce(&song, &sounds, synth, RATE, &whole(id), &mut stop);
        assert_eq!(stopped, Ok(None));
    }
    /// The most that a bounce of this track differs from live playback.
    fn difference(song: &Song, id: TrackId, sounds: &Sounds) -> (f32, f32) {
        let any = |_: TrackId, track: &Track| match track.kind() {
            Track::SOUND => fq_devices::create(sound_track::ID).unwrap(),
            kind => fq_devices::create(kind).unwrap(),
        };
        let bounced = bounce(song, sounds, any, RATE, &whole(id), &mut |_| true);
        let bounced = bounced.unwrap().unwrap();
        let (frozen, mut replayed) = frozen(song, id, &bounced);
        // The instrument's own sounds are not needed to play the file.
        for file in song.timeline_files() {
            if let Some(long) = sounds.long(&file.file) {
                replayed.insert_long(file.file.clone(), long.clone());
            }
        }
        let play = |song: &Song, sounds: &Sounds| {
            render_offline(song, sounds, 0, any, RATE, 256, FRAMES).unwrap()
        };
        let live = play(song, sounds);
        let replay = play(&frozen, &replayed);
        let peak = live.0.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
        let sides = [(&live.0, &replay.0), (&live.1, &replay.1)];
        let worst = sides
            .into_iter()
            .flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()))
            .fold(0.0, f32::max);
        (peak, worst)
    }

    /// One track of this kind, with two notes from the second bar on.
    fn playing(kind: &str, pitch: u8) -> (Song, TrackId) {
        let mut song = Song::default();
        song.apply(Command::SetLoop(fq_model::LoopRange {
            on: false,
            ..song.loop_range()
        }))
        .unwrap();
        let (id, first) = song.tracks().next().unwrap();
        let clip = first.clips().next().unwrap().0;
        if kind != Track::SYNTH {
            let info = first.info().clone();
            let notes = first.clips().next().unwrap().1.clone();
            // A song keeps at least one track, so another one stands in meanwhile.
            let other = song.new_track_id();
            let stand_in = Track::new(song.new_track_info(), song.new_device_id());
            song.apply(Command::AddTrack(other, 1, Box::new(stand_in)))
                .unwrap();
            song.apply(Command::RemoveTrack(id)).unwrap();
            let mut track = Track::new(info, song.new_device_id())
                .with_kind(kind)
                .with_clip(clip, notes);
            if kind == sampler::ID {
                let sound = SoundFile {
                    file: "fedcba9876543210.wav".into(),
                    name: "Sample".into(),
                    sample_rate: RATE,
                    frames: u64::from(RATE),
                };
                track = track.with_zone(Some(Zone::whole(sound)));
            }
            song.apply(Command::AddTrack(id, 0, Box::new(track)))
                .unwrap();
            song.apply(Command::RemoveTrack(other)).unwrap();
            if kind == Track::RACK {
                let info = PadInfo {
                    note: 36,
                    name: "Kick".into(),
                    color: 0,
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: false,
                    cut_by: Default::default(),
                };
                let drum = fq_devices::one_drum::IDS[0].1;
                let pad = Pad::new(info, song.new_device_id()).with_kind(drum);
                let add = Command::AddPad(id, song.new_pad_id(), Box::new(pad));
                song.apply(add).unwrap();
            }
        }
        for start in [16, 22] {
            let note = Note {
                pitch,
                start: start * TICKS_PER_SIXTEENTH,
                length: 4 * TICKS_PER_SIXTEENTH,
                velocity: 110,
            };
            let note_id = song.new_note_id();
            song.apply(Command::AddNote(clip, note_id, note)).unwrap();
        }
        (song, id)
    }

    #[test]
    fn each_built_in_instrument_and_effect_bounces_as_it_plays() {
        let mut sounds = Sounds::default();
        let wave = (0..RATE).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let sample = sampler::prepare(RATE, wave, None).unwrap();
        sounds.insert("fedcba9876543210.wav".into(), sample);
        let mut failed = Vec::new();
        let mut check = |what: &str, song: &Song, id| {
            let (peak, worst) = difference(song, id, &sounds);
            if peak < 0.01 || worst > AGREED {
                failed.push(format!("{what}: peak {peak}, differs by {worst}"));
            }
        };
        for (kind, pitch) in [
            (Track::SYNTH, 57),
            (drum_kit::ID, 36),
            (sampler::ID, 60),
            (Track::RACK, 36),
        ] {
            let (song, id) = playing(kind, pitch);
            check(kind, &song, id);
        }
        for kind in [
            arpeggiator::ID,
            cloud::ID,
            compressor::ID,
            crush::ID,
            drive::ID,
            echo::ID,
            equaliser::ID,
            filter::ID,
            halo::ID,
            limiter::ID,
            reverb::ID,
            smear::ID,
            soften_s::ID,
            tone::ID,
            utility::ID,
        ] {
            let (mut song, id) = playing(Track::SYNTH, 57);
            let device = song.new_device_id();
            let effect = Box::new(Effect::new(kind));
            let add = Command::AddEffect(Chain::Track(id), device, 0, effect);
            song.apply(add).unwrap();
            check(kind, &song, id);
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn less_than_all_of_a_frozen_track_comes_from_its_notes_and_effects() {
        let (song, id) = song();
        let wet = rendered(&song, &whole(id));
        let (frozen, sounds) = frozen(&song, id, &wet);
        let clip = song.track(id).unwrap().clips().next().unwrap().0;
        for part in [
            Part {
                effects: false,
                ..whole(id)
            },
            Part {
                clips: Some([clip].into()),
                ..whole(id)
            },
        ] {
            let bounced = bounce(&frozen, &sounds, synth, RATE, &part, &mut |_| true);
            let bounced = bounced.unwrap().expect("there is something to render");
            let live = rendered(&song, &part);
            assert_eq!(bounced.left, live.left);
        }
    }
}
