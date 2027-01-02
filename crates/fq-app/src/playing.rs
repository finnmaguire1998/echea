//! Which notes and clips are heard, and how far each has faded.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH};

/// When the song starts, what is not heard takes this long to step back.
const DIM: Duration = Duration::from_millis(250);
/// What is heard takes this long to return.
const RETURN: Duration = Duration::from_millis(150);
/// What is no longer heard takes this long to step back again.
const FALL: Duration = Duration::from_millis(500);
/// When the song stops, all return within this. Less than the 0.4 s that is allowed, so that
/// the last frame is drawn in time.
const STOP: Duration = Duration::from_millis(350);
/// A playhead that moves on further than this between two frames has jumped.
pub const JUMP: i64 = TICKS_PER_QUARTER;
/// After a jump, what began up to this long before the playhead was heard.
pub const AFTER_JUMP: i64 = TICKS_PER_SIXTEENTH / 2;

/// The stretch of the song that the playhead has covered since the last frame.
#[derive(Clone, Copy, Debug)]
pub struct Reach {
    /// What started after this, and no later than `at`, was heard.
    since: i64,
    at: i64,
}

impl Reach {
    /// For a count of ticks that has gone on from `since` to `at`.
    pub fn new(since: i64, at: i64) -> Self {
        Self { since, at }
    }

    /// Where it starts, which is not part of it.
    pub fn since(self) -> i64 {
        self.since
    }

    /// Where it ends.
    pub fn at(self) -> i64 {
        self.at
    }

    /// Whether something from `start` up to `end` sounds now, or began since the last frame.
    pub fn hears(self, start: i64, end: i64) -> bool {
        start <= self.at && (end > self.at || start > self.since)
    }
}

/// Follows a playhead from frame to frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Head {
    last: Option<i64>,
}

impl Head {
    /// Moves on to here. `None` while there is no playhead.
    pub fn advance(&mut self, at: Option<i64>) -> Option<Reach> {
        let last = std::mem::replace(&mut self.last, at);
        let at = at?;
        let since = match last {
            Some(last) if (0..=JUMP).contains(&(at - last)) => last,
            // Nothing in between was heard.
            _ => at - AFTER_JUMP - 1,
        };
        Some(Reach { since, at })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Level {
    value: f32,
    /// It was heard, and has not yet returned all the way.
    rising: bool,
}

/// How strongly each thing shows that it is heard, from 0 (resting) to 1 (heard).
#[derive(Debug)]
pub struct Playing<Id> {
    /// How far everything that is not heard has stepped back.
    dim: f32,
    /// Only what is above 0, or about to be.
    heard: BTreeMap<Id, Level>,
    /// When this was last moved on, while there is something to move.
    last: Option<Instant>,
    /// Changes happen at once.
    at_once: bool,
    moving: bool,
}

impl<Id> Default for Playing<Id> {
    fn default() -> Self {
        Self {
            dim: 0.0,
            heard: BTreeMap::new(),
            last: None,
            // Until the window says what may move.
            at_once: true,
            moving: false,
        }
    }
}

/// From 0 to 1, without the crumbs that adding up times leaves at either end.
fn snapped(value: f32) -> f32 {
    if value > 0.999 {
        1.0
    } else if value < 0.001 {
        0.0
    } else {
        value
    }
}

impl<Id: Ord + Copy> Playing<Id> {
    /// With `at_once`, nothing fades.
    pub fn set_at_once(&mut self, at_once: bool) {
        self.at_once = at_once;
    }

    /// Moves on to `now`. `heard` is `None` while the song is stopped. Returns whether
    /// anything changed.
    pub fn follow(&mut self, heard: Option<&BTreeSet<Id>>, now: Instant) -> bool {
        let passed = self
            .last
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        let at_once = self.at_once;
        let part = |of: Duration| {
            if at_once {
                1.0
            } else {
                passed.as_secs_f32() / of.as_secs_f32()
            }
        };
        let mut changed = false;
        let Some(heard) = heard else {
            let dim = snapped(self.dim - part(STOP));
            changed |= dim != self.dim;
            self.dim = dim;
            self.moving = dim > 0.0;
            if dim > 0.0 {
                self.last = Some(now);
            } else {
                // What is heard keeps its place until all the rest has caught up with it.
                self.heard.clear();
                self.last = None;
            }
            return changed;
        };
        self.last = Some(now);
        let dim = snapped(self.dim + part(DIM));
        changed |= dim != self.dim;
        self.dim = dim;
        let mut moving = dim < 1.0;
        for id in heard {
            self.heard.entry(*id).or_default().rising = true;
        }
        let (rise, fall) = (part(RETURN), part(FALL));
        self.heard.retain(|id, level| {
            let is_heard = heard.contains(id);
            let old = level.value;
            if is_heard || level.rising && !at_once {
                level.value = snapped(old + rise);
                // A short note returns all the way before it steps back.
                level.rising = level.value < 1.0;
                moving |= level.rising || !is_heard;
            } else {
                level.value = snapped(old - fall);
                level.rising = false;
                moving |= level.value > 0.0;
            }
            changed |= level.value != old;
            is_heard || level.rising || level.value > 0.0
        });
        self.moving = moving;
        changed
    }

    /// Forgets which things were heard, as they are no longer the ones shown.
    pub fn forget(&mut self) {
        self.heard.clear();
    }

    /// The part of its normal strength that this one has now, where `resting` is what it has
    /// when the song plays and it is not heard. 1 for all while stopped.
    pub fn strength(&self, id: Id, resting: f32) -> f32 {
        let value = self.heard.get(&id).map_or(0.0, |level| level.value);
        1.0 - (1.0 - resting) * self.dim * (1.0 - value)
    }

    /// Whether something still fades, so that another frame must follow.
    pub fn is_moving(&self) -> bool {
        self.moving
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Follows at made-up times, in milliseconds.
    struct Fake {
        playing: Playing<u8>,
        start: Instant,
        ms: u64,
    }

    impl Fake {
        fn new() -> Self {
            let mut playing = Playing::default();
            playing.set_at_once(false);
            Self {
                playing,
                start: Instant::now(),
                ms: 0,
            }
        }

        /// Frames 10 ms apart for this long, with these heard. `None` while stopped.
        fn run(&mut self, heard: Option<&[u8]>, ms: u64) {
            let heard = heard.map(|heard| heard.iter().copied().collect::<BTreeSet<_>>());
            let end = self.ms + ms;
            while self.ms < end {
                self.ms += 10;
                let now = self.start + Duration::from_millis(self.ms);
                self.playing.follow(heard.as_ref(), now);
            }
        }

        fn strength(&self, id: u8) -> f32 {
            self.playing.strength(id, 0.7)
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    /// Playing for a while, with nothing heard. The first frame only takes the time.
    fn dimmed() -> Fake {
        let mut fake = Fake::new();
        fake.run(Some(&[]), 300);
        fake
    }

    #[test]
    fn what_is_not_heard_steps_back_over_a_quarter_of_a_second() {
        let mut fake = Fake::new();
        assert_eq!(fake.strength(1), 1.0);
        fake.run(Some(&[]), 10);
        fake.run(Some(&[]), 120);
        assert!(fake.strength(1) > 0.75 && fake.strength(1) < 0.95);
        fake.run(Some(&[]), 130);
        assert!(near(fake.strength(1), 0.7));
        assert!(!fake.playing.is_moving());
    }

    #[test]
    fn it_takes_0_15_s_to_return_and_0_5_s_to_step_back() {
        let mut fake = dimmed();
        fake.run(Some(&[1]), 140);
        assert!(fake.strength(1) < 0.995);
        fake.run(Some(&[1]), 10);
        assert!(near(fake.strength(1), 1.0));
        assert_eq!(fake.strength(2), fake.playing.strength(2, 0.7));
        assert!(near(fake.strength(2), 0.7));
        fake.run(Some(&[]), 480);
        assert!(fake.strength(1) > 0.705);
        fake.run(Some(&[]), 30);
        assert!(near(fake.strength(1), 0.7));
        assert!(!fake.playing.is_moving());
    }

    #[test]
    fn a_hit_between_two_frames_returns_all_the_way() {
        let mut fake = dimmed();
        fake.run(Some(&[1]), 10);
        fake.run(Some(&[]), 140);
        assert!(near(fake.strength(1), 1.0), "{}", fake.strength(1));
        fake.run(Some(&[]), 250);
        assert!(fake.strength(1) < 0.9);
    }

    #[test]
    fn stopping_returns_all_within_0_4_s_and_then_keeps_nothing() {
        let mut fake = dimmed();
        fake.run(Some(&[1]), 200);
        let mut last = [fake.strength(1), fake.strength(2)];
        for _ in 0..40 {
            fake.run(None, 10);
            let now = [fake.strength(1), fake.strength(2)];
            assert!(now[0] >= last[0] && now[1] >= last[1], "nothing steps back");
            last = now;
        }
        assert_eq!(last, [1.0, 1.0]);
        assert!(!fake.playing.is_moving());
        assert!(fake.playing.heard.is_empty() && fake.playing.last.is_none());
        let later = fake.start + Duration::from_secs(9);
        assert!(!fake.playing.follow(None, later));
    }

    #[test]
    fn at_once_nothing_fades() {
        let mut fake = Fake::new();
        fake.playing.set_at_once(true);
        fake.run(Some(&[1]), 10);
        assert_eq!([fake.strength(1), fake.strength(2)], [1.0, 0.7]);
        assert!(!fake.playing.is_moving());
        fake.run(Some(&[2]), 10);
        assert_eq!([fake.strength(1), fake.strength(2)], [0.7, 1.0]);
        fake.run(None, 10);
        assert_eq!([fake.strength(1), fake.strength(2)], [1.0, 1.0]);
    }

    /// Which of these, as (start, end), are heard when the playhead gets here.
    fn hears(head: &mut Head, at: i64, notes: &[(i64, i64)]) -> Vec<usize> {
        let reach = head.advance(Some(at)).unwrap();
        let notes = notes.iter().enumerate();
        notes
            .filter(|(_, (start, end))| reach.hears(*start, *end))
            .map(|(place, _)| place)
            .collect()
    }

    #[test]
    fn what_began_since_the_last_frame_counts_but_not_what_a_jump_passed() {
        let quarter = TICKS_PER_QUARTER;
        let mut head = Head::default();
        assert_eq!(hears(&mut head, 0, &[(0, 10), (20, 30)]), [0]);
        // Over before this frame.
        assert_eq!(
            hears(&mut head, 100, &[(0, 10), (20, 30), (100, 101)]),
            [1, 2]
        );
        // Under way.
        assert_eq!(hears(&mut head, 200, &[(0, 201), (0, 200)]), [0]);
        // A jump on passes what is in between.
        let later = 200 + 8 * quarter;
        assert_eq!(hears(&mut head, later, &[(300, 400), (0, later + 1)]), [1]);
        // A jump back hears what began a 32nd note before, and no earlier.
        let back = 4 * quarter;
        let short = [
            (back - AFTER_JUMP, back - AFTER_JUMP + 1),
            (back - AFTER_JUMP - 1, back - AFTER_JUMP),
            (back + 1, back + 2),
        ];
        assert_eq!(hears(&mut head, back, &short), [0]);
        assert!(head.advance(None).is_none());
    }
}
