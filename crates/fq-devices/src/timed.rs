//! What the effects that keep time with the song share: note lengths, a place in a turn of
//! movement, and going through a block with the time and the notes.

use fq_engine::device::{DeviceEvent, ProcessContext, TimedEvent, Transport};

use crate::effect::{Controls, copy};

/// The note lengths that movement can take, from short to long, and how many beats each
/// lasts. A bar is four beats.
pub(crate) const LENGTHS: [(&str, f64); 17] = [
    ("1/32", 0.125),
    ("1/16 triplet", 1.0 / 6.0),
    ("1/16", 0.25),
    ("1/8 triplet", 1.0 / 3.0),
    ("1/16 dotted", 0.375),
    ("1/8", 0.5),
    ("1/4 triplet", 2.0 / 3.0),
    ("1/8 dotted", 0.75),
    ("1/4", 1.0),
    ("5/16", 1.25),
    ("1/4 dotted", 1.5),
    ("7/16", 1.75),
    ("1/2", 2.0),
    ("1/2 dotted", 3.0),
    ("1 bar", 4.0),
    ("2 bars", 8.0),
    ("4 bars", 16.0),
];

/// What a "Time" list has: no note length, and then each of them.
pub(crate) fn time_names() -> Vec<std::borrow::Cow<'static, str>> {
    let lengths = LENGTHS.iter().map(|(name, _)| *name);
    std::iter::once("Free")
        .chain(lengths)
        .map(Into::into)
        .collect()
}

/// The choice of [`time_names`] that is this length.
pub(crate) const fn time_of(place: usize) -> f32 {
    (place + 1) as f32
}

/// How long the chosen "Time" is in beats, or `None` if it is free.
pub(crate) fn beats(time: f32) -> Option<f64> {
    let place = (time as usize).checked_sub(1)?;
    LENGTHS.get(place).map(|(_, beats)| *beats)
}

/// Keeps the place in the song, sample by sample.
#[derive(Clone, Copy)]
pub(crate) struct SongClock {
    rate: f64,
    bpm: f64,
    playing: bool,
    /// Samples from the start of the song at this tempo.
    samples: f64,
}

impl SongClock {
    pub(crate) fn new(rate: f64) -> Self {
        Self {
            rate,
            bpm: 120.0,
            playing: false,
            samples: 0.0,
        }
    }

    /// Takes the time at the next sample.
    pub(crate) fn begin(&mut self, transport: Transport) {
        if transport.bpm.is_finite() {
            self.bpm = transport.bpm.clamp(20.0, 300.0);
        }
        self.playing = transport.playing && transport.position.is_finite();
        if self.playing {
            let samples = transport.position * 60.0 / self.bpm * self.rate;
            // A whole sample, if it is one apart from rounding, so that no block size
            // changes the sound.
            let whole = samples.round();
            self.samples = if (samples - whole).abs() < 1e-3 {
                whole
            } else {
                samples
            };
        }
    }

    pub(crate) fn beats_per_second(&self) -> f64 {
        self.bpm / 60.0
    }

    /// Moves a place in a turn, from 0 up to 1, on by one sample, and returns where it is
    /// for this one. While the song plays, it comes from the place in the song, so it is
    /// the same after a jump and on every export. A turn lasts `length` beats, or there are
    /// `hertz` turns in a second.
    pub(crate) fn turn(
        &self,
        phase: &mut f64,
        length: Option<f64>,
        hertz: f64,
        later: usize,
    ) -> f64 {
        let per_second = length.map_or(hertz, |beats| self.bpm / 60.0 / beats);
        if self.playing {
            let seconds = (self.samples + later as f64) / self.rate;
            let turns = match length {
                Some(beats) => seconds * self.bpm / 60.0 / beats,
                None => seconds * hertz,
            };
            // A hair more, so that rounding never puts a turn one sample late.
            let now = (turns + 1e-9).rem_euclid(1.0);
            *phase = (now + per_second / self.rate).rem_euclid(1.0);
            now
        } else {
            let now = *phase;
            *phase = (now + per_second / self.rate).rem_euclid(1.0);
            now
        }
    }

    /// Moves on, after this many samples have been worked out.
    pub(crate) fn pass(&mut self, samples: usize) {
        if self.playing {
            self.samples += samples as f64;
        }
    }
}

/// A sine wave at this many turns, close enough for a movement and several times quicker.
/// It is within 0.1% of the true one.
pub(crate) fn sine(turns: f64) -> f64 {
    // From -0.5 up to 0.5.
    let x = turns - (turns + 0.5).floor();
    let rough = 8.0 * x - 16.0 * x * x.abs();
    rough + 0.225 * (rough * rough.abs() - rough)
}

/// An effect that keeps time.
pub(crate) trait Timed<const N: usize> {
    fn begin(&mut self, transport: Transport);
    fn follow(&mut self, values: [f32; N]);
    /// A note of the track starts. Only effects that follow notes hear of them.
    fn note(&mut self, _pitch: u8) {}
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);
}

/// Copies the input to the output, and goes through the block in order, so that each control
/// changes, and each note starts, on its exact sample.
pub(crate) fn process<const N: usize>(
    controls: &mut Controls<N>,
    sound: &mut Option<impl Timed<N>>,
    context: ProcessContext<'_>,
) {
    let (left, right) = (context.output.left, context.output.right);
    let input = context.inputs.first();
    copy(input.map_or(&[], |input| input.left), left);
    copy(input.map_or(&[], |input| input.right), right);
    let frames = left.len().min(right.len());
    if let Some(sound) = sound {
        sound.begin(context.transport);
    }
    let mut done = 0;
    // The frame of the last note, and its pitch: the lowest of a chord counts.
    let mut last_note: Option<(usize, u8)> = None;
    for TimedEvent { frame, event } in context.events {
        let frame = (*frame).clamp(done, frames);
        if let Some(sound) = sound {
            sound.render(&mut left[done..frame], &mut right[done..frame]);
        }
        done = frame;
        match *event {
            DeviceEvent::SetParameter { id, value } => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
            DeviceEvent::NoteOn {
                pitch, velocity, ..
            } if velocity > 0 => {
                if last_note.is_some_and(|(at, low)| at == frame && low <= pitch) {
                    continue;
                }
                last_note = Some((frame, pitch));
                if let Some(sound) = sound {
                    sound.note(pitch);
                }
            }
            _ => {}
        }
    }
    if let Some(sound) = sound {
        sound.render(&mut left[done..frames], &mut right[done..frames]);
    }
}
