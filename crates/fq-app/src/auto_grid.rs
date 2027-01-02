//! A grid whose size goes by the zoom.

use fq_time::grid::GridSize;

/// The lines a part opens with are at least this far apart, in points.
const FIRST_GAP: f64 = 16.0;
/// Lines further apart than this make the grid one size finer.
const FINER_PAST: f64 = 40.0;
/// Lines closer than this make it one size coarser.
const COARSER_UNDER: f64 = 12.0;

/// Which sizes the grid keeps to while it goes by the zoom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auto {
    Straight,
    Triplets,
}

impl Auto {
    pub const ALL: [Self; 2] = [Self::Straight, Self::Triplets];

    /// Its name in the grid's menu.
    pub fn name(self) -> &'static str {
        match self {
            Self::Straight => "Automatic",
            Self::Triplets => "Automatic triplets",
        }
    }

    /// Coarsest first.
    fn sizes(self) -> &'static [GridSize] {
        match self {
            Self::Straight => &STRAIGHT,
            Self::Triplets => &TRIPLETS,
        }
    }

    /// The size of the boxes of the step sequencer.
    pub fn steps(self) -> GridSize {
        match self {
            Self::Straight => GridSize::Sixteenth,
            Self::Triplets => GridSize::SixteenthTriplet,
        }
    }

    /// The size a part opens with. `scale` is how many points a tick takes.
    pub fn first(self, scale: f64) -> GridSize {
        let sizes = self.sizes();
        let fits = |size: &&GridSize| size.ticks() as f64 * scale >= FIRST_GAP;
        *sizes.iter().rev().find(fits).unwrap_or(&sizes[0])
    }

    /// The size after a change of zoom. It stays as it is while its lines are neither too
    /// far apart nor too close, so that it does not flicker.
    pub fn follow(self, now: GridSize, scale: f64) -> GridSize {
        if !self.sizes().contains(&now) {
            return self.first(scale);
        }
        let mut size = now;
        let apart = |size: GridSize| size.ticks() as f64 * scale;
        while apart(size) > FINER_PAST {
            let Some(next) = next_in(self.sizes(), size, 1) else {
                break;
            };
            size = next;
        }
        while apart(size) < COARSER_UNDER {
            let Some(next) = next_in(self.sizes(), size, -1) else {
                break;
            };
            size = next;
        }
        size
    }
}

const STRAIGHT: [GridSize; 6] = [
    GridSize::Bar,
    GridSize::Half,
    GridSize::Quarter,
    GridSize::Eighth,
    GridSize::Sixteenth,
    GridSize::ThirtySecond,
];

const TRIPLETS: [GridSize; 3] = [
    GridSize::QuarterTriplet,
    GridSize::EighthTriplet,
    GridSize::SixteenthTriplet,
];

/// The plain sizes that a finer or coarser grid steps through. The automatic grid stops
/// before the last.
const PLAIN: [GridSize; 7] = [
    GridSize::Bar,
    GridSize::Half,
    GridSize::Quarter,
    GridSize::Eighth,
    GridSize::Sixteenth,
    GridSize::ThirtySecond,
    GridSize::SixtyFourth,
];

fn next_in(sizes: &[GridSize], size: GridSize, by: isize) -> Option<GridSize> {
    let at = sizes.iter().position(|other| *other == size)?;
    sizes.get(at.checked_add_signed(by)?).copied()
}

/// The next size along from this one among its own kind, straight or triplet.
fn along(size: GridSize, by: isize) -> Option<GridSize> {
    next_in(&PLAIN, size, by).or_else(|| next_in(&TRIPLETS, size, by))
}

pub fn finer(size: GridSize) -> Option<GridSize> {
    along(size, 1)
}

pub fn coarser(size: GridSize) -> Option<GridSize> {
    along(size, -1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use GridSize::*;

    /// The scale at which lines of this size are so many points apart.
    fn apart(size: GridSize, points: f64) -> f64 {
        points / size.ticks() as f64
    }

    #[test]
    fn a_part_opens_with_the_finest_lines_at_least_16_points_apart() {
        let straight = Auto::Straight;
        assert_eq!(straight.first(apart(Sixteenth, 16.0)), Sixteenth);
        assert_eq!(straight.first(apart(Sixteenth, 15.9)), Eighth);
        assert_eq!(straight.first(apart(Bar, 1.0)), Bar);
        assert_eq!(straight.first(apart(ThirtySecond, 500.0)), ThirtySecond);
        let triplets = Auto::Triplets;
        assert_eq!(triplets.first(apart(EighthTriplet, 16.0)), EighthTriplet);
        assert_eq!(triplets.first(apart(Bar, 1.0)), QuarterTriplet);
    }

    #[test]
    fn the_size_changes_past_40_points_and_under_12() {
        let straight = Auto::Straight;
        for points in [12.0, 16.0, 25.0, 40.0] {
            assert_eq!(straight.follow(Eighth, apart(Eighth, points)), Eighth);
        }
        assert_eq!(straight.follow(Eighth, apart(Eighth, 40.1)), Sixteenth);
        assert_eq!(straight.follow(Eighth, apart(Eighth, 11.9)), Quarter);
        // A large jump in zoom goes several sizes.
        assert_eq!(straight.follow(Bar, apart(Sixteenth, 30.0)), Sixteenth);
    }

    #[test]
    fn the_size_stops_at_the_finest_and_the_coarsest() {
        let straight = Auto::Straight;
        assert_eq!(straight.follow(Sixteenth, apart(Bar, 1.0)), Bar);
        assert_eq!(
            straight.follow(Bar, apart(ThirtySecond, 900.0)),
            ThirtySecond
        );
        let triplets = Auto::Triplets;
        assert_eq!(
            triplets.follow(EighthTriplet, apart(Bar, 1.0)),
            QuarterTriplet
        );
        assert_eq!(
            triplets.follow(Sixteenth, apart(EighthTriplet, 20.0)),
            EighthTriplet
        );
    }

    #[test]
    fn finer_and_coarser_keep_to_one_kind() {
        assert_eq!(finer(Sixteenth), Some(ThirtySecond));
        assert_eq!(finer(ThirtySecond), Some(SixtyFourth));
        assert_eq!(finer(SixtyFourth), None);
        assert_eq!(coarser(SixtyFourth), Some(ThirtySecond));
        for size in [QuarterDotted, EighthDotted, SixteenthDotted, Five, Seven] {
            assert_eq!((finer(size), coarser(size)), (None, None));
        }
        let closest = apart(Bar, 900.0);
        assert_eq!(Auto::Straight.follow(Sixteenth, closest), ThirtySecond);
        assert_eq!(coarser(Bar), None);
        assert_eq!(coarser(QuarterTriplet), None);
        assert_eq!(finer(EighthTriplet), Some(SixteenthTriplet));
    }
}
