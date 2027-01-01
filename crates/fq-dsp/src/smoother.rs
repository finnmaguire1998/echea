//! Moves settings smoothly, because a sudden change can be heard as a click.

use crate::{checked_rate, limited, samples};

/// Moves a value to its target in a straight line, taking a fixed time.
#[derive(Clone, Debug)]
pub struct Smoother {
    target: f32,
    /// How far each sample moves.
    step: f64,
    /// Samples left until the target.
    remaining: u64,
    length: u64,
}

impl Smoother {
    /// Starts at `value`, or at 0 if that is not finite. A time of 0, or one
    /// that makes no sense, reaches each target with the next sample.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32, seconds: f32, value: f32) -> Self {
        let rate = checked_rate(sample_rate);
        Self {
            target: if value.is_finite() { value } else { 0.0 },
            step: 0.0,
            remaining: 0,
            length: samples(limited(seconds, 0.0, f32::MAX).unwrap_or(0.0), rate),
        }
    }

    /// Starts moving to a value. Repeating the current target changes nothing,
    /// so it is safe to call this for every block.
    pub fn set_target(&mut self, value: f32) {
        if value.is_finite() && value != self.target {
            self.step = (f64::from(value) - self.value()) / self.length as f64;
            self.target = value;
            self.remaining = self.length;
        }
    }

    /// Goes to a value at once.
    pub fn jump(&mut self, value: f32) {
        if value.is_finite() {
            self.target = value;
            self.remaining = 0;
        }
    }

    pub fn is_moving(&self) -> bool {
        self.remaining > 0
    }

    pub fn next_sample(&mut self) -> f32 {
        self.remaining = self.remaining.saturating_sub(1);
        self.value() as f32
    }

    /// Measured back from the target, so that it is reached exactly.
    fn value(&self) -> f64 {
        f64::from(self.target) - self.step * self.remaining as f64
    }
}
