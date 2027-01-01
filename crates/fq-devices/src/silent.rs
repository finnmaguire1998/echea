//! What plays when an instrument is missing.

use std::sync::Arc;

use fq_engine::device::{
    Device, DeviceDescriptor, DeviceKind, ProcessConfig, ProcessContext, Tail,
};

/// Makes no sound and has no controls. It takes the place of an instrument that this
/// version does not have.
#[derive(Default)]
pub struct Silent {}

impl Silent {
    pub fn new() -> Self {
        Self {}
    }
}

impl Device for Silent {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            // Songs never store this. They keep the ID of the instrument that is missing.
            id: "freequency.silent".into(),
            name: "Silent".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, _: &ProcessConfig) {}

    fn process(&mut self, context: ProcessContext<'_>) {
        // It holds old samples.
        context.output.left.fill(0.0);
        context.output.right.fill(0.0);
    }

    fn reset(&mut self) {}

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }
}
