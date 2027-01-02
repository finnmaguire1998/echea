//! Shapes a note from the moment a key is pressed until its sound has gone.

use crate::{checked_rate, limited, samples};

/// How long a held note takes to reach a new sustain level.
const GLIDE_SECONDS: f32 = 0.02;

/// How sharply decay and release bend: the `5` in `e^(-5p)`.
const BEND: f64 = 5.0;

/// How much of a decay or a release is left after this part of it, from 0 to 1. For
/// drawing. [`Envelope`] follows the same curve one sample at a time.
pub fn left_after(part: f32) -> f32 {
    let part = f64::from(part.clamp(0.0, 1.0));
    let end = (-BEND).exp();
    (((-BEND * part).exp() - end) / (1.0 - end)) as f32
}

/// Times are in seconds, from 0 to 60. Sustain is a level from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvelopeSettings {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Attack,
    Decay,
    /// Holding, or gliding to a new sustain level.
    Sustain,
    /// Falling silent, or already silent.
    Release,
}

/// Rises in a straight line when a note is pressed, falls to the sustain level
/// while it is held, and fades to nothing when it is released. Falls start
/// quickly and slow down, like a real instrument.
///
/// Every stage takes its full time, whatever level it starts from.
#[derive(Clone, Debug)]
pub struct Envelope {
    rate: f64,
    settings: EnvelopeSettings,
    stage: Stage,
    /// Samples left in this stage, and how many it had.
    remaining: u64,
    length: u64,
    /// The level is `target + distance * left`, where `left` goes from 1 to 0.
    target: f64,
    distance: f64,
    left: f64,
    /// Each sample turns `left` into `left * scale - drop`. That makes both a
    /// straight line and a curve, without working out `e^x` every time.
    scale: f64,
    drop: f64,
}

impl Envelope {
    /// Starts silent, with no attack, decay or release, and full sustain.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            rate: checked_rate(sample_rate),
            settings: EnvelopeSettings {
                attack: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.0,
            },
            stage: Stage::Release,
            remaining: 0,
            length: 0,
            target: 0.0,
            distance: 0.0,
            left: 0.0,
            scale: 1.0,
            drop: 0.0,
        }
    }

    /// Applies from the next stage, except that a held note glides to a new
    /// sustain level instead of jumping. Each setting that is not finite keeps
    /// its old value.
    pub fn set(&mut self, settings: EnvelopeSettings) {
        let old = self.settings;
        let time = |new, old| limited(new, 0.0, 60.0).unwrap_or(old);
        self.settings = EnvelopeSettings {
            attack: time(settings.attack, old.attack),
            decay: time(settings.decay, old.decay),
            sustain: limited(settings.sustain, 0.0, 1.0).unwrap_or(old.sustain),
            release: time(settings.release, old.release),
        };
        if self.stage == Stage::Sustain {
            self.follow_sustain();
        }
    }

    /// Starts the attack from the current level.
    pub fn press(&mut self) {
        self.stage = Stage::Attack;
        self.line(1.0, self.settings.attack);
    }

    /// Starts the release from the current level. Does nothing if the note has
    /// already been released.
    pub fn release(&mut self) {
        if self.stage != Stage::Release {
            self.stage = Stage::Release;
            self.curve(0.0, self.settings.release);
            if self.distance == 0.0 {
                self.remaining = 0; // There is nothing to fade.
            }
        }
    }

    /// Whether the note can still be heard.
    ///
    /// While a note is held, `false` is not final. A held note that has faded to
    /// a sustain level of 0 is not active, but it is still held, so a higher
    /// sustain level brings it back. Call `release` before using its voice for
    /// anything else.
    pub fn is_active(&self) -> bool {
        self.remaining > 0 || self.level() > 0.0
    }

    /// How far the note is, for drawing: the attack goes from 0 to 1, the decay from 1 to 2, and
    /// the release from 3 to 4. A note that holds is at 2, and one that is silent at 4.
    pub fn place(&self) -> f32 {
        let start = match self.stage {
            Stage::Attack => 0.0,
            Stage::Decay => 1.0,
            Stage::Sustain => return 2.0,
            Stage::Release => 3.0,
        };
        if self.remaining == 0 {
            return start + 1.0;
        }
        start + (1.0 - self.remaining as f64 / self.length as f64) as f32
    }

    /// From 0 to 1.
    pub fn next_sample(&mut self) -> f32 {
        if self.remaining == 0 {
            match self.stage {
                Stage::Attack => {
                    self.stage = Stage::Decay;
                    self.curve(f64::from(self.settings.sustain), self.settings.decay);
                }
                Stage::Decay => {
                    self.stage = Stage::Sustain;
                    // The sustain level may have changed during the decay.
                    self.follow_sustain();
                }
                Stage::Sustain | Stage::Release => {}
            }
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            self.left = if self.remaining == 0 {
                0.0 // Reaches the target exactly.
            } else {
                (self.left * self.scale - self.drop).max(0.0)
            };
        }
        self.level() as f32
    }

    fn level(&self) -> f64 {
        self.target + self.distance * self.left
    }

    /// Glides to the sustain level, unless already there or on the way.
    fn follow_sustain(&mut self) {
        let sustain = f64::from(self.settings.sustain);
        if self.target != sustain {
            self.line(sustain, GLIDE_SECONDS);
        }
    }

    fn line(&mut self, target: f64, seconds: f32) {
        let samples = self.start(target, seconds);
        self.scale = 1.0;
        self.drop = 1.0 / samples;
    }

    /// Follows `(e^(-5p) - e^(-5)) / (1 - e^(-5))` as `p` goes from 0 to 1.
    fn curve(&mut self, target: f64, seconds: f32) {
        let samples = self.start(target, seconds);
        let end = (-BEND).exp();
        self.scale = (-BEND / samples).exp();
        self.drop = (1.0 - self.scale) * end / (1.0 - end);
    }

    /// Starts a stage from the current level, and returns its length in samples.
    fn start(&mut self, target: f64, seconds: f32) -> f64 {
        self.distance = self.level() - target;
        self.target = target;
        self.left = 1.0;
        self.remaining = samples(seconds, self.rate);
        self.length = self.remaining;
        self.remaining as f64
    }
}
