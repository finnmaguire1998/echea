//! Connects a window to the GPU.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use crate::{Color, FrameStats, Renderer, Scene, block_on::block_on};

/// How many times in a row to connect to the graphics device again.
const MOST_REBUILDS: u32 = 3;

/// What happened when a frame was requested.
pub enum Frame {
    Drawn(FrameStats),
    /// The window is not visible, so there is nothing to do until it is.
    Hidden,
    /// The surface was not ready. Ask for another frame.
    Retry,
}

/// When a frame asked the display for room, and when it got it.
#[derive(Clone, Copy, Debug)]
pub struct FrameTime {
    pub asked: Instant,
    pub ready: Instant,
}

/// How an attempt to draw a frame ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Drawn,
    /// The window is covered, or the display was busy.
    Waiting,
    /// The surface no longer matches the window.
    Outdated,
    SurfaceLost,
    DeviceLost,
}

/// What to do before the next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Nothing,
    Configure,
    ReplaceSurface,
    Rebuild,
    GiveUp,
}

/// Remembers the faults that no frame has recovered from yet.
#[derive(Default)]
struct Recovery {
    /// The surface was replaced, and the new one has not worked yet.
    replaced: bool,
    /// Attempts to replace everything since a frame was last drawn.
    rebuilds: u32,
}

impl Recovery {
    fn after(&mut self, outcome: Outcome) -> Action {
        match outcome {
            Outcome::Drawn => {
                *self = Self::default();
                Action::Nothing
            }
            Outcome::Waiting => {
                self.replaced = false;
                Action::Nothing
            }
            Outcome::Outdated => Action::Configure,
            // Losing it again straight away means a new surface does not help.
            Outcome::SurfaceLost if self.replaced => Action::GiveUp,
            Outcome::SurfaceLost => {
                self.replaced = true;
                Action::ReplaceSurface
            }
            Outcome::DeviceLost if self.rebuilds == MOST_REBUILDS => Action::GiveUp,
            Outcome::DeviceLost => {
                self.rebuilds += 1;
                // Rebuilding makes a new surface too.
                self.replaced = false;
                Action::Rebuild
            }
        }
    }
}

/// The size to draw at, in pixels: the window's own, or the largest of the same
/// shape that the graphics device allows. The system stretches it to fit.
fn surface_size([width, height]: [u32; 2], limit: u32) -> [u32; 2] {
    // A minimised window can report zero, which is not a valid surface size.
    let size = [width.max(1), height.max(1)];
    let longest = size[0].max(size[1]);
    if longest <= limit {
        return size;
    }
    let shrink = f64::from(limit) / f64::from(longest);
    size.map(|side| ((f64::from(side) * shrink).round() as u32).clamp(1, limit))
}

/// How many pixels of the surface to use for each point, so that everything appears
/// where it can be clicked once the surface is stretched over the window.
fn surface_scale(scale: f32, window: [u32; 2], surface: [u32; 2]) -> f32 {
    let longest = |[width, height]: [u32; 2]| width.max(height).max(1) as f32;
    scale * longest(surface) / longest(window)
}

/// A connection to the graphics device. Public only for a test that must run in a
/// program of its own.
#[doc(hidden)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Set if the whole graphics device stops working, not just the surface.
    lost: Arc<AtomicBool>,
    /// The longest side that a surface can have.
    limit: u32,
}

impl Gpu {
    /// `times_gpu` asks for [`FrameStats::gpu_ms`], where the device can measure it.
    pub fn connect(adapter: &wgpu::Adapter, times_gpu: bool) -> Result<Self, String> {
        let limit = adapter.limits().max_texture_dimension_2d;
        let wanted = if times_gpu {
            Renderer::OPTIONAL_FEATURES
        } else {
            wgpu::Features::empty()
        };
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & wanted,
            required_limits: wgpu::Limits {
                max_texture_dimension_2d: limit,
                ..Default::default()
            },
            ..Default::default()
        }))
        .map_err(|e| format!("could not use the graphics device: {e}"))?;
        let lost = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&lost);
        device.set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
        // Whatever was being done when the device was lost can fail in other ways
        // too. Any other error is a mistake in our code, so panic as `wgpu` would.
        let flag = Arc::clone(&lost);
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            assert!(flag.load(Ordering::Acquire), "wgpu error: {error}");
        }));
        Ok(Self {
            device,
            queue,
            lost,
            limit,
        })
    }

    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }
}

type SharedWindow = Arc<dyn wgpu::DisplayAndWindowHandle>;

/// Everything that is lost with the graphics device. Several windows can share it.
struct Graphics {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    gpu: Gpu,
    renderer: Renderer,
    /// The colour format that the renderer draws in.
    format: wgpu::TextureFormat,
    /// Goes up each time everything is made again. Surfaces made before that are of no use.
    generation: u32,
}

impl Graphics {
    /// Connects to a window of this size. The surface must be configured before
    /// it is used, but only after any earlier one for the window is dropped.
    fn connect(
        target: wgpu::SurfaceTarget<'static>,
        size: [u32; 2],
        times_gpu: bool,
    ) -> Result<(Self, Surface), String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(target)
            .map_err(|e| format!("could not draw to the window: {e}"))?;
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("no suitable graphics device was found: {e}"))?;
        let gpu = Gpu::connect(&adapter, times_gpu)?;
        let [width, height] = surface_size(size, gpu.limit);
        let config = surface
            .get_default_config(&adapter, width, height)
            .ok_or("the graphics device cannot draw to this window")?;
        let graphics = Self {
            renderer: Renderer::new(&gpu.device, &gpu.queue, config.format),
            instance,
            adapter,
            gpu,
            format: config.format,
            generation: 0,
        };
        let surface = Surface {
            surface,
            config,
            generation: 0,
        };
        Ok((graphics, surface))
    }

    /// Makes a surface for another window, or a new one for the same. It must be
    /// configured as after [`connect`](Self::connect).
    fn surface(&self, window: SharedWindow, size: [u32; 2]) -> Result<Surface, String> {
        let surface = self
            .instance
            .create_surface(window)
            .map_err(|e| format!("could not draw to the window: {e}"))?;
        let [width, height] = surface_size(size, self.gpu.limit);
        let mut config = surface
            .get_default_config(&self.adapter, width, height)
            .ok_or("the graphics device cannot draw to this window")?;
        // One renderer draws for every window, and it knows only this format.
        config.format = self.format;
        Ok(Surface {
            surface,
            config,
            generation: self.generation,
        })
    }

    /// Prepares a new surface. A window can only have one configured surface.
    fn configure_new(&self, surface: &Surface) -> Result<(), String> {
        // By default `wgpu` panics if this fails, so catch the error instead. It
        // does not report a lost device here.
        let invalid = self
            .gpu
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let no_memory = self
            .gpu
            .device
            .push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        surface.configure(&self.gpu);
        // The last one added must be removed first.
        let no_memory = block_on(no_memory.pop());
        if let Some(error) = no_memory.or(block_on(invalid.pop())) {
            return Err(format!("could not draw to the window: {error}"));
        }
        Ok(())
    }
}

/// What one window shows its frames on.
struct Surface {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// The [`Graphics::generation`] that it was made with.
    generation: u32,
}

impl Surface {
    fn configure(&self, gpu: &Gpu) {
        self.surface.configure(&gpu.device, &self.config);
    }
}

/// Draws scenes to a window.
pub struct WindowRenderer {
    surface: Surface,
    graphics: Rc<RefCell<Graphics>>,
    /// Kept so that lost graphics can be made again. `None` if the window came
    /// in a form that cannot be shared.
    window: Option<SharedWindow>,
    /// The window's size in display pixels.
    size: [u32; 2],
    times_gpu: bool,
    recovery: Recovery,
    /// Why the latest attempt to replace everything failed, if it did.
    rebuild_error: Option<String>,
    last_frame: Option<FrameTime>,
}

impl WindowRenderer {
    /// `width` and `height` are the window's size in display pixels.
    pub fn new(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        Self::connect(window.into(), [width, height], false)
    }

    /// The same, but also measures [`FrameStats::gpu_ms`]. That is extra work in every
    /// frame, so it is only for tools that show the result.
    pub fn with_gpu_times(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        Self::connect(window.into(), [width, height], true)
    }

    fn connect(
        window: wgpu::SurfaceTarget<'static>,
        size: [u32; 2],
        times_gpu: bool,
    ) -> Result<Self, String> {
        let (target, window) = match window {
            wgpu::SurfaceTarget::DisplayAndWindow(window) => {
                let window = SharedWindow::from(window);
                (Arc::clone(&window).into(), Some(window))
            }
            other => (other, None),
        };
        let (graphics, surface) = Graphics::connect(target, size, times_gpu)?;
        graphics.configure_new(&surface)?;
        Ok(Self {
            surface,
            graphics: Rc::new(RefCell::new(graphics)),
            window,
            size,
            times_gpu,
            recovery: Recovery::default(),
            rebuild_error: None,
            last_frame: None,
        })
    }

    /// Draws to another window too, with the same graphics device, renderer and letters.
    /// Only the surface is its own. Either can be dropped first.
    pub fn beside(
        &self,
        window: impl wgpu::DisplayAndWindowHandle + 'static,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let window: SharedWindow = Arc::new(window);
        let size = [width, height];
        let graphics = self.graphics.borrow();
        let mut surface = graphics.surface(Arc::clone(&window), size)?;
        // One frame fewer waits to be shown than in the main window, which saves a picture
        // as large as the window.
        surface.config.desired_maximum_frame_latency = 1;
        graphics.configure_new(&surface)?;
        Ok(Self {
            surface,
            graphics: Rc::clone(&self.graphics),
            window: Some(window),
            size,
            times_gpu: self.times_gpu,
            recovery: Recovery::default(),
            rebuild_error: None,
            last_frame: None,
        })
    }

    pub fn adapter_name(&self) -> String {
        self.graphics.borrow().adapter.get_info().name
    }

    /// When the latest frame was drawn. `None` until there has been one.
    pub fn last_frame(&self) -> Option<FrameTime> {
        self.last_frame
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = [width, height];
        let graphics = self.graphics.borrow();
        let [width, height] = surface_size(self.size, graphics.gpu.limit);
        self.surface.config.width = width;
        self.surface.config.height = height;
        // One of an earlier device is replaced before the next frame, at this size.
        if self.surface.generation == graphics.generation {
            self.surface.configure(&graphics.gpu);
        }
    }

    /// Breaks the connection to the graphics device, to try recovering from it.
    #[cfg(debug_assertions)]
    pub fn lose_device(&self) {
        let graphics = self.graphics.borrow();
        graphics.gpu.device.destroy();
        // The loss is only reported once all earlier work is done.
        let _ = graphics
            .gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely());
    }

    fn is_lost(&self) -> bool {
        self.graphics.borrow().gpu.is_lost()
    }

    /// Makes a new surface for the same window.
    fn replace_surface(&mut self) -> Result<(), String> {
        let window = self.window.clone().ok_or("the window cannot be reused")?;
        let graphics = self.graphics.borrow();
        let latency = self.surface.config.desired_maximum_frame_latency;
        // Assigning drops the old surface before the new one is configured.
        self.surface = graphics.surface(window, self.size)?;
        self.surface.config.desired_maximum_frame_latency = latency;
        graphics.configure_new(&self.surface)
    }

    /// Connects to the graphics device again, or to another one, for every window that
    /// shares it. If that fails, the device still counts as lost.
    fn rebuild(&mut self) -> Result<(), String> {
        let window = self.window.clone().ok_or("the window cannot be reused")?;
        let (mut new, mut surface) = Graphics::connect(window.into(), self.size, self.times_gpu)?;
        let mut graphics = self.graphics.borrow_mut();
        new.generation = graphics.generation + 1;
        surface.config.desired_maximum_frame_latency =
            self.surface.config.desired_maximum_frame_latency;
        surface.generation = new.generation;
        // Assigning drops the old surface before the new one is configured.
        self.surface = surface;
        *graphics = new;
        graphics.configure_new(&self.surface).inspect_err(|_| {
            graphics.gpu.lost.store(true, Ordering::Release);
        })
    }

    /// Draws a scene, first waiting until the display can take a new frame.
    ///
    /// Recovers from lost graphics, and then asks for another frame. An error means
    /// that it could not, so do not draw again.
    pub fn draw(&mut self, scene: &Scene, scale: f32, background: Color) -> Result<Frame, String> {
        self.draw_from(scene, [0.0; 2], scale, background)
    }

    /// The same, but with this point of the scene in the window's top left corner.
    pub fn draw_from(
        &mut self,
        scene: &Scene,
        corner: [f32; 2],
        scale: f32,
        background: Color,
    ) -> Result<Frame, String> {
        // Another window found the device lost, and made everything but this again.
        if self.surface.generation != self.graphics.borrow().generation {
            self.replace_surface_unless_lost()?;
        }
        let (outcome, frame) = self.try_draw(scene, corner, scale, background)?;
        match self.recovery.after(outcome) {
            Action::Nothing => {}
            Action::Configure => self.surface.configure(&self.graphics.borrow().gpu),
            Action::ReplaceSurface => self.replace_surface_unless_lost()?,
            Action::Rebuild => self.rebuild_error = self.rebuild().err(),
            Action::GiveUp => {
                return Err(match self.rebuild_error.take() {
                    _ if outcome == Outcome::SurfaceLost => {
                        "lost the connection to the display".into()
                    }
                    Some(error) => format!("the graphics device stopped working: {error}"),
                    None => "the graphics device keeps failing".into(),
                });
            }
        }
        Ok(frame)
    }

    /// Only fails if the device still works. Else the next attempt to draw finds out that it
    /// is lost, and replaces everything.
    fn replace_surface_unless_lost(&mut self) -> Result<(), String> {
        match self.replace_surface() {
            Err(_) if self.is_lost() => Ok(()),
            result => result,
        }
    }

    fn try_draw(
        &mut self,
        scene: &Scene,
        corner: [f32; 2],
        scale: f32,
        background: Color,
    ) -> Result<(Outcome, Frame), String> {
        use wgpu::CurrentSurfaceTexture as Current;
        let graphics = &mut *self.graphics.borrow_mut();
        // Asking a surface that could not be configured for a frame would panic.
        if graphics.gpu.is_lost() {
            return Ok((Outcome::DeviceLost, Frame::Retry));
        }
        let asked = Instant::now();
        let texture = match self.surface.surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => texture,
            Current::Occluded => return Ok((Outcome::Waiting, Frame::Hidden)),
            Current::Timeout => return Ok((Outcome::Waiting, Frame::Retry)),
            Current::Outdated => return Ok((Outcome::Outdated, Frame::Retry)),
            // `wgpu` has no answer of its own for a lost device.
            _ if graphics.gpu.is_lost() => return Ok((Outcome::DeviceLost, Frame::Retry)),
            Current::Lost => return Ok((Outcome::SurfaceLost, Frame::Retry)),
            other => return Err(format!("lost the connection to the display: {other:?}")),
        };
        let ready = Instant::now();
        // Smaller than the window if that is too large, so that everything still
        // appears where it can be clicked.
        let surface = [self.surface.config.width, self.surface.config.height];
        let scale = surface_scale(scale, self.size, surface);
        let view = texture.texture.create_view(&Default::default());
        let renderer = &mut graphics.renderer;
        let stats = renderer.render_from(scene, corner, scale, background, &view);
        graphics.gpu.queue.present(texture);
        if graphics.gpu.is_lost() {
            return Ok((Outcome::DeviceLost, Frame::Retry));
        }
        self.last_frame = Some(FrameTime { asked, ready });
        Ok((Outcome::Drawn, Frame::Drawn(stats)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_surface_is_replaced_once() {
        let mut recovery = Recovery::default();
        assert_eq!(recovery.after(Outcome::SurfaceLost), Action::ReplaceSurface);
        assert_eq!(recovery.after(Outcome::SurfaceLost), Action::GiveUp);
    }

    #[test]
    fn a_surface_that_worked_can_be_replaced_again() {
        for worked in [Outcome::Drawn, Outcome::Waiting] {
            let mut recovery = Recovery::default();
            recovery.after(Outcome::SurfaceLost);
            assert_eq!(recovery.after(worked), Action::Nothing);
            assert_eq!(recovery.after(Outcome::SurfaceLost), Action::ReplaceSurface);
        }
    }

    #[test]
    fn a_lost_device_is_rebuilt_three_times_in_a_row_at_most() {
        let mut recovery = Recovery::default();
        for _ in 0..3 {
            assert_eq!(recovery.after(Outcome::DeviceLost), Action::Rebuild);
            // None of these shows that the new device can draw.
            assert_eq!(recovery.after(Outcome::Waiting), Action::Nothing);
            assert_eq!(recovery.after(Outcome::Outdated), Action::Configure);
            assert_eq!(recovery.after(Outcome::SurfaceLost), Action::ReplaceSurface);
        }
        assert_eq!(recovery.after(Outcome::DeviceLost), Action::GiveUp);
    }

    #[test]
    fn a_drawn_frame_starts_the_count_again() {
        let mut recovery = Recovery::default();
        for _ in 0..5 {
            assert_eq!(recovery.after(Outcome::DeviceLost), Action::Rebuild);
            assert_eq!(recovery.after(Outcome::DeviceLost), Action::Rebuild);
            assert_eq!(recovery.after(Outcome::Drawn), Action::Nothing);
        }
    }

    #[test]
    fn surfaces_stay_within_the_limit_and_keep_their_shape() {
        assert_eq!(surface_size([0, 0], 8192), [1, 1]);
        assert_eq!(surface_size([1280, 0], 8192), [1280, 1]);
        assert_eq!(surface_size([8192, 8192], 8192), [8192, 8192]);
        assert_eq!(surface_size([8193, 8193], 8192), [8192, 8192]);
        assert_eq!(surface_size([8193, 100], 8192), [8192, 100]);
        // Two 5K displays side by side.
        assert_eq!(surface_size([10240, 2880], 8192), [8192, 2304]);
        assert_eq!(surface_size([2880, 10240], 8192), [2304, 8192]);
        assert_eq!(surface_size([u32::MAX, 1], 8192), [8192, 1]);
    }

    #[test]
    fn everything_appears_where_it_is_clicked() {
        let scale = 2.0;
        for window in [
            [0, 0],
            [2560, 1600],
            [8192, 100],
            [8193, 5000],
            [10240, 2880],
            [2880, 10240],
        ] {
            let surface = surface_size(window, 8192);
            let drawn_at = surface_scale(scale, window, surface);
            for side in 0..2 {
                // The system stretches each side of the surface to the window's.
                let stretch = window[side].max(1) as f32 / surface[side] as f32;
                // The far edge, in points, is where any error would be largest.
                let clicked = window[side] as f32;
                let shown = clicked / scale * drawn_at * stretch;
                assert!((shown - clicked).abs() < 1.0, "{window:?}: {shown}");
            }
        }
    }
}
