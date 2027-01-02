//! The mastering app, a working name: a small app that finishes songs, so that a release is
//! ready to share.

mod doc;
mod export;
// The menu bar is only on a Mac.
#[cfg(any(target_os = "macos", test))]
mod menus;
mod player;
mod screen;
mod sound;
#[cfg(test)]
mod testing;
mod worker;

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
    time::Instant,
};

use fq_format::handover;
use fq_gfx::{Frame, Scene, TextSystem, WindowRenderer};
#[cfg(target_os = "macos")]
use fq_platform::share;
use fq_platform::{apps, audio::SystemOutput, control::OutputControl, dialogs};
use fq_shell::{
    drops::Drops,
    options::Options,
    window::{self, MainWindow, Pane, motion, title_bar_style},
    zoom,
};
use fq_ui::{
    look::Theme,
    tree::{Event, Size},
};
use fq_window::WindowClipboard;
#[cfg(target_os = "macos")]
use winit::event_loop::EventLoopProxy;
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::WindowId,
};

use screen::{BAR_HEIGHT, SMALLEST_WINDOW, Screen};

const TITLE: &str = "Mastering";
/// The app's own folder, beside Echea's, so that each keeps its own settings.
const FOLDER: &str = "Echea Mastering";
/// How large the window is at first, in the system's points.
const FIRST_WINDOW: (f32, f32) = (1280.0, 800.0);

/// Wakes the app from outside its window's own events.
enum Message {
    /// Someone chose this from the menu bar.
    #[cfg(target_os = "macos")]
    Menu(usize),
    /// Someone chose these files to add.
    #[cfg(target_os = "macos")]
    Files(Vec<PathBuf>),
    /// Someone chose a folder to export into, or chose none.
    #[cfg(target_os = "macos")]
    Folder(Option<PathBuf>),
    /// There is news of the sound device, or of a song.
    News,
}

struct App {
    /// The folder that Echea and this app share.
    shared: Option<PathBuf>,
    /// Held while this app runs, so that Echea can tell that it does.
    _running: Option<handover::Running>,
    started: Instant,
    smoke_test: bool,
    screen: Screen,
    clipboard: WindowClipboard,
    text: TextSystem,
    scene: Scene,
    /// The window, once it is open.
    pane: Option<Pane<()>>,
    /// The theme that the title bar matches.
    theme: Theme,
    dropped: Drops,
    /// Where the window was when its top bar was last pressed.
    pressed_at: Option<PhysicalPosition<i32>>,
    #[cfg(target_os = "macos")]
    menu_bar: Option<fq_platform::menu::MenuBar>,
    #[cfg(target_os = "macos")]
    messages: EventLoopProxy<Message>,
    error: Option<String>,
}

impl App {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let window = window::open_main(
            event_loop,
            &MainWindow {
                title: TITLE,
                size: FIRST_WINDOW,
                smallest: SMALLEST_WINDOW,
                theme: self.theme,
                bar_height: BAR_HEIGHT,
            },
        )?;
        let window = Arc::new(window);
        let size = window.inner_size();
        let gpu = WindowRenderer::new(window.clone(), size.width, size.height)?;
        #[cfg(target_os = "macos")]
        if let Some(view) = fq_window::view(&window) {
            let messages = self.messages.clone();
            // This only fails when the app is closing.
            let chosen = move |id| drop(messages.send_event(Message::Menu(id)));
            // SAFETY: The view was just taken from a live `winit` window.
            self.menu_bar = unsafe { fq_platform::menu::MenuBar::new(view, menus::APP, chosen) };
        }
        window.set_visible(true);
        self.screen.set_motion(motion());
        window.request_redraw();
        let mut pane = Pane::new((), window, gpu);
        // Until the system says otherwise.
        pane.focused = true;
        self.pane = Some(pane);
        Ok(())
    }

    /// Asks for files to add, if someone wants to.
    fn choose_files(&mut self) {
        let wanted = self.screen.take_wants_files();
        #[cfg(target_os = "macos")]
        if wanted && let Some(view) = self.pane.as_ref().and_then(|p| fq_window::view(&p.window)) {
            let messages = self.messages.clone();
            // SAFETY: The view was just taken from a live `winit` window.
            unsafe {
                dialogs::choose_files(view, fq_media::EXTENSIONS, true, move |paths| {
                    // This only fails when the app is closing.
                    drop(messages.send_event(Message::Files(paths)));
                });
            }
        }
        // Only a Mac has the dialog.
        #[cfg(not(target_os = "macos"))]
        let _ = wanted;
    }

    /// Asks where to export to, and shows an exported folder, if someone wants either.
    fn ask_the_mac(&mut self) {
        let folder = self.screen.take_wants_folder();
        let reveal = self.screen.take_wants_reveal();
        #[cfg(target_os = "macos")]
        {
            if let Some(folder) = reveal {
                share::show_in_finder(&folder);
            }
            if folder
                && let Some(view) = self.pane.as_ref().and_then(|p| fq_window::view(&p.window))
            {
                let messages = self.messages.clone();
                // SAFETY: The view was just taken from a live `winit` window.
                unsafe {
                    dialogs::choose_folder(view, "Export here", move |folder| {
                        // This only fails when the app is closing.
                        drop(messages.send_event(Message::Folder(folder)));
                    });
                }
            }
        }
        // Only a Mac has the dialog and the Finder.
        #[cfg(not(target_os = "macos"))]
        let _ = (folder, reveal);
    }

    fn redraw(&self) {
        if let Some(pane) = self.pane.as_ref().filter(|pane| pane.next_draw.is_none()) {
            pane.window.request_redraw();
        }
    }

    fn send(&mut self, event: &Event) {
        if let Event::PointerDown { point, clicks, .. } = event
            && cfg!(target_os = "macos")
            && self.screen.moves_window(*point)
            && let Some(pane) = &self.pane
        {
            window::press_title_bar(&pane.window, *clicks, &mut self.pressed_at);
            return;
        }
        if self
            .screen
            .event(event, &mut self.text, &mut self.clipboard)
        {
            self.redraw();
        }
        self.choose_files();
        self.ask_the_mac();
        self.show_pointer();
    }

    fn show_pointer(&mut self) {
        let shape = self.screen.pointer_shape();
        if let Some(pane) = &mut self.pane {
            pane.show_pointer(shape);
        }
    }

    /// Prepares the next frame, which shows this time.
    fn arrange(&mut self, now: Instant) {
        let Some(pane) = &mut self.pane else { return };
        let theme = self.screen.theme();
        if std::mem::replace(&mut self.theme, theme) != theme {
            pane.window.set_theme(Some(title_bar_style(theme)));
        }
        let size = pane.size();
        let scale = self.screen.zoom_for(size);
        let before = std::mem::replace(&mut pane.zoom, scale);
        if before != scale {
            pane.input.rescale(before / scale);
            // Whatever is being dragged is somewhere else now.
            self.screen
                .event(&Event::PointerCancel, &mut self.text, &mut self.clipboard);
        }
        let [width, height] = zoom::to_studio([size.w, size.h], scale);
        self.screen
            .set_window_buttons(window::window_buttons(&pane.window) / scale);
        self.screen.set_time(now);
        self.screen.layout(Size::new(width, height), &mut self.text);
        self.scene.clear();
        self.screen.paint(&mut self.scene);
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        let began = Instant::now();
        if let Some(pane) = &mut self.pane {
            pane.next_draw = None;
        }
        self.arrange(began);
        // What is under a still pointer may have changed.
        self.show_pointer();
        let Some(pane) = &mut self.pane else { return };
        window::centre_window_buttons(&pane.window, BAR_HEIGHT, pane.zoom);
        let Some(drawn) = pane.draw(&self.scene, [0.0; 2], self.theme.window()) else {
            return;
        };
        match drawn {
            Ok(Frame::Drawn(_)) if self.smoke_test => {
                let ms = self.started.elapsed().as_millis();
                let name = pane.gpu.as_ref().map(WindowRenderer::adapter_name);
                println!("first frame after {ms} ms on {}", name.unwrap_or_default());
                self.smoke_test = false;
                event_loop.exit();
            }
            Ok(Frame::Drawn(_)) => pane.pace(began, self.screen.is_moving(began)),
            Ok(Frame::Retry) => pane.window.request_redraw(),
            Ok(Frame::Hidden) => {}
            Err(error) => self.fail(event_loop, error),
        }
    }

    /// Closes the app, after showing why. Someone who opened it from Finder would not
    /// see the terminal.
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        // Nothing can be drawn any more.
        self.pane = None;
        if !self.smoke_test {
            let detail = format!("The reason: {error}.");
            #[cfg(target_os = "macos")]
            dialogs::tell("The mastering app has to close", &detail);
            #[cfg(not(target_os = "macos"))]
            let _ = detail;
        }
        self.error = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler<Message> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.pane.is_none()
            && self.error.is_none()
            && let Err(error) = self.open(event_loop)
        {
            self.fail(event_loop, error);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(pane) = &mut self.pane else { return };
        match &event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut pane.gpu {
                    gpu.resize(size.width, size.height);
                }
                pane.window.request_redraw();
            }
            WindowEvent::Focused(active) => {
                let active = *active;
                pane.focused = active;
                // The screen's rate may have been changed in another app.
                pane.screen_frame = None;
                self.screen.set_window_active(active);
                if active {
                    self.screen.look_now();
                    // This setting may have been changed in another app.
                    self.screen.set_motion(motion());
                } else {
                    // The button may be released over another window.
                    self.send(&Event::PointerCancel);
                }
                self.redraw();
            }
            // It may be on another screen now.
            WindowEvent::Moved(_) => pane.screen_frame = None,
            WindowEvent::Occluded(false) => pane.window.request_redraw(),
            WindowEvent::RedrawRequested => self.draw(event_loop),
            WindowEvent::HoveredFile(_) => {
                if self.screen.hover_files(true) {
                    self.redraw();
                }
            }
            WindowEvent::HoveredFileCancelled => {
                if self.screen.hover_files(false) {
                    self.redraw();
                }
            }
            WindowEvent::DroppedFile(path) => {
                // Where they were dropped does not matter here.
                self.dropped.add(path.clone(), || None);
            }
            event => {
                let scale = zoom::scale(pane.window.scale_factor(), pane.zoom);
                for translated in pane.input.translate(event, scale, Instant::now()) {
                    self.send(&translated);
                }
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, message: Message) {
        match message {
            #[cfg(target_os = "macos")]
            Message::Menu(id) => {
                if let Some(choice) = self.screen.choices().get(id)
                    && self.screen.choose(*choice)
                {
                    self.redraw();
                }
                self.choose_files();
            }
            #[cfg(target_os = "macos")]
            Message::Folder(folder) => {
                self.screen.export_to(folder);
                self.redraw();
            }
            #[cfg(target_os = "macos")]
            Message::Files(paths) => {
                self.screen.drop_files(&paths);
                self.redraw();
            }
            // `about_to_wait` takes the news in.
            Message::News => {}
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        let now = Instant::now();
        let due = |next: &mut Instant| *next <= now;
        if let Some(pane) = &mut self.pane
            && pane.next_draw.take_if(due).is_some()
        {
            pane.window.request_redraw();
        } else if matches!(cause, StartCause::ResumeTimeReached { .. }) && self.screen.update(now) {
            self.redraw();
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.screen.shutdown();
    }

    /// Sleeps until something happens, so that an idle app uses no processor time.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some((paths, _)) = self.dropped.take() {
            self.screen.drop_files(&paths);
            if let Some(pane) = &self.pane {
                // The other app is still in front.
                pane.window.focus_window();
            }
            self.redraw();
        }
        if self.screen.take_wants_echea() {
            let shared = self.shared.as_deref();
            let running =
                shared.and_then(|shared| handover::who_runs(shared, handover::App::Echea));
            if let Err(error) = apps::open_app("echea", running) {
                self.screen.echea_failed(&error);
                self.redraw();
            }
        }
        // Sound, reading and keyboards may all have news.
        if self.screen.update(Instant::now()) {
            self.redraw();
        }
        #[cfg(target_os = "macos")]
        if let (Some(bar), Some(pane)) = (&mut self.menu_bar, &self.pane) {
            let full_screen = pane.window.fullscreen().is_some();
            bar.show(menus::menus(&self.screen, full_screen));
        }
        let now = Instant::now();
        let next_draw = self.pane.as_ref().and_then(|pane| pane.next_draw);
        let due = self.screen.due(now).and_then(|time| now.checked_add(time));
        event_loop.set_control_flow(match next_draw.into_iter().chain(due).min() {
            Some(next) => ControlFlow::WaitUntil(next),
            None => ControlFlow::Wait,
        });
    }
}

fn run() -> Result<(), String> {
    let started = Instant::now();
    let real = || dialogs::data_folder().map(|folder: PathBuf| folder.join(FOLDER));
    let options = Options::read(std::env::args_os().skip(1), &[], real)?;
    let event_loop = EventLoop::<Message>::with_user_event()
        .build()
        .map_err(|e| format!("could not start the app: {e}"))?;
    let messages = event_loop.create_proxy();
    let wake = messages.clone();
    // Waking only fails when the app is closing.
    let wake = move || drop(wake.send_event(Message::News));
    let news = messages.clone();
    let news = move || drop(news.send_event(Message::News));
    let output = OutputControl::with_wake(SystemOutput::new(), wake);
    let mut screen = Screen::new(options.folder.as_deref(), Box::new(output), news);
    // Beside the app's own folder, so that a trial run keeps to itself.
    let shared = options.folder.as_deref().and_then(Path::parent);
    let shared = shared.map(handover::folder);
    let running = shared
        .as_deref()
        .and_then(|shared| handover::running_now(shared, handover::App::Mastering));
    screen.set_handover(shared.clone());
    let mut app = App {
        shared,
        _running: running,
        started,
        smoke_test: options.smoke_test,
        theme: screen.theme(),
        screen,
        clipboard: WindowClipboard::default(),
        text: TextSystem::default(),
        scene: Scene::default(),
        pane: None,
        dropped: Drops::default(),
        pressed_at: None,
        #[cfg(target_os = "macos")]
        menu_bar: None,
        #[cfg(target_os = "macos")]
        messages,
        error: None,
    };
    event_loop.set_control_flow(ControlFlow::Wait);
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("the app stopped unexpectedly: {e}"))?;
    app.error.map_or(Ok(()), Err)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Mastering: {error}");
            ExitCode::FAILURE
        }
    }
}
