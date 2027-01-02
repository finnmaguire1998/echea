//! What notes and clips do after an edit: slide to their new place, grow, fade in or out,
//! and keep an outline for a moment. It knows nothing about the screen: a thing is drawn
//! where it now is, moved by what is left of its way.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use fq_ui::{Glide, tree::Motion};

use crate::movement;

/// Where something is drawn, as compared with where it is. In ticks and rows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Offset {
    pub start: f64,
    pub end: f64,
    pub row: f64,
}

impl Offset {
    fn left(self, part: f64) -> Self {
        Self {
            start: self.start * part,
            end: self.end * part,
            row: self.row * part,
        }
    }
}

/// How to draw one thing now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub offset: Offset,
    /// How much of its length shows, from its start.
    pub length: f32,
    pub opacity: f32,
    /// How strong the line around it is.
    pub outline: f32,
}

impl Drawn {
    /// As it is when nothing moves.
    pub const STILL: Self = Self {
        offset: Offset {
            start: 0.0,
            end: 0.0,
            row: 0.0,
        },
        length: 1.0,
        opacity: 1.0,
        outline: 0.0,
    };
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Slide(Offset),
    Grow,
    Appear,
}

#[derive(Clone, Copy, Debug)]
struct Moving {
    kind: Kind,
    glide: Glide,
    /// How much of the way was behind it when last moved on.
    done: f32,
}

impl Moving {
    fn new(kind: Kind, time: Duration) -> Self {
        Self {
            kind,
            glide: Glide::new(time),
            done: 0.0,
        }
    }
}

/// The movements of many things, each by its id.
#[derive(Debug)]
pub struct Glides<Id> {
    motion: Motion,
    moving: BTreeMap<Id, Moving>,
    /// The line around what Undo changed, and how much of it shows.
    outlines: BTreeMap<Id, (Glide, f32)>,
}

impl<Id> Default for Glides<Id> {
    fn default() -> Self {
        Self {
            // Until the window says what may move.
            motion: Motion::Off,
            moving: BTreeMap::new(),
            outlines: BTreeMap::new(),
        }
    }
}

impl<Id: Ord + Copy> Glides<Id> {
    pub fn set_motion(&mut self, motion: Motion) {
        if self.motion != motion {
            self.motion = motion;
            self.clear();
        }
    }

    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// Everything is where it is.
    pub fn clear(&mut self) {
        self.moving.clear();
        self.outlines.clear();
    }

    /// Stops the movement of one thing.
    pub fn stop(&mut self, id: Id) {
        self.moving.remove(&id);
    }

    /// `id` is now `from` away from where it was last drawn to be. It goes there from where it
    /// is drawn, even if it was still on the way.
    pub fn slide(&mut self, id: Id, from: Offset) {
        if self.motion != Motion::Full {
            return;
        }
        let now = self.drawn(id).offset;
        let from = Offset {
            start: from.start + now.start,
            end: from.end + now.end,
            row: from.row + now.row,
        };
        let moving = Moving::new(Kind::Slide(from), movement::MOVE);
        self.moving.insert(id, moving);
    }

    /// A copy comes out from its original, which is `from` away. Without that in sight, or
    /// when nothing may slide, it fades in.
    pub fn come_out(&mut self, id: Id, from: Option<Offset>) {
        match from {
            Some(from) if self.motion == Motion::Full => {
                let moving = Moving::new(Kind::Slide(from), movement::COPY);
                self.moving.insert(id, moving);
            }
            _ => self.appear(id),
        }
    }

    /// A new thing grows from its start, or only fades in when nothing may slide.
    pub fn grow(&mut self, id: Id) {
        match self.motion {
            Motion::Full => {
                let moving = Moving::new(Kind::Grow, movement::GROW);
                self.moving.insert(id, moving);
            }
            _ => self.appear(id),
        }
    }

    pub fn appear(&mut self, id: Id) {
        if self.motion != Motion::Off {
            let moving = Moving::new(Kind::Appear, movement::GROW);
            self.moving.insert(id, moving);
        }
    }

    /// Puts a line around it for about a second.
    pub fn mark(&mut self, id: Id) {
        if self.motion != Motion::Off {
            self.outlines
                .insert(id, (Glide::new(movement::OUTLINE), 1.0));
        }
    }

    /// Moves everything on. Returns whether anything moved.
    pub fn follow(&mut self, now: Instant) -> bool {
        let moved = self.is_moving();
        self.moving.retain(|_, moving| {
            moving.done = moving.glide.progress(now);
            moving.done < 1.0
        });
        self.outlines.retain(|_, (glide, shows)| {
            let left = movement::OUTLINE.saturating_sub(glide.passed(now));
            *shows = (left.as_secs_f32() / movement::OUTLINE_FADE.as_secs_f32()).min(1.0);
            !left.is_zero()
        });
        moved
    }

    pub fn is_moving(&self) -> bool {
        !self.moving.is_empty() || !self.outlines.is_empty()
    }

    pub fn drawn(&self, id: Id) -> Drawn {
        let mut drawn = Drawn::STILL;
        drawn.outline = self.outlines.get(&id).map_or(0.0, |(_, shows)| *shows);
        match self.moving.get(&id) {
            Some(Moving {
                kind: Kind::Slide(from),
                done,
                ..
            }) => drawn.offset = from.left(f64::from(1.0 - done)),
            Some(Moving {
                kind: Kind::Grow,
                done,
                ..
            }) => drawn.length = *done,
            Some(Moving {
                kind: Kind::Appear,
                done,
                ..
            }) => drawn.opacity = *done,
            None => {}
        }
        drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn glides(motion: Motion) -> (Glides<u8>, Instant) {
        let mut glides = Glides::default();
        glides.set_motion(motion);
        (glides, Instant::now())
    }

    const BACK: Offset = Offset {
        start: -100.0,
        end: -100.0,
        row: 2.0,
    };

    #[test]
    fn a_slide_goes_from_where_it_was_to_where_it_is() {
        let (mut glides, start) = glides(Motion::Full);
        glides.slide(1, BACK);
        assert_eq!(glides.drawn(1).offset, BACK);
        glides.follow(start);
        glides.follow(start + ms(100));
        let half = glides.drawn(1).offset;
        assert!(half.start < 0.0 && half.start > BACK.start);
        glides.follow(start + ms(200));
        assert_eq!(glides.drawn(1), Drawn::STILL);
        assert!(!glides.is_moving());
    }

    #[test]
    fn a_second_edit_carries_on_from_where_it_is_drawn() {
        let (mut glides, start) = glides(Motion::Full);
        glides.slide(1, BACK);
        glides.follow(start);
        glides.follow(start + ms(50));
        let there = glides.drawn(1).offset;
        // It moved on by another 10 ticks.
        let again = Offset {
            start: -10.0,
            end: -10.0,
            row: 0.0,
        };
        glides.slide(1, again);
        assert_eq!(glides.drawn(1).offset.start, there.start - 10.0);
        assert_eq!(glides.drawn(1).offset.row, there.row);
    }

    #[test]
    fn without_sliding_new_things_fade_in_and_moved_ones_do_not_slide() {
        let (mut glides, start) = glides(Motion::FadesOnly);
        glides.slide(1, BACK);
        glides.grow(2);
        glides.come_out(3, Some(BACK));
        glides.follow(start);
        assert_eq!(glides.drawn(1), Drawn::STILL);
        for id in [2, 3] {
            let drawn = glides.drawn(id);
            assert_eq!(
                (drawn.offset, drawn.length, drawn.opacity),
                (Offset::default(), 1.0, 0.0)
            );
        }
    }

    #[test]
    fn an_outline_stays_for_about_a_second() {
        let (mut glides, start) = glides(Motion::Full);
        glides.mark(1);
        glides.follow(start);
        glides.follow(start + ms(500));
        assert_eq!(glides.drawn(1).outline, 1.0);
        glides.follow(start + ms(900));
        let fading = glides.drawn(1).outline;
        assert!(fading > 0.0 && fading < 1.0);
        glides.follow(start + ms(1_000));
        assert!(!glides.is_moving());
    }

    #[test]
    fn nothing_moves_when_nothing_may() {
        let (mut glides, _) = glides(Motion::Off);
        glides.slide(1, BACK);
        glides.grow(2);
        glides.mark(3);
        assert!(!glides.is_moving());
    }
}
