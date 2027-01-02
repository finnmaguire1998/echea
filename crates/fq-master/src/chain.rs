//! The four effects that a song goes through.

use std::sync::Arc;

use fq_devices::{compressor, create, equaliser, limiter};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, ParameterId, ProcessConfig, ProcessContext, TimedEvent,
    Transport,
};
use fq_engine::meter::Readings;
use fq_engine::plan::{Stereo, StereoMut};

use crate::release::{COMPRESSOR, EQUALISER, LIMITER, Song};

/// How long the trim takes to reach a new value, as the controls of the effects do.
const GLIDE_SECONDS: f32 = 0.02;

/// The four effects, ready to play. Live sound and an export both use this.
///
/// The sound goes through the equaliser, the compressor, Utility and the limiter. An effect
/// that is off is not there, so the chain has to be made again to turn one on or off.
pub struct Chain {
    /// The effects that are on, each in its place.
    effects: [Option<Box<dyn Device>>; LIMITER + 1],
    points: Points,
    /// How many times louder the sound gets just before the limiter.
    trim: Smoother,
    trim_to: f32,
    /// What goes into an effect, while its output takes the place of the sound.
    input: [Box<[f32]>; 2],
    /// The effects send no notes, so this has no room.
    sent: EventBuffer,
}

impl Chain {
    /// Takes the trim and the limiter's Louder from [`Finished`](crate::Finished), and not
    /// from the song. It goes through the sound in parts of at most `most_frames`. Not for the
    /// audio thread.
    ///
    /// # Panics
    ///
    /// If the sample rate is 0.
    pub fn new(song: &Song, trim_db: f32, louder_db: f32, rate: u32, most_frames: usize) -> Self {
        let most_frames = most_frames.max(1);
        let trim_to = times(trim_db).unwrap_or(1.0);
        let mut chain = Self {
            effects: std::array::from_fn(|place| create(&song.effect(place)?.kind)),
            points: Points::default(),
            trim: Smoother::new(rate as f32, GLIDE_SECONDS, trim_to),
            trim_to,
            input: [(); 2].map(|()| vec![0.0; most_frames].into()),
            sent: EventBuffer::new(0),
        };
        for effect in chain.effects.iter_mut().flatten() {
            effect.prepare(&ProcessConfig {
                sample_rate: rate.into(),
                max_frames: most_frames,
            });
        }
        // Nothing has played yet, so these count at once.
        for (place, effect) in song.effects.iter().enumerate() {
            for (&control, &value) in &effect.values {
                if !is_only_for_listening(place, control) {
                    chain.set(place, control, value);
                }
            }
        }
        chain.set(LIMITER, limiter::LOUDER.0, louder_db);
        chain
    }

    /// Changes the sound where it is. What comes out does not depend on how long the blocks
    /// are. If one side is longer, the rest of it stays as it was. Real-time safe.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.shape(left, right);
        self.limit(left, right);
    }

    /// Everything before the trim.
    pub(crate) fn shape(&mut self, left: &mut [f32], right: &mut [f32]) {
        for place in 0..LIMITER {
            self.run(place, left, right);
        }
    }

    /// The trim and the limiter.
    pub(crate) fn limit(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.trim.is_moving() || self.trim_to != 1.0 {
            for (left, right) in left.iter_mut().zip(&mut *right) {
                let trim = self.trim.next_sample();
                *left *= trim;
                *right *= trim;
            }
        }
        self.run(LIMITER, left, right);
    }

    fn run(&mut self, place: usize, left: &mut [f32], right: &mut [f32]) {
        let Some(effect) = &mut self.effects[place] else {
            return;
        };
        let [input_left, input_right] = &mut self.input;
        let most = input_left.len();
        for (left, right) in left.chunks_mut(most).zip(right.chunks_mut(most)) {
            // Neither is longer than the room for it, so these cannot panic.
            let frames = left.len().min(right.len());
            let (left, right) = (&mut left[..frames], &mut right[..frames]);
            let (input_left, input_right) = (&mut input_left[..frames], &mut input_right[..frames]);
            input_left.copy_from_slice(left);
            input_right.copy_from_slice(right);
            let input = Stereo {
                left: input_left,
                right: input_right,
            };
            process(
                effect,
                input,
                StereoMut { left, right },
                &[],
                &mut self.sent,
            );
        }
    }

    /// Turns a control of the effect in this place, by its permanent number. It glides there
    /// without a click. Ignores an effect that is off, and a control or value that the effect
    /// does not have. Real-time safe.
    pub fn set(&mut self, effect: usize, control: u32, value: f32) {
        let Some(Some(device)) = self.effects.get_mut(effect) else {
            return;
        };
        let mut send = |id, value| {
            let event = TimedEvent {
                frame: 0,
                event: DeviceEvent::SetParameter { id, value },
            };
            // Events apply even if there is no sound.
            let input = Stereo {
                left: &[],
                right: &[],
            };
            let output = StereoMut {
                left: &mut [],
                right: &mut [],
            };
            process(device, input, output, &[event], &mut self.sent);
        };
        if effect == EQUALISER {
            self.points.set(ParameterId(control), value, send);
        } else {
            send(ParameterId(control), value);
        }
    }

    /// Changes how much louder or quieter the sound gets just before the limiter, without a
    /// click. Ignores one that is not finite. Real-time safe.
    pub fn set_trim(&mut self, trim_db: f32) {
        if let Some(trim) = times(trim_db) {
            self.trim_to = trim;
            self.trim.set_target(trim);
        }
    }

    /// Forgets the sound so far, for when it goes on from another place. Every control stays
    /// where it is. Real-time safe.
    pub fn reset(&mut self) {
        for effect in self.effects.iter_mut().flatten() {
            effect.reset();
        }
        self.trim.jump(self.trim_to);
    }

    /// Where the effect in this place reports what it does, if it does. Not for the audio
    /// thread.
    pub fn readings(&self, effect: usize) -> Option<Arc<Readings>> {
        self.effects.get(effect)?.as_ref()?.readings()
    }

    /// How many samples late the sound comes out. It never changes.
    pub fn latency_samples(&self) -> usize {
        self.latency_before_limiter() + latency(&self.effects[LIMITER..])
    }

    pub(crate) fn latency_before_limiter(&self) -> usize {
        latency(&self.effects[..LIMITER])
    }

    /// Whether the limiter is on.
    pub(crate) fn has_limiter(&self) -> bool {
        self.effects[LIMITER].is_some()
    }
}

fn latency(effects: &[Option<Box<dyn Device>>]) -> usize {
    let effects = effects.iter().flatten();
    effects
        .map(|effect| effect.latency_samples() as usize)
        .sum()
}

fn process(
    effect: &mut Box<dyn Device>,
    input: Stereo<'_>,
    output: StereoMut<'_>,
    events: &[TimedEvent],
    sent: &mut EventBuffer,
) {
    effect.process(ProcessContext {
        inputs: &[input],
        output,
        events,
        sent,
        // None of the four follows the beat.
        transport: Transport {
            playing: false,
            bpm: 120.0,
            position: 0.0,
        },
    });
}

/// Whether the control only plays a part of the sound for people to hear. A finished song
/// never has that, whatever its file says.
fn is_only_for_listening(place: usize, control: u32) -> bool {
    match place {
        EQUALISER => control == equaliser::LISTEN.0,
        COMPRESSOR => control == compressor::LISTEN.0,
        _ => false,
    }
}

/// How many times louder this is, or `None` if it is not finite. Exactly 1 for 0 dB.
fn times(db: f32) -> Option<f32> {
    let times = 10_f32.powf(db / 20.0);
    (db.is_finite() && times.is_finite()).then_some(times)
}

/// Leaves out the points of the equaliser that are at 0 dB. They would change nothing that
/// can be heard, but take time, and could change the last bit of a sample.
#[derive(Default)]
struct Points {
    points: [Point; equaliser::POINTS],
    /// The number of the point that is heard alone, from 1, or 0.
    listen: usize,
}

#[derive(Clone, Copy, Default)]
struct Point {
    on: bool,
    /// Its place in the list of types.
    shape: f32,
    gain_db: f32,
    /// What the equaliser was last told about `on`.
    sent: bool,
}

impl Points {
    /// Sends the control on, unless it turns a point on that changes nothing. Also sends which
    /// points come and go because of it. The equaliser fades those.
    fn set(&mut self, id: ParameterId, value: f32, mut send: impl FnMut(ParameterId, f32)) {
        if !value.is_finite() {
            return;
        }
        let mut is_on = false;
        if id == equaliser::LISTEN {
            self.listen = value.round() as usize;
        }
        for (place, point) in self.points.iter_mut().enumerate() {
            if id == equaliser::on(place) {
                point.on = value >= 0.5;
                is_on = true;
            } else if id == equaliser::shape(place) {
                point.shape = value.round();
            } else if id == equaliser::gain(place) {
                point.gain_db = value;
            }
        }
        // First, so that a point that comes is right from its first sample.
        if !is_on {
            send(id, value);
        }
        for (place, point) in self.points.iter_mut().enumerate() {
            let on = point.on && (!point.is_flat() || self.listen == place + 1);
            if on != point.sent {
                point.sent = on;
                send(equaliser::on(place), f32::from(on));
            }
        }
    }
}

impl Point {
    /// A Bell, Low shelf or High shelf at 0 dB. The other types have no gain.
    fn is_flat(self) -> bool {
        self.shape <= 2.0 && self.gain_db == 0.0
    }
}
