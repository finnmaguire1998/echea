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

    /// The current place, where the whole range of a `u32` is one cycle. Then
    /// moves on by one sample.
    pub(crate) fn advance(&mut self) -> u32 {
        let position = (self.position >> 32) as u32;
        self.position = self.position.wrapping_add(self.step);
        position
    }

    /// Moves this many times as fast as another does, up to half a cycle for each sample.
    pub(crate) fn set_step_like(&mut self, other: &Self, times: f32) {
        // A number that is not one gives 0, and the phase stands still.
        self.step = ((other.step as f64 * f64::from(times)) as u64).min(1 << 63);
    }

    /// Goes to a part of a cycle ahead of where another is.
    pub(crate) fn follow(&mut self, other: &Self, ahead: f32) {
        if let Some(ahead) = crate::limited(ahead, 0.0, 1.0) {
            let ahead = (f64::from(ahead.fract()) * CYCLE) as u64;
            self.position = other.position.wrapping_add(ahead);
        }
    }

    /// Calls `each` with what `advance` would give, this many times. Each place is worked out
    /// from the first, so that a processor can work on several at once.
    pub(crate) fn run<T>(&mut self, out: &mut [T], mut each: impl FnMut(u32, usize, &mut T)) {
        let (start, step) = (self.position, self.step);
        for (i, out) in out.iter_mut().enumerate() {
            let place = start.wrapping_add(step.wrapping_mul(i as u64));
            each((place >> 32) as u32, i, out);
        }
        self.position = start.wrapping_add(step.wrapping_mul(out.len() as u64));
    }

    /// Moves on by this many samples at once.
    pub(crate) fn skip(&mut self, samples: u32) {
        let far = self.step.wrapping_mul(u64::from(samples));
        self.position = self.position.wrapping_add(far);
    }
}
