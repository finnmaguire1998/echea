//! Works out a swell: what a note, or the start of a piece of sound, sounds like in a large
//! room, played backwards, so that it rises out of nothing into where that starts.
//!
//! It changes no song. The same song and choice always give the same samples.

use fq_compiler::{Sounds, render_offline, track_notes};
use fq_devices::reverb;
use fq_model::{
    Chain, Clip, ClipId, ClipTimes, Command, ControlId, Effect, Note, Song, Sound, SoundClip,
    SoundTimes, TrackId,
};
use fq_time::TICKS_PER_SIXTEENTH;

use crate::sound::instrument;

/// The file that a swell becomes has this many samples in a second, as an export does.
pub const SAMPLE_RATE: u32 = 48_000;
/// Its loudest sample, which leaves room beside the note that it leads into.
const PEAK: f32 = 0.5;
/// It fades in and out, in samples, so that neither end clicks.
const FADE_IN: usize = 480;
const FADE_OUT: usize = 144;
/// The room is quieter than this before it answers.
const QUIET: f32 = 1e-5;

/// A swell that is ready to be put in the song.
pub struct Swell {
    /// Where it starts, and where the note is that it leads into, both in ticks.
    pub start: i64,
    pub onset: i64,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

/// Why there is no swell, in words for the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    NoNotes,
    NoRoom,
    Silent,
}

impl Why {
    pub fn words(self) -> &'static str {
        match self {
            Self::NoNotes => "This clip has no notes to lead into.",
            Self::NoRoom => "There is no room before the first note for a swell this long.",
            Self::Silent => "The first note makes no sound, so there is nothing to swell.",
        }
    }
}

/// A swell of this many ticks into the start of the clip: its first notes, or the start of its
/// sound.
pub fn render(song: &Song, sounds: &Sounds, clip: ClipId, length: i64) -> Result<Swell, Why> {
    let track = song.track_of(clip).ok_or(Why::NoNotes)?;
    let (onset, source) = source(song, track, clip)?;
    let start = onset - length;
    if start < 0 {
        return Err(Why::NoRoom);
    }
    let per_tick = song.tempo().samples_per_tick(SAMPLE_RATE.into());
    // Rounded as the players round, so that it ends on the sample where the note starts.
    let sample = |tick: i64| (tick as f64 * per_tick).round() as usize;
    let samples = sample(onset) - sample(start);
    // A second more, because the room takes a while to answer.
    let frames = samples + SAMPLE_RATE as usize;
    let rendered = render_offline(&source, sounds, 0, instrument, SAMPLE_RATE, 256, frames);
    let (left, right) = rendered.map_err(|_| Why::Silent)?;
    let answers = |i: &usize| left[*i].abs() > QUIET || right[*i].abs() > QUIET;
    let first = (0..frames).find(answers).ok_or(Why::Silent)?;
    let backwards = |side: &[f32]| {
        let mut part: Vec<f32> = side[first..].iter().copied().take(samples).collect();
        part.resize(samples, 0.0);
        part.reverse();
        part
    };
    let (mut left, mut right) = (backwards(&left), backwards(&right));
    let loudest = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    if loudest <= QUIET {
        return Err(Why::Silent);
    }
    for side in [&mut left, &mut right] {
        let count = side.len();
        for (i, sample) in side.iter_mut().enumerate() {
            let rise = (i as f32 / FADE_IN as f32).min(1.0);
            let fall = ((count - 1 - i) as f32 / FADE_OUT as f32).min(1.0);
            *sample *= PEAK / loudest * rise.min(fall);
        }
    }
    Ok(Swell {
        start,
        onset,
        left,
        right,
    })
}

/// Where the first note of the clip is heard, and a song that plays only that note, from
/// tick 0, into a large room with nothing else.
fn source(song: &Song, track: TrackId, clip: ClipId) -> Result<(i64, Song), Why> {
    let mut temp = song.clone();
    let apply = |temp: &mut Song, command| temp.apply(command).map(|_| ()).ok();
    let mut info = song.track(track).ok_or(Why::NoNotes)?.info().clone();
    // The new track gets the volume and the pan.
    (info.volume_db, info.pan, info.muted) = (0.0, 0.0, false);
    for (other, _) in song.tracks().filter(|(other, _)| *other != track) {
        apply(&mut temp, Command::RemoveTrack(other));
    }
    let on = song.track(track).ok_or(Why::NoNotes)?;
    let removed = on.clips().map(|(id, _)| id);
    for id in removed.chain(on.sound_clips().map(|(id, _)| id)) {
        apply(&mut temp, Command::RemoveClip(id));
    }
    let onset;
    let new = temp.new_clip_id();
    if let Some(piece) = song.sound_clip(clip) {
        onset = piece.times.start;
        // Its first second, or less.
        let length = piece.times.length.min(piece.sound.sample_rate.into());
        let times = SoundTimes {
            start: 0,
            length,
            ..piece.times
        };
        let sound = piece.sound.clone();
        let first = Box::new(SoundClip { sound, times });
        apply(&mut temp, Command::AddSoundClip(track, new, first));
    } else {
        let place = song.clip(clip).ok_or(Why::NoNotes)?.times();
        let swing = song.swing();
        let within = swing.heard(place.start)..swing.heard(place.end());
        let notes = track_notes(song, track);
        let notes = notes.iter().filter(|note| within.contains(&note.start));
        onset = notes
            .clone()
            .map(|note| note.start)
            .min()
            .ok_or(Why::NoNotes)?;
        let first: Vec<_> = notes.filter(|note| note.start == onset).collect();
        let longest = first.iter().map(|note| note.length).max().unwrap_or(0);
        let times = ClipTimes::new(0, longest.max(TICKS_PER_SIXTEENTH));
        let empty = Box::new(Clip::new(times));
        apply(&mut temp, Command::AddClip(track, new, empty));
        for note in first {
            let note = Note {
                pitch: note.pitch,
                velocity: note.velocity,
                start: 0,
                length: note.length,
            };
            let id = temp.new_note_id();
            apply(&mut temp, Command::AddNote(new, id, note));
        }
    }
    let straight = fq_model::Swing::STRAIGHT;
    apply(&mut temp, Command::SetSwing(straight));
    let mut around = temp.loop_range();
    around.on = false;
    apply(&mut temp, Command::SetLoop(around));
    apply(&mut temp, Command::SetMainVolume(0.0));
    apply(&mut temp, Command::ChangeTrack(track, info));
    let mut room = Sound::default();
    for (control, value) in [
        (reverb::SIZE, 60.0),
        (reverb::LENGTH, 4.0),
        (reverb::WAIT, 0.0),
        // Only the room is left.
        (reverb::AMOUNT, 100.0),
    ] {
        let _ = room.set_control(ControlId(control.0), Some(value));
    }
    let effect = Box::new(Effect::new(reverb::ID).with_sound(room));
    let id = temp.new_device_id();
    let add = Command::AddEffect(Chain::Track(track), id, usize::MAX, effect);
    apply(&mut temp, add).ok_or(Why::Silent)?;
    Ok((onset, temp))
}

#[cfg(test)]
mod tests {
    use fq_model::Track;
    use fq_time::{TICKS_PER_QUARTER as BEAT, Tempo, bar_start};

    use super::*;

    /// A synth track with one clip from bar 3, whose first note is a beat into it.
    fn song(bpm: f64) -> (Song, ClipId) {
        let mut song = Song::default();
        let tempo = Tempo::new(bpm).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
        let track = TrackId::new(0);
        let old: Vec<_> = song
            .track(track)
            .unwrap()
            .clips()
            .map(|(id, _)| id)
            .collect();
        for id in old {
            song.apply(Command::RemoveClip(id)).unwrap();
        }
        let clip = song.new_clip_id();
        let times = ClipTimes::new(bar_start(2), bar_start(1));
        let add = Command::AddClip(track, clip, Box::new(Clip::new(times)));
        song.apply(add).unwrap();
        for (pitch, start) in [(60, BEAT), (64, BEAT), (67, 2 * BEAT)] {
            let note = Note {
                pitch,
                velocity: 100,
                start,
                length: BEAT,
            };
            let id = song.new_note_id();
            song.apply(Command::AddNote(clip, id, note)).unwrap();
        }
        (song, clip)
    }

    #[test]
    fn it_ends_on_the_first_sample_of_the_note_at_every_tempo() {
        for bpm in [60.0, 97.3, 120.0, 133.7, 240.0] {
            let (song, clip) = song(bpm);
            let swell = render(&song, &Sounds::default(), clip, bar_start(1) / 4).unwrap();
            let onset = bar_start(2) + BEAT;
            assert_eq!((swell.start, swell.onset), (onset - BEAT, onset));
            let per_tick = song.tempo().samples_per_tick(SAMPLE_RATE.into());
            let sample = |tick: i64| (tick as f64 * per_tick).round() as usize;
            assert_eq!(
                sample(swell.start) + swell.left.len(),
                sample(onset),
                "{bpm}"
            );
            assert_eq!(swell.left.len(), swell.right.len());
        }
    }

    #[test]
    fn neither_end_clicks_and_it_rises() {
        let (song, clip) = song(120.0);
        let swell = render(&song, &Sounds::default(), clip, bar_start(1)).unwrap();
        for side in [&swell.left, &swell.right] {
            assert_eq!((side[0], side[side.len() - 1]), (0.0, 0.0));
        }
        let loud = |part: &[f32]| part.iter().fold(0.0_f32, |a, s| a.max(s.abs()));
        let quarter = swell.left.len() / 4;
        assert!(loud(&swell.left[3 * quarter..]) > 2.0 * loud(&swell.left[..quarter]));
        let both = loud(&swell.left).max(loud(&swell.right));
        assert!(both <= PEAK && both > PEAK * 0.9, "{both}");
    }

    #[test]
    fn the_same_choice_always_gives_the_same_sound() {
        let (song, clip) = song(111.0);
        let one = render(&song, &Sounds::default(), clip, bar_start(1) / 2).unwrap();
        let two = render(&song, &Sounds::default(), clip, bar_start(1) / 2).unwrap();
        assert!(one.left == two.left && one.right == two.right);
    }

    #[test]
    fn without_room_before_the_note_or_without_notes_it_says_so() {
        let (mut song, clip) = song(120.0);
        let none = render(&song, &Sounds::default(), clip, bar_start(3));
        assert_eq!(none.err(), Some(Why::NoRoom));
        let empty = song.new_clip_id();
        let times = ClipTimes::new(bar_start(8), bar_start(1));
        let add = Command::AddClip(TrackId::new(0), empty, Box::new(Clip::new(times)));
        song.apply(add).unwrap();
        let none = render(&song, &Sounds::default(), empty, bar_start(1));
        assert_eq!(none.err(), Some(Why::NoNotes));
        assert!(
            song.track(TrackId::new(0))
                .is_some_and(|t| t.kind() == Track::SYNTH)
        );
    }
}
