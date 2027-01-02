//! The instrument maker, a working name: a small app that turns recordings into an
//! instrument for Echea.

mod instrument;
mod loader;
// The menu bar is only on a Mac.
#[cfg(any(target_os = "macos", test))]
mod menus;
mod player;
mod project;
mod publish;
mod screen;
#[cfg(test)]
mod testing;

use std::{path::PathBuf, process::ExitCode, sync::Arc, thread, time::Instant};

use fq_gfx::{Frame, Scene, TextSystem, WindowRenderer};
use fq_platform::{
    audio::SystemOutput,
    control::OutputControl,
    dialogs,
    midi::{MidiError, MidiInput, SystemMidi},
};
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
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::WindowId,
};

use screen::{BAR_HEIGHT, Letter, SMALLEST_WINDOW, Screen};

const TITLE: &str = "Instrument maker";
/// The app's own folder, beside Echea's, so that each keeps its own settings.
const FOLDER: &str = "Echea Instrument Maker";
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
    /// There is news of the sound device.
    Sound,
    /// MIDI input has started, or could not.
    Midi(Result<Box<dyn MidiInput + Send>, MidiError>),
}

struct App {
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
    messages: EventLoopProxy<Message>,
    /// The keys that change what others do.
    held: ModifiersState,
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
        if !self.smoke_test {
            self.start_midi();
        }
        Ok(())
    }

    /// Starts listening to MIDI keyboards, the first time that this is called.
    fn start_midi(&mut self) {
        let Some(sender) = self.screen.take_midi_sender() else {
            return;
        };
        let receive = fq_shell::midi::receiver(sender);
        let messages = self.messages.clone();
        // Waking only fails when the app is closing.
        let done = move |input| drop(messages.send_event(Message::Midi(input)));
        let failed = done.clone();
        // On its own thread, because the first connection to the system's MIDI service
        // can be slow.
        let started = thread::Builder::new()
            .name("fq-midi-start".into())
            .spawn(move || {
                let mut input = SystemMidi::new();
                let started = input.start(receive);
                done(started.map(|()| Box::new(input) as Box<dyn MidiInput + Send>));
            });
        if let Err(error) = started {
            failed(Err(MidiError::System {
                operation: "start a thread",
                status: error.raw_os_error().unwrap_or(-1),
            }));
        }
    }

    /// Lets a letter of the computer's keyboard play a note.
    fn play_key(&mut self, event: &KeyEvent) {
        let held = self.held;
        let down = event.state == ElementState::Pressed;
        // A release is always taken, or the note would never end.
        let modified = held.super_key() || held.control_key() || held.alt_key();
        let PhysicalKey::Code(place) = event.physical_key else {
            return;
        };
        if let Some(letter) = letter(place)
            && (!down || !event.repeat && !modified)
            && self.screen.letter(letter, down)
        {
            self.redraw();
        }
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
            dialogs::tell("The instrument maker has to close", &detail);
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
            WindowEvent::ModifiersChanged(held) => {
                self.held = held.state();
                // macOS does not report keys that come up while Command is down.
                if self.held.super_key() && self.screen.release_all() {
                    self.redraw();
                }
                if let Some(pane) = &mut self.pane {
                    let scale = zoom::scale(pane.window.scale_factor(), pane.zoom);
                    pane.input.translate(&event, scale, Instant::now());
                }
            }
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
                    // This setting may have been changed in another app.
                    self.screen.set_motion(motion());
                } else {
                    // The button or a key may be released over another window.
                    self.send(&Event::PointerCancel);
                    self.screen.release_all();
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
                if let WindowEvent::KeyboardInput { event, .. } = event {
                    self.play_key(event);
                }
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, message: Message) {
        match message {
            #[cfg(target_os = "macos")]
            Message::Menu(id) => {
                if self.screen.choose_item(id) {
                    self.redraw();
                }
                self.choose_files();
            }
            #[cfg(target_os = "macos")]
            Message::Files(paths) => {
                self.screen.drop_files(&paths);
                self.redraw();
            }
            // `about_to_wait` takes the news in.
            Message::Sound => {}
            Message::Midi(input) => {
                let input = input.map(|input| input as Box<dyn MidiInput>);
                self.screen.midi_started(input);
            }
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
    let mut own = false;
    let real = || {
        own = true;
        dialogs::data_folder().map(|folder: PathBuf| folder.join(FOLDER))
    };
    let options = Options::read(std::env::args_os().skip(1), &[], real)?;
    let event_loop = EventLoop::<Message>::with_user_event()
        .build()
        .map_err(|e| format!("could not start the app: {e}"))?;
    let messages = event_loop.create_proxy();
    let wake = messages.clone();
    // Waking only fails when the app is closing.
    let wake = move || drop(wake.send_event(Message::Sound));
    let output = OutputControl::with_wake(SystemOutput::new(), wake);
    let mut screen = Screen::new(options.folder.as_deref(), Box::new(output));
    // Where Echea looks. A trial run keeps them in its own folder, as Echea's does.
    let library = if own {
        dialogs::library_folder().map(|library| library.join("Packs"))
    } else {
        options.folder.as_ref().map(|folder| folder.join("Sounds"))
    };
    if let Some(library) = library {
        screen.set_library(library);
    }
    let mut app = App {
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
        messages,
        held: ModifiersState::default(),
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
            eprintln!("Instrument maker: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What the key at this place does, whatever is printed on it, as in Echea.
fn letter(place: KeyCode) -> Option<Letter> {
    Some(Letter::Note(match place {
        KeyCode::KeyA => 0,
        KeyCode::KeyW => 1,
        KeyCode::KeyS => 2,
        KeyCode::KeyE => 3,
        KeyCode::KeyD => 4,
        KeyCode::KeyF => 5,
        KeyCode::KeyT => 6,
        KeyCode::KeyG => 7,
        KeyCode::KeyY => 8,
        KeyCode::KeyH => 9,
        KeyCode::KeyU => 10,
        KeyCode::KeyJ => 11,
        KeyCode::KeyK => 12,
        KeyCode::KeyO => 13,
        KeyCode::KeyL => 14,
        KeyCode::KeyP => 15,
        KeyCode::Semicolon => 16,
        KeyCode::KeyZ => return Some(Letter::OctaveDown),
        KeyCode::KeyX => return Some(Letter::OctaveUp),
        KeyCode::Digit5 => return Some(Letter::Softer),
        KeyCode::Digit6 => return Some(Letter::Harder),
        _ => return None,
    }))
}
