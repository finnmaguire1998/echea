//! The sound of the metronome.

use std::f64::consts::TAU;
use std::mem;
use std::sync::Arc;

use fq_engine::device::{
    Device, DeviceDescriptor, DeviceEvent, DeviceKind, ProcessConfig, ProcessContext, Tail,
};
use fq_engine::plan::StereoMut;

/// The lowest pitch that clicks. See [`pitch`].
const FIRST: u8 = 64;
/// How many kinds of click there are for each division of the beat.
const KINDS: u8 = 4;
/// The most parts that a beat is divided into.
pub const MOST_PARTS: u8 = 4;

/// What a click stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A strong beat, which is higher.
    Strong,
    /// Any other beat.
    Ordinary,
    /// A beat that makes no sound.
    Silent,
    /// Between two beats, and quieter.
    Between,
}

/// The pitch of a click, where a beat is divided into `parts`, from 1 to [`MOST_PARTS`]. Every
/// beat says how many, and clicks between beats are only heard if they agree with the last
/// beat. So a new choice is heard from the next beat, even if its notes change between two.
/// [`spare`] keeps the choice before it going until then.
pub fn pitch(kind: Kind, parts: u8) -> u8 {
    FIRST + (parts.clamp(1, MOST_PARTS) - 1) * KINDS + kind as u8
}

/// The pitch of a click between beats of a choice that is no longer made. It is only heard
/// after a beat that said `parts`, so that a beat which has begun is finished as it was.
pub fn spare(parts: u8) -> u8 {
    pitch(Kind::Between, parts) + SPARE
}

/// How far the spare pitches are above the others.
const SPARE: u8 = MOST_PARTS * KINDS;

/// What this pitch stands for, the parts of a beat, and whether it is a spare.
fn meaning(pitch: u8) -> Option<(Kind, u8, bool)> {
    let from = pitch.checked_sub(FIRST)?;
    let (from, spare) = match from.checked_sub(SPARE) {
        Some(from) => (from, true),
        None => (from, false),
    };
    let parts = from / KINDS + 1;
    let kind = match from % KINDS {
        0 => Kind::Strong,
        1 => Kind::Ordinary,
        2 => Kind::Silent,
        _ => Kind::Between,
    };
    let known = parts <= MOST_PARTS && (!spare || kind == Kind::Between);
    known.then_some((kind, parts, spare))
}

/// A click between beats is 9 dB quieter than a beat.
const BETWEEN: f32 = 0.354_813_4;

const BAR_HZ: f64 = 1_500.0;
const BEAT_HZ: f64 = 1_000.0;
const SECONDS: f64 = 0.03;
/// How long a click takes to fade when it is cut.
const CUT_SECONDS: f64 = 0.005;
/// This is −12 dB.
const LEVEL: f64 = 0.251_188_643_150_958;

/// A short, soft tick. [`pitch`] says which is which. Other pitches are silent. It always
/// lasts 30 ms, however long the note is.
#[derive(Default)]
pub struct Click {
    /// The whole sound of each, made by `prepare`.
    bar: Vec<f32>,
    beat: Vec<f32>,
    /// The parts of a beat, as the last beat said. `None` before the first.
    parts: Option<u8>,
    /// Two, so that a click never cuts off the end of the one before.
    playing: [Option<Playing>; 2],
    /// How many samples a cut takes.
    cut_samples: usize,
}

#[derive(Clone, Copy)]
struct Playing {
    is_bar: bool,
    gain: f32,
    /// How many samples have been played.
    done: usize,
    /// How many samples are left, if it was cut.
    cut_left: Option<usize>,
}

impl Click {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds what is playing to these samples, and moves on.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for slot in &mut self.playing {
            let Some(playing) = slot else { continue };
            let sound = if playing.is_bar {
                &self.bar
            } else {
                &self.beat
            };
            let rest = sound.get(playing.done..).unwrap_or_default();
            for ((left, right), sample) in left.iter_mut().zip(right.iter_mut()).zip(rest) {
                let mut gain = playing.gain;
                if let Some(cut) = &mut playing.cut_left {
                    gain *= *cut as f32 / self.cut_samples as f32;
                    *cut = cut.saturating_sub(1);
                }
                *left += sample * gain;
                *right += sample * gain;
            }
            playing.done = playing.done.saturating_add(left.len());
            if playing.done >= sound.len() || playing.cut_left == Some(0) {
                *slot = None;
            }
        }
    }

    fn start(&mut self, pitch: u8, velocity: u8) {
        let Some((kind, parts, spare)) = meaning(pitch) else {
            return;
        };
        let (is_bar, loudness) = match kind {
            Kind::Between => {
                // Before the first beat, only the choice that is made now is known.
                if self.parts.map_or(spare, |now| now != parts) {
                    return;
                }
                (false, BETWEEN)
            }
            _ => {
                self.parts = Some(parts);
                match kind {
                    Kind::Silent => return,
                    _ => (kind == Kind::Strong, 1.0),
                }
            }
        };
        // The newest is first, so the oldest makes way.
        let [newest, oldest] = &mut self.playing;
        *oldest = newest.replace(Playing {
            is_bar,
            gain: loudness * f32::from(velocity.min(127)) / 127.0,
            done: 0,
            cut_left: None,
        });
    }

    /// Fades out what is playing.
    fn cut(&mut self) {
        // The next one may start anywhere, between beats too.
        self.parts = None;
        for playing in self.playing.iter_mut().flatten() {
            playing.cut_left.get_or_insert(self.cut_samples);
        }
    }
}

/// A sine that fades away. It leaves out the 0 at the very start, so that it can be heard from
/// its first sample.
fn tick(hz: f64, sample_rate: f64) -> Vec<f32> {
    let length = (SECONDS * sample_rate).round().max(1.0);
    (0..length as usize)
        .map(|i| {
            let fade = 1.0 - i as f64 / length;
            let sine = (TAU * hz * (i + 1) as f64 / sample_rate).sin();
            // The square falls quickly at first, as struck things do.
            (LEVEL * fade * fade * sine) as f32
        })
        .collect()
}

impl Device for Click {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            // Songs never store this.
            id: "freequency.click".into(),
            name: "Click".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.bar = tick(BAR_HZ, config.sample_rate);
        self.beat = tick(BEAT_HZ, config.sample_rate);
        self.cut_samples = ((CUT_SECONDS * config.sample_rate) as usize).max(1);
        self.reset();
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let StereoMut {
            mut left,
            mut right,
        } = context.output;
        // They hold old samples.
        left.fill(0.0);
        right.fill(0.0);
        let mut done = 0;
        for event in context.events {
            if matches!(event.event, DeviceEvent::NoteOn { .. } | DeviceEvent::Cut) {
                // The limits mean that splitting cannot panic.
                let frames = event.frame.saturating_sub(done);
                let frames = frames.min(left.len()).min(right.len());
                let (now, later) = mem::take(&mut left).split_at_mut(frames);
                let (right_now, right_later) = mem::take(&mut right).split_at_mut(frames);
                self.render(now, right_now);
                (left, right) = (later, right_later);
                done += frames;
                match event.event {
                    DeviceEvent::NoteOn {
                        pitch, velocity, ..
                    } => self.start(pitch, velocity),
                    _ => self.cut(),
                }
            }
        }
        self.render(left, right);
    }

    fn reset(&mut self) {
        self.parts = None;
        self.playing = [None; 2];
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.bar.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use fq_engine::device::{EventBuffer, NoteKey, TimedEvent, Transport};

    use super::*;

    const RATE: usize = 48_000;
    const BAR: u8 = FIRST;
    const BEAT: u8 = FIRST + 1;
    /// 30 ms.
    const LENGTH: usize = 1_440;

    /// Plays notes, each with a sample, a pitch and a velocity, in blocks of this size.
    fn play(notes: &[(usize, u8, u8)], block: usize, frames: usize) -> Vec<f32> {
        let mut click = Click::new();
        click.prepare(&ProcessConfig {
            sample_rate: RATE as f64,
            max_frames: block,
        });
        let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
        let blocks = left.chunks_mut(block).zip(right.chunks_mut(block));
        for (i, (left, right)) in blocks.enumerate() {
            let from = i * block;
            let events: Vec<_> = (notes.iter())
                .filter(|(at, ..)| (from..from + block).contains(at))
                .map(|&(at, pitch, velocity)| TimedEvent {
                    frame: at - from,
                    event: DeviceEvent::NoteOn {
                        key: NoteKey(at as u32),
                        pitch,
                        velocity,
                    },
                })
                .collect();
            click.process(ProcessContext {
                inputs: &[],
                output: StereoMut { left, right },
                events: &events,
                sent: &mut EventBuffer::new(1),
                transport: Transport {
                    playing: true,
                    bpm: 120.0,
                    position: 0.0,
                },
            });
        }
        assert_eq!(left, right);
        left
    }

    /// How often it goes from below 0 to above.
    fn waves(sound: &[f32]) -> usize {
        let rises = |pair: &&[f32]| pair[0] < 0.0 && pair[1] >= 0.0;
        sound.windows(2).filter(rises).count()
    }

    #[test]
    fn a_click_is_a_short_tone_that_fades() {
        // 30 ms has 30 waves at 1,000 Hz and 45 at 1,500 Hz. The last has no rise after it.
        for (pitch, count) in [(BEAT, 30), (BAR, 45)] {
            let sound = play(&[(100, pitch, 127)], 256, 3_000);
            assert!(sound[..100].iter().all(|s| *s == 0.0));
            assert!(sound[100] > 0.0);
            assert!(sound[100 + LENGTH..].iter().all(|s| *s == 0.0));
            let waves = waves(&sound);
            assert!((count - 1..=count).contains(&waves), "{waves}");
            let peak = |part: &[f32]| part.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            let loudest = peak(&sound);
            assert!((0.24..=0.251_2).contains(&loudest), "{loudest}");
            assert!(peak(&sound[100 + LENGTH * 9 / 10..]) < 0.003);
        }
    }

    #[test]
    fn the_size_of_a_block_makes_no_difference() {
        let notes = [
            (0, BAR, 127),
            (700, BEAT, 90),
            (1_000, BAR, 1),
            (5_003, 60, 127),
            (7_777, BEAT, 127),
        ];
        let expected = play(&notes, 10_000, 10_000);
        for block in [1, 7, 64, 256, 1_000] {
            assert!(play(&notes, block, 10_000) == expected, "{block}");
        }
    }

    #[test]
    fn a_click_does_not_cut_off_the_one_before() {
        let both = play(&[(0, BAR, 127), (500, BEAT, 127)], 256, 3_000);
        let one = play(&[(0, BAR, 127)], 256, 3_000);
        let two = play(&[(500, BEAT, 127)], 256, 3_000);
        for (i, sound) in both.iter().enumerate() {
            assert!((sound - one[i] - two[i]).abs() < 1e-6, "sample {i}");
        }
    }

    #[test]
    fn other_pitches_are_silent() {
        assert!(play(&[(0, 60, 127), (9, 80, 127)], 64, 500) == [0.0; 500]);
    }

    fn peak(sound: &[f32]) -> f32 {
        sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    #[test]
    fn a_click_between_beats_is_9_db_quieter_and_a_silent_beat_makes_no_sound() {
        let ordinary = peak(&play(&[(0, pitch(Kind::Ordinary, 2), 127)], 64, 2_000));
        let between = peak(&play(&[(0, pitch(Kind::Between, 2), 127)], 64, 2_000));
        let quieter = 20.0 * (between / ordinary).log10();
        assert!((quieter + 9.0).abs() < 0.01, "{quieter}");
        assert!(play(&[(0, pitch(Kind::Silent, 1), 127)], 64, 500) == [0.0; 500]);
    }

    #[test]
    fn clicks_between_beats_wait_for_a_beat_that_agrees() {
        let halves = pitch(Kind::Between, 2);
        let thirds = pitch(Kind::Between, 3);
        // After a beat in halves, the choice changes to thirds.
        let notes = [(0, pitch(Kind::Silent, 2), 127), (10, thirds, 127)];
        assert!(play(&notes, 64, 2_000) == [0.0; 2_000]);
        let notes = [
            (0, pitch(Kind::Silent, 2), 127),
            (10, halves, 127),
            (2_000, pitch(Kind::Silent, 3), 127),
            (2_010, thirds, 127),
        ];
        let sound = play(&notes, 64, 4_000);
        assert!(peak(&sound[10..100]) > 0.01 && peak(&sound[2_010..2_100]) > 0.01);
        // A spare finishes the beat that said its parts, and no other.
        let notes = [(0, pitch(Kind::Silent, 2), 127), (10, spare(2), 127)];
        assert!(peak(&play(&notes, 64, 2_000)[10..100]) > 0.01);
        let notes = [(0, pitch(Kind::Silent, 3), 127), (10, spare(2), 127)];
        assert!(play(&notes, 64, 2_000) == [0.0; 2_000]);
        assert!(play(&[(0, spare(2), 127)], 64, 500) == [0.0; 500]);
        // Playing can begin between two beats.
        assert!(peak(&play(&[(0, thirds, 127)], 64, 500)) > 0.01);
    }
}
