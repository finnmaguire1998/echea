//! A low-frequency oscillator, for movement such as vibrato.

use std::f64::consts::TAU;

use crate::phase::Phase;
use crate::{checked_rate, limited};

/// Sine and triangle start at 0 and rise. Square starts at 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LfoShape {
    Sine,
    Triangle,
    RampUp,
    RampDown,
    Square,
}

/// Changes a sound slowly, so it needs no protection against aliasing.
#[derive(Clone, Debug)]
pub struct Lfo {
    rate: f64,
    shape: LfoShape,
    phase: Phase,
}

impl Lfo {
    /// Starts as a sine at 1 Hz.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32) -> Self {
        let mut lfo = Self {
            rate: checked_rate(sample_rate),
            shape: LfoShape::Sine,
            phase: Phase::default(),
        };
        lfo.set_frequency(1.0);
        lfo
    }

    pub fn set_shape(&mut self, shape: LfoShape) {
        self.shape = shape;
    }

    /// Limited to between 0.01 and 50 Hz.
    pub fn set_frequency(&mut self, hertz: f32) {
        if let Some(hertz) = limited(hertz, 0.01, 50.0) {
            self.phase.set_step(f64::from(hertz) / self.rate);
        }
    }

    /// Starts again at a place in the cycle, from 0 up to 1.
    pub fn reset(&mut self, phase: f32) {
        self.phase.reset(phase);
    }

    /// The place in the cycle of the next sample, from 0 up to 1.
    pub fn place(&self) -> f32 {
        self.phase.place()
    }

    /// From -1 to 1.
    pub fn next_sample(&mut self) -> f32 {
        // From 0 up to, but never reaching, 1.
        let place = f64::from(self.phase.advance()) / 4_294_967_296.0;
        let level = match self.shape {
            LfoShape::Sine => (place * TAU).sin(),
            LfoShape::Triangle if place < 0.25 => 4.0 * place,
            LfoShape::Triangle if place < 0.75 => 2.0 - 4.0 * place,
            LfoShape::Triangle => 4.0 * place - 4.0,
            LfoShape::RampUp => 2.0 * place - 1.0,
            LfoShape::RampDown => 1.0 - 2.0 * place,
            LfoShape::Square if place < 0.5 => 1.0,
            LfoShape::Square => -1.0,
        };
        level as f32
    }
}
