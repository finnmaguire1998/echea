//! The grid that notes and clips line up with.

use crate::{TICKS_PER_BAR, TICKS_PER_QUARTER};

/// How far apart the lines of the grid are. Triplets fit three in the time of two. A dotted
/// size is one and a half times its plain one, and its lines start again at each bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridSize {
    Bar,
    Half,
    Quarter,
    Eighth,
    #[default]
    Sixteenth,
    ThirtySecond,
    SixtyFourth,
    QuarterTriplet,
    EighthTriplet,
    SixteenthTriplet,
    QuarterDotted,
    EighthDotted,
    SixteenthDotted,
    /// Five to a beat, which is a quarter note.
    Five,
    /// Seven to a beat.
    Seven,
}

impl GridSize {
    /// Every size, in the order to choose from.
    pub const ALL: [Self; 15] = [
        Self::Bar,
        Self::Half,
        Self::Quarter,
        Self::Eighth,
        Self::Sixteenth,
        Self::ThirtySecond,
        Self::SixtyFourth,
        Self::QuarterTriplet,
        Self::EighthTriplet,
        Self::SixteenthTriplet,
        Self::QuarterDotted,
        Self::EighthDotted,
        Self::SixteenthDotted,
        Self::Five,
        Self::Seven,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bar => "1 bar",
            Self::Half => "1/2",
            Self::Quarter => "1/4",
            Self::Eighth => "1/8",
            Self::Sixteenth => "1/16",
            Self::ThirtySecond => "1/32",
            Self::SixtyFourth => "1/64",
            Self::QuarterTriplet => "1/4 triplet",
            Self::EighthTriplet => "1/8 triplet",
            Self::SixteenthTriplet => "1/16 triplet",
            Self::QuarterDotted => "1/4 dotted",
            Self::EighthDotted => "1/8 dotted",
            Self::SixteenthDotted => "1/16 dotted",
            Self::Five => "5 to a beat",
            Self::Seven => "7 to a beat",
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
            Self::SixtyFourth => TICKS_PER_QUARTER / 16,
            Self::QuarterDotted => 3 * TICKS_PER_QUARTER / 2,
            Self::EighthDotted => 3 * TICKS_PER_QUARTER / 4,
            Self::SixteenthDotted => 3 * TICKS_PER_QUARTER / 8,
            Self::Five => TICKS_PER_QUARTER / 5,
            Self::Seven => TICKS_PER_QUARTER / 7,
        }
    }

    /// How many lines each bar has, counting the one that it starts with. The last step of a
    /// bar of a dotted size is shorter than the others.
    fn per_bar(self) -> i64 {
        (TICKS_PER_BAR + self.ticks() - 1) / self.ticks()
    }

    /// The number of the line at or before a tick, counting from the start of the song.
    pub fn index(self, tick: i64) -> i64 {
        let bar = tick.div_euclid(TICKS_PER_BAR);
        bar * self.per_bar() + tick.rem_euclid(TICKS_PER_BAR) / self.ticks()
    }

    /// Where the line with this number is.
    pub fn line(self, index: i64) -> i64 {
        let per_bar = self.per_bar();
        index.div_euclid(per_bar) * TICKS_PER_BAR + index.rem_euclid(per_bar) * self.ticks()
    }

    /// The line at or before a tick.
    pub fn before(self, tick: i64) -> i64 {
        self.line(self.index(tick))
    }

    /// The first line after a tick.
    pub fn after(self, tick: i64) -> i64 {
        self.line(self.index(tick) + 1)
    }

    /// The first line at or after a tick.
    pub fn at_or_after(self, tick: i64) -> i64 {
        self.after(tick - 1)
    }

    /// The nearest line. Exactly between two, the later one.
    pub fn nearest(self, tick: i64) -> i64 {
        let (before, after) = (self.before(tick), self.after(tick));
        if tick - before < after - tick {
            before
        } else {
            after
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TICKS_PER_QUARTER, bar_start};

    const DOTTED: [GridSize; 3] = [
        GridSize::QuarterDotted,
        GridSize::EighthDotted,
        GridSize::SixteenthDotted,
    ];

    #[test]
    fn every_size_but_the_dotted_ones_fits_a_bar_exactly() {
        for size in GridSize::ALL
            .into_iter()
            .filter(|size| !DOTTED.contains(size))
        {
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
    fn dotted_lines_start_again_at_each_bar() {
        let size = GridSize::QuarterDotted;
        let (step, bar) = (size.ticks(), TICKS_PER_BAR);
        let lines = [0, step, 2 * step, bar, bar + step, bar + 2 * step, 2 * bar];
        for (index, line) in (0..).zip(lines) {
            assert_eq!(size.line(index), line);
            assert_eq!(size.index(line), index);
            assert_eq!(size.before(line), line);
            assert_eq!(size.at_or_after(line), line);
        }
        for pair in lines.windows(2) {
            assert_eq!(size.before(pair[1] - 1), pair[0]);
            assert_eq!(size.after(pair[0]), pair[1]);
            assert_eq!(size.at_or_after(pair[0] + 1), pair[1]);
        }
        // The step before the bar line is shorter.
        assert_eq!(size.nearest(2 * step + (bar - 2 * step) / 2 - 1), 2 * step);
        assert_eq!(size.nearest(2 * step + (bar - 2 * step) / 2), bar);
        assert_eq!(size.before(-1), -bar + 2 * step);
    }

    #[test]
    fn new_sizes_are_whole_numbers_of_ticks() {
        assert_eq!(GridSize::SixtyFourth.ticks() * 16, TICKS_PER_QUARTER);
        assert_eq!(GridSize::Five.ticks() * 5, TICKS_PER_QUARTER);
        assert_eq!(GridSize::Seven.ticks() * 7, TICKS_PER_QUARTER);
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
            ("1/64", 5_040),
            ("1/4 triplet", 53_760),
            ("1/8 triplet", 26_880),
            ("1/16 triplet", 13_440),
            ("1/4 dotted", 120_960),
            ("1/8 dotted", 60_480),
            ("1/16 dotted", 30_240),
            ("5 to a beat", 16_128),
            ("7 to a beat", 11_520),
        ];
        assert_eq!(sizes, expected);
        assert_eq!(GridSize::default().name(), "1/16");
    }
}
