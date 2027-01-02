//! Turns a [`Scene`] into GPU work.

use std::{f32::consts::TAU, time::Instant};

use crate::{
    atlas::{Atlas, Full, SheetKind},
    scene::{Color, Primitive, Rect, Scene},
    timer::GpuTimer,
};

/// Numbers per instance. Must match `Instance` in `shader.wgsl`.
const FLOATS: usize = 20;
type Instance = [f32; FLOATS];

const KIND_QUAD: f32 = 0.0;
const KIND_LINE: f32 = 1.0;
const KIND_GLYPH: f32 = 2.0;
const KIND_COLOR_GLYPH: f32 = 3.0;
const KIND_TRIANGLE: f32 = 4.0;
const KIND_ARC: f32 = 5.0;
const KIND_SHADOW: f32 = 6.0;
const KIND_IMAGE: f32 = 7.0;

/// What one frame cost.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    pub draw_calls: u32,
    /// Primitives sent to the GPU, after skipping those that cannot be seen.
    pub instances: u32,
    /// Glyphs that had to be drawn into the atlas for this frame.
    pub new_glyphs: u32,
    /// Time spent preparing the frame.
    pub cpu_ms: f32,
    /// Time the GPU spent on a recent frame. Only some frames are measured, so
    /// this is `None` unless a new result arrived. A window measures none unless it was
    /// made with [`WindowRenderer::with_gpu_times`](crate::WindowRenderer::with_gpu_times).
    pub gpu_ms: Option<f32>,
}

/// What has been done in this frame about a full atlas texture that cannot grow.
#[derive(Clone, Copy, Default, PartialEq)]
enum Attempt {
    #[default]
    Nothing,
    /// Everything from earlier frames was removed.
    Emptied,
    /// This frame alone is too much, so skip the glyphs that do not fit.
    LeaveOut,
}

/// One for each [`SheetKind`]. The textures fill up separately, so running out
/// of room in one must not affect glyphs in the other.
type Attempts = [Attempt; 2];

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    /// What `globals` holds, because every write takes a new buffer to carry it.
    viewport: Option<[f32; 2]>,
    bind_group: wgpu::BindGroup,
    pub(crate) atlas: Atlas,
    instance_buffer: wgpu::Buffer,
    /// Kept between frames to avoid allocating again.
    instances: Vec<Instance>,
    timer: Option<GpuTimer>,
}

impl Renderer {
    /// Device features that improve [`FrameStats`]. Drawing works without them.
    pub const OPTIONAL_FEATURES: wgpu::Features = GpuTimer::FEATURES;

    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipeline = create_pipeline(device, &shader, format);
        let atlas = Atlas::new(device, queue);
        let bind_group = create_bind_group(device, &pipeline, &globals, &atlas);
        Self {
            pipeline,
            globals,
            viewport: None,
            bind_group,
            atlas,
            instance_buffer: create_instance_buffer(device, 1024),
            instances: Vec::new(),
            timer: GpuTimer::new(device, queue),
            device: device.clone(),
            queue: queue.clone(),
        }
    }

    /// Draws a scene over `background`, filling the whole target.
    ///
    /// `scale` is the number of display pixels per point.
    pub fn render(
        &mut self,
        scene: &Scene,
        scale: f32,
        background: Color,
        target: &wgpu::TextureView,
    ) -> FrameStats {
        self.render_from(scene, [0.0; 2], scale, background, target)
    }

    /// The same, but with this point of the scene in the top left corner of the target. So
    /// several windows can each show a part of one scene.
    pub fn render_from(
        &mut self,
        scene: &Scene,
        corner: [f32; 2],
        scale: f32,
        background: Color,
        target: &wgpu::TextureView,
    ) -> FrameStats {
        let view = View { corner, scale };
        let start = Instant::now();
        let size = target.texture().size();
        let viewport = [size.width as f32, size.height as f32];
        self.prepare(scene, view, viewport);
        self.upload(viewport);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let [r, g, b, a] = background.0.map(f64::from);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: self.timer.as_ref().and_then(GpuTimer::writes),
            ..Default::default()
        });
        let count = self.instances.len() as u32;
        if count > 0 {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(0, self.instance_buffer.slice(..));
            pass.draw(0..4, 0..count);
        }
        drop(pass);
        if let Some(timer) = &mut self.timer {
            timer.finish(&mut encoder);
        }
        self.queue.submit([encoder.finish()]);
        FrameStats {
            draw_calls: u32::from(count > 0),
            instances: count,
            new_glyphs: self.atlas.take_new_glyphs(),
            cpu_ms: start.elapsed().as_secs_f32() * 1000.0,
            gpu_ms: self
                .timer
                .as_mut()
                .and_then(|timer| timer.read(&self.device, &self.queue)),
        }
    }

    /// Converts the scene to instances, making room for new glyphs as needed.
    fn prepare(&mut self, scene: &Scene, view: View, viewport: [f32; 2]) {
        let mut attempts = Attempts::default();
        while let Err(Full(sheet)) = self.build(scene, view, viewport, attempts) {
            // At full size, start afresh once. If this frame alone still does
            // not fit, leave out the glyphs that have no room.
            if !self.atlas.can_grow(sheet) {
                let attempt = &mut attempts[sheet as usize];
                if *attempt == Attempt::Emptied {
                    *attempt = Attempt::LeaveOut;
                    continue;
                }
                *attempt = Attempt::Emptied;
            }
            self.atlas.reset(sheet);
            self.bind_group =
                create_bind_group(&self.device, &self.pipeline, &self.globals, &self.atlas);
        }
    }

    fn build(
        &mut self,
        scene: &Scene,
        view: View,
        viewport: [f32; 2],
        attempts: Attempts,
    ) -> Result<(), Full> {
        self.instances.clear();
        for (primitive, clip) in &scene.items {
            let window = Rect::new(0.0, 0.0, viewport[0], viewport[1]);
            let clip = view.rect(*clip).intersect(window);
            if let Primitive::Text {
                layout,
                origin,
                color,
            } = primitive
            {
                let area = Rect::new(origin[0], origin[1], layout.width(), layout.height());
                if !may_show_text(view.rect(area), clip) {
                    continue;
                }
                for run in layout.runs() {
                    for &glyph in &run.glyphs {
                        let at = view.point([origin[0] + glyph.x, origin[1] + glyph.y]);
                        let found = self.atlas.glyph(run, glyph, view.scale, at, clip);
                        let (slot, bounds) = match found {
                            Ok(Some(found)) => found,
                            Ok(None) => continue,
                            Err(Full(sheet)) if attempts[sheet as usize] == Attempt::LeaveOut => {
                                continue;
                            }
                            Err(full) => return Err(full),
                        };
                        let kind = match slot.sheet {
                            SheetKind::Mask => KIND_GLYPH,
                            SheetKind::Color => KIND_COLOR_GLYPH,
                        };
                        let uv = Color([slot.uv[0] as f32, slot.uv[1] as f32, 0.0, 0.0]);
                        let params = [kind, 0.0, 0.0, 0.0];
                        self.instances
                            .push(pack(edges(bounds), clip, *color, uv, params));
                    }
                }
            } else if let Primitive::Image {
                rect,
                image,
                source,
                opacity,
            } = primitive
            {
                let bounds = view.rect(*rect);
                if bounds.intersect(clip).is_empty() {
                    continue;
                }
                let [x, y] = match self.atlas.image(image) {
                    Ok(at) => at,
                    Err(Full(sheet)) if attempts[sheet as usize] == Attempt::LeaveOut => continue,
                    Err(full) => return Err(full),
                };
                let from = Color([x as f32 + source.x, y as f32 + source.y, source.w, source.h]);
                let tint = Color([1.0, 1.0, 1.0, *opacity]);
                let params = [KIND_IMAGE, 0.0, 0.0, 0.0];
                self.instances
                    .push(pack(edges(bounds), clip, tint, from, params));
            } else {
                self.instances.extend(shape(primitive, clip, view));
            }
        }
        Ok(())
    }

    fn upload(&mut self, viewport: [f32; 2]) {
        if self.viewport.replace(viewport) != Some(viewport) {
            self.queue
                .write_buffer(&self.globals, 0, as_bytes(&[viewport]));
        }
        if self.instances.is_empty() {
            return;
        }
        let bytes = as_bytes(&self.instances);
        if bytes.len() as u64 > self.instance_buffer.size() {
            let capacity = self.instances.len().next_power_of_two();
            self.instance_buffer = create_instance_buffer(&self.device, capacity);
        }
        self.queue.write_buffer(&self.instance_buffer, 0, bytes);
    }
}

/// The part of a scene that a target shows, from this corner on.
#[derive(Clone, Copy)]
struct View {
    corner: [f32; 2],
    /// The number of display pixels per point.
    scale: f32,
}

impl View {
    /// Where a point of the scene is in the target, in pixels.
    fn point(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [left, top] = self.corner;
        [(x - left) * self.scale, (y - top) * self.scale]
    }

    fn rect(self, r: Rect) -> Rect {
        let [x, y] = self.point([r.x, r.y]);
        Rect::new(x, y, r.w * self.scale, r.h * self.scale)
    }
}

/// Whether text might be visible. Letters can reach outside their measured
/// area, so this allows a margin of one line on every side.
fn may_show_text(area: Rect, clip: Rect) -> bool {
    let margin = area.h;
    let reach = Rect::new(
        area.x - margin,
        area.y - margin,
        area.w + margin * 2.0,
        area.h + margin * 2.0,
    );
    !reach.intersect(clip).is_empty()
}

/// Converts a shape to display pixels. Returns `None` if it cannot be seen.
/// `clip` is already in pixels.
fn shape(primitive: &Primitive, clip: Rect, view: View) -> Option<Instance> {
    let scale = view.scale;
    let (bounds, geometry, color, border_color, params) = match *primitive {
        Primitive::Quad {
            rect,
            radius,
            fill,
            border,
            border_color,
        } => {
            let r = view.rect(rect);
            let radius = (radius * scale).min(r.w * 0.5).min(r.h * 0.5).max(0.0);
            let params = [KIND_QUAD, radius, border * scale, 0.0];
            (r, edges(r), fill, border_color, params)
        }
        Primitive::Line {
            from,
            to,
            width,
            color,
        } => {
            let ([x0, y0], [x1, y1]) = (view.point(from), view.point(to));
            let half = width * scale * 0.5;
            let bounds = Rect::new(
                x0.min(x1) - half,
                y0.min(y1) - half,
                (x1 - x0).abs() + half * 2.0,
                (y1 - y0).abs() + half * 2.0,
            );
            let params = [KIND_LINE, half, 0.0, 0.0];
            (bounds, [x0, y0, x1, y1], color, Color::TRANSPARENT, params)
        }
        Primitive::Triangle {
            corners,
            rounding,
            color,
        } => {
            let [[ax, ay], [bx, by], [cx, cy]] = corners.map(|corner| view.point(corner));
            let rounding = (rounding * scale).max(0.0);
            let (left, top) = (ax.min(bx).min(cx), ay.min(by).min(cy));
            let (right, bottom) = (ax.max(bx).max(cx), ay.max(by).max(cy));
            let bounds = Rect::new(
                left - rounding,
                top - rounding,
                right - left + rounding * 2.0,
                bottom - top + rounding * 2.0,
            );
            // The third corner travels where other shapes keep a border colour.
            let third = Color([cx, cy, 0.0, 0.0]);
            let params = [KIND_TRIANGLE, rounding, 0.0, 0.0];
            (bounds, [ax, ay, bx, by], color, third, params)
        }
        Primitive::Arc {
            center,
            radius,
            width,
            start,
            sweep,
            color,
        } => {
            let [x, y] = view.point(center);
            let half = width * scale * 0.5;
            let reach = radius * scale + half;
            // All of the circle, even if only a part of it is drawn.
            let circle = Rect::new(x - reach, y - reach, reach * 2.0, reach * 2.0);
            let sweep = sweep.clamp(-TAU, TAU);
            let (middle_y, middle_x) = (start + sweep * 0.5).sin_cos();
            let (end_y, end_x) = (sweep.abs() * 0.5).sin_cos();
            // These travel where other shapes keep a border colour.
            let directions = Color([middle_x, middle_y, end_x, end_y]);
            let params = [KIND_ARC, half, 0.0, 0.0];
            (circle, edges(circle), color, directions, params)
        }
        Primitive::Shadow {
            rect,
            radius,
            blur,
            color,
        } => {
            let r = view.rect(rect);
            // Without a blur, the edge is still one pixel soft.
            let blur = (blur * scale).max(1.0);
            // Rounder further out, as real shadows are. This also keeps the inside smooth.
            let radius = (radius * scale + blur * 0.5).min(r.w * 0.5).min(r.h * 0.5);
            let bounds = Rect::new(r.x - blur * 0.5, r.y - blur * 0.5, r.w + blur, r.h + blur);
            let params = [KIND_SHADOW, radius.max(0.0), blur, 0.0];
            (bounds, edges(r), color, Color::TRANSPARENT, params)
        }
        Primitive::Text { .. } | Primitive::Image { .. } => return None,
    };
    if bounds.intersect(clip).is_empty() {
        return None;
    }
    Some(pack(geometry, clip, color, border_color, params))
}

fn pack(
    geometry: [f32; 4],
    clip: Rect,
    color: Color,
    border_color: Color,
    params: [f32; 4],
) -> Instance {
    let mut out = [0.0; FLOATS];
    let parts = [geometry, edges(clip), color.0, border_color.0, params];
    for (slot, part) in out.as_chunks_mut::<4>().0.iter_mut().zip(parts) {
        *slot = part;
    }
    out
}

fn edges(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.x + r.w, r.y + r.h]
}

fn as_bytes<const N: usize>(values: &[[f32; N]]) -> &[u8] {
    // SAFETY: arrays of f32 have no padding, every byte of an f32 is
    // initialised, and u8 has no alignment requirement.
    unsafe { std::slice::from_raw_parts(values.as_ptr().cast(), size_of_val(values)) }
}

fn create_bind_group(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    globals: &wgpu::Buffer,
    atlas: &Atlas,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("scene"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(atlas.mask_view()),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(atlas.color_view()),
            },
        ],
    })
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("instances"),
        size: (capacity * size_of::<Instance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn create_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("primitives"),
        layout: None,
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Instance>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4
                ],
            })],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
