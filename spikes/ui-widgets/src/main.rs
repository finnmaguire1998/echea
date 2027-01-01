//! Shows every widget in a window, for trying them by hand.
//!
//! ```text
//! cargo run --release -p ui-widgets
//! ```
//!
//! Everything the widgets report is printed, along with where the input
//! method's window should go. On a Mac, Control-Command-Space opens the emoji
//! picker.
//!
//! Screen readers such as VoiceOver can use every widget. What they ask for is
//! printed too.

mod status;

use std::{process::ExitCode, sync::Arc, time::Instant};

use fq_gfx::{Color, Frame, Scene, TextSystem, WindowRenderer};
use fq_ui::{
    access::Access,
    button::Button,
    column::Column,
    list::List,
    menu::{MenuButton, MenuItem},
    scroll::ScrollArea,
    slider::Slider,
    text_field::TextField,
    tree::{Action, Event, Outcome, Services, Size, Tree, WidgetId},
};
use fq_window::{Input, TextInput, WindowClipboard};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{self, Window},
};

use status::Status;

/// Wakes the program from outside its window's own events.
enum Wake {
    /// There is inserted text to collect.
    #[cfg(target_os = "macos")]
    Text,
    ScreenReader(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Wake {
    fn from(event: accesskit_winit::Event) -> Self {
        Self::ScreenReader(event)
    }
}

struct Ids {
    name: WidgetId,
    notes: WidgetId,
    clear: WidgetId,
    add: WidgetId,
    sound: WidgetId,
    volume: WidgetId,
    tracks: WidgetId,
    status: WidgetId,
}

fn build() -> (Tree, Ids) {
    let mut tree = Tree::new(Column);
    let root = tree.root();
    let tracks = [
        "Kick",
        "Snare",
        "Hi-hat",
        "Bass",
        "Piano",
        "Strings",
        "日本語",
        "العربية",
        "Vocals 🎤",
        "Choir",
        "Reverb",
        "Master",
    ];
    let add = vec![
        MenuItem::new("Synth track").shortcut("⌘T"),
        MenuItem::new("Audio track"),
        MenuItem::new("Copy of this track").disabled(),
        MenuItem::new("Marker").shortcut("⌘M").line_above(),
    ];
    let sounds = (1..=40).map(|i| MenuItem::new(format!("Sound {i}")));
    // Outside the panel, so that it can always be seen.
    let status = tree.add(root, Status::new("Press Tab to move between controls."));
    let panel = tree.add(root, ScrollArea::new("Controls").gap(16.0));
    let ids = Ids {
        name: tree.add(panel, TextField::new("Song name", "Untitled")),
        notes: tree.add(panel, TextField::new("Notes", "Anything else")),
        clear: tree.add(panel, Button::new("Clear both fields")),
        add: tree.add(panel, MenuButton::new("Add", add)),
        sound: tree.add(
            panel,
            MenuButton::choice("Choose a sound", sounds.collect(), Some(29)).width(160.0),
        ),
        volume: tree.add(panel, Slider::new("Volume", " dB", -60.0..=6.0, 0.5, 0.0)),
        tracks: tree.add(
            panel,
            List::new("Tracks", tracks.map(String::from).to_vec(), 6),
        ),
        status,
    };
    (tree, ids)
}

struct App {
    tree: Tree,
    ids: Ids,
    input: Input,
    text: TextSystem,
    clipboard: WindowClipboard,
    typing: TextInput,
    scene: Scene,
    proxy: winit::event_loop::EventLoopProxy<Wake>,
    access: Access,
    screen_reader: Option<accesskit_winit::Adapter>,
    // Declared before `window` so the surface is dropped first.
    gpu: Option<WindowRenderer>,
    window: Option<Arc<Window>>,
    active: bool,
    error: Option<String>,
}

impl App {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let attributes = Window::default_attributes()
            .with_title("Freequency widgets")
            .with_inner_size(LogicalSize::new(480.0, 650.0))
            // Screen reader support must be ready before the window is shown.
            .with_visible(false);
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| format!("could not open a window: {e}"))?;
        // This and `text_input::watch` both extend the class of the window's
        // view. This has to come first, and the other then builds on it.
        self.screen_reader = Some(accesskit_winit::Adapter::with_event_loop_proxy(
            event_loop,
            &window,
            self.proxy.clone(),
        ));
        let window = Arc::new(window);
        let size = window.inner_size();
        self.gpu = Some(WindowRenderer::new(
            window.clone(),
            size.width,
            size.height,
        )?);
        #[cfg(target_os = "macos")]
        {
            let proxy = self.proxy.clone();
            // Waking only fails when the program is closing.
            let wake = move || drop(proxy.send_event(Wake::Text));
            self.typing.watch(&window, wake);
        }
        window.set_visible(true);
        window.request_redraw();
        self.window = Some(window);
        Ok(())
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        self.error = Some(error);
        event_loop.exit();
    }

    fn send(&mut self, event: &Event) {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        let outcome = self.tree.event(event, &mut services);
        if !matches!(event, Event::PointerMove { .. }) && outcome.redraw {
            println!("{event:?}");
        }
        self.respond(outcome);
    }

    fn respond(&mut self, outcome: Outcome) {
        for (id, action) in &outcome.actions {
            let message = self.describe(*id, action);
            println!("  {message}");
            self.set_status(message);
            if *id == self.ids.clear {
                for id in [self.ids.name, self.ids.notes] {
                    let mut services = Services {
                        text: &mut self.text,
                        clipboard: &mut self.clipboard,
                    };
                    let outcome =
                        self.tree
                            .change(id, &mut services, |field: &mut TextField, ctx| {
                                field.set_text("", ctx);
                            });
                    self.respond(outcome);
                }
            }
        }
        if let Some(error) = outcome.error {
            eprintln!("{error}");
            self.set_status(error);
        }
        let Some(window) = &self.window else { return };
        if outcome.reset_input_method {
            println!("  the input method was reset");
            self.typing.reset(window);
        }
        if outcome.redraw {
            window.request_redraw();
            // macOS does not draw a covered window, but it can still be typed in.
            self.arrange();
        }
    }

    /// Passes on text that `winit` did not report.
    fn insert_waiting(&mut self) {
        while let Some(event) = self.typing.next() {
            println!("text that winit did not report");
            self.send(&event);
        }
    }

    fn describe(&self, id: WidgetId, action: &Action) -> String {
        let name = match id {
            id if id == self.ids.name => "Song name",
            id if id == self.ids.notes => "Notes",
            id if id == self.ids.volume => "Volume",
            id if id == self.ids.tracks => "Tracks",
            id if id == self.ids.add => "Add",
            id if id == self.ids.sound => "Sound",
            _ => "Clear",
        };
        let field = self.tree.get::<TextField>(id).map(TextField::text);
        match (action, field) {
            (Action::Selected(index), _) => {
                let list = self.tree.get::<List>(id).expect("this is a list");
                format!("{name}: {}", list.items()[*index])
            }
            (Action::Chosen(index), _) => format!("{name}: item {}", index + 1),
            (Action::ValueChanged(value), _) => format!("{name}: {value}"),
            (Action::Pressed, _) => format!("{name} was pressed"),
            (Action::Submitted, Some(text)) => format!("{name} entered: “{text}”"),
            (_, text) => format!("{name}: “{}”", text.unwrap_or_default()),
        }
    }

    fn set_status(&mut self, message: String) {
        let status = self.tree.get_mut::<Status>(self.ids.status);
        status.expect("this is the status").set(message);
    }

    /// Prepares the next frame, and tells the input method where the caret is
    /// and the screen reader what changed.
    fn arrange(&mut self) {
        let Some(window) = &self.window else { return };
        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<f32>(scale);
        self.tree
            .layout(Size::new(size.width, size.height), &mut self.text);
        self.scene.clear();
        let caret = self.tree.paint(&mut self.scene);
        // Another app may be in front only briefly, so leave typing as it was.
        if self.active
            && self.typing.place_caret(window, caret)
            && let Some(area) = caret
        {
            println!("  caret at {:.0}, {:.0}", area.x, area.y);
        }
        if let Some(screen_reader) = &mut self.screen_reader {
            screen_reader.update_if_active(|| self.access.update(&self.tree, scale));
        }
    }

    fn answer_screen_reader(&mut self, event: accesskit_winit::WindowEvent) {
        match event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                println!("a screen reader or similar tool connected");
                self.access.reset();
                self.arrange();
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                println!("a screen reader asked for {:?}", request.action);
                let mut services = Services {
                    text: &mut self.text,
                    clipboard: &mut self.clipboard,
                };
                let outcome = self.tree.access_request(request, &mut services);
                self.respond(outcome);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => self.access.reset(),
        }
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        self.arrange();
        let (Some(window), Some(gpu)) = (&self.window, &mut self.gpu) else {
            return;
        };
        let scale = window.scale_factor();
        match gpu.draw(&self.scene, scale as f32, Color::hex(0x16181D)) {
            Ok(Frame::Retry) => window.request_redraw(),
            Ok(Frame::Drawn(_) | Frame::Hidden) => {}
            Err(error) => self.fail(event_loop, error),
        }
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(error) = self.open(event_loop)
        {
            self.fail(event_loop, error);
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, wake: Wake) {
        self.insert_waiting();
        match wake {
            #[cfg(target_os = "macos")]
            Wake::Text => {}
            Wake::ScreenReader(event) => self.answer_screen_reader(event.window_event),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _: window::WindowId,
        event: WindowEvent,
    ) {
        // A key can overtake the wake-up, but must not overtake the text.
        self.insert_waiting();
        let (Some(window), Some(gpu)) = (&self.window, &mut self.gpu) else {
            return;
        };
        if let Some(screen_reader) = &mut self.screen_reader {
            screen_reader.process_event(window, &event);
        }
        match &event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                gpu.resize(size.width, size.height);
                window.request_redraw();
            }
            WindowEvent::Focused(active) => {
                self.active = *active;
                self.tree.set_window_active(*active);
                window.request_redraw();
                if !active {
                    // The button may be released over another window.
                    self.send(&Event::PointerCancel);
                }
            }
            WindowEvent::Occluded(false) => window.request_redraw(),
            WindowEvent::RedrawRequested => self.draw(event_loop),
            #[cfg(target_os = "macos")]
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state == winit::event::ElementState::Pressed
                    && key.logical_key == winit::keyboard::NamedKey::Space
                    && self.input.held().super_key()
                    && self.input.held().control_key() =>
            {
                fq_platform::text_input::show_emoji_picker();
            }
            event => {
                let events = self
                    .input
                    .translate(event, window.scale_factor(), Instant::now());
                for event in events {
                    self.send(&event);
                }
            }
        }
    }
}

fn run() -> Result<(), String> {
    let event_loop = EventLoop::with_user_event()
        .build()
        .map_err(|e| format!("could not start: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let (tree, ids) = build();
    let mut app = App {
        tree,
        ids,
        input: Input::default(),
        text: TextSystem::default(),
        clipboard: WindowClipboard::default(),
        typing: TextInput::default(),
        scene: Scene::default(),
        proxy: event_loop.create_proxy(),
        access: Access::default(),
        screen_reader: None,
        gpu: None,
        window: None,
        active: true,
        error: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("stopped unexpectedly: {e}"))?;
    app.error.map_or(Ok(()), Err)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Freequency: {error}");
            ExitCode::FAILURE
        }
    }
}
