//! Turns a song into what the audio engine can play. The engine has no dependencies,
//! so it cannot read a song itself.
//!
//! None of this is for the audio thread.

mod align;
mod band;
mod file;
#[cfg(test)]
mod large_song;
mod moves;
mod note_moves;
mod rack;
mod row;
mod runs;
mod sounds;

use fq_engine::device::Device;
pub use fq_engine::meter::{Peak, Reading};
use fq_engine::player::PatternError;
use fq_model::{Command, LoopRange, Song, Track, TrackId};

pub use band::{
    Band, ClickPattern, Fault, Playback, TrackError, TrackPedals, playback, playback_with_workers,
    track_notes,
};
pub use file::{FileLoop, FilePlay, FileStart};
pub use moves::track_moves;
pub use sounds::Sounds;

/// The block size of [`render_to_end`], which is what the app asks its sound device for.
const BLOCK: usize = 256;
/// The end of a song has faded once it stays below this, which is −80 dB.
const FADED: f32 = 0.0001;
/// The longest that an end may take to fade.
const LONGEST_END_SECONDS: usize = 60;
/// The longest quiet that an effect can leave between two sounds, in quarter notes. It is the
/// longest time that an echo can have.
const LONGEST_GAP: f64 = 2.0;
/// How much of the progress is the song. Nobody knows how long the end will take.
const SONG_SHARE: f64 = 0.95;

/// The engine goes on without a track that has a fault. A file must not, because nobody would
/// know that the track is missing.
fn check_whole(band: &Band) {
    assert_eq!(band.fault(), None, "part of the song could not be played");
}

/// Prepares an engine that plays the song from this tick, with its own sounds, as soon as it
/// renders.
fn play(
    song: &Song,
    sounds: &Sounds,
    from: i64,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    sample_rate: u32,
    block: usize,
) -> Result<Playback, PatternError> {
    if sample_rate == 0 {
        return Err(PatternError::BadTiming);
    }
    start(
        song,
        sounds,
        from,
        playback(sample_rate, block, make_device),
    )
}

/// Makes a new engine play the song from this tick, as soon as it renders.
fn start(
    song: &Song,
    sounds: &Sounds,
    from: i64,
    mut playback: Playback,
) -> Result<Playback, PatternError> {
    playback.band.play_from(from);
    while !playback
        .band
        .update(song, sounds)
        .map_err(|error| error.error)?
    {
        // Nothing plays yet, so a sample that nobody hears makes room for more messages.
        // An empty block would not reach the players.
        playback.engine.render(&mut [0.0], &mut [0.0]);
    }
    Ok(playback)
}

/// Plays the song from this tick without a sound card, as Play does. Returns left and right,
/// each with `frames` samples. A `block` of 0 counts as 1. The song starts with the first
/// sample, even if its effects delay the sound. A
/// track whose sound file is not in `sounds` is silent.
///
/// # Panics
///
/// Panics if an instrument does.
pub fn render_offline(
    song: &Song,
    sounds: &Sounds,
    from: i64,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    sample_rate: u32,
    block: usize,
    frames: usize,
) -> Result<Sides, PatternError> {
    // A block longer than the whole sound would only waste memory.
    let block = block.min(frames).max(1);
    let playback = play(song, sounds, from, make_device, sample_rate, block)?;
    Ok(render_frames(playback, block, frames))
}

/// The first samples of the song. The engine must be about to play it.
fn render_frames(mut playback: Playback, block: usize, frames: usize) -> Sides {
    let late = playback.band.latency_samples() as usize;
    let (mut left, mut right) = (vec![0.0; frames + late], vec![0.0; frames + late]);
    for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
        playback.engine.render(left, right);
        check_whole(&playback.band);
    }
    left.drain(..late);
    right.drain(..late);
    (left, right)
}

/// The samples for the left and for the right.
pub type Sides = (Vec<f32>, Vec<f32>);

/// Part of a song to write, in ticks from the start of the song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stretch {
    pub from: i64,
    pub to: i64,
    /// Whether to carry on after `to` until the sound has faded. No note starts there. If
    /// not, the sound lasts exactly from `from` to `to`.
    pub ring_out: bool,
}

/// Writes only a stretch of the song. It starts with what the song plays there when it is
/// played from its start, so earlier notes and echoes are in it. Without `ring_out`, the
/// last 5 ms fade, so that there is no click. Otherwise as [`render_to_end`].
///
/// # Panics
///
/// Panics if an instrument does.
pub fn render_stretch(
    song: &Song,
    sounds: &Sounds,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    sample_rate: u32,
    stretch: Stretch,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Sides>, PatternError> {
    if sample_rate == 0 {
        return Err(PatternError::BadTiming);
    }
    let playback = playback(sample_rate, BLOCK, make_device);
    export(
        song,
        sounds,
        playback,
        None,
        sample_rate,
        Some(stretch),
        carry_on,
    )
}

/// Plays the song once, from the start of the first clip to the end of the last, whatever the
/// loop is. Then it carries on until the sound has faded.
///
/// A track whose sound file is not in `sounds` is silent.
///
/// `carry_on` gets the share that is done, from 0 to 1, at least once for every 4,096 samples.
/// If it returns false, this stops and returns `None`. The song starts with the first sample,
/// even if its effects delay the sound.
///
/// # Panics
///
/// Panics if an instrument does.
pub fn render_to_end(
    song: &Song,
    sounds: &Sounds,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    sample_rate: u32,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Sides>, PatternError> {
    if sample_rate == 0 {
        return Err(PatternError::BadTiming);
    }
    let playback = playback(sample_rate, BLOCK, make_device);
    export(song, sounds, playback, None, sample_rate, None, carry_on)
}

/// As [`render_to_end`], but starting at this tick, which must be no later than the first
/// clip.
///
/// # Panics
///
/// Panics if an instrument does.
pub fn render_from_to_end(
    song: &Song,
    sounds: &Sounds,
    from: i64,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    sample_rate: u32,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Sides>, PatternError> {
    if sample_rate == 0 {
        return Err(PatternError::BadTiming);
    }
    let playback = playback(sample_rate, BLOCK, make_device);
    export(
        song,
        sounds,
        playback,
        Some(from),
        sample_rate,
        None,
        carry_on,
    )
}

/// Does the rest of [`render_to_end`], [`render_from_to_end`] and [`render_stretch`]. The
/// engine must be new, and take blocks of [`BLOCK`].
fn export(
    song: &Song,
    sounds: &Sounds,
    playback: Playback,
    from: Option<i64>,
    sample_rate: u32,
    stretch: Option<Stretch>,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Result<Option<Sides>, PatternError> {
    let mut song = song.clone();
    let no_loop = LoopRange {
        on: false,
        ..song.loop_range()
    };
    let no_loop = song.apply(Command::SetLoop(no_loop));
    no_loop.expect("a loop can always be turned off");
    let starts = song.tracks().flat_map(|(_, track)| {
        let sounds = track.sound_clips().map(|(_, clip)| clip.times.start);
        track
            .clips()
            .map(|(_, clip)| clip.times().start)
            .chain(sounds)
    });
    let first = from.or_else(|| starts.min()).unwrap_or(0);
    // A stretch is heard as it is after playing from the start, which may be silence.
    let first = stretch.map_or(first, |stretch| first.min(stretch.from));
    let Playback {
        mut engine,
        mut band,
        clock: _,
    } = start(&song, sounds, first, playback)?;
    // Everything comes out of the engine this much later. All the times below are the
    // engine's, and the start is left out at the end.
    let late = band.latency_samples() as usize;
    let per_tick = song.tempo().samples_per_tick(sample_rate.into());
    // The players round in the same way.
    let samples = |ticks: i64| (ticks as f64 * per_tick).round() as usize;
    // `skip` samples come before what is kept, and stopping is at `end`.
    let (skip, end) = match stretch {
        // Its length depends only on the length of the stretch, so that it can go round.
        Some(Stretch { from, to, .. }) => {
            let skip = samples(from - first);
            (skip, skip + samples(to - from))
        }
        // Swing can take the last notes a little past where they are written.
        None => (0, samples(song.swing().heard(song.end()) - first)),
    };
    let ring_out = stretch.is_none_or(|stretch| stretch.ring_out);
    let rate = sample_rate as usize;
    // An echo can follow after a long silence, so wait for it.
    let mut effects = song.tracks().flat_map(|(_, track)| {
        let pads = track.pads().flat_map(|(_, pad)| pad.effects());
        track.effects().chain(pads)
    });
    let gap = if effects.any(|(_, effect)| effect.is_on()) {
        (LONGEST_GAP * 60.0 / song.tempo().bpm() * f64::from(sample_rate)).ceil() as usize
    } else {
        0
    };
    let longest = if ring_out {
        LONGEST_END_SECONDS * rate
    } else {
        0
    };
    let most = end + late + longest;
    let start_of_sound = late + skip;
    let (mut left, mut right) = (Vec::new(), Vec::new());
    // How long both sides have been quiet since the end of the song was heard.
    let mut quiet = 0;
    while left.len() < most {
        let from = left.len();
        let share = if from < end {
            SONG_SHARE * from as f64 / end as f64
        } else if !ring_out {
            SONG_SHARE
        } else {
            SONG_SHARE + (1.0 - SONG_SHARE) * (from - end) as f64 / (most - end) as f64
        };
        if !carry_on(share as f32) {
            return Ok(None);
        }
        if from == end && ring_out {
            band.stop();
            let stopped = band.update(&song, sounds).map_err(|error| error.error)?;
            assert!(stopped, "every player has read its messages");
        }
        // Stopping takes effect with the next block, so one must end exactly there.
        let to = (from + BLOCK).min(if from < end { end } else { most });
        left.resize(to, 0.0);
        right.resize(to, 0.0);
        engine.render(&mut left[from..], &mut right[from..]);
        check_whole(&band);
        if from < end || !ring_out {
            continue;
        }
        for i in from.max(end + late)..to {
            let faded = left[i].abs() < FADED && right[i].abs() < FADED;
            quiet = if faded { quiet + 1 } else { 0 };
            if quiet >= gap + rate / 2 {
                // Nothing came, so the wait for it is not part of the sound.
                left.truncate(i + 1 - gap);
                right.truncate(i + 1 - gap);
                left.drain(..start_of_sound);
                right.drain(..start_of_sound);
                // What is left is too quiet to hear, but must not end with a step.
                fade_out(&mut left, rate / 100);
                fade_out(&mut right, rate / 100);
                return Ok(Some((left, right)));
            }
        }
    }
    left.drain(..start_of_sound);
    right.drain(..start_of_sound);
    // A sound that never ends fades for a second. One that is cut has a 5 ms fade.
    let fade = if ring_out { rate } else { rate / 200 };
    fade_out(&mut left, fade);
    fade_out(&mut right, fade);
    Ok(Some((left, right)))
}

/// Fades the last samples in a straight line. The very last one becomes 0.
fn fade_out(sound: &mut [f32], samples: usize) {
    let samples = samples.clamp(1, sound.len().max(1));
    let start = sound.len().saturating_sub(samples);
    for (i, sample) in sound[start..].iter_mut().enumerate() {
        *sample *= (samples - 1 - i) as f32 / samples as f32;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use fq_engine::device::{
        DeviceDescriptor, DeviceEvent, DeviceKind, NoteKey, ParameterDescriptor, ParameterId,
        ParameterKind, ProcessConfig, ProcessContext, Tail,
    };
    use fq_engine::nodes::Synth;
    use fq_model::{
        Chain, Clip, ClipId, ClipTimes, Command, ControlId, Effect, Instrument, MoveKind, Note,
        NoteId, NoteMoveKind, Sound, Swing, Track,
    };
    use fq_time::{TICKS_PER_SIXTEENTH, Tempo, grid::GridSize};

    use super::*;
    use crate::band::check;

    const RATE: u32 = 8_000;

    fn synth(_: TrackId, _: &Track) -> Box<dyn Device> {
        Box::new(Synth::new(RATE.into()).0)
    }

    /// Two bars, with a chord and notes that touch. The last note ends with the
    /// loop, so it fades out while the loop starts again.
    fn melody() -> Song {
        let mut song = Song::default();
        // Slightly odd, so that notes do not fall on whole samples.
        let tempo = Tempo::new(173.0).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
        for (pitch, start, length, velocity) in [
            (60, 0, 8, 100),
            (64, 0, 6, 90),
            (67, 0, 4, 80),
            (72, 4, 2, 127),
            (72, 6, 2, 60),
            (74, 8, 3, 100),
            (48, 8, 16, 110),
            (71, 12, 4, 1),
            (67, 16, 7, 100),
            (69, 24, 4, 100),
            (76, 28, 4, 120),
        ] {
            let note = Note {
                pitch,
                start: start * TICKS_PER_SIXTEENTH,
                length: length * TICKS_PER_SIXTEENTH,
                velocity,
            };
            let id = song.new_note_id();
            song.apply(Command::AddNote(first_clip(&song), id, note))
                .unwrap();
        }
        song
    }

    fn first_clip(song: &Song) -> ClipId {
        let mut clips = song.tracks().flat_map(|(_, track)| track.clips());
        clips.next().unwrap().0
    }

    /// `melody.f32` is this melody as it sounded before a change to the
    /// engine, recorded on an Apple M3. It holds little-endian mono samples. They were
    /// made by playing the melody in blocks of 256 samples and writing each one's
    /// `to_le_bytes`.
    #[test]
    fn the_melody_sounds_as_it_was_recorded() {
        // The loop lasts 22,197 samples, so this plays it twice.
        let (left, right) =
            render_offline(&melody(), &Sounds::default(), 0, synth, RATE, 256, 45_000).unwrap();
        assert!(left == right);

        let (recorded, []) = include_bytes!("melody.f32").as_chunks() else {
            panic!("the recording holds whole samples");
        };
        let recorded: Vec<_> = recorded.iter().map(|b| f32::from_le_bytes(*b)).collect();
        assert_eq!(recorded.len(), left.len());
        let peak = recorded.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        assert!(peak > 0.1, "the recording is too quiet: {peak}");
        // 120 dB below the peak. Sines differ very slightly between systems.
        let allowed = peak * 1e-6;
        for (at, (now, before)) in left.iter().zip(&recorded).enumerate() {
            let difference = (now - before).abs();
            assert!(difference <= allowed, "{difference} at sample {at}");
        }
    }

    fn set(song: &mut Song, id: u32, value: f32) {
        let synth = song.tracks().next().unwrap().1.instrument().0;
        let set = Command::SetControl(synth, ControlId(id), Some(value));
        song.apply(set).unwrap();
    }

    #[test]
    fn a_song_plays_with_its_own_sound() {
        let play = |song: &Song, synth: fq_devices::synth::Synth, block| {
            let mut synth = Some(synth);
            let make = move |_, _: &Track| Box::new(synth.take().unwrap()) as _;
            render_offline(song, &Sounds::default(), 0, make, 48_000, block, 60_000).unwrap()
        };
        let new = fq_devices::synth::Synth::new;
        let plain = play(&melody(), new(), 256);
        for preset in fq_devices::presets::PRESETS {
            let mut song = melody();
            for (id, value) in preset.values {
                set(&mut song, id.0, *value);
            }
            let values = fq_devices::synth::Synth::with_values(preset.values);
            let expected = play(&melody(), values, 256);
            assert!(play(&song, new(), 256) == expected, "{}", preset.name);
            assert_eq!(expected == plain, preset.values.is_empty());
        }
        // Every control the song can have, though the synth knows only some.
        let mut song = melody();
        let mut values = Vec::new();
        for id in 0..Sound::MOST_CONTROLS as u32 {
            set(&mut song, id, 1.0);
            values.push((ParameterId(id), 1.0));
        }
        let expected = play(
            &melody(),
            fq_devices::synth::Synth::with_values(&values),
            64,
        );
        assert!(play(&song, new(), 64) == expected);
    }

    #[test]
    fn an_exported_song_has_its_own_sound() {
        let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as _;
        let export = |song: &Song| {
            let sound = render_to_end(song, &Sounds::default(), synth, 48_000, &mut |_| true);
            sound.unwrap().unwrap()
        };
        let mut song = melody();
        for (id, value) in fq_devices::presets::PRESETS[1].values {
            set(&mut song, id.0, *value);
        }
        let (left, right) = export(&song);
        // Before the loop ends and the last notes fade.
        let frames = 60_000;
        let expected =
            render_offline(&song, &Sounds::default(), 0, synth, 48_000, BLOCK, frames).unwrap();
        assert!(left[..frames] == expected.0 && right[..frames] == expected.1);
        assert!(export(&melody()).0[..frames] != expected.0);
    }

    /// Plays the sum of its controls all the time.
    struct Sum(Vec<f32>);

    impl Device for Sum {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            let control = |id| ParameterDescriptor {
                id: ParameterId(id),
                name: "Control".into(),
                group: "Controls".into(),
                main: false,
                help: None,
                kind: ParameterKind::Switch { default: false },
            };
            Arc::new(DeviceDescriptor {
                id: "freequency.test-sum".into(),
                name: "Sum".into(),
                kind: DeviceKind::Instrument,
                parameters: (0..self.0.len() as u32).map(control).collect(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            for event in context.events {
                if let DeviceEvent::SetParameter { id, value } = event.event {
                    self.0[id.0 as usize] = value;
                }
            }
            let sum = self.0.iter().sum();
            context.output.left.fill(sum);
            context.output.right.fill(sum);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    #[test]
    fn an_instrument_can_have_more_controls_than_the_player_takes_at_once() {
        for count in [0, 1, 62, 63, 64, 65, 300] {
            let mut song = melody();
            for id in 0..count {
                set(&mut song, id, 1.0);
            }
            let sum = move |_, _: &Track| Box::new(Sum(vec![0.0; count as usize])) as _;
            let (left, right) =
                render_offline(&song, &Sounds::default(), 0, sum, RATE, 64, 1_000).unwrap();
            // The main output bends such a level, but in the same way for every sample.
            let expected = if count == 0 { 0.0..=0.0 } else { 0.9..=1.0 };
            let same = |side: &[f32]| side.iter().all(|s| expected.contains(s) && *s == side[0]);
            assert!(same(&left) && same(&right), "{count} controls");
        }
    }

    /// A track with an empty clip of two bars.
    fn new_track(song: &Song) -> Track {
        let clip = Clip::new(ClipTimes::new(0, song.loop_length()));
        let track = Track::new(song.new_track_info(), song.new_device_id());
        track.with_clip(song.new_clip_id(), clip)
    }

    #[test]
    fn a_track_without_a_clip_is_silent() {
        let render = |song: &Song| {
            render_offline(song, &Sounds::default(), 0, synth, RATE, 256, 30_000).unwrap()
        };
        let mut song = melody();
        let empty = Track::new(song.new_track_info(), song.new_device_id());
        let id = song.new_track_id();
        song.apply(Command::AddTrack(id, 0, Box::new(empty)))
            .unwrap();
        assert!(render(&song) == render(&melody()));
        song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
        let silent = |(left, right): Sides| left.iter().chain(&right).all(|sample| *sample == 0.0);
        assert!(silent(render(&song)));
        // There is nothing to export, but that is no reason to crash.
        let exported = render_to_end(&song, &Sounds::default(), synth, RATE, &mut |_| true);
        assert!(silent(exported.unwrap().unwrap()));
    }

    #[test]
    fn a_clip_sounds_where_it_is() {
        // At 120 beats per minute, a bar lasts 16,000 samples.
        const BAR: usize = 16_000;
        let note = Note {
            pitch: 60,
            start: 0,
            length: 4 * TICKS_PER_SIXTEENTH,
            velocity: 100,
        };
        let song = |bar: i64| {
            let mut song = Song::default();
            let (track, _) = song.tracks().next().unwrap();
            let clip = song.track(track).unwrap().clips().next().unwrap().0;
            let times = ClipTimes::new(fq_time::bar_start(bar), fq_time::bar_start(2));
            for command in [
                Command::SetLoop(LoopRange {
                    on: false,
                    ..song.loop_range()
                }),
                Command::ChangeClip(clip, track, times),
                Command::AddNote(clip, song.new_note_id(), note),
            ] {
                song.apply(command).unwrap();
            }
            song
        };
        let render = |song: &Song, from, frames| {
            render_offline(song, &Sounds::default(), from, synth, 8_000, 256, frames)
                .unwrap()
                .0
        };
        let first = render(&song(0), 0, 2 * BAR);
        let third = render(&song(2), 0, 4 * BAR);
        assert!(first.iter().any(|s| *s != 0.0));
        assert!(third[..2 * BAR].iter().all(|s| *s == 0.0));
        assert!(third[2 * BAR..] == first);
        // From there, it is heard at once. An export starts there too, wherever the loop is.
        assert!(render(&song(2), fq_time::bar_start(2), 2 * BAR) == first);
        let exported = |song: &Song| {
            let sound = render_to_end(song, &Sounds::default(), synth, 8_000, &mut |_| true);
            sound.unwrap().unwrap().0
        };
        let mut moved = song(2);
        assert!(exported(&moved)[..2 * BAR] == first);
        assert_eq!(exported(&moved).len(), 2 * BAR + 8_000 / 2);
        moved
            .apply(Command::SetLoop(LoopRange {
                on: true,
                ..moved.loop_range()
            }))
            .unwrap();
        assert!(exported(&moved) == exported(&song(0)));
    }

    /// What a track plays, worked out one small step at a time.
    fn slowly(clips: &[(ClipTimes, Vec<Note>)], step: i64) -> Vec<(u8, i64, i64)> {
        let mut heard = Vec::new();
        for (times, notes) in clips {
            let mut before = None;
            let mut place = times.start;
            while let Some(content) = times.content_at(place) {
                let edge = before != Some(content - step);
                // How long the content goes on without a jump.
                let mut end = content;
                while times.content_at(place + end - content) == Some(end) {
                    end += step;
                }
                for note in notes {
                    let left = note.end().min(end) - content;
                    let began_earlier = edge && note.start < content;
                    if note.start == content || began_earlier && left >= TICKS_PER_SIXTEENTH {
                        heard.push((note.pitch, place, left));
                    }
                }
                before = Some(content);
                place += step;
            }
        }
        heard.sort_unstable();
        heard
    }

    #[test]
    fn notes_are_cut_at_every_edge_of_a_clip() {
        const STEP: i64 = TICKS_PER_SIXTEENTH / 4;
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: i64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as i64
        };
        let (mut cut, mut heard) = (0, 0);
        for round in 0..400 {
            let mut song = Song::default();
            let (id, _) = song.tracks().next().unwrap();
            song.apply(Command::RemoveClip(first_clip(&song))).unwrap();
            let mut clips = Vec::new();
            let mut start = 0;
            for _ in 0..1 + below(3) {
                start += below(40) * STEP;
                let (loop_start, loop_length) = (below(30) * STEP, (4 + below(40)) * STEP);
                let times = ClipTimes {
                    start,
                    length: (4 + below(150)) * STEP,
                    offset: below((loop_start + loop_length) / STEP) * STEP,
                    loop_start,
                    loop_length,
                };
                start = times.end();
                let mut notes = Vec::new();
                for pitch in 60..64 {
                    let mut at = below(20) * STEP;
                    while at < 80 * STEP {
                        let length = (1 + below(30)) * STEP;
                        notes.push(Note {
                            pitch,
                            start: at,
                            length,
                            velocity: 100,
                        });
                        at += length + below(10) * STEP;
                    }
                }
                let ids = (song.new_note_id().number()..).map(NoteId::new);
                let clip = Clip::new(times).with_notes(ids.zip(notes.iter().copied()));
                let add = Command::AddClip(id, song.new_clip_id(), Box::new(clip));
                song.apply(add).unwrap();
                clips.push((times, notes));
            }
            let mut found: Vec<_> = track_notes(&song, id)
                .iter()
                .map(|note| (note.pitch, note.start, note.length))
                .collect();
            found.sort_unstable();
            let expected = slowly(&clips, STEP);
            assert_eq!(found, expected, "round {round}: {clips:?}");
            assert_eq!(check(&song, 48_000), Ok(()));
            heard += found.len();
            cut += clips
                .iter()
                .filter(|(times, _)| times.passes().count() > 1 || times.offset > 0)
                .count();
        }
        assert!(heard > 5_000 && cut > 300, "{heard} {cut}");
        assert!(track_notes(&Song::default(), TrackId::new(99)).is_empty());
    }

    #[test]
    fn every_track_is_played_and_exported() {
        let render = |song: &Song| {
            render_offline(song, &Sounds::default(), 0, synth, RATE, 256, 5_000).unwrap()
        };
        let alone = melody();
        let mut song = melody();
        let (track, clip) = (song.new_track_id(), song.new_clip_id());
        let new = Box::new(new_track(&song));
        song.apply(Command::AddTrack(track, 1, new)).unwrap();
        let note = Note {
            pitch: 60,
            start: 0,
            length: song.loop_length(),
            velocity: 100,
        };
        let add = Command::AddNote(clip, song.new_note_id(), note);
        song.apply(add).unwrap();
        let both = render(&song);
        assert!(both != render(&alone));
        // Before the loop ends, a file holds the same.
        let sound = render_to_end(&song, &Sounds::default(), synth, RATE, &mut |_| true);
        assert!(sound.unwrap().unwrap().0[..5_000] == both.0);
    }

    #[test]
    fn any_block_size_and_length_is_allowed() {
        let render = |block, frames| {
            let (left, right) =
                render_offline(&melody(), &Sounds::default(), 0, synth, RATE, block, frames)
                    .unwrap();
            assert_eq!((left.len(), right.len()), (frames, frames));
            left
        };
        assert!(render(1, 5_000).iter().any(|sample| *sample != 0.0));
        assert!(render(0, 5_000) == render(1, 5_000));
        // One block, however long.
        assert!(render(usize::MAX, 5_000) == render(5_000, 5_000));
        render(64, 0);
        render(0, 0);
    }

    /// Holds one level for ever.
    struct Drone;

    impl Device for Drone {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "drone".into(),
                name: "Drone".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(0.5);
            context.output.right.fill(-0.5);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    /// The sample where a song ends that starts at once.
    fn end(song: &Song) -> usize {
        let ticks = song.end() as f64;
        (ticks * song.tempo().samples_per_tick(RATE.into())).round() as usize
    }

    #[test]
    fn the_song_plays_once_and_then_rings_out() {
        let render = || {
            let carry_on = &mut |_| true;
            let sound = render_to_end(&melody(), &Sounds::default(), synth, RATE, carry_on);
            sound.unwrap().unwrap()
        };
        let (left, right) = render();
        let end = end(&melody());
        let (heard, _) =
            render_offline(&melody(), &Sounds::default(), 0, synth, RATE, 256, end).unwrap();
        assert!(left[..end] == heard);
        let ring = &left[end..];
        assert!(ring.iter().any(|s| s.abs() > 1e-4), "the end was cut off");
        assert!(
            ring.iter()
                .rev()
                .take(RATE as usize / 2 - 1)
                .all(|s| s.abs() < 1e-4)
        );
        assert_eq!(left.last(), Some(&0.0));
        assert!(render() == (left, right), "two exports differ");
    }

    #[test]
    fn a_render_can_start_before_the_first_clip() {
        let mut later = melody();
        let clip = ClipId::new(0);
        let times = later.clip(clip).unwrap().times();
        let start = 16 * TICKS_PER_SIXTEENTH;
        let moved = ClipTimes { start, ..times };
        let track = later.tracks().next().unwrap().0;
        later
            .apply(Command::ChangeClip(clip, track, moved))
            .unwrap();
        let sounds = Sounds::default();
        let whole = render_from_to_end(&later, &sounds, 0, synth, RATE, &mut |_| true);
        let (left, _) = whole.unwrap().unwrap();
        let first = render_to_end(&later, &sounds, synth, RATE, &mut |_| true);
        let (from_first, _) = first.unwrap().unwrap();
        let quiet = left.len() - from_first.len();
        assert!(quiet > RATE as usize, "the empty bar is left out");
        assert!(left[..quiet].iter().all(|sample| *sample == 0.0));
    }

    /// The pedal goes down and up, and both wheels move from start to end.
    fn moving_melody() -> Song {
        let mut song = melody();
        let clip = first_clip(&song);
        let range = 0..song.loop_length();
        let step = TICKS_PER_SIXTEENTH;
        let bend = (0..150).map(|i| (i * 4_300 + 7, (i * 109 - 8_192) as i16));
        let wheel = (0..60).map(|i| (i * 10_700 + 3, (i * 2 + 1) as i16));
        for (kind, moves) in [
            (
                MoveKind::Pedal,
                vec![(3 * step, 1), (15 * step, 0), (28 * step, 1)],
            ),
            (MoveKind::Bend, bend.collect()),
            (MoveKind::Wheel, wheel.collect()),
            (MoveKind::Pressure, vec![(5 * step, 90), (9 * step, 0)]),
            (MoveKind::Swell, vec![(2 * step, 9_000), (20 * step, 100)]),
        ] {
            song.apply(Command::SetMoves(clip, kind, range.clone(), moves))
                .unwrap();
        }
        // One note after the other moves in its own way.
        let ids: Vec<_> = song.notes().map(|(id, _)| id).collect();
        for (id, kind) in ids.into_iter().zip(NoteMoveKind::ALL.into_iter().cycle()) {
            let end = *kind.values().end() / 24;
            let low = (-end).max(*kind.values().start());
            let points = vec![(0, 0), (step, end), (2 * step + 7, low), (3 * step, 0)];
            song.apply(Command::SetNoteMoves(id, kind, points)).unwrap();
        }
        song
    }

    #[test]
    fn an_exported_song_moves_as_it_does_when_played() {
        let own =
            |_: TrackId, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
        let song = moving_melody();
        let end = end(&song);
        let sounds = Sounds::default();
        let file = render_to_end(&song, &sounds, own, RATE, &mut |_| true);
        let file = file.unwrap().unwrap().0;
        for block in [64, 256, 1_000] {
            let (left, _) = render_offline(&song, &sounds, 0, own, RATE, block, end).unwrap();
            assert!(file[..end] == left, "blocks of {block}");
        }
        // Each control changes the sound.
        for kind in MoveKind::ALL {
            let mut without = song.clone();
            let all = 0..song.loop_length();
            let clear = Command::SetMoves(first_clip(&song), kind, all, vec![]);
            without.apply(clear).unwrap();
            let (left, _) = render_offline(&without, &sounds, 0, own, RATE, 256, end).unwrap();
            assert!(file[..end] != left, "{kind:?} does nothing");
        }
        for kind in NoteMoveKind::ALL {
            let mut without = song.clone();
            for (id, _) in song.notes() {
                without
                    .apply(Command::SetNoteMoves(id, kind, vec![]))
                    .unwrap();
            }
            let (left, _) = render_offline(&without, &sounds, 0, own, RATE, 256, end).unwrap();
            assert!(file[..end] != left, "{kind:?} of notes does nothing");
        }
    }

    #[test]
    fn an_exported_song_swings_as_it_does_when_played() {
        let own =
            |_: TrackId, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
        let straight = moving_melody();
        let mut song = straight.clone();
        let swing = Swing {
            grid: GridSize::Eighth,
            late: 13_440,
        };
        song.apply(Command::SetSwing(swing)).unwrap();
        let end = end(&song);
        let sounds = Sounds::default();
        let export = |song: &Song| {
            let file = render_to_end(song, &sounds, own, RATE, &mut |_| true);
            file.unwrap().unwrap().0
        };
        let file = export(&song);
        let (left, _) = render_offline(&song, &sounds, 0, own, RATE, 256, end).unwrap();
        assert!(file[..end] == left);
        assert!(export(&straight)[..end] != left);
    }

    #[test]
    fn an_exported_song_has_the_notes_that_swing_plays_after_its_written_end() {
        let step = TICKS_PER_SIXTEENTH;
        let mut song = Song::default();
        let (track, clip) = (song.tracks().next().unwrap().0, first_clip(&song));
        let note = Note {
            pitch: 60,
            start: 5 * step / 2,
            length: step / 2,
            velocity: 100,
        };
        let swing = Swing {
            grid: GridSize::Eighth,
            late: 13_440,
        };
        for command in [
            Command::ChangeClip(clip, track, ClipTimes::new(0, 3 * step)),
            Command::AddNote(clip, song.new_note_id(), note),
            Command::SetSwing(swing),
        ] {
            song.apply(command).unwrap();
        }
        let heard = swing.heard(3 * step);
        assert!(swing.heard(note.start) >= song.end());
        let until = (heard as f64 * song.tempo().samples_per_tick(RATE.into())).round() as usize;
        let sounds = Sounds::default();
        let file = render_to_end(&song, &sounds, synth, RATE, &mut |_| true);
        let (left, _) = render_offline(&song, &sounds, 0, synth, RATE, 256, until).unwrap();
        assert!(left.iter().any(|sample| *sample != 0.0));
        assert!(file.unwrap().unwrap().0[..until] == left);
    }

    /// Writes down the pitch of each note that ends.
    struct Ends {
        ended: Arc<Mutex<Vec<u8>>>,
        pitches: HashMap<NoteKey, u8>,
    }

    impl Device for Ends {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Drone.descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            for event in context.events {
                match event.event {
                    DeviceEvent::NoteOn { key, pitch, .. } => {
                        self.pitches.insert(key, pitch);
                    }
                    DeviceEvent::NoteOff { key } => {
                        self.ended.lock().unwrap().push(self.pitches[&key]);
                    }
                    _ => {}
                }
            }
            context.output.left.fill(0.0);
            context.output.right.fill(0.0);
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
    fn notes_end_oldest_first_when_the_pedal_comes_up() {
        let mut song = Song::default();
        let clip = first_clip(&song);
        let step = TICKS_PER_SIXTEENTH;
        for (start, pitch) in [(0, 64), (1, 72), (2, 60), (3, 67)] {
            let note = Note {
                pitch,
                start: start * step,
                length: step,
                velocity: 100,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
        let press = vec![(0, 1), (6 * step, 0)];
        song.apply(Command::SetMoves(clip, MoveKind::Pedal, 0..8 * step, press))
            .unwrap();
        let ended = Arc::<Mutex<Vec<u8>>>::default();
        let to = ended.clone();
        let device = move |_: TrackId, _: &Track| {
            let (ended, pitches) = (to.clone(), HashMap::new());
            Box::new(Ends { ended, pitches }) as Box<dyn Device>
        };
        render_offline(&song, &Sounds::default(), 0, device, RATE, 256, 10_000).unwrap();
        assert_eq!(*ended.lock().unwrap(), [64, 72, 60, 67]);
    }

    /// Holds a level that is as high as its pitch wheel.
    struct Lean(f32);

    impl Device for Lean {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Drone.descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            for event in context.events {
                if let DeviceEvent::Bend { amount } = event.event {
                    self.0 = amount;
                }
            }
            context.output.left.fill(self.0);
            context.output.right.fill(self.0);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    #[test]
    fn a_new_instrument_starts_where_the_wheel_is() {
        let mut song = Song::default();
        let all = 0..song.loop_length();
        // It moves once, before the instrument changes.
        let up = Command::SetMoves(first_clip(&song), MoveKind::Bend, all, vec![(0, 8_191)]);
        song.apply(up).unwrap();
        let lean = |_: TrackId, _: &Track| Box::new(Lean(0.0)) as Box<dyn Device>;
        let sounds = Sounds::default();
        let mut playback = play(&song, &sounds, 0, lean, RATE, 64).unwrap();
        let mut level = |song: &Song| {
            let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
            for _ in 0..60 {
                playback.band.update(song, &sounds).unwrap();
                playback.engine.render(&mut left, &mut right);
                playback.band.collect_garbage();
            }
            left[63]
        };
        let before = level(&song);
        assert!(before > 0.1, "{before}");
        let track = song.tracks().next().unwrap().0;
        let instrument = Instrument {
            kind: "test.other".into(),
            sound: Sound::default(),
            zone: None,
            recorded: None,
        };
        let new = song.new_device_id();
        song.apply(Command::SetInstrument(track, new, Box::new(instrument)))
            .unwrap();
        assert_eq!(level(&song), before);
    }

    /// Between the echoes, it is quiet for longer than the end of a song may be.
    #[test]
    fn an_exported_song_keeps_its_last_echoes() {
        use fq_devices::echo;
        for (bpm, on) in [(20.0, true), (60.0, true), (60.0, false)] {
            let mut song = Song::default();
            let tempo = Tempo::new(bpm).unwrap();
            song.apply(Command::SetTempo(tempo)).unwrap();
            let length = song.loop_length();
            let note = Note {
                pitch: 60,
                start: length - TICKS_PER_SIXTEENTH,
                length: TICKS_PER_SIXTEENTH,
                velocity: 127,
            };
            let add = Command::AddNote(first_clip(&song), song.new_note_id(), note);
            song.apply(add).unwrap();
            let track = song.tracks().next().unwrap().0;
            let id = song.new_device_id();
            let effect = Box::new(Effect::new(echo::ID).with_on(on));
            song.apply(Command::AddEffect(Chain::Track(track), id, 0, effect))
                .unwrap();
            // The longest time, which is two beats, and no repeats after the first.
            for (control, value) in [(echo::TIME, 5.0), (echo::REPEATS, 0.0)] {
                let set = Command::SetControl(id, ControlId(control.0), Some(value));
                song.apply(set).unwrap();
            }
            let sound = render_to_end(&song, &Sounds::default(), synth, RATE, &mut |_| true);
            let (left, _) = sound.unwrap().unwrap();
            let seconds = (left.len() - end(&song)) as f64 / f64::from(RATE);
            // The echo ends two beats after the song, or there is none. Then comes half a
            // second of quiet, and none of the longer wait.
            let echo = if on { 2.0 * 60.0 / bpm } else { 0.0 };
            assert!(
                (echo + 0.4..echo + 0.7).contains(&seconds),
                "{bpm} {on}: {seconds}"
            );
        }
    }

    #[test]
    fn no_note_starts_after_the_end() {
        for bpm in [20.0, 173.0, 299.0, 300.0] {
            let mut song = Song::default();
            let tempo = Tempo::new(bpm).unwrap();
            song.apply(Command::SetTempo(tempo)).unwrap();
            let note = Note {
                pitch: 60,
                start: 0,
                length: TICKS_PER_SIXTEENTH,
                velocity: 127,
            };
            let add = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
            song.apply(add).unwrap();
            let sound = render_to_end(&song, &Sounds::default(), synth, RATE, &mut |_| true);
            let (left, right) = sound.unwrap().unwrap();
            let end = end(&song);
            assert!(left[..end].iter().any(|s| s.abs() > 0.01));
            assert!(left[end..].iter().chain(&right[end..]).all(|s| *s == 0.0));
            assert_eq!(left.len(), end + RATE as usize / 2, "{bpm}");
        }
    }

    #[test]
    fn a_sound_that_never_ends_is_faded_out() {
        let render = render_to_end(
            &melody(),
            &Sounds::default(),
            |_, _| Box::new(Drone),
            RATE,
            &mut |_| true,
        );
        let (left, right) = render.unwrap().unwrap();
        let rate = RATE as usize;
        assert_eq!(left.len(), end(&melody()) + 60 * rate);
        let fade = left.len() - rate;
        assert!(left[..fade].iter().all(|s| *s == 0.5));
        let steps = left[fade - 1..].windows(2).map(|pair| pair[0] - pair[1]);
        assert!(steps.into_iter().all(|by| (0.0..0.001).contains(&by)));
        assert_eq!((left.last(), right.last()), (Some(&0.0), Some(&0.0)));
    }

    #[test]
    fn rendering_can_be_stopped_at_any_time() {
        let mut shares = Vec::new();
        let mut render = |stop_at: usize| {
            shares.clear();
            let carry_on = &mut |share| {
                shares.push(share);
                shares.len() != stop_at
            };
            let sound =
                render_to_end(&melody(), &Sounds::default(), synth, RATE, carry_on).unwrap();
            (sound.map(|(left, _)| left.len()), shares.clone())
        };
        let (length, shares) = render(usize::MAX);
        assert!(shares.len() >= length.unwrap().div_ceil(4_096));
        assert!(shares.is_sorted() && shares[0] == 0.0 && *shares.last().unwrap() <= 1.0);
        for stop_at in [1, 2, shares.len() / 2, shares.len()] {
            let (sound, shares) = render(stop_at);
            assert_eq!((sound, shares.len()), (None, stop_at));
        }
    }

    #[test]
    fn rendering_to_the_end_refuses_a_rate_of_0() {
        let result = render_to_end(&melody(), &Sounds::default(), synth, 0, &mut |_| true);
        assert_eq!(result, Err(PatternError::BadTiming));
    }

    #[test]
    fn a_rate_of_0_is_refused() {
        let result = render_offline(&melody(), &Sounds::default(), 0, synth, 0, 64, 100);
        assert_eq!(result, Err(PatternError::BadTiming));
    }

    #[test]
    fn every_song_that_commands_can_make_can_be_played() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |limit: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % limit
        };
        let (mut accepted, mut refused, mut clashing) = (0, 0, 0);
        for _ in 0..200 {
            let mut song = Song::default();
            let length = song.loop_length();
            for _ in 0..200 {
                // Mostly sensible, but some reach past every edge.
                let start = match below(8) {
                    0 => 0,
                    1 => length - below(3) as i64,
                    2 => below(length as u64 * 2) as i64 - length / 2,
                    _ => below(33) as i64 * TICKS_PER_SIXTEENTH,
                };
                let note = Note {
                    pitch: match below(8) {
                        0 => below(256) as u8,
                        _ => 60 + below(4) as u8,
                    },
                    start,
                    length: match below(8) {
                        0 => below(3) as i64 - 1,
                        1 => length - start,
                        2 => i64::MAX,
                        _ => below(9) as i64 * TICKS_PER_SIXTEENTH,
                    },
                    velocity: below(140) as u8,
                };
                let ids: Vec<_> = song.notes().map(|(id, _)| id).collect();
                let some = ids.get(below(ids.len() as u64 + 1) as usize).copied();
                let some = some.unwrap_or(song.new_note_id());
                let tracks: Vec<_> = song.tracks().collect();
                let place = below(tracks.len() as u64) as usize;
                let (track, clip) = (tracks[place].0, tracks[place].1.clips().next().unwrap().0);
                let command = match below(12) {
                    0 => Command::RemoveNote(some),
                    11 => {
                        let grid = [GridSize::Eighth, GridSize::Sixteenth][below(2) as usize];
                        let late = below(grid.ticks() as u64 / 2 + 1) as i64;
                        Command::SetSwing(Swing { grid, late })
                    }
                    10 => {
                        let kind = MoveKind::ALL[below(3) as usize];
                        let (least, most) = kind.values().into_inner();
                        let values = (most as i64 - least as i64 + 1) as u64;
                        let from = below(length as u64) as i64;
                        // Some reach past the end of the clip.
                        let to = from + 1 + below(length as u64) as i64;
                        let moves = (0..below(6)).map(|_| {
                            let tick = from + below((to - from) as u64) as i64;
                            (tick, (least as i64 + below(values) as i64) as i16)
                        });
                        Command::SetMoves(clip, kind, from..to, moves.collect())
                    }
                    1 | 2 => Command::ChangeNote(some, note),
                    3 => {
                        let bpm = Tempo::MIN + below(281) as f64;
                        Command::SetTempo(Tempo::new(bpm).unwrap())
                    }
                    // Few enough that tracks have time to fill with notes.
                    4 => match below(12) {
                        0 => Command::RemoveTrack(track),
                        1..5 => Command::MoveTrack(track, below(4) as usize),
                        _ => {
                            let new = new_track(&song);
                            Command::AddTrack(song.new_track_id(), place, Box::new(new))
                        }
                    },
                    _ => Command::AddNote(clip, song.new_note_id(), note),
                };
                match song.apply(command) {
                    Ok(_) => accepted += 1,
                    Err(_) => refused += 1,
                }
                let rate = [8_000, 44_100, 48_000, 192_000][below(4) as usize];
                let result = check(&song, rate);
                assert!(result.is_ok(), "{result:?} for {song:?}");
            }
            // Notes of one pitch may overlap if they are in different tracks.
            let mut notes: Vec<_> = song.notes().map(|(_, note)| note).collect();
            notes.sort_by_key(|note| (note.pitch, note.start));
            let clash =
                |pair: &[Note]| pair[0].pitch == pair[1].pitch && pair[1].start < pair[0].end();
            clashing += usize::from(notes.windows(2).any(clash));
        }
        assert!(accepted > 5_000 && refused > 5_000, "{accepted} {refused}");
        assert!(clashing > 100, "{clashing}");
    }

    /// Otherwise the file would lack a track, and nobody would know.
    #[test]
    fn a_fault_never_goes_unnoticed_in_a_file() {
        /// Panics after this many blocks.
        struct Breaks(usize);
        impl Device for Breaks {
            fn descriptor(&self) -> std::sync::Arc<fq_engine::device::DeviceDescriptor> {
                Synth::new(48_000.0).0.descriptor()
            }
            fn prepare(&mut self, _: &fq_engine::device::ProcessConfig) {}
            fn process(&mut self, _: fq_engine::device::ProcessContext<'_>) {
                self.0 = self.0.checked_sub(1).expect("a deliberate fault");
            }
            fn reset(&mut self) {}
            fn latency_samples(&self) -> u32 {
                0
            }
            fn tail(&self) -> fq_engine::device::Tail {
                fq_engine::device::Tail::Samples(0)
            }
        }
        for blocks in [0, 3] {
            let make = move |_: TrackId, _: &Track| Box::new(Breaks(blocks)) as Box<dyn Device>;
            let offline = move || {
                render_offline(&melody(), &Sounds::default(), 0, make, 48_000, 256, 10_000).is_ok()
            };
            assert!(std::panic::catch_unwind(offline).is_err(), "{blocks}");
            let file = move || {
                render_to_end(&melody(), &Sounds::default(), make, 48_000, &mut |_| true).is_ok()
            };
            assert!(std::panic::catch_unwind(file).is_err(), "{blocks}");
        }
    }

    /// The keys that are down, and the movement that each control was last told of.
    type Down = HashMap<NoteKey, [Option<DeviceEvent>; NoteMoveKind::ALL.len()]>;

    /// Writes down which keys are down, and how they move. Silent.
    struct Follows(Arc<Mutex<Down>>);

    impl Device for Follows {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Drone.descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut down = self.0.lock().unwrap();
            for event in context.events {
                match event.event {
                    DeviceEvent::NoteOn { key, .. } => {
                        assert_eq!(down.insert(key, [None; NoteMoveKind::ALL.len()]), None);
                    }
                    DeviceEvent::NoteOff { key } => {
                        down.remove(&key).expect("each ends once");
                    }
                    DeviceEvent::MoveNote { key, control, .. } => {
                        let of_key = down.get_mut(&key).expect("only keys that are down move");
                        of_key[control as usize] = Some(event.event);
                    }
                    _ => {}
                }
            }
            context.output.left.fill(0.0);
            context.output.right.fill(0.0);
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
    fn nothing_sticks_while_movements_change_10_000_times() {
        let mut song = melody();
        let down = Arc::<Mutex<Down>>::default();
        let to = down.clone();
        let device = move |_: TrackId, _: &Track| Box::new(Follows(to.clone())) as Box<dyn Device>;
        let sounds = Sounds::default();
        let mut playback = play(&song, &sounds, 0, device, RATE, 64).unwrap();
        let ids: Vec<_> = song.notes().map(|(id, _)| id).collect();
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as usize
        };
        let mut render = |song: &Song| {
            assert!(playback.band.update(song, &sounds).unwrap());
            let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
            playback.engine.render(&mut left, &mut right);
            assert_eq!(playback.band.fault(), None);
        };
        let (mut moved, mut sounded) = (0, 0);
        for _ in 0..10_000 {
            let kind = NoteMoveKind::ALL[below(4)];
            let end = *kind.values().end() as usize;
            let low = i64::from(*kind.values().start());
            let mut tick = 0;
            let points = (0..below(5)).map(|_| {
                tick += 1 + below(TICKS_PER_SIXTEENTH as usize * 2) as i64;
                (
                    tick,
                    (below(2 * end + 1) as i64 - end as i64).max(low) as i16,
                )
            });
            let points = points.collect();
            let id = ids[below(ids.len())];
            song.apply(Command::SetNoteMoves(id, kind, points)).unwrap();
            render(&song);
            let down = down.lock().unwrap();
            sounded += down.len();
            moved += (down.values().flatten().flatten()).count();
        }
        assert!(moved > 10_000 && sounded > 10_000, "{moved} {sounded}");
        // Without movements, every note that is down goes back to rest.
        for id in ids {
            for kind in NoteMoveKind::ALL {
                let clear = Command::SetNoteMoves(id, kind, vec![]);
                song.apply(clear).unwrap();
            }
        }
        render(&song);
        for event in down.lock().unwrap().values().flatten().flatten() {
            let is_at_rest = |event: &DeviceEvent| {
                let DeviceEvent::MoveNote { to, samples, .. } = event else {
                    return false;
                };
                (*to, *samples) == (0.0, 0.0)
            };
            assert!(is_at_rest(event), "{event:?}");
        }
        playback.band.stop();
        assert!(playback.band.update(&song, &sounds).unwrap());
        playback.engine.render(&mut [0.0; 64], &mut [0.0; 64]);
        assert_eq!(down.lock().unwrap().len(), 0);
    }

    fn whole(song: &Song) -> Sides {
        let sound = render_to_end(song, &Sounds::default(), synth, RATE, &mut |_| true);
        sound.unwrap().unwrap()
    }

    fn part(song: &Song, from: i64, to: i64, ring_out: bool) -> Sides {
        let stretch = Stretch { from, to, ring_out };
        let sound = render_stretch(song, &Sounds::default(), synth, RATE, stretch, &mut |_| {
            true
        });
        sound.unwrap().unwrap()
    }

    const BAR: i64 = 16 * TICKS_PER_SIXTEENTH;

    #[test]
    fn a_stretch_without_a_tail_lasts_exactly_its_bars() {
        let mut song = melody();
        song.apply(Command::SetTempo(Tempo::new(120.0).unwrap()))
            .unwrap();
        let stretch = Stretch {
            from: 0,
            to: 8 * BAR,
            ring_out: false,
        };
        let sound = render_stretch(
            &song,
            &Sounds::default(),
            synth,
            48_000,
            stretch,
            &mut |_| true,
        );
        let (left, right) = sound.unwrap().unwrap();
        assert_eq!((left.len(), right.len()), (768_000, 768_000));
    }

    #[test]
    fn a_stretch_sounds_as_the_song_does_there() {
        let song = melody();
        let (all, _) = whole(&song);
        // From the middle of a note, so that it began before the stretch.
        let (from, to) = (BAR / 32, BAR);
        let samples = |ticks: i64| {
            (ticks as f64 * song.tempo().samples_per_tick(RATE.into())).round() as usize
        };
        let (left, _) = part(&song, from, to, false);
        assert_eq!(left.len(), samples(to - from));
        let fade = RATE as usize / 200;
        let same = left.len() - fade;
        assert!(left[..same] == all[samples(from)..samples(from) + same]);
        assert!(left.iter().any(|s| s.abs() > 0.01));
    }

    #[test]
    fn a_cut_stretch_ends_without_a_click() {
        let stretch = Stretch {
            from: 0,
            to: BAR,
            ring_out: false,
        };
        let sound = render_stretch(
            &melody(),
            &Sounds::default(),
            |_, _| Box::new(Drone),
            RATE,
            stretch,
            &mut |_| true,
        );
        let (left, right) = sound.unwrap().unwrap();
        let fade = left.len() - RATE as usize / 200;
        assert!(left[..fade].iter().all(|s| *s == 0.5));
        assert_eq!((left.last(), right.last()), (Some(&0.0), Some(&0.0)));
    }

    #[test]
    fn a_stretch_can_ring_out_and_no_note_starts_after_it() {
        let song = melody();
        let (cut, _) = part(&song, 0, BAR / 2, false);
        let (rung, _) = part(&song, 0, BAR / 2, true);
        assert!(rung.len() > cut.len());
        let end = rung.len() - RATE as usize / 2;
        assert!(rung[end..].iter().all(|s| s.abs() < FADED));
    }

    #[test]
    fn a_stretch_before_and_after_the_clips_is_silent() {
        let song = melody();
        let after = song.end();
        let (left, right) = part(&song, after + BAR, after + 2 * BAR, false);
        assert!(left.iter().chain(&right).all(|s| *s == 0.0));
        assert!(!left.is_empty());
    }
}
