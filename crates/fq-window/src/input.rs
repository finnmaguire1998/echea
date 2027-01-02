//! Turns a `winit` window's input into events for widgets.

use std::time::{Duration, Instant};

use fq_ui::{
    tree::{Event, Key, Modifiers},
    wheel::{ScrollKind, ScrollSource},
};
use winit::{
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    keyboard::{self, KeyCode, ModifiersState, NamedKey, PhysicalKey},
};

const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_DISTANCE: f32 = 4.0;
/// How far one notch of a mouse wheel scrolls, in points.
const LINE: f32 = 26.0;
/// How quickly scrolling zooms while a key is held, for each point.
const ZOOM: f32 = 0.005;

/// Turns the window system's events into the interface's.
#[derive(Default)]
pub struct Input {
    pointer: [f32; 2],
    held: ModifiersState,
    last_click: Option<(Instant, [f32; 2], u32)>,
    /// The button that is down was a right-click, so its release says nothing.
    control_click: bool,
    /// Where the latest scrolling was from.
    scroll: ScrollSource,
}

impl Input {
    /// Where the latest [`Event::Scroll`] was from.
    pub fn scroll_source(&self) -> ScrollSource {
        self.scroll
    }

    /// The modifier keys that are down.
    pub fn held(&self) -> ModifiersState {
        self.held
    }

    /// Keeps the pointer where it is on the screen when the window zooms, which makes
    /// each point `by` times as many as before.
    pub fn rescale(&mut self, by: f32) {
        self.pointer = self.pointer.map(|side| side * by);
        // Two clicks at either side of this are not a double click.
        self.last_click = None;
    }

    /// The events to give to the widgets, in order. `now` is passed in so that
    /// tests can count double clicks.
    pub fn translate(&mut self, event: &WindowEvent, scale: f64, now: Instant) -> Vec<Event> {
        let point = self.pointer;
        match event {
            WindowEvent::ModifiersChanged(held) => {
                self.held = held.state();
                vec![Event::ModifiersChanged(modifiers(self.held))]
            }
            WindowEvent::CursorMoved { position, .. } => {
                let position = position.to_logical::<f32>(scale);
                self.pointer = [position.x, position.y];
                vec![Event::PointerMove {
                    point: self.pointer,
                }]
            }
            WindowEvent::CursorLeft { .. } => vec![Event::PointerLeave],
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let held = modifiers(self.held);
                // On a Mac, this is a right-click.
                self.control_click = held.control;
                if held.control {
                    self.last_click = None;
                    vec![Event::SecondaryDown {
                        point,
                        modifiers: Modifiers {
                            control: false,
                            ..held
                        },
                    }]
                } else {
                    vec![Event::PointerDown {
                        point,
                        clicks: self.count_click(now),
                        modifiers: held,
                    }]
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if std::mem::take(&mut self.control_click) {
                    Vec::new()
                } else {
                    vec![Event::PointerUp { point }]
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => vec![Event::SecondaryDown {
                point,
                modifiers: modifiers(self.held),
            }],
            WindowEvent::MouseWheel {
                delta: event_delta, ..
            } => {
                let [x, y] = match event_delta {
                    MouseScrollDelta::LineDelta(x, y) => [x * LINE, y * LINE],
                    MouseScrollDelta::PixelDelta(delta) => delta.to_logical::<f32>(scale).into(),
                };
                let delta = [-x, -y];
                let held = modifiers(self.held);
                self.scroll = scroll_source(event_delta, held.shift);
                let by = (-delta[1] * ZOOM).exp();
                vec![if held.command {
                    let amount = [by, 1.0];
                    Event::Zoom { point, amount }
                } else if held.word {
                    let amount = [1.0, by];
                    Event::Zoom { point, amount }
                } else {
                    Event::Scroll { point, delta }
                }]
            }
            // The system can send something that is not a number.
            WindowEvent::PinchGesture { delta, .. } if !delta.is_nan() => {
                let by = (1.0 + delta).clamp(0.5, 2.0) as f32;
                vec![Event::Zoom {
                    point,
                    amount: [by, 1.0],
                }]
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                Press {
                    logical: &event.logical_key,
                    physical: event.physical_key,
                    text: event.text.as_deref(),
                    repeat: event.repeat,
                }
                .events(self.held)
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Preedit(text, cursor) => vec![Event::Composition {
                    text: text.clone(),
                    cursor: *cursor,
                }],
                Ime::Commit(text) => vec![Event::Text(text.clone())],
                Ime::Disabled => vec![Event::Composition {
                    text: String::new(),
                    cursor: None,
                }],
                Ime::Enabled => vec![],
            },
            _ => vec![],
        }
    }

    fn count_click(&mut self, now: Instant) -> u32 {
        let [x, y] = self.pointer;
        let clicks = match self.last_click {
            Some((time, [old_x, old_y], clicks))
                if now - time < DOUBLE_CLICK_TIME
                    && (x - old_x).hypot(y - old_y) < DOUBLE_CLICK_DISTANCE =>
            {
                clicks + 1
            }
            _ => 1,
        };
        self.last_click = Some((now, self.pointer, clicks));
        clicks
    }
}

/// Where this scrolling is from, as far as the system says.
fn scroll_source(delta: &MouseScrollDelta, fine: bool) -> ScrollSource {
    #[cfg(target_os = "macos")]
    let (glides, natural) = {
        let latest = fq_platform::scroll::latest();
        (latest.glides, latest.natural)
    };
    #[cfg(not(target_os = "macos"))]
    let (glides, natural) = (false, false);
    let kind = match delta {
        _ if glides => ScrollKind::Glide,
        MouseScrollDelta::LineDelta(..) => ScrollKind::Wheel,
        MouseScrollDelta::PixelDelta(_) => ScrollKind::Fingers,
    };
    ScrollSource {
        kind,
        natural,
        fine,
    }
}

/// Whether this is the key that shortcuts are held with.
pub fn is_command_key(key: KeyCode) -> bool {
    if cfg!(target_os = "macos") {
        matches!(key, KeyCode::SuperLeft | KeyCode::SuperRight)
    } else {
        matches!(key, KeyCode::ControlLeft | KeyCode::ControlRight)
    }
}

/// Whether Command is down and nothing else is.
pub fn command_alone(held: Modifiers) -> bool {
    // Elsewhere, Control is all of these.
    let mac = cfg!(target_os = "macos");
    held.command && !held.shift && !(mac && (held.word || held.control))
}

fn modifiers(held: ModifiersState) -> Modifiers {
    let mac = cfg!(target_os = "macos");
    Modifiers {
        shift: held.shift_key(),
        command: if mac {
            held.super_key()
        } else {
            held.control_key()
        },
        word: if mac {
            held.alt_key()
        } else {
            held.control_key()
        },
        control: mac && held.control_key(),
    }
}

/// The parts of a pressed key that matter here. Only `winit` can make a whole
/// `KeyEvent`, so tests use this instead.
struct Press<'a> {
    logical: &'a keyboard::Key,
    physical: PhysicalKey,
    text: Option<&'a str>,
    repeat: bool,
}

impl Press<'_> {
    fn events(&self, held: ModifiersState) -> Vec<Event> {
        let mut events = Vec::new();
        if let Some(key) = self.key() {
            events.push(Event::KeyDown {
                key,
                modifiers: modifiers(held),
                repeat: self.repeat,
            });
        }
        let types = matches!(
            self.logical,
            keyboard::Key::Character(_) | keyboard::Key::Named(NamedKey::Space)
        );
        if types && !held.super_key() && !held.control_key() {
            events.extend(self.text.map(|text| Event::Text(text.to_owned())));
        }
        events
    }

    fn key(&self) -> Option<Key> {
        Some(match self.logical {
            keyboard::Key::Named(named) => match named {
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                NamedKey::Tab => Key::Tab,
                NamedKey::Enter => Key::Enter,
                NamedKey::Space => Key::Space,
                NamedKey::Escape => Key::Escape,
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Delete => Key::Delete,
                NamedKey::F10 => Key::F10,
                _ => return None,
            },
            keyboard::Key::Character(text) => {
                let letter = text.chars().next()?.to_ascii_lowercase();
                // On a Russian or Greek keyboard, shortcuts go by the key's place.
                let by_place = match self.physical {
                    PhysicalKey::Code(KeyCode::KeyA) => Some('a'),
                    PhysicalKey::Code(KeyCode::KeyC) => Some('c'),
                    PhysicalKey::Code(KeyCode::KeyD) => Some('d'),
                    PhysicalKey::Code(KeyCode::KeyV) => Some('v'),
                    PhysicalKey::Code(KeyCode::KeyX) => Some('x'),
                    PhysicalKey::Code(KeyCode::KeyK) => Some('k'),
                    PhysicalKey::Code(KeyCode::KeyN) => Some('n'),
                    PhysicalKey::Code(KeyCode::KeyO) => Some('o'),
                    PhysicalKey::Code(KeyCode::KeyR) => Some('r'),
                    PhysicalKey::Code(KeyCode::KeyS) => Some('s'),
                    PhysicalKey::Code(KeyCode::KeyZ) => Some('z'),
                    _ => None,
                };
                Key::Character(match by_place {
                    Some(place) if !letter.is_ascii() => place,
                    _ => letter,
                })
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
