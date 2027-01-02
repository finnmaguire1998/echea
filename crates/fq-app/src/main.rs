//! The Echea desktop app.

#[cfg(any(target_os = "macos", test))]
mod about;
mod actions;
mod auto_grid;
mod awake;
mod card;
mod carry_over;
mod chain;
mod check_window;
mod choose_panel;
mod clears;
mod click_file;
mod click_loudness;
mod clip_drag;
mod cloud_picture;
mod compressor_panel;
mod control;
mod cover;
mod crew;
mod crowded;
mod details_box;
mod dial_value;
mod dimming;
mod drop;
mod edge_scroll;
mod effect_row;
mod effects_list;
mod equaliser_panel;
mod export;
mod export_choice;
mod feedback;
mod file_browser;
mod file_index;
mod file_key;
mod file_preview;
mod file_scan;
mod file_strip;
mod files;
mod filter_panel;
mod folders_file;
mod glides;
mod go_to;
mod guide;
mod instruments;
mod kept_file;
mod kept_list;
mod keys;
mod knobs;
mod label;
mod level;
mod limiter_panel;
mod links_window;
mod live_sound;
mod loader;
mod loop_name;
mod loudness;
mod memory;
#[cfg(any(target_os = "macos", test))]
mod menu_bar;
mod midi;
mod mixer;
mod mixer_effects;
mod move_lane;
mod movement;
mod muted_file;
mod new_sound_file;
mod note_edits;
mod note_rules;
mod note_values;
mod options;
mod outputs;
mod pack_window;
mod packs;
mod pad;
mod pad_card;
mod pads;
mod panel_file;
mod part_export;
mod part_length;
mod piano_roll;
mod pictures;
mod played_by;
mod playing;
mod rack;
mod rail;
mod recent_file;
mod record_file;
mod recorder;
mod reflow;
mod reshape;
mod reshape_panel;
mod route_map;
mod routing;
mod row_height;
mod score;
mod scroll_file;
mod second_copy;
mod shell;
mod shortcut_panel;
mod soften_panel;
mod song_area;
mod song_check;
mod song_sounds;
mod sound;
mod sound_history;
mod sound_panel;
mod sounds_window;
mod starter;
mod steadiness;
mod steps;
mod studio;
mod swing;
mod synth_cards;
mod synth_panels;
mod timeline;
mod tool;
mod touch;
mod tour_file;
mod track_list;
mod usual_names;
mod velocity;
mod wave_button;
mod wave_now;
mod wave_view;
mod waveform;
mod window_file;
mod windows;
mod words;

use std::{
    ffi::c_void,
    path::PathBuf,
    process::ExitCode,
    ptr::NonNull,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use fq_gfx::{Frame, Rect, Scene, TextSystem, WindowRenderer};
use fq_platform::{
    audio::SystemOutput,
    clock,
    control::OutputControl,
    dialogs,
    drag_out::{self, News},
    midi::{MidiError, MidiInput, SystemMidi},
    outputs::{OutputList, OutputWatch, watch_outputs},
};
use fq_shell::{
    drops::Drops,
    theme_file,
    window::{self, MainWindow, motion, title_bar_style},
    zoom,
};
use fq_ui::{
    look::Theme,
    tree::{Event, PointerShape, Size},
};
use fq_window::{TextInput, WindowClipboard};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ElementState, KeyEvent, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{ModifiersState, PhysicalKey},
    monitor::MonitorHandle,
    window::{Window, WindowId},
};

use files::{Reply, Request};
#[cfg(test)]
use fq_shell::window::WINDOW_BUTTONS;
use keys::Letter;
use options::Options;
use part_export::Held;
use studio::{KeyChange, Share, Studio, Wake};
use window_file::Spot;
use windows::{Pane, Place};

/// How often to follow the sound while no frames are drawn, for example because
/// the window is covered.
const HIDDEN_UPDATE: Duration = Duration::from_millis(100);

/// How often `--lose-graphics` does so. Long enough to start the song first.
#[cfg(debug_assertions)]
const LOSE_GRAPHICS_EVERY: Duration = Duration::from_secs(5);

/// Any smaller, and the top bar or the grid would not fit.
const SMALLEST_WINDOW: (f32, f32) = (640.0, 420.0);

/// A window's place is remembered once it has stopped moving for this long.
const SETTLED: Duration = Duration::from_secs(1);

/// Wakes the app from outside its window's own events.
enum Message {
    /// The user's answer to a request.
    Reply(Reply),
    /// There is typed text to collect.
    #[cfg(target_os = "macos")]
    Text,
    /// Someone chose this from the menu bar.
    #[cfg(target_os = "macos")]
    Menu(usize),
    /// What has happened to a file of this that is being dragged out.
    DragOut(Held, News),
    /// There is news of the sound device.
    Sound,
    /// The speakers and headphones that are there.
    Outputs(OutputList),
    /// There is news of the user's files.
    Files,
    /// The user has seen why the app has to close.
    #[cfg(target_os = "macos")]
    Close,
    /// Listening to MIDI keyboards has started, or could not.
    Midi(Result<Box<dyn MidiInput + Send>, MidiError>),
}

/// The system's view of a window, which only a Mac can drag out of so far.
fn native_view(window: &Window) -> Option<NonNull<c_void>> {
    #[cfg(target_os = "macos")]
    return fq_window::view(window);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        None
    }
}

struct App {
    started: Instant,
    smoke_test: bool,
    /// The same, which stays so.
    smoked: bool,
    /// Print how punctual the sound was, once the app closes.
    sound_stats: bool,
    studio: Studio<OutputControl>,
    /// Present once the outputs are watched.
    watch: Option<OutputWatch>,
    /// Watching them was started, or could not be.
    watched: bool,
    typing: TextInput,
    /// One of the windows is in front.
    active: bool,
    text: TextSystem,
    /// What every window shows, each from its own corner.
    scene: Scene,
    /// The time that the scene shows.
    painted: Option<Instant>,
    /// Something may have changed since then.
    changed: bool,
    /// The main window, once it is open, and then those of the sections that have one.
    panes: Vec<Pane>,
    /// The window that the pointer was last in.
    pointer_in: Place,
    /// The window that sets when every window draws next.
    leader: Place,
    pointer: PointerShape,
    #[cfg(target_os = "macos")]
    menu_bar: Option<fq_platform::menu::MenuBar>,
    /// The theme that the title bar matches.
    theme: Theme,
    /// The title bars were last left to follow the Mac.
    follows_mac: bool,
    /// The window that files were last held over.
    files_in: Place,
    /// Files that were dropped and are not with the studio yet.
    dropped: Drops,
    /// Where the windows are remembered, if anywhere.
    folder: Option<PathBuf>,
    /// Where each window was, and which were open.
    saved: window_file::Saved,
    /// When to remember that again, after something moved.
    save_at: Option<Instant>,
    /// Where the window was when its top bar was last pressed.
    pressed_at: Option<PhysicalPosition<i32>>,
    /// The open project's name, and whether it is all saved, as last shown.
    title: Option<(String, bool)>,
    messages: EventLoopProxy<Message>,
    error: Option<String>,
    /// When to lose the graphics device next, to try recovering from it.
    #[cfg(debug_assertions)]
    lose_graphics: Option<Instant>,
}

impl App {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let window = window::open_main(
            event_loop,
            &MainWindow {
                title: "Echea",
                size: (1280.0, 800.0),
                smallest: SMALLEST_WINDOW,
                theme: self.theme,
                bar_height: shell::BAR_HEIGHT,
            },
        )?;
        if let Some(was) = self.saved.spot(Place::Main) {
            let screens: Vec<Spot> = event_loop.available_monitors().map(screen_spot).collect();
            let first = event_loop.primary_monitor().map(screen_spot);
            if let Some(first) = first.or_else(|| screens.first().copied()) {
                put(&window, window_file::choose(was, &screens, first));
            }
        }
        #[cfg(target_os = "macos")]
        self.watch_typing(&window);
        // Before the first frame, so that it is not in the other theme.
        if self.studio.follows_mac() {
            self.follows_mac = true;
            self.ask_the_mac(&window);
            self.theme = self.studio.theme();
        }
        let window = Arc::new(window);
        let size = window.inner_size();
        let gpu = WindowRenderer::new(window.clone(), size.width, size.height)?;
        #[cfg(target_os = "macos")]
        if let Some(view) = fq_window::view(&window) {
            let messages = self.messages.clone();
            // This only fails when the app is closing.
            let chosen = move |id| drop(messages.send_event(Message::Menu(id)));
            // SAFETY: The view was just taken from a live `winit` window.
            let bar = unsafe { fq_platform::menu::MenuBar::new(view, "Echea", chosen) };
            self.menu_bar = bar.map(|mut bar| {
                let version = env!("CARGO_PKG_VERSION");
                bar.set_about(about::about(version, env!("ECHEA_COMMIT")));
                bar
            });
        }
        #[cfg(target_os = "macos")]
        fq_platform::scroll::watch();
        window.set_visible(true);
        self.studio.set_motion(motion());
        window.request_redraw();
        let mut pane = Pane::new(Place::Main, window, gpu);
        // Until the system says otherwise.
        pane.focused = true;
        self.panes.push(pane);
        let open = Place::OWN.map(|place| self.saved.is_open(place));
        self.studio.restore_windows(open, &mut self.text);
        Ok(())
    }

    fn pane(&self, place: Place) -> Option<&Pane> {
        self.panes.iter().find(|pane| pane.place == place)
    }

    /// The main window.
    fn window(&self) -> Option<&Arc<Window>> {
        self.pane(Place::Main).map(|pane| &pane.window)
    }

    /// Collects the text that a window is given without key presses.
    #[cfg(target_os = "macos")]
    fn watch_typing(&self, window: &Window) {
        let messages = self.messages.clone();
        // Waking only fails when the app is closing.
        let wake = move || drop(messages.send_event(Message::Text));
        self.typing.watch(window, wake);
    }

    /// Lets a window follow the Mac again, and hears from it whether that is dark.
    fn ask_the_mac(&mut self, window: &Window) {
        window.set_theme(None);
        if let Some(theme) = window.theme() {
            self.studio
                .set_mac_dark(theme == winit::window::Theme::Dark);
        }
    }

    /// Opens or closes the windows of the sections, as the studio wants them.
    fn follow_own_windows(&mut self, event_loop: &ActiveEventLoop) {
        for place in Place::OWN {
            let wanted = self.studio.has_window(place);
            if wanted == self.pane(place).is_some() {
                continue;
            }
            if wanted {
                if let Err(why) = self.open_own(event_loop, place) {
                    self.studio.no_window(place, &why, &mut self.text);
                }
            } else {
                // To open it there again.
                self.note_spots();
                let had_keyboard = self.pane(place).is_some_and(|pane| pane.focused);
                self.panes.retain(|pane| pane.place != place);
                if self.pointer_in == place {
                    self.pointer_in = Place::Main;
                }
                if self.files_in == place {
                    self.files_in = Place::Main;
                }
                if let Some(main) = self.panes.first_mut() {
                    // The system gives it the keyboard now, but only says so in a moment.
                    main.focused |= had_keyboard;
                }
            }
            self.save_at = Some(Instant::now() + SETTLED);
            self.show_change();
        }
    }

    /// Notes where each window is. One that fills the screen or is in the Dock keeps the
    /// place that it had before.
    fn note_spots(&mut self) {
        for pane in &self.panes {
            let window = &pane.window;
            if window.fullscreen().is_some() || window.is_minimized() == Some(true) {
                continue;
            }
            // Not every system says.
            let Ok(at) = window.outer_position() else {
                continue;
            };
            let scale = window.scale_factor();
            let at = at.to_logical::<f64>(scale);
            let size = window.inner_size().to_logical::<f64>(scale);
            if size.width >= 1.0 && size.height >= 1.0 {
                let spot = Spot {
                    x: at.x,
                    y: at.y,
                    w: size.width,
                    h: size.height,
                };
                self.saved.set_spot(pane.place, spot);
            }
        }
    }

    /// Remembers where the windows are, and which sections have their own.
    fn save_windows(&mut self) {
        self.save_at = None;
        // A run that only measures the start leaves no trace.
        if self.panes.is_empty() {
            return;
        }
        self.note_spots();
        for place in Place::OWN {
            self.saved.set_open(place, self.studio.has_window(place));
        }
        window_file::save(self.folder.as_deref(), &self.saved);
    }

    fn open_own(&mut self, event_loop: &ActiveEventLoop, place: Place) -> Result<(), String> {
        let main = self.pane(Place::Main);
        let Some((main, gpu)) = main.and_then(|main| Some((main, main.gpu.as_ref()?))) else {
            // The app is closing.
            return Ok(());
        };
        let attributes = Window::default_attributes()
            .with_title(own_title(place, &self.studio.title().0))
            .with_inner_size(LogicalSize::<f32>::from(place.first_size()))
            .with_min_inner_size(LogicalSize::<f32>::from(place.smallest_size()))
            .with_theme((!self.follows_mac).then(|| title_bar_style(self.theme)))
            // Until it is in its place.
            .with_visible(false);
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| e.to_string())?;
        if let Some(was) = self.saved.spot(place) {
            let screens: Vec<Spot> = window.available_monitors().map(screen_spot).collect();
            let mains = main.window.current_monitor().map(screen_spot);
            if let Some(mains) = mains.or_else(|| screens.first().copied()) {
                put(&window, window_file::choose(was, &screens, mains));
            }
        } else if let Ok(inner) = main.window.inner_position() {
            let scale = zoom::scale(main.window.scale_factor(), main.zoom);
            let [x, y] = self.studio.came_from(place).map(f64::from);
            let mut at = [
                f64::from(inner.x) + x * scale,
                f64::from(inner.y) + y * scale,
            ];
            if let Some(screen) = main.window.current_monitor() {
                let (corner, room) = (screen.position(), screen.size());
                let size = window.outer_size();
                at = windows::on_screen(
                    at,
                    [size.width.into(), size.height.into()],
                    [corner.x.into(), corner.y.into()],
                    [room.width.into(), room.height.into()],
                );
            }
            window.set_outer_position(PhysicalPosition::new(at[0], at[1]));
        }
        let window = Arc::new(window);
        let size = window.inner_size();
        let gpu = gpu.beside(Arc::clone(&window), size.width, size.height)?;
        #[cfg(target_os = "macos")]
        self.watch_typing(&window);
        window.set_visible(true);
        window.request_redraw();
        self.panes.push(Pane::new(place, window, gpu));
        Ok(())
    }

    /// Asks for a frame that shows a change, in every window. While the song plays, the next
    /// one is soon enough. Starting it early would make whatever comes next, such as the
    /// other notes of a chord, wait for the display.
    fn show_change(&mut self) {
        self.changed = true;
        self.ask_to_draw(None);
    }

    /// Asks for a frame in each window that sets its own beat and is not waiting to draw,
    /// apart from `but`. The leader draws the rest.
    fn ask_to_draw(&mut self, but: Option<Place>) {
        let with_leader = self.with_leader();
        for pane in &self.panes {
            let leads = pane.place == self.leader;
            let own = leads || !with_leader.contains(&pane.place);
            if own && pane.next_draw.is_none() && but != Some(pane.place) {
                pane.window.request_redraw();
            }
        }
    }

    /// The windows that the leader draws, with itself among them. It also takes the lead
    /// from a window that has closed.
    fn with_leader(&mut self) -> Vec<Place> {
        if self.pane(self.leader).is_none() {
            self.leader = Place::Main;
        }
        let screens: Vec<_> = self
            .panes
            .iter_mut()
            .map(|pane| (pane.place, pane.frame_time()))
            .collect();
        windows::drawn_with(self.leader, &screens)
    }

    fn send(&mut self, event: &Event) {
        let redraw = self.studio.event(event, &mut self.text);
        self.follow(redraw);
    }

    /// Does what the window must do after input, which says whether to draw again.
    fn follow(&mut self, redraw: bool) {
        if self.window().is_none() {
            return;
        }
        if self.studio.take_input_method_reset()
            && let Some(pane) = self.panes.iter().find(|pane| pane.focused)
        {
            self.typing.reset(&pane.window);
        }
        self.show_pointer();
        if redraw {
            self.show_change();
            // macOS does not draw a covered window, but it can still be used.
            self.arrange(Instant::now());
        }
    }

    /// Lets a key play a note, after the widgets have had what it types.
    fn play_key(&mut self, event: &KeyEvent, held: ModifiersState) {
        let change = KeyChange {
            letter: match event.physical_key {
                PhysicalKey::Code(place) => Letter::at(place),
                PhysicalKey::Unidentified(_) => None,
            },
            down: event.state == ElementState::Pressed,
            repeat: event.repeat,
            modified: held.super_key() || held.control_key() || held.alt_key(),
        };
        if self.studio.key_changed(change) {
            self.show_change();
        }
    }

    /// Asks the Mac to do what was chosen from the Share menu.
    #[cfg(target_os = "macos")]
    fn share(&mut self, share: &Share) {
        use fq_platform::share;
        match share {
            Share::Upload(file) => {
                let opened = share::open_upload_page();
                // Last, so that the file is in front, ready to drag.
                share::show_in_finder(file);
                self.studio.upload_opened(opened);
            }
            Share::Reveal(file) => share::show_in_finder(file),
            Share::Send(file) => {
                let point = self.studio.share_anchor();
                if let Some(pane) = self.pane(Place::Main)
                    && let Some(view) = fq_window::view(&pane.window)
                {
                    let point = point.map(|side| f64::from(zoom::to_system(side, pane.zoom)));
                    // SAFETY: The view was just taken from a live `winit` window.
                    unsafe { share::show_sharing_menu(view, point, file) };
                }
            }
        }
    }

    /// Only the Mac can share a file yet.
    #[cfg(not(target_os = "macos"))]
    fn share(&mut self, share: &Share) {
        if matches!(share, Share::Upload(_)) {
            self.studio.upload_opened(false);
        }
    }

    /// Tells the studio that Command went down. Only the window that has the keyboard hears
    /// of it, so a press that began in another app is not heard of.
    fn follow_command(&mut self, event: &KeyEvent) {
        let command = match event.physical_key {
            PhysicalKey::Code(code) => fq_window::is_command_key(code),
            PhysicalKey::Unidentified(_) => false,
        };
        if command && event.state == ElementState::Pressed && !event.repeat {
            self.studio.command_pressed();
        }
    }

    /// Where the pointer is while files are held over a window, in the studio's points.
    fn files_at(&self) -> Option<[f32; 2]> {
        let pane = self.pane(self.files_in)?;
        let [x, y] = window::pointer_while_dragging(&pane.window, pane.zoom)?;
        let [left, top] = pane.place.corner();
        Some([x + left, y + top])
    }

    /// Passes on files that were dropped together.
    fn drop_files(&mut self) {
        let Some((paths, at)) = self.dropped.take() else {
            return;
        };
        self.studio.drop_files(paths, at);
        if let Some(pane) = self.pane(self.files_in) {
            // The other app is still in front, and the letters should play this one.
            pane.window.focus_window();
        }
        self.show_change();
    }

    /// Passes on text that did not come with a window event.
    fn insert_waiting(&mut self) {
        while let Some(event) = self.typing.next() {
            self.send(&event);
        }
    }

    /// Lets the top bar act as the window's title bar. Returns whether it did.
    fn move_window(&mut self, event: &Event) -> bool {
        let Event::PointerDown { point, clicks, .. } = event else {
            return false;
        };
        if !cfg!(target_os = "macos") || !self.studio.moves_window(*point) {
            return false;
        }
        // It is still a click elsewhere for whatever has the keyboard. The system may
        // keep the release to itself.
        self.send(event);
        self.send(&Event::PointerCancel);
        let Some(window) = self.window().cloned() else {
            return true;
        };
        window::press_title_bar(&window, *clicks, &mut self.pressed_at);
        true
    }

    /// Prepares the next frame, which shows this time.
    fn arrange(&mut self, now: Instant) {
        let Some(main) = self.panes.first() else {
            return;
        };
        let buttons = window::window_buttons(&main.window);
        let follows = self.studio.follows_mac();
        let turned = std::mem::replace(&mut self.follows_mac, follows) != follows;
        if turned && follows {
            let windows: Vec<_> = self.panes.iter().map(|pane| pane.window.clone()).collect();
            for window in windows {
                self.ask_the_mac(&window);
            }
        }
        let theme = self.studio.theme();
        let themed = std::mem::replace(&mut self.theme, theme) != theme;
        let mut main_size = Size::new(0.0, 0.0);
        let mut zoomed = false;
        for pane in &mut self.panes {
            if !follows && (themed || turned) {
                pane.window.set_theme(Some(title_bar_style(theme)));
            }
            let size = pane.size();
            let zoom = match pane.place {
                Place::Main => self.studio.zoom_for(size),
                place => self.studio.zoom_for_window(place, size),
            };
            let before = std::mem::replace(&mut pane.zoom, zoom);
            if before != zoom {
                pane.input.rescale(before / zoom);
                zoomed = true;
            }
            let [width, height] = zoom::to_studio([size.w, size.h], zoom);
            let size = Size::new(width, height);
            match pane.place {
                Place::Main => main_size = size,
                place => self.studio.set_window_size(place, size),
            }
        }
        if zoomed {
            // Whatever is being dragged is somewhere else now.
            self.studio.event(&Event::PointerCancel, &mut self.text);
        }
        let zoom = self.panes[0].zoom;
        // They stay the same size, so they are fewer of the studio's points.
        self.studio.set_window_buttons(buttons / zoom);
        self.studio.set_time(now);
        self.studio.layout(main_size, &mut self.text);
        self.scene.clear();
        let caret = self.studio.paint(&mut self.scene);
        (self.painted, self.changed) = (Some(now), false);
        // Another app may be in front only briefly, so leave typing as it was.
        if self.active {
            self.place_caret(caret);
        }
    }

    /// Tells the window that the caret is in where it is, or the one with the keyboard that
    /// nothing takes text.
    fn place_caret(&mut self, caret: Option<Rect>) {
        let has_caret =
            |pane: &&Pane| caret.is_some_and(|area| Place::nearest(area.x) == pane.place);
        let pane = self.panes.iter().find(has_caret);
        let pane = pane.or_else(|| self.panes.iter().find(|pane| pane.focused));
        let Some(pane) = pane.or(self.panes.first()) else {
            return;
        };
        let ([left, top], zoom) = (pane.place.corner(), pane.zoom);
        let caret = caret.map(|area| Rect {
            x: zoom::to_system(area.x - left, zoom),
            y: zoom::to_system(area.y - top, zoom),
            w: zoom::to_system(area.w, zoom),
            h: zoom::to_system(area.h, zoom),
        });
        self.typing.place_caret(&pane.window, caret);
    }

    /// Gives the pointer the shape of what is under it, in the window that it is in.
    fn show_pointer(&mut self) {
        if let Some(shape) = self.studio.take_pointer_shape() {
            self.pointer = shape;
        }
        let (place, shape) = (self.pointer_in, self.pointer);
        if let Some(pane) = self.panes.iter_mut().find(|pane| pane.place == place) {
            pane.show_pointer(shape);
        }
    }

    /// Draws the window that asked to be drawn. The leader draws those on screens with the
    /// same rate straight after itself, so that they keep to the screen's beat and only one
    /// of them waits for it. A window on a screen with another rate keeps its own beat.
    ///
    /// The leader is the main window, unless that one could not be drawn the last time.
    fn draw(&mut self, event_loop: &ActiveEventLoop, place: Place) {
        let with_leader = self.with_leader();
        if place != self.leader {
            let own = !with_leader.contains(&place);
            self.draw_one(event_loop, place, false, own);
            return;
        }
        let mut paced = false;
        for place in with_leader {
            if self.draw_one(event_loop, place, true, !paced) && !paced {
                (paced, self.leader) = (true, place);
            }
        }
    }

    /// Draws one of the windows, which may have closed meanwhile. `together` is whether
    /// the leader is drawing it with others, and `paces` whether it is to set when it is
    /// drawn next. Says whether it was drawn.
    fn draw_one(
        &mut self,
        event_loop: &ActiveEventLoop,
        place: Place,
        together: bool,
        paces: bool,
    ) -> bool {
        let Some(index) = self.panes.iter().position(|pane| pane.place == place) else {
            return false;
        };
        let began = Instant::now();
        self.panes[index].next_draw = None;
        // The scene has every window, and another one may just have painted it.
        let painted = self.painted.filter(|painted| {
            let age = began.saturating_duration_since(*painted);
            self.panes.len() > 1 && !self.changed && (together && !paces || windows::is_fresh(age))
        });
        if painted.is_none() {
            // Those drawn together show the change anyway.
            if self.studio.update() && !together {
                self.changed = true;
                self.ask_to_draw(Some(place));
            }
            if self.studio.has_files_over() {
                self.studio.move_files(self.files_at());
            }
            self.arrange(began);
            // What is under a still pointer may have changed, such as a button that is now
            // faint.
            self.show_pointer();
        }
        let shown = painted.unwrap_or(began);
        let pane = &mut self.panes[index];
        if place == Place::Main {
            window::centre_window_buttons(&pane.window, shell::BAR_HEIGHT, pane.zoom);
        }
        #[cfg(debug_assertions)]
        if let Some(time) = self.lose_graphics.as_mut().filter(|time| **time <= began) {
            *time = began + LOSE_GRAPHICS_EVERY;
            eprintln!("Losing the graphics device");
            if let Some(gpu) = &pane.gpu {
                gpu.lose_device();
            }
        }
        let background = self.theme.window();
        let Some(drawn) = pane.draw(&self.scene, place.corner(), background) else {
            return false;
        };
        match drawn {
            Ok(Frame::Drawn(_)) if self.smoke_test => {
                let ms = self.started.elapsed().as_millis();
                let name = pane.gpu.as_ref().map(WindowRenderer::adapter_name);
                println!("first frame after {ms} ms on {}", name.unwrap_or_default());
                // Another redraw may already be queued, so report only once.
                self.smoke_test = false;
                event_loop.exit();
            }
            Ok(Frame::Drawn(_)) => {
                // By the time of this frame, so that one always follows with everything
                // where it ends up.
                if paces {
                    pane.pace(began, self.studio.wake_at(shown) == Wake::NextFrame);
                }
                self.start_midi();
                self.watch_outputs();
                return true;
            }
            Ok(Frame::Retry) => pane.window.request_redraw(),
            Ok(Frame::Hidden) => {}
            Err(error) => self.fail(event_loop, error),
        }
        false
    }

    /// Starts to hear which speakers and headphones there are, the first time that this
    /// is called.
    fn watch_outputs(&mut self) {
        if std::mem::replace(&mut self.watched, true) {
            return;
        }
        let messages = self.messages.clone();
        // Waking only fails when the app is closing.
        let changed = move |list| drop(messages.send_event(Message::Outputs(list)));
        // If it cannot, the list only offers the Mac's own output.
        self.watch = watch_outputs(changed).ok();
    }

    /// Starts listening to MIDI keyboards, the first time that this is called.
    fn start_midi(&mut self) {
        let Some(receive) = self.studio.take_midi_receiver() else {
            return;
        };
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

    /// Starts to drag a sound file out of the window that has the pointer. Where that
    /// cannot be done, the drag inside the window carries on as it was.
    fn start_drag_out(&mut self, name: &str, colour: [u8; 3], held: Held) {
        let window = self.pane(self.pointer_in).map(|pane| &pane.window);
        let Some(view) = window.and_then(|window| native_view(window)) else {
            return;
        };
        let messages = self.messages.clone();
        let news = move |news| {
            // This only fails when the app is closing, which drops the promise.
            drop(messages.send_event(Message::DragOut(held.clone(), news)));
        };
        // SAFETY: The view was just taken from a live `winit` window.
        unsafe { drag_out::start(view, name, colour, news) };
        self.files_in = self.pointer_in;
    }

    /// Acts on what has happened to a file that is being dragged out. Until it is let go,
    /// the drag inside the window follows it, because the window hears nothing else.
    fn follow_drag_out(&mut self, held: &Held, news: News) {
        let at = self.files_at();
        match news {
            News::Moved => {
                if let Some(point) = at {
                    self.send(&Event::PointerMove { point });
                }
            }
            News::LetGo => match at {
                Some(point) => {
                    self.send(&Event::PointerMove { point });
                    self.send(&Event::PointerUp { point });
                }
                None => self.send(&Event::PointerCancel),
            },
            News::Gone => self.send(&Event::PointerCancel),
            News::Wanted(place, promise) => {
                let redraw = self.studio.write_dragged(held, place, promise);
                self.follow(redraw);
            }
        }
    }

    /// Does what the studio asked the window for.
    fn handle(&mut self, request: Request, event_loop: &ActiveEventLoop) {
        if request == Request::Quit {
            return event_loop.exit();
        }
        // The pointer is still down, so no window comes forward.
        if let Request::DragOut { name, colour, held } = request {
            return self.start_drag_out(&name, colour, held);
        }
        // It is asked on the main window, which may be behind another or in the Dock.
        let another = self.panes.len() > 1;
        if let Some(main) = self
            .pane(Place::Main)
            .filter(|main| another && !main.focused)
        {
            main.bring_forward();
        }
        #[cfg(target_os = "macos")]
        if let Some(view) = self.window().and_then(|window| fq_window::view(window)) {
            let messages = self.messages.clone();
            // This only fails when the app is closing.
            let reply = move |reply| drop(messages.send_event(Message::Reply(reply)));
            // SAFETY: The view was just taken from a live `winit` window.
            unsafe {
                match request {
                    Request::ChooseProject => dialogs::choose_folder(view, "Open", move |path| {
                        reply(Reply::Path(path));
                    }),
                    Request::ChoosePlace {
                        name,
                        extension,
                        message,
                    } => {
                        dialogs::choose_new_file(view, &name, extension, message, move |path| {
                            reply(Reply::Path(path));
                        });
                    }
                    Request::ChooseSoundFolder => {
                        dialogs::choose_folder(view, "Add", move |path| {
                            reply(Reply::Path(path));
                        });
                    }
                    Request::ChooseCopyFolder => {
                        dialogs::choose_folder(view, "Choose", move |path| {
                            reply(Reply::Path(path));
                        });
                    }
                    Request::ChoosePack => {
                        dialogs::choose_files(view, &["zip"], false, move |paths| {
                            reply(Reply::Path(paths.into_iter().next()));
                        });
                    }
                    Request::ChooseMidi => {
                        dialogs::choose_files(view, &["mid", "midi"], false, move |paths| {
                            reply(Reply::Paths(paths));
                        });
                    }
                    Request::ChoosePicture => {
                        let endings = &["jpg", "jpeg", "png"];
                        dialogs::choose_files(view, endings, false, move |paths| {
                            reply(Reply::Paths(paths));
                        });
                    }
                    Request::ChooseSounds { several } => {
                        let endings = fq_media::EXTENSIONS;
                        dialogs::choose_files(view, endings, several, move |paths| {
                            reply(Reply::Paths(paths));
                        });
                    }
                    Request::Ask {
                        title,
                        detail,
                        buttons,
                    } => dialogs::ask(view, &title, &detail, buttons, move |button| {
                        reply(Reply::Button(button));
                    }),
                    Request::Quit | Request::DragOut { .. } => {}
                }
            }
            return;
        }
        // Other systems have no dialogs yet, so every answer is to cancel.
        let _ = self.messages.send_event(Message::Reply(match request {
            Request::Ask { .. } => Reply::Button(usize::MAX),
            Request::ChooseSounds { .. } | Request::ChooseMidi | Request::ChoosePicture => {
                Reply::Paths(Vec::new())
            }
            _ => Reply::Path(None),
        }));
    }

    #[cfg(target_os = "macos")]
    fn show_menus(&mut self) {
        // Full Screen is about the window in front.
        let front = self.panes.iter().find(|pane| pane.focused);
        let front = front.or(self.panes.first());
        if let (Some(bar), Some(pane)) = (&mut self.menu_bar, front) {
            bar.show(self.studio.menus(pane.window.fullscreen().is_some()));
        }
    }

    fn show_title(&mut self) {
        let title = self.studio.title();
        if self.title.as_ref() == Some(&title) {
            return;
        }
        let Some(window) = self.window() else { return };
        window.set_title(&format!("{} – Echea", title.0));
        #[cfg(target_os = "macos")]
        winit::platform::macos::WindowExtMacOS::set_document_edited(&**window, !title.1);
        for pane in self.panes.iter().filter(|pane| pane.place != Place::Main) {
            pane.window.set_title(&own_title(pane.place, &title.0));
        }
        self.title = Some(title);
    }

    /// Closes the app, after showing why. Someone who opened it from Finder would not
    /// see the terminal.
    fn fail(&mut self, event_loop: &ActiveEventLoop, error: String) {
        // Nothing can be drawn any more.
        for pane in &mut self.panes {
            (pane.gpu, pane.next_draw) = (None, None);
        }
        #[cfg(target_os = "macos")]
        if !self.smoke_test {
            let detail = format!(
                "The reason: {error}.\n\nAny unsaved changes will be offered the next time you open it."
            );
            if let Some(main) = self.pane(Place::Main)
                && let Some(view) = fq_window::view(&main.window)
            {
                if self.panes.len() > 1 {
                    main.bring_forward();
                }
                self.error = Some(error);
                let messages = self.messages.clone();
                // Waking only fails when the app is closing.
                let close = move |_| drop(messages.send_event(Message::Close));
                // SAFETY: The view was just taken from a live `winit` window.
                unsafe {
                    dialogs::ask(view, "Echea has to close", &detail, &["Close"], close);
                }
                return;
            }
            dialogs::tell("Echea could not start", &detail);
        }
        self.error = Some(error);
        event_loop.exit();
    }
}

/// What having more than one window adds.
impl App {
    /// Passes on input from one of the windows.
    fn take_input(&mut self, place: Place, event: Event) {
        let event = place.to_tree(event);
        match event {
            // It may have gone straight to another window, which said so first.
            Event::PointerLeave if self.pointer_in != place => return,
            Event::PointerMove { .. } | Event::PointerDown { .. } => self.pointer_in = place,
            _ => {}
        }
        let done = match place {
            Place::Main => self.move_window(&event),
            place if windows::closes(&event) => {
                self.close_own(place);
                true
            }
            _ => false,
        };
        if !done {
            self.send(&event);
        }
    }

    /// Puts a section back in its tab. Its window closes once this event is dealt with.
    fn close_own(&mut self, place: Place) {
        self.studio.put_back(place, &mut self.text);
        self.show_change();
    }

    /// One of the windows has the keyboard. Going between them changes nothing here.
    fn come_forward(&mut self) {
        if std::mem::replace(&mut self.active, true) {
            return;
        }
        self.studio.set_window_active(true);
        // This setting may have been changed in another app.
        self.studio.set_motion(motion());
        if let Some(watch) = &self.watch {
            watch.look_again();
        }
    }

    /// Notices that another app is in front. The window that loses the keyboard says so before
    /// the one that gets it, so this waits until both have.
    fn go_behind(&mut self) {
        if self.active && !self.panes.iter().any(|pane| pane.focused) {
            self.active = false;
            self.studio.set_window_active(false);
            self.show_change();
        }
    }
}

impl ApplicationHandler<Message> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.panes.is_empty()
            && let Err(error) = self.open(event_loop)
        {
            self.fail(event_loop, error);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // First, because anything else could take a while.
        self.studio.set_input_time(clock::input_nanos());
        // A key can overtake the wake-up, but must not overtake the text.
        self.insert_waiting();
        // One that has just closed can still have news.
        let pane = self.panes.iter_mut().find(|pane| pane.window.id() == id);
        let Some(pane) = pane else { return };
        let (Some(gpu), place) = (&mut pane.gpu, pane.place) else {
            return;
        };
        match &event {
            WindowEvent::CloseRequested if place != Place::Main => self.close_own(place),
            // Without dialogs, unsaved edits are offered the next time instead.
            WindowEvent::CloseRequested if cfg!(not(target_os = "macos")) => event_loop.exit(),
            WindowEvent::CloseRequested => self.studio.ask_to_quit(&mut self.text),
            WindowEvent::Resized(size) => {
                gpu.resize(size.width, size.height);
                pane.window.request_redraw();
                self.changed = true;
                self.save_at = Some(Instant::now() + SETTLED);
            }
            WindowEvent::Focused(active) => {
                pane.focused = *active;
                // Its rate may have been changed in another app.
                pane.screen_frame = None;
                if *active {
                    self.studio.set_front(place, &mut self.text);
                    self.come_forward();
                } else {
                    // The button or the key may be released over another window.
                    self.studio.release_keys();
                    self.send(&Event::PointerCancel);
                }
                self.show_change();
            }
            // It may be on another screen now.
            WindowEvent::Moved(_) => {
                pane.screen_frame = None;
                self.save_at = Some(Instant::now() + SETTLED);
            }
            WindowEvent::Occluded(false) => pane.window.request_redraw(),
            WindowEvent::ThemeChanged(theme) => {
                let dark = *theme == winit::window::Theme::Dark;
                if self.studio.set_mac_dark(dark) {
                    self.show_change();
                }
            }
            WindowEvent::RedrawRequested => self.draw(event_loop, place),
            WindowEvent::HoveredFile(path) => {
                self.files_in = place;
                self.studio.hover_file(path.clone());
                self.show_change();
            }
            WindowEvent::HoveredFileCancelled => {
                if self.studio.leave_files() {
                    self.show_change();
                }
            }
            WindowEvent::DroppedFile(path) => {
                self.files_in = place;
                let mut dropped = std::mem::take(&mut self.dropped);
                dropped.add(path.clone(), || self.files_at());
                self.dropped = dropped;
            }
            event => {
                let scale = zoom::scale(pane.window.scale_factor(), pane.zoom);
                let events = pane.input.translate(event, scale, Instant::now());
                let held = pane.input.held();
                self.studio.set_scroll_source(pane.input.scroll_source());
                if let WindowEvent::ModifiersChanged(held) = &event {
                    self.studio.set_shift(held.state().shift_key());
                }
                for event in events {
                    self.take_input(place, event);
                }
                match event {
                    WindowEvent::KeyboardInput {
                        event,
                        is_synthetic,
                        ..
                    } => {
                        if !is_synthetic {
                            self.follow_command(event);
                        }
                        self.play_key(event, held);
                    }
                    // macOS does not report keys that come up while Command is down.
                    WindowEvent::ModifiersChanged(held) if held.state().super_key() => {
                        if self.studio.release_keys() {
                            self.show_change();
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    fn user_event(&mut self, event_loop: &ActiveEventLoop, message: Message) {
        self.insert_waiting();
        let redraw = match message {
            Message::Reply(reply) => self.studio.reply(reply, &mut self.text),
            Message::DragOut(held, news) => return self.follow_drag_out(&held, news),
            #[cfg(target_os = "macos")]
            Message::Text => return,
            #[cfg(target_os = "macos")]
            Message::Menu(id) => {
                let redraw = self.studio.choose_from_menu(id, &mut self.text);
                return self.follow(redraw);
            }
            Message::Sound | Message::Files => self.studio.update(),
            Message::Outputs(list) => self.studio.outputs_changed(list),
            #[cfg(target_os = "macos")]
            Message::Close => return event_loop.exit(),
            Message::Midi(input) => {
                let input = input.map(|input| input as Box<dyn MidiInput>);
                self.studio.midi_started(input)
            }
        };
        if redraw {
            self.show_change();
        }
    }

    /// This is also how the app hears about Quit in the Dock and logging out. The program
    /// then ends without dropping anything, so whatever must happen has to happen here.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if !self.smoked {
            self.save_windows();
        }
        self.studio.close(&mut self.text);
        if std::mem::take(&mut self.sound_stats) {
            println!("{:?}", self.studio.sound_stats());
        }
    }

    fn new_events(&mut self, _: &ActiveEventLoop, cause: StartCause) {
        let now = Instant::now();
        if self.save_at.is_some_and(|at| at <= now) {
            self.save_windows();
        }
        let mut due = false;
        for pane in &mut self.panes {
            if pane.next_draw.take_if(|next| *next <= now).is_some() {
                pane.window.request_redraw();
                due = true;
            }
        }
        if due {
            // That also follows the sound.
        } else if matches!(cause, StartCause::ResumeTimeReached { .. }) && self.studio.update() {
            self.show_change();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.drop_files();
        self.follow_own_windows(event_loop);
        if let Some(place) = self.studio.take_to_front()
            && let Some(pane) = self.pane(place)
        {
            pane.bring_forward();
        }
        while let Some(request) = self.studio.next_request() {
            self.handle(request, event_loop);
        }
        if let Some(share) = self.studio.take_share() {
            self.share(&share);
            self.show_change();
        }
        if let Some(address) = self.studio.take_mail() {
            let opened = fq_platform::about_mac::open_mail(&address);
            self.studio.mail_opened(opened);
            self.show_change();
        }
        self.show_title();
        #[cfg(target_os = "macos")]
        self.show_menus();
        self.go_behind();
        let next_draw = windows::soonest(self.panes.iter().map(|pane| pane.next_draw));
        let next = windows::soonest([next_draw, self.save_at]);
        let studio = match self.studio.wake() {
            _ if next_draw.is_some() => None,
            Wake::Never => None,
            Wake::After(time) => Some(time),
            // Each frame asks for the next, but covered windows draw no frames.
            Wake::NextFrame => Some(HIDDEN_UPDATE),
        };
        let studio = studio.and_then(|time| Instant::now().checked_add(time));
        event_loop.set_control_flow(match windows::soonest([next, studio]) {
            Some(next) => ControlFlow::WaitUntil(next),
            None => ControlFlow::Wait,
        });
    }
}

/// A screen's place.
fn screen_spot(screen: MonitorHandle) -> Spot {
    let scale = screen.scale_factor();
    let at = screen.position().to_logical::<f64>(scale);
    let size = screen.size().to_logical::<f64>(scale);
    Spot {
        x: at.x,
        y: at.y,
        w: size.width,
        h: size.height,
    }
}

/// Puts a window in a place.
fn put(window: &Window, spot: Spot) {
    // The system says the new size in an event, if not at once.
    let _ = window.request_inner_size(LogicalSize::new(spot.w, spot.h));
    window.set_outer_position(LogicalPosition::new(spot.x, spot.y));
}

/// The title of a section's own window, for a song of this name.
fn own_title(place: Place, song: &str) -> String {
    format!("{} – {song}", place.name())
}

fn run() -> Result<(), String> {
    let started = Instant::now();
    // Only a run that uses the user's own folder looks for it, or moves anything.
    let mut users = None;
    let real = || {
        let library = dialogs::library_folder();
        let found = carry_over::folders(&dialogs::data_folder()?, library.as_deref());
        let data = found.data.clone();
        users = Some(found);
        Some(data)
    };
    let options = Options::read(std::env::args_os().skip(1), real)?;
    let event_loop = EventLoop::with_user_event()
        .build()
        .map_err(|e| format!("could not start the app: {e}"))?;
    let messages = event_loop.create_proxy();
    // Waking only fails when the app is closing.
    let wake = move || drop(messages.send_event(Message::Sound));
    let mut studio = Studio::new(
        OutputControl::with_wake(SystemOutput::new(), wake),
        WindowClipboard::default(),
        options.folder.as_deref(),
    );
    let messages = event_loop.create_proxy();
    // As above.
    studio.set_waker(Box::new(move || drop(messages.send_event(Message::Files))));
    let messages = event_loop.create_proxy();
    studio.set_copy_waker(Box::new(move || drop(messages.send_event(Message::Files))));
    // A trial run closes after one frame, so nobody could answer.
    if !options.smoke_test {
        studio.offer_tour();
    }
    // In the library, so that people and other apps of the suite find the packs. A trial run
    // keeps them in its own folder.
    let sounds = match users {
        Some(users) => Some(users.sounds),
        None => options.folder.as_ref().map(|folder| folder.join("Sounds")),
    };
    if let Some(sounds) = sounds {
        studio.set_sounds_folder(&sounds);
    }
    let messages = event_loop.create_proxy();
    studio.set_packs_waker(std::sync::Arc::new(move || {
        drop(messages.send_event(Message::Files));
    }));
    let mut app = App {
        started,
        smoke_test: options.smoke_test,
        sound_stats: options.sound_stats,
        theme: studio.theme(),
        follows_mac: false,
        studio,
        watch: None,
        watched: false,
        typing: TextInput::default(),
        active: true,
        text: TextSystem::default(),
        scene: Scene::default(),
        painted: None,
        changed: true,
        panes: Vec::new(),
        pointer_in: Place::Main,
        leader: Place::Main,
        pointer: PointerShape::Usual,
        files_in: Place::Main,
        dropped: Drops::default(),
        #[cfg(target_os = "macos")]
        menu_bar: None,
        pressed_at: None,
        saved: window_file::load(options.folder.as_deref()),
        folder: options.folder.clone(),
        save_at: None,
        smoked: options.smoke_test,
        title: None,
        messages: event_loop.create_proxy(),
        error: None,
        #[cfg(debug_assertions)]
        lose_graphics: options.lose_graphics.then(|| started + LOSE_GRAPHICS_EVERY),
    };
    // Sleep until something happens, rather than redrawing continuously.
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
            eprintln!("Echea: {error}");
            ExitCode::FAILURE
        }
    }
}
