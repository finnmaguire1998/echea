//! An app's window: how it is opened and drawn, and how its top bar acts as a title bar.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use fq_gfx::{Color, Frame, Scene, WindowRenderer};
use fq_platform::reduces_motion;
use fq_ui::{
    look::Theme,
    tree::{Motion, PointerShape, Size},
};
use fq_window::Input;
use winit::{
    dpi::{LogicalSize, PhysicalPosition},
    event_loop::ActiveEventLoop,
    window::{CursorIcon, Window, WindowAttributes},
};

use crate::{pacer, zoom};

/// Room for the three buttons that macOS draws over the top left corner, in the system's
/// points.
pub const WINDOW_BUTTONS: f32 = 84.0;

/// How an app's main window starts.
pub struct MainWindow<'a> {
    pub title: &'a str,
    /// In the system's points, as is `smallest`.
    pub size: (f32, f32),
    pub smallest: (f32, f32),
    pub theme: Theme,
    /// The height of the app's top bar, which is also the window's title bar.
    pub bar_height: f32,
}

/// Opens the app's main window, with the top bar reaching up under its buttons. It is
/// hidden, so show it once whatever must come first has been done.
///
/// Call it once, for the program's only main window.
pub fn open_main(event_loop: &ActiveEventLoop, main: &MainWindow) -> Result<Window, String> {
    let attributes = Window::default_attributes()
        .with_title(main.title)
        .with_inner_size(LogicalSize::<f32>::from(main.size))
        .with_min_inner_size(LogicalSize::<f32>::from(main.smallest))
        .with_theme(Some(title_bar_style(main.theme)))
        // The window's view is changed below, which must come first.
        .with_visible(false);
    let attributes = blend_title_bar(attributes);
    // Each of the app's windows stays a window, whatever the system's settings say.
    #[cfg(target_os = "macos")]
    winit::platform::macos::ActiveEventLoopExtMacOS::set_allows_automatic_window_tabbing(
        event_loop, false,
    );
    let window = event_loop
        .create_window(attributes)
        .map_err(|e| format!("could not open a window: {e}"))?;
    // Both extend the class of the window's view. This one must find it
    // unchanged, and the other builds on whatever it finds.
    stop_system_drags(&window);
    keep_window_buttons_centred(&window, main.bar_height);
    Ok(window)
}

/// What belongs to one window alone. `P` says which of the app's windows it is.
pub struct Pane<P> {
    pub place: P,
    pub input: Input,
    /// How much everything was enlarged when last laid out.
    pub zoom: f32,
    // Declared before `window` so the surface is dropped first.
    pub gpu: Option<WindowRenderer>,
    pub window: Arc<Window>,
    /// It has the keyboard.
    pub focused: bool,
    /// The shape that the pointer was last given over it.
    pub pointer: PointerShape,
    /// When to draw the next frame, while something moves.
    pub next_draw: Option<Instant>,
    /// How long the window's screen shows each frame, if it says. The outer `None`
    /// means that it must be asked again.
    pub screen_frame: Option<Option<Duration>>,
}

impl<P> Pane<P> {
    pub fn new(place: P, window: Arc<Window>, gpu: WindowRenderer) -> Self {
        Self {
            place,
            input: Input::default(),
            zoom: 1.0,
            gpu: Some(gpu),
            window,
            focused: false,
            pointer: PointerShape::Usual,
            next_draw: None,
            screen_frame: None,
        }
    }

    /// The window's size in the system's points.
    pub fn size(&self) -> Size {
        let scale = self.window.scale_factor();
        let size = self.window.inner_size().to_logical(scale);
        Size::new(size.width, size.height)
    }

    /// Brings the window in front of the others, even out of the Dock.
    pub fn bring_forward(&self) {
        if self.window.is_minimized() == Some(true) {
            self.window.set_minimized(false);
        }
        self.window.focus_window();
    }

    /// Gives the pointer this shape while it is over the window.
    pub fn show_pointer(&mut self, shape: PointerShape) {
        if self.pointer != shape {
            self.pointer = shape;
            self.window.set_cursor(cursor(shape));
        }
    }

    /// Draws the part of the scene that starts at `corner`. `None` if the app is closing,
    /// and nothing can be drawn.
    pub fn draw(
        &mut self,
        scene: &Scene,
        corner: [f32; 2],
        background: Color,
    ) -> Option<Result<Frame, String>> {
        let scale = zoom::scale(self.window.scale_factor(), self.zoom) as f32;
        let gpu = self.gpu.as_mut()?;
        Some(gpu.draw_from(scene, corner, scale, background))
    }

    /// How long this window's screen shows each frame, if it says.
    pub fn frame_time(&mut self) -> Option<Duration> {
        let window = &self.window;
        *self
            .screen_frame
            .get_or_insert_with(|| screen_frame(window))
    }

    /// Call after a frame is drawn. While something is moving, this decides when to start
    /// the next one. `began` is when this one was started.
    pub fn pace(&mut self, began: Instant, moving: bool) {
        if !moving {
            self.screen_frame = None;
        } else if let Some(time) = self.gpu.as_ref().and_then(WindowRenderer::last_frame) {
            let preparing = time.asked.duration_since(began);
            let pause = pacer::pause(preparing, self.frame_time());
            self.next_draw = Some(time.ready + pause);
        }
    }
}

/// Where the pointer is while files are held over a window, in the program's own points.
/// Only macOS says.
pub fn pointer_while_dragging(window: &Window, zoom: f32) -> Option<[f32; 2]> {
    #[cfg(target_os = "macos")]
    if let Some(view) = fq_window::view(window) {
        // SAFETY: The view was just taken from a live `winit` window.
        let [x, y] = unsafe { fq_platform::drag::pointer(view) }?;
        return Some(zoom::to_studio([x as f32, y as f32], zoom));
    }
    let _ = (window, zoom);
    None
}

/// Acts on a press of the top bar as a title bar does: a double click enlarges the window,
/// and anything else starts to move it. `pressed_at` keeps where the window was when the
/// bar was last pressed.
pub fn press_title_bar(
    window: &Window,
    clicks: u32,
    pressed_at: &mut Option<PhysicalPosition<i32>>,
) {
    if window.fullscreen().is_some() {
        return;
    }
    // Clicks are counted by their place in the window, which stays the same
    // when the window moves. Two quick moves are not a double click.
    let place = window.outer_position().ok();
    let moved = std::mem::replace(pressed_at, place) != place;
    if clicks % 2 == 0 && !moved {
        window.set_maximized(!window.is_maximized());
    } else {
        // Not every system can do this. Then the window stays where it is.
        let _ = window.drag_window();
    }
}

/// The width that the system's buttons cover at the left of the top bar, in the system's
/// points. The system hides them in full screen.
pub fn window_buttons(window: &Window) -> f32 {
    let covered = cfg!(target_os = "macos") && window.fullscreen().is_none();
    if covered { WINDOW_BUTTONS } else { 0.0 }
}

pub fn cursor(shape: PointerShape) -> CursorIcon {
    match shape {
        PointerShape::Usual => CursorIcon::Default,
        PointerShape::Hand => CursorIcon::Pointer,
        PointerShape::Grab => CursorIcon::Grab,
        PointerShape::Grabbing => CursorIcon::Grabbing,
        PointerShape::Sideways => CursorIcon::EwResize,
        PointerShape::UpDown => CursorIcon::NsResize,
        PointerShape::Text => CursorIcon::Text,
        PointerShape::Cross => CursorIcon::Crosshair,
    }
}

/// What may move, as chosen in the system's settings.
pub fn motion() -> Motion {
    if reduces_motion() {
        Motion::FadesOnly
    } else {
        Motion::Full
    }
}

/// Matches the window's own buttons to the app's colours.
pub fn title_bar_style(theme: Theme) -> winit::window::Theme {
    if theme.is_dark() {
        winit::window::Theme::Dark
    } else {
        winit::window::Theme::Light
    }
}

/// How long the window's screen shows each frame, if it says.
fn screen_frame(window: &Window) -> Option<Duration> {
    let rate = window.current_monitor()?.refresh_rate_millihertz()?;
    (rate > 0).then(|| Duration::from_secs_f64(1_000.0 / f64::from(rate)))
}

/// Draws the app right up to the top of the window, under its buttons.
#[cfg(target_os = "macos")]
fn blend_title_bar(attributes: WindowAttributes) -> WindowAttributes {
    use winit::platform::macos::WindowAttributesExtMacOS;
    attributes
        .with_titlebar_transparent(true)
        .with_title_hidden(true)
        .with_fullsize_content_view(true)
}

#[cfg(not(target_os = "macos"))]
fn blend_title_bar(attributes: WindowAttributes) -> WindowAttributes {
    attributes
}

#[cfg(target_os = "macos")]
fn stop_system_drags(window: &Window) {
    if let Some(view) = fq_window::view(window) {
        // SAFETY: `window` is alive, and this is its view. `open_main` calls
        // this straight after making the window, before anything else uses it
        // and while it is still hidden.
        unsafe { fq_platform::title_bar::stop_system_drags(view) };
    }
}

#[cfg(not(target_os = "macos"))]
fn stop_system_drags(_: &Window) {}

#[cfg(target_os = "macos")]
fn keep_window_buttons_centred(window: &Window, bar_height: f32) {
    if let Some(view) = fq_window::view(window) {
        // SAFETY: `window` is alive, and this is its view.
        unsafe { fq_platform::title_bar::keep_buttons_centred(view, bar_height.into()) };
    }
}

#[cfg(not(target_os = "macos"))]
fn keep_window_buttons_centred(_: &Window, _: f32) {}

/// Keeps the system's buttons in the middle of the top bar. Call it before every frame.
#[cfg(target_os = "macos")]
pub fn centre_window_buttons(window: &Window, bar_height: f32, zoom: f32) {
    if let Some(view) = fq_window::view(window) {
        let height = f64::from(bar_height * zoom);
        // SAFETY: `window` is alive, and this is its view.
        unsafe { fq_platform::title_bar::centre_buttons(view, height) };
    }
}

/// Keeps the system's buttons in the middle of the top bar. Call it before every frame.
#[cfg(not(target_os = "macos"))]
pub fn centre_window_buttons(_: &Window, _: f32, _: f32) {}
