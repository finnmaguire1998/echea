//! What the effects share: their controls, and going through a block in order.

use std::iter;
use std::sync::Arc;

use fq_engine::device::{
    DeviceDescriptor, DeviceEvent, ParameterDescriptor, ParameterId, ProcessContext, TimedEvent,
};

/// How long a control takes to reach a new value.
pub(crate) const GLIDE_MS: f32 = 20.0;

/// The controls of an effect, and what each is set to.
pub(crate) struct Controls<const N: usize> {
    pub(crate) descriptor: Arc<DeviceDescriptor>,
    /// In the order of the descriptor.
    pub(crate) values: [f32; N],
}

impl<const N: usize> Controls<N> {
    /// Starts at the defaults, apart from these values.
    pub(crate) fn new(descriptor: DeviceDescriptor, values: &[(ParameterId, f32)]) -> Self {
        let mut defaults = [0.0; N];
        let parameters = descriptor.parameters.iter();
        for (value, default) in
            (defaults.iter_mut()).zip(parameters.map(ParameterDescriptor::default_value))
        {
            *value = default;
        }
        let mut controls = Self {
            descriptor: Arc::new(descriptor),
            values: defaults,
        };
        for (id, value) in values {
            controls.set(*id, *value);
        }
        controls
    }

    /// Limits the value to what the control allows. Ignores a control that is not here, and
    /// a value that is not a number.
    pub(crate) fn set(&mut self, id: ParameterId, value: f32) {
        let parameters = self.descriptor.parameters.iter().zip(&mut self.values);
        for (parameter, current) in parameters {
            if parameter.id == id
                && let Some(value) = parameter.limit(value)
            {
                *current = value;
            }
        }
    }
}

/// What happens next in a block.
pub(crate) enum Step<'a> {
    /// This much sound, on the left and right, to be changed where it is.
    Sound(&'a mut [f32], &'a mut [f32]),
    Set(ParameterId, f32),
}

/// Copies the input to the output, and goes through the block in order, so that each control
/// changes on its exact sample. Without an input there is silence.
pub(crate) fn go_through(context: ProcessContext<'_>, mut take: impl FnMut(Step<'_>)) {
    let (left, right) = (context.output.left, context.output.right);
    let input = context.inputs.first();
    copy(input.map_or(&[], |input| input.left), left);
    copy(input.map_or(&[], |input| input.right), right);
    let frames = left.len().min(right.len());
    let mut done = 0;
    for TimedEvent { frame, event } in context.events {
        // From `done` to `frames`, so these ranges always fit.
        let frame = (*frame).max(done).min(frames);
        take(Step::Sound(&mut left[done..frame], &mut right[done..frame]));
        done = frame;
        if let DeviceEvent::SetParameter { id, value } = event {
            take(Step::Set(*id, *value));
        }
    }
    take(Step::Sound(
        &mut left[done..frames],
        &mut right[done..frames],
    ));
}

/// Copies the sound, with silence where there is none.
fn copy(from: &[f32], to: &mut [f32]) {
    let from = from.iter().copied().chain(iter::repeat(0.0));
    for (to, from) in to.iter_mut().zip(from) {
        *to = from;
    }
}
