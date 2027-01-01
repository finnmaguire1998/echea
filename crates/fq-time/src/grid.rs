//! The grid that notes and clips line up with.

use crate::{TICKS_PER_BAR, TICKS_PER_QUARTER};

/// How far apart the lines of the grid are. Triplets fit three in the time of two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridSize {
    Bar,
    Half,
    Quarter,
    Eighth,
    #[default]
    Sixteenth,
    ThirtySecond,
    QuarterTriplet,
    EighthTriplet,
    SixteenthTriplet,
}

impl GridSize {
    /// Every size, in the order to choose from.
    pub const ALL: [Self; 9] = [
        Self::Bar,
        Self::Half,
        Self::Quarter,
        Self::Eighth,
        Self::Sixteenth,
        Self::ThirtySecond,
        Self::QuarterTriplet,
        Self::EighthTriplet,
        Self::SixteenthTriplet,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bar => "1 bar",
            Self::Half => "1/2",
            Self::Quarter => "1/4",
            Self::Eighth => "1/8",
            Self::Sixteenth => "1/16",
            Self::ThirtySecond => "1/32",
            Self::QuarterTriplet => "1/4 triplet",
            Self::EighthTriplet => "1/8 triplet",
            Self::SixteenthTriplet => "1/16 triplet",
        }
    }

    pub fn ticks(self) -> i64 {
        match self {
            Self::Bar => TICKS_PER_BAR,
            Self::Half => 2 * TICKS_PER_QUARTER,
            Self::Quarter => TICKS_PER_QUARTER,
            Self::Eighth => TICKS_PER_QUARTER / 2,
            Self::Sixteenth => TICKS_PER_QUARTER / 4,
            Self::ThirtySecond => TICKS_PER_QUARTER / 8,
            Self::QuarterTriplet => 2 * TICKS_PER_QUARTER / 3,
            Self::EighthTriplet => TICKS_PER_QUARTER / 3,
            Self::SixteenthTriplet => TICKS_PER_QUARTER / 6,
        }
    }

    /// The line at or before a tick.
    pub fn before(self, tick: i64) -> i64 {
        tick.div_euclid(self.ticks()) * self.ticks()
    }

    /// The nearest line. Exactly between two, the later one.
    pub fn nearest(self, tick: i64) -> i64 {
        self.before(tick + self.ticks() / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_start;

    #[test]
    fn every_size_fits_a_bar_exactly() {
        for size in GridSize::ALL {
            assert_eq!(bar_start(1) % size.ticks(), 0, "{}", size.name());
            let line = 5 * size.ticks();
            assert_eq!(size.before(line - 1), line - size.ticks());
            assert_eq!(size.before(line), line);
            assert_eq!(size.before(line + 1), line);
            let half = size.ticks() / 2;
            assert_eq!(size.nearest(line), line);
            assert_eq!(size.nearest(line + half - 1), line);
            assert_eq!(size.nearest(line + half), line + size.ticks());
            // Something dragged past the start is briefly before it.
            assert_eq!(size.before(-1), -size.ticks());
            assert_eq!(size.nearest(-half), 0);
        }
    }

    #[test]
    fn sizes_have_the_right_names_and_lengths() {
        let sizes = GridSize::ALL.map(|size| (size.name(), size.ticks()));
        let expected = [
            ("1 bar", 322_560),
            ("1/2", 161_280),
            ("1/4", 80_640),
            ("1/8", 40_320),
            ("1/16", 20_160),
            ("1/32", 10_080),
            ("1/4 triplet", 53_760),
            ("1/8 triplet", 26_880),
            ("1/16 triplet", 13_440),
        ];
        assert_eq!(sizes, expected);
        assert_eq!(GridSize::default().name(), "1/16");
    }
}
