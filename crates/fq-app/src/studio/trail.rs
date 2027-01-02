//! The folders and searches of the panel that were open before, to go back and forward
//! through them.

use std::{collections::BTreeSet, path::PathBuf};

/// No more places than this are remembered.
const MOST: usize = 50;

/// What the panel shows: a tab, the words in the search box and the folders that are open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Place {
    pub(super) tab: usize,
    pub(super) typed: String,
    pub(super) open: BTreeSet<PathBuf>,
}

#[derive(Default)]
pub(super) struct Trail {
    back: Vec<Place>,
    forward: Vec<Place>,
    now: Option<Place>,
    /// The last change was typing, so more of it belongs to the same place.
    typing: bool,
}

impl Trail {
    /// Remembers what the panel shows now. A word that is being typed is one place.
    pub(super) fn note(&mut self, place: Place) {
        let Some(now) = &self.now else {
            self.now = Some(place);
            return;
        };
        if *now == place {
            return;
        }
        let words_only = now.tab == place.tab && now.open == place.open;
        let continues =
            self.typing && words_only && !now.typed.is_empty() && !place.typed.is_empty();
        self.typing = words_only && !place.typed.is_empty();
        let before = self.now.replace(place);
        if !continues {
            keep(&mut self.back, before);
        }
        self.forward.clear();
    }

    /// Takes this as where the panel is, with nothing to go back to because of it.
    pub(super) fn replace(&mut self, place: Place) {
        self.now = Some(place);
        self.typing = false;
    }

    /// The next words that are typed make a new place.
    pub(super) fn settle(&mut self) {
        self.typing = false;
    }

    /// Goes to the place before this one, if there is one.
    pub(super) fn back(&mut self) -> Option<Place> {
        let place = self.back.pop()?;
        keep(&mut self.forward, self.now.replace(place.clone()));
        self.typing = false;
        Some(place)
    }

    /// Undoes [`back`](Self::back).
    pub(super) fn forward(&mut self) -> Option<Place> {
        let place = self.forward.pop()?;
        keep(&mut self.back, self.now.replace(place.clone()));
        self.typing = false;
        Some(place)
    }

    /// Whether there is a place to go back to, and one to go forward to.
    pub(super) fn can(&self) -> [bool; 2] {
        [!self.back.is_empty(), !self.forward.is_empty()]
    }
}

/// Adds a place, letting the oldest go once there are too many.
fn keep(places: &mut Vec<Place>, place: Option<Place>) {
    places.extend(place);
    if places.len() > MOST {
        places.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn searching(typed: &str) -> Place {
        Place {
            typed: typed.into(),
            ..Place::default()
        }
    }

    fn with_open(typed: &str, folder: &str) -> Place {
        Place {
            open: BTreeSet::from([PathBuf::from(folder)]),
            ..searching(typed)
        }
    }

    #[test]
    fn a_typed_word_is_one_place_and_emptying_the_box_is_another() {
        let mut trail = Trail::default();
        for typed in ["", "k", "ki", "kick", ""] {
            trail.note(searching(typed));
        }
        assert_eq!(trail.back(), Some(searching("kick")));
        assert_eq!(trail.back(), Some(searching("")));
        assert_eq!(trail.back(), None);
        assert_eq!(trail.forward(), Some(searching("kick")));
        assert_eq!(trail.forward(), Some(searching("")));
        assert_eq!(trail.forward(), None);
    }

    #[test]
    fn opening_a_folder_or_choosing_a_result_ends_the_word() {
        let mut trail = Trail::default();
        trail.note(searching(""));
        trail.note(searching("kick"));
        trail.settle();
        trail.note(searching("kick drum"));
        trail.note(with_open("kick drum", "a"));
        assert_eq!(trail.back(), Some(searching("kick drum")));
        assert_eq!(trail.back(), Some(searching("kick")));
        assert_eq!(trail.back(), Some(searching("")));
    }

    #[test]
    fn going_elsewhere_after_going_back_forgets_what_was_ahead() {
        let mut trail = Trail::default();
        trail.note(searching(""));
        trail.note(with_open("", "a"));
        assert_eq!(trail.can(), [true, false]);
        trail.back();
        assert_eq!(trail.can(), [false, true]);
        // Looking at it again changes nothing.
        trail.note(searching(""));
        assert_eq!(trail.can(), [false, true]);
        trail.note(with_open("", "b"));
        assert_eq!(trail.can(), [true, false]);
    }

    #[test]
    fn a_replaced_place_is_not_one_to_go_back_to_and_old_places_are_let_go() {
        let mut trail = Trail::default();
        trail.note(searching(""));
        trail.replace(with_open("", "a"));
        assert_eq!(trail.can(), [false, false]);
        for folder in 0..MOST + 10 {
            trail.note(with_open("", &folder.to_string()));
        }
        let steps = std::iter::from_fn(|| trail.back()).count();
        assert_eq!(steps, MOST);
    }
}
