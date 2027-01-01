//! Measures how long the GPU spends on a frame.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const SIZE: u64 = 16; // Two 64-bit timestamps.

pub struct GpuTimer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readable: wgpu::Buffer,
    /// Nanoseconds per timestamp unit.
    period: f32,
    stage: Stage,
    /// Set once the GPU has finished the current stage.
    done: Arc<AtomicBool>,
    /// Whether this frame started a new stage.
    started: bool,
}

/// Measuring takes several frames. Apple chips can write the end time after a
/// copy in the same submission has run, so copying waits until drawing is done.
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Idle,
    Drawing,
    Copying,
}

impl GpuTimer {
    pub const FEATURES: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY;

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(Self::FEATURES) {
            return None;
        }
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame timer"),
                size: SIZE,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("frame timer"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readable: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            period: queue.get_timestamp_period(),
            stage: Stage::Idle,
            done: Arc::default(),
            started: false,
        })
    }

    /// Asks the pass to record its start and end, unless a measurement is under way.
    pub fn writes(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        (self.stage == Stage::Idle).then_some(wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        })
    }

    /// Call after the pass has ended and before submitting.
    pub fn finish(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.stage = match self.stage {
            Stage::Idle => Stage::Drawing,
            Stage::Drawing if self.done.load(Ordering::Acquire) => {
                encoder.resolve_query_set(&self.queries, 0..2, &self.resolved, 0);
                encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.readable, 0, SIZE);
                Stage::Copying
            }
            _ => return,
        };
        self.done = Arc::default();
        self.started = true;
    }

    /// Call after submitting. Returns a measurement in milliseconds if a new
    /// one has arrived, without waiting for the GPU.
    pub fn read(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<f32> {
        if std::mem::take(&mut self.started) {
            let done = self.done.clone();
            if self.stage == Stage::Drawing {
                queue.on_submitted_work_done(move || done.store(true, Ordering::Release));
            } else {
                self.readable
                    .map_async(wgpu::MapMode::Read, .., move |result| {
                        done.store(result.is_ok(), Ordering::Release);
                    });
            }
        }
        // An error here means the device was lost, which drawing also reports.
        let _ = device.poll(wgpu::PollType::Poll);
        let mut result = None;
        if self.stage == Stage::Copying && self.done.load(Ordering::Acquire) {
            if let Ok(data) = self.readable.get_mapped_range(..) {
                let time = |i: usize| u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
                // Report nothing rather than an impossible time.
                if let Some(units) = time(8).checked_sub(time(0)).filter(|&units| units > 0) {
                    result = Some(units as f32 * self.period / 1.0e6);
                }
            }
            self.readable.unmap();
            self.stage = Stage::Idle;
        }
        result
    }
}
