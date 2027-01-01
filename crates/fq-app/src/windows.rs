//! The app's windows: the main one, and one that the Mixer can have to itself.
//!
//! There is one studio with one tree of widgets, and each window shows its own area of it.
//! So whatever changes in one window shows in the other, and undo works from both.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use fq_gfx::{Rect, WindowRenderer};
use fq_ui::tree::{Event, Key, PointerShape, Size, WidgetId};
use fq_window::Input;
use winit::window::Window;

/// Where the Mixer's window is in the tree, in the studio's points. It is so far along that
/// nothing in the main window reaches it. Any further, and places would be less exact.
pub const MIXER_CORNER: [f32; 2] = [16_384.0, 0.0];
/// How large the Mixer's window is at first, in the system's points.
pub const FIRST_MIXER: (f32, f32) = (820.0, 360.0);
/// Any smaller, and the controls of a strip would not fit.
pub const SMALLEST_MIXER: (f32, f32) = (320.0, 288.0);

/// One of the app's windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Main,
    Mixer,
}

impl Place {
    /// The point of the tree in the window's top left corner.
    pub fn corner(self) -> [f32; 2] {
        match self {
            Self::Main => [0.0; 2],
            Self::Mixer => MIXER_CORNER,
        }
    }

    /// Input from this window, with its points where they are in the tree.
    pub fn to_tree(self, mut event: Event) -> Event {
        let [left, top] = self.corner();
        match &mut event {
            Event::PointerMove { point }
            | Event::PointerDown { point, .. }
            | Event::PointerUp { point }
            | Event::SecondaryDown { point, .. }
            | Event::Scroll { point, .. }
            | Event::Zoom { point, .. } => *point = [point[0] + left, point[1] + top],
            // None of these has a place. Every kind is named, so that a new one is not
            // forgotten here.
            Event::PointerLeave
            | Event::PointerCancel
            | Event::KeyDown { .. }
            | Event::ModifiersChanged(_)
            | Event::Text(_)
            | Event::ReplaceBefore { .. }
            | Event::Composition { .. }
            | Event::FocusGained
            | Event::FocusLost
            | Event::ShowArea { .. }
            | Event::Access(_) => {}
        }
        event
    }
}

/// What belongs to one window alone. The studio, the scene and the graphics device are shared.
pub struct Pane {
    pub place: Place,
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
    /// When to draw the next frame, while the song plays or something moves.
    pub next_draw: Option<Instant>,
    /// How long the window's screen shows each frame, if it says. The outer `None`
    /// means that it must be asked again.
    pub screen_frame: Option<Option<Duration>>,
}

impl Pane {
    pub fn new(place: Place, window: Arc<Window>, gpu: WindowRenderer) -> Self {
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
}

/// What the studio knows about the windows.
#[derive(Default)]
pub struct Windows {
    /// The size of the Mixer's window in the studio's points, while it has one.
    pub mixer: Option<Size>,
    /// Where the Mixer was in the main window when it got its own.
    pub came_from: [f32; 2],
    /// The one with the keyboard, or the last one that had it.
    pub front: Place,
    /// The one that has to come to the front.
    pub to_front: Option<Place>,
    /// What had the keyboard in the window that is not in front.
    pub back: Option<WidgetId>,
    /// The tab that showed last, apart from the Mixer.
    pub other_tab: usize,
}

impl Windows {
    /// The Mixer's area in the tree, while it has a window.
    pub fn mixer_area(&self) -> Option<Rect> {
        let [x, y] = MIXER_CORNER;
        self.mixer.map(|Size { w, h }| Rect::new(x, y, w, h))
    }
}

/// Whether this means to close the window, such as Command W on a Mac.
pub fn closes(event: &Event) -> bool {
    // Elsewhere, Control is both of these.
    let word = |held: bool| held && cfg!(target_os = "macos");
    matches!(
        event,
        Event::KeyDown { key: Key::Character('w'), modifiers, repeat: false }
            if modifiers.command && !modifiers.shift && !word(modifiers.word) && !modifiers.control
    )
}

/// Whether this starts something, rather than ending or following what was started before.
pub fn is_new_input(event: &Event) -> bool {
    matches!(
        event,
        Event::PointerDown { .. }
            | Event::SecondaryDown { .. }
            | Event::Scroll { .. }
            | Event::Zoom { .. }
            | Event::KeyDown { .. }
            | Event::Text(_)
            | Event::ReplaceBefore { .. }
            | Event::Composition { .. }
    )
}

/// Where a new window goes, so that it starts at `wanted` but all of it is on the screen if
/// there is room. Everything is in pixels from the same corner.
pub fn on_screen(wanted: [f64; 2], size: [f64; 2], screen: [f64; 2], room: [f64; 2]) -> [f64; 2] {
    std::array::from_fn(|side| {
        let last = screen[side] + room[side] - size[side];
        wanted[side].min(last).max(screen[side])
    })
}

/// Whether a scene that was painted this long ago can be shown in another window too. Both
/// windows often draw at nearly the same time, and the second then needs no work.
pub fn is_fresh(age: Duration) -> bool {
    // Under half a frame, even at 120 a second.
    age < Duration::from_millis(4)
}

/// The soonest of the times at which a window wants to draw again.
pub fn soonest(times: impl IntoIterator<Item = Option<Instant>>) -> Option<Instant> {
    times.into_iter().flatten().min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fq_ui::tree::Modifiers;

    #[test]
    fn points_from_the_mixers_window_are_in_its_area() {
        let point = [10.0, 20.0];
        let moved = [MIXER_CORNER[0] + 10.0, MIXER_CORNER[1] + 20.0];
        let modifiers = Modifiers::default();
        let events = |point| {
            [
                Event::PointerMove { point },
                Event::PointerUp { point },
                Event::PointerDown {
                    point,
                    clicks: 2,
                    modifiers,
                },
                Event::Scroll {
                    point,
                    delta: [1.0, 2.0],
                },
                Event::PointerLeave,
            ]
        };
        for (event, expected) in events(point).into_iter().zip(events(moved)) {
            assert_eq!(Place::Main.to_tree(event.clone()), event);
            assert_eq!(Place::Mixer.to_tree(event), expected);
        }
    }

    #[test]
    fn only_command_w_closes_the_window() {
        let press = |letter, command, shift, repeat| Event::KeyDown {
            key: Key::Character(letter),
            modifiers: Modifiers {
                command,
                shift,
                ..Modifiers::default()
            },
            repeat,
        };
        assert!(closes(&press('w', true, false, false)));
        for other in [
            press('w', false, false, false),
            press('w', true, true, false),
            press('w', true, false, true),
            press('q', true, false, false),
            Event::Text("w".into()),
        ] {
            assert!(!closes(&other), "{other:?}");
        }
    }

    #[test]
    fn a_new_window_opens_where_it_came_from_but_never_off_the_screen() {
        let size = [820.0, 388.0];
        let (screen, room) = ([1000.0, -200.0], [1440.0, 900.0]);
        let place = |wanted| on_screen(wanted, size, screen, room);
        assert_eq!(place([1200.0, 100.0]), [1200.0, 100.0]);
        assert_eq!(place([2000.0, 600.0]), [1620.0, 312.0]);
        assert_eq!(place([900.0, -300.0]), [1000.0, -200.0]);
        // Where it does not fit, its title bar still shows.
        assert_eq!(
            on_screen([5.0, 5.0], size, [0.0; 2], [640.0, 300.0]),
            [0.0; 2]
        );
    }
}
