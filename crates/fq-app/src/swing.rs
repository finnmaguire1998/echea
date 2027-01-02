//! The swings that the app offers, and what they are called.

use fq_model::Swing;
use fq_time::grid::GridSize;

/// How late every second step is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Amount {
    Light,
    Medium,
    Strong,
    /// The first step of each pair lasts twice as long as the second.
    Triplet,
}

impl Amount {
    const ALL: [Self; 4] = [Self::Light, Self::Medium, Self::Strong, Self::Triplet];

    fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Medium => "medium",
            Self::Strong => "strong",
            Self::Triplet => "triplet",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Straight,
    Sixteenth(Amount),
    Eighth(Amount),
}

impl Choice {
    /// In the order to choose from.
    pub fn all() -> impl Iterator<Item = Self> {
        let sixteenths = Amount::ALL.map(Self::Sixteenth);
        let eighths = Amount::ALL.map(Self::Eighth);
        [Self::Straight]
            .into_iter()
            .chain(sixteenths)
            .chain(eighths)
    }

    pub fn swing(self) -> Swing {
        let (grid, late) = match self {
            Self::Straight => return Swing::STRAIGHT,
            Self::Sixteenth(Amount::Light) => (GridSize::Sixteenth, 1_613),
            Self::Sixteenth(Amount::Medium) => (GridSize::Sixteenth, 3_226),
            Self::Sixteenth(Amount::Strong) => (GridSize::Sixteenth, 4_838),
            Self::Sixteenth(Amount::Triplet) => (GridSize::Sixteenth, 6_720),
            Self::Eighth(Amount::Light) => (GridSize::Eighth, 3_226),
            Self::Eighth(Amount::Medium) => (GridSize::Eighth, 6_451),
            Self::Eighth(Amount::Strong) => (GridSize::Eighth, 9_677),
            Self::Eighth(Amount::Triplet) => (GridSize::Eighth, 13_440),
        };
        Swing { grid, late }
    }

    /// Whether a song with this swing has chosen it.
    pub fn is(self, swing: Swing) -> bool {
        // Nothing is late on either grid then.
        self.swing() == swing || (self == Self::Straight && swing.late == 0)
    }

    /// As in the menu.
    pub fn name(self) -> String {
        match self {
            Self::Straight => "Straight".into(),
            Self::Sixteenth(amount) => format!("1/16 {}", amount.name()),
            Self::Eighth(amount) => format!("1/8 {}", amount.name()),
        }
    }

    /// Whether it is the first of a group in the menu.
    pub fn starts_group(self) -> bool {
        matches!(
            self,
            Self::Straight | Self::Sixteenth(Amount::Light) | Self::Eighth(Amount::Light)
        )
    }

    /// The end of its permanent id.
    pub fn id(self) -> String {
        match self {
            Self::Straight => "straight".into(),
            Self::Sixteenth(amount) => format!("16_{}", amount.name()),
            Self::Eighth(amount) => format!("8_{}", amount.name()),
        }
    }

    /// What to say once it is chosen.
    pub fn message(self) -> String {
        match self {
            Self::Straight => "The song now plays straight.".into(),
            _ => format!("Swing: {}. Your notes are not changed.", self.name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_amount_splits_a_pair_as_it_should() {
        // How much of a pair the first step takes, in percent.
        let split = |swing: Swing| {
            let step = swing.grid.ticks();
            100.0 * (step + swing.late) as f64 / (2 * step) as f64
        };
        for amounts in [Choice::Sixteenth, Choice::Eighth] {
            let of = |amount| split(amounts(amount).swing());
            for (amount, expected) in [
                (Amount::Light, 54.0),
                (Amount::Medium, 58.0),
                (Amount::Strong, 62.0),
            ] {
                assert!((of(amount) - expected).abs() < 0.01, "{}", of(amount));
            }
            let Swing { grid, late } = amounts(Amount::Triplet).swing();
            assert_eq!(3 * late, grid.ticks(), "exactly two thirds");
        }
        assert_eq!(split(Choice::Straight.swing()), 50.0);
    }

    #[test]
    fn every_song_has_chosen_at_most_one() {
        let chosen = |swing| -> Vec<_> { Choice::all().filter(|c| c.is(swing)).collect() };
        for choice in Choice::all() {
            assert_eq!(chosen(choice.swing()), [choice]);
        }
        let with = |grid, late| chosen(Swing { grid, late });
        assert_eq!(with(GridSize::Eighth, 0), [Choice::Straight]);
        assert_eq!(with(GridSize::Sixteenth, 1_000), []);
    }
}
