/// A place in a repeating cycle, where the whole range of a `u64` is one cycle.
/// Whole numbers wrap by themselves, and never lose accuracy as time passes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Phase {
    position: u64,
    step: u64,
}

/// 2 to the power of 64.
const CYCLE: f64 = 18_446_744_073_709_551_616.0;

impl Phase {
    /// Sets how much of a cycle passes with each sample.
    pub(crate) fn set_step(&mut self, cycles: f64) {
        self.step = (cycles * CYCLE) as u64;
    }

    /// How many harmonics fit below half the sample rate, or `None` when the
    /// phase stands still.
    pub(crate) fn harmonics(&self) -> Option<u64> {
        (1_u64 << 63).checked_div(self.step)
    }

    /// Goes to a place in the cycle. 1 is the same place as 0.
    pub(crate) fn reset(&mut self, phase: f32) {
        if let Some(phase) = crate::limited(phase, 0.0, 1.0) {
            self.position = (f64::from(phase.fract()) * CYCLE) as u64;
        }
    }

    /// The current place, from 0 up to 1.
    pub(crate) fn place(&self) -> f32 {
        // Cut short, because rounding could reach 1.
        (self.position >> 40) as f32 / 16_777_216.0
    }

    /// The current place, where the whole range of a `u32` is one cycle. Then
    /// moves on by one sample.
    pub(crate) fn advance(&mut self) -> u32 {
        let position = (self.position >> 32) as u32;
        self.position = self.position.wrapping_add(self.step);
        position
    }

    /// Moves on by this many samples at once.
    pub(crate) fn skip(&mut self, samples: u32) {
        let far = self.step.wrapping_mul(u64::from(samples));
        self.position = self.position.wrapping_add(far);
    }
}
