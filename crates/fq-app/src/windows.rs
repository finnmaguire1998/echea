//! The app's windows: the main one, and one each that Notes, Sound and the Mixer can have to
//! themselves.
//!
//! There is one studio with one tree of widgets, and each window shows its own area of it.
//! So whatever changes in one window shows in the others, and undo works from all.

use std::time::{Duration, Instant};

use fq_gfx::Rect;
use fq_ui::tree::{Event, Key, Size, WidgetId};

/// How far apart the areas of the windows are in the tree, in the studio's points. Nothing
/// in one window reaches another. Any further, and places would be less exact.
const APART: f32 = 16_384.0;

/// One of the app's windows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Main,
    Notes,
    Sound,
    Mixer,
}

impl Place {
    /// The sections that can have a window of their own, in the order of their tabs.
    pub const OWN: [Place; 3] = [Self::Notes, Self::Sound, Self::Mixer];

    /// Which of the tabs the window shows. The main one shows whichever is chosen.
    pub fn tab(self) -> Option<usize> {
        Self::OWN.iter().position(|place| *place == self)
    }

    /// The name of its section.
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "Echea",
            Self::Notes => "Notes",
            Self::Sound => "Sound",
            Self::Mixer => "Mixer",
        }
    }

    /// The point of the tree in the window's top left corner.
    pub fn corner(self) -> [f32; 2] {
        let along = match self {
            Self::Main => 0.0,
            Self::Mixer => 1.0,
            Self::Notes => 2.0,
            Self::Sound => 3.0,
        };
        [along * APART, 0.0]
    }

    /// The window that a point this far along the tree is in.
    pub fn nearest(x: f32) -> Self {
        let from = |place: &Self| (x - place.corner()[0]).abs();
        let all = [Self::Main, Self::Notes, Self::Sound, Self::Mixer];
        let nearest = all.into_iter().min_by(|a, b| from(a).total_cmp(&from(b)));
        nearest.unwrap_or_default()
    }

    /// The window whose area has this left edge.
    pub fn at(left: f32) -> Self {
        let places = [Self::Notes, Self::Sound, Self::Mixer];
        let found = places.into_iter().find(|place| place.corner()[0] == left);
        found.unwrap_or_default()
    }

    /// How large its window is at first, in the system's points.
    pub fn first_size(self) -> (f32, f32) {
        match self {
            Self::Main => (1280.0, 800.0),
            Self::Notes => (1000.0, 560.0),
            Self::Sound => (900.0, 420.0),
            Self::Mixer => (820.0, 360.0),
        }
    }

    /// Any smaller, and its controls would not fit.
    pub fn smallest_size(self) -> (f32, f32) {
        match self {
            Self::Main => crate::SMALLEST_WINDOW,
            Self::Notes => (616.0, 328.0),
            Self::Sound => (616.0, 288.0),
            Self::Mixer => (320.0, 288.0),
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

/// One of the app's open windows. The studio, the scene and the graphics device are shared.
pub type Pane = fq_shell::window::Pane<Place>;

/// What the studio knows about the windows.
pub struct Windows {
    /// The size of each section's own window in the studio's points, while it has one. In
    /// the order of the tabs.
    pub sizes: [Option<Size>; 3],
    /// Where each was in the main window when it got its own.
    pub came_from: [[f32; 2]; 3],
    /// The one with the keyboard, or the last one that had it.
    pub front: Place,
    /// The one that has to come to the front.
    pub to_front: Option<Place>,
    /// Windows have come back, and the main one is to have the keyboard once they are
    /// open. Unlike `to_front`, its having the keyboard already does not settle this.
    pub restored: bool,
    /// What had the keyboard in each window that is not in front. In the order of [`Place`].
    pub back: [Option<WidgetId>; 4],
    /// The tabs, with the one that showed last first.
    pub recent: [usize; 3],
}

impl Default for Windows {
    fn default() -> Self {
        Self {
            sizes: [None; 3],
            came_from: [[0.0; 2]; 3],
            front: Place::Main,
            to_front: None,
            restored: false,
            back: [None; 4],
            recent: [0, 1, 2],
        }
    }
}

impl Windows {
    pub fn is_open(&self, place: Place) -> bool {
        place.tab().is_none_or(|tab| self.sizes[tab].is_some())
    }

    /// Whether this tab's section has a window of its own. Score never has one.
    pub fn is_out(&self, tab: usize) -> bool {
        self.sizes.get(tab).is_some_and(Option::is_some)
    }

    /// The area of each section's window in the tree, in the order of the tabs.
    pub fn areas(&self) -> [Option<Rect>; 3] {
        std::array::from_fn(|tab| {
            let [x, y] = Place::OWN[tab].corner();
            self.sizes[tab].map(|Size { w, h }| Rect::new(x, y, w, h))
        })
    }

    /// Puts this tab before the others that showed.
    pub fn showed(&mut self, tab: usize) {
        let before = self.recent.iter().position(|other| *other == tab);
        self.recent[..=before.unwrap_or(0)].rotate_right(1);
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

/// Which windows the leader draws with itself: those whose screens show each frame for as
/// long as the leader's does. The others have to draw at their own screen's rate. `screens`
/// has every window with that time, if its screen says.
pub fn drawn_with(leader: Place, screens: &[(Place, Option<Duration>)]) -> Vec<Place> {
    let beat = screens.iter().find(|(place, _)| *place == leader);
    let beat = beat.map(|(_, frame)| *frame);
    let same = screens
        .iter()
        .filter(|(_, frame)| beat.is_none_or(|beat| *frame == beat));
    same.map(|(place, _)| *place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fq_ui::tree::Modifiers;

    #[test]
    fn the_leader_draws_only_windows_on_screens_of_its_own_rate() {
        let slow = Some(Duration::from_micros(16_667));
        let fast = Some(Duration::from_micros(8_333));
        let screens = [
            (Place::Main, slow),
            (Place::Notes, fast),
            (Place::Mixer, slow),
        ];
        assert_eq!(
            drawn_with(Place::Main, &screens),
            [Place::Main, Place::Mixer]
        );
        assert_eq!(drawn_with(Place::Notes, &screens), [Place::Notes]);
        // A leader that has gone leaves no beat to keep to.
        assert_eq!(drawn_with(Place::Sound, &screens).len(), 3);
    }

    #[test]
    fn points_from_the_mixers_window_are_in_its_area() {
        let point = [10.0, 20.0];
        let corner = Place::Mixer.corner();
        let moved = [corner[0] + 10.0, corner[1] + 20.0];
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
    fn each_window_has_an_area_of_its_own() {
        for place in Place::OWN {
            assert_eq!(Place::at(place.corner()[0]), place);
            assert_eq!(Place::OWN[place.tab().unwrap()], place);
        }
        assert_eq!(Place::at(0.0), Place::Main);
        assert_eq!(Place::nearest(1_200.0), Place::Main);
        let [left, _] = Place::Notes.corner();
        assert_eq!(Place::nearest(left - 200.0), Place::Notes);
        let mut windows = Windows::default();
        for (tab, expected) in [(2, [2, 0, 1]), (1, [1, 2, 0]), (1, [1, 2, 0])] {
            windows.showed(tab);
            assert_eq!(windows.recent, expected);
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
