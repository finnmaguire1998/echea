//! Renders scenes off-screen and reads the pixels back.
#![allow(dead_code)] // Each test file uses a different part of this module.

use std::{
    future::Future,
    pin::pin,
    sync::OnceLock,
    task::{Context, Poll, Waker},
};

use fq_gfx::{Color, FrameStats, Renderer, Scene};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

pub const BLACK: Color = Color([0.0, 0.0, 0.0, 1.0]);
pub const WHITE: Color = Color([1.0; 4]);
pub const RED: Color = Color([1.0, 0.0, 0.0, 1.0]);
pub const GREEN: Color = Color([0.0, 1.0, 0.0, 1.0]);

pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}

pub struct Canvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub renderer: Renderer,
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue, opacity for each pixel, as shown on screen.
    pub pixels: Vec<[u8; 4]>,
    pub stats: FrameStats,
}

impl Image {
    pub fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.pixels[(y * self.width + x) as usize]
    }

    /// Counts pixels inside a region that satisfy a condition.
    pub fn count(
        &self,
        x: std::ops::Range<u32>,
        y: std::ops::Range<u32>,
        f: impl Fn([u8; 4]) -> bool,
    ) -> usize {
        y.flat_map(|y| x.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| f(self.at(x, y)))
            .count()
    }
}

/// Every test in a program shares one device, as the app does. Some software
/// drivers crash when several are created and destroyed at the same time.
fn shared_device() -> &'static (wgpu::Device, wgpu::Queue) {
    static DEVICE: OnceLock<(wgpu::Device, wgpu::Queue)> = OnceLock::new();
    DEVICE.get_or_init(|| {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = block_on(instance.request_adapter(&Default::default()))
            .expect("these tests need a graphics device or a software one");
        block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & Renderer::OPTIONAL_FEATURES,
            ..Default::default()
        }))
        .unwrap()
    })
}

impl Canvas {
    pub fn new() -> Self {
        let (device, queue) = shared_device();
        Self::on(device, queue)
    }

    pub fn on(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            renderer: Renderer::new(device, queue, FORMAT),
            device: device.clone(),
            queue: queue.clone(),
        }
    }

    pub fn can_measure_gpu_time(&self) -> bool {
        self.device.features().contains(Renderer::OPTIONAL_FEATURES)
    }

    /// Draws a scene over black.
    pub fn draw(&mut self, scene: &Scene, width: u32, height: u32, scale: f32) -> Image {
        self.draw_from(scene, [0.0; 2], width, height, scale)
    }

    /// The same, with this point of the scene in the top left corner.
    pub fn draw_from(
        &mut self,
        scene: &Scene,
        corner: [f32; 2],
        width: u32,
        height: u32,
        scale: f32,
    ) -> Image {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let stats = self
            .renderer
            .render_from(scene, corner, scale, BLACK, &view);

        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(stride * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let data = buffer.get_mapped_range(..).unwrap();
        let pixels = data
            .chunks_exact(stride as usize)
            .flat_map(|row| row[..(width * 4) as usize].as_chunks::<4>().0)
            .copied()
            .collect();
        Image {
            width,
            height,
            pixels,
            stats,
        }
    }
}
