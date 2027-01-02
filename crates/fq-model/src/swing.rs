//! Swing: every second step of a song sounds a little late, so that a straight beat rolls.
//!
//! The notes stay where they are written. What is heard is worked out from them each time, so
//! that the swing can be changed, or taken off, at any time.

use fq_time::grid::GridSize;

use crate::{Command, EditError, Song, TrackId};

/// Every second step of the grid sounds late. Counted from the start of the song.
///
/// The steps go in pairs. The pairs never move, but the middle of each does. Everything in the
/// first half of a pair stretches evenly to fill it, and the second half shrinks evenly. So
/// nothing ever passes anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swing {
    /// `Eighth` or `Sixteenth`.
    pub grid: GridSize,
    /// How late, in ticks: from 0, which is straight, to half a step.
    pub late: i64,
}

impl Swing {
    pub const STRAIGHT: Self = Self {
        grid: GridSize::Sixteenth,
        late: 0,
    };

    /// Where something written at this tick is heard.
    pub fn heard(&self, tick: i64) -> i64 {
        let (step, middle) = (self.grid.ticks(), self.middle());
        self.moved(tick, step, middle)
    }

    /// Where to write something so that it is heard at this tick. The opposite of `heard`, to
    /// within one tick.
    pub fn written(&self, tick: i64) -> i64 {
        let (step, middle) = (self.grid.ticks(), self.middle());
        self.moved(tick, middle, step)
    }

    /// Where the middle of a pair is heard, from the start of the pair.
    fn middle(&self) -> i64 {
        self.grid.ticks() + self.late
    }

    /// Stretches both halves of a pair so that its middle goes from one place to another.
    fn moved(&self, tick: i64, from: i64, to: i64) -> i64 {
        let pair = 2 * self.grid.ticks();
        let into = tick.rem_euclid(pair);
        let start = tick - into;
        start
            + if into <= from {
                nearest(into * to, from)
            } else {
                to + nearest((into - from) * (pair - to), pair - from)
            }
    }

    /// Whether a song or a track can have this.
    pub fn is_allowed(self) -> bool {
        self.check().is_ok()
    }

    pub(crate) fn check(self) -> Result<(), EditError> {
        let is_grid = [GridSize::Eighth, GridSize::Sixteenth].contains(&self.grid);
        if is_grid && (0..=self.grid.ticks() / 2).contains(&self.late) {
            Ok(())
        } else {
            Err(EditError::BadSwing)
        }
    }
}

/// Divides to the nearest whole number. Neither may be negative.
fn nearest(number: i64, by: i64) -> i64 {
    (2 * number + by) / (2 * by)
}

impl Song {
    pub fn swing(&self) -> Swing {
        self.swing
    }

    /// How the notes of this track are heard: its own swing, or else the song's.
    pub fn swing_of(&self, track: TrackId) -> Swing {
        let own = self.track(track).and_then(|track| track.swing);
        own.unwrap_or(self.swing)
    }

    /// Every swing that some track of the song is heard with.
    pub fn swings(&self) -> impl Iterator<Item = Swing> + '_ {
        let tracks = self.tracks.iter();
        tracks.map(|(_, track)| track.swing.unwrap_or(self.swing))
    }

    /// See [`Command::SetTrackSwing`].
    pub(crate) fn set_track_swing(
        &mut self,
        id: TrackId,
        swing: Option<Swing>,
    ) -> Result<Command, EditError> {
        swing.map_or(Ok(()), Swing::check)?;
        let place = self.index_of(id)?;
        let old = std::mem::replace(&mut self.tracks[place].1.swing, swing);
        Ok(Command::SetTrackSwing(id, old))
    }

    /// See [`Command::SetSwing`].
    pub(crate) fn set_swing(&mut self, swing: Swing) -> Result<Command, EditError> {
        swing.check()?;
        Ok(Command::SetSwing(std::mem::replace(&mut self.swing, swing)))
    }
}

#[cfg(test)]
mod tests {
    use fq_time::bar_start;

    use super::*;
    use crate::History;
    use crate::tests::random_numbers;

    /// Every amount that the app offers.
    const AMOUNTS: [(GridSize, i64); 10] = [
        (GridSize::Sixteenth, 0),
        (GridSize::Sixteenth, 1_613),
        (GridSize::Sixteenth, 3_226),
        (GridSize::Sixteenth, 4_838),
        (GridSize::Sixteenth, 6_720),
        (GridSize::Eighth, 0),
        (GridSize::Eighth, 3_226),
        (GridSize::Eighth, 6_451),
        (GridSize::Eighth, 9_677),
        (GridSize::Eighth, 13_440),
    ];

    #[test]
    fn a_track_can_have_a_swing_of_its_own() {
        let mut song = Song::default();
        let id = song.tracks().next().unwrap().0;
        let medium = Swing {
            grid: GridSize::Sixteenth,
            late: 3_226,
        };
        let strong = Swing {
            grid: GridSize::Sixteenth,
            late: 4_838,
        };
        song.apply(Command::SetSwing(medium)).unwrap();
        assert_eq!(song.track(id).unwrap().swing(), None);
        assert_eq!(song.swing_of(id), medium);
        for own in [Some(Swing::STRAIGHT), Some(strong)] {
            song.apply(Command::SetTrackSwing(id, own)).unwrap();
            assert_eq!(song.swing_of(id), own.unwrap());
        }
        // The song's swing changes the others only.
        song.apply(Command::SetSwing(Swing::STRAIGHT)).unwrap();
        assert_eq!(song.swing_of(id), strong);
        let copy = song.copy_track(id, "Copy".into()).unwrap();
        song.apply(copy).unwrap();
        let swings: Vec<_> = song.tracks().map(|(_, track)| track.swing()).collect();
        assert_eq!(swings, [Some(strong), Some(strong)]);

        let mut history = History::new(song.clone());
        history.apply(Command::SetTrackSwing(id, None)).unwrap();
        history.end_step();
        history.apply(Command::SetTrackSwing(id, None)).unwrap();
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song().swing_of(id), strong);
        assert!(!history.undo(), "one step, and none for no change");

        let bad = Swing {
            grid: GridSize::Quarter,
            late: 0,
        };
        let refused = song.apply(Command::SetTrackSwing(id, Some(bad)));
        assert_eq!(refused, Err(EditError::BadSwing));
    }

    #[test]
    fn triplet_swing_is_exact() {
        let step = GridSize::Sixteenth.ticks();
        let swing = Swing {
            grid: GridSize::Sixteenth,
            late: step / 3,
        };
        let heard = [0, step / 2, step, 2 * step, 3 * step].map(|tick| swing.heard(tick));
        // The second step is on the last line of a 1/8 triplet, 26,880 ticks in.
        assert_eq!(heard, [0, 13_440, 26_880, 40_320, 67_200]);
        assert_eq!(swing.written(26_880), step);

        let step = GridSize::Eighth.ticks();
        let swing = Swing {
            grid: GridSize::Eighth,
            late: step / 3,
        };
        let heard = [0, step, 2 * step, 3 * step].map(|tick| swing.heard(tick));
        let third = GridSize::EighthTriplet.ticks();
        assert_eq!(heard, [0, 2 * third, 3 * third, 5 * third]);
        assert_eq!(swing.written(2 * third), step);
    }

    #[test]
    fn nothing_passes_anything_else_and_written_is_the_opposite() {
        let mut below = random_numbers(0x9E37_79B9_7F4A_7C15);
        let most = [GridSize::Sixteenth, GridSize::Eighth].map(|grid| (grid, grid.ticks() / 2));
        for (grid, late) in AMOUNTS.into_iter().chain(most) {
            let swing = Swing { grid, late };
            assert_eq!(swing.check(), Ok(()));
            let mut ticks: Vec<_> = (0..100_000)
                .map(|_| below(Song::LONGEST as u64) as i64)
                .collect();
            // Many close together too.
            ticks.extend(0..2 * grid.ticks() + 2);
            ticks.sort_unstable();
            let mut last = (0, 0);
            for tick in ticks {
                let (heard, written) = (swing.heard(tick), swing.written(tick));
                assert!(heard >= last.0 && written >= last.1, "{swing:?} {tick}");
                last = (heard, written);
                let there_and_back = swing.heard(written);
                assert!((there_and_back - tick).abs() <= 1, "{swing:?} {tick}");
                assert!((0..=late).contains(&(heard - tick)), "{swing:?} {tick}");
                if late == 0 {
                    assert_eq!((heard, written), (tick, tick));
                }
            }
            for bar in 0..1_000 {
                let line = bar_start(bar);
                assert_eq!((swing.heard(line), swing.written(line)), (line, line));
            }
            // The middle of a pair is as late as it says.
            assert_eq!(swing.heard(3 * grid.ticks()), 3 * grid.ticks() + late);
        }
    }

    #[test]
    fn another_grid_or_amount_is_refused() {
        let mut song = Song::default();
        for grid in GridSize::ALL {
            let half = grid.ticks() / 2;
            let is_good = [GridSize::Eighth, GridSize::Sixteenth].contains(&grid);
            for late in [-1, half + 1, i64::MIN, i64::MAX] {
                let set = Command::SetSwing(Swing { grid, late });
                assert_eq!(song.apply(set), Err(EditError::BadSwing), "{grid:?} {late}");
            }
            for late in [0, 1, half] {
                let mut song = Song::default();
                let made = song.apply(Command::SetSwing(Swing { grid, late }));
                assert_eq!(made.is_ok(), is_good, "{grid:?} {late}");
                assert_eq!(song.swing() == Swing { grid, late }, made.is_ok());
            }
        }
        assert_eq!(song.swing(), Swing::STRAIGHT);
        assert_eq!(song, Song::default());
    }

    #[test]
    fn it_is_undone_in_one_step_and_says_so_when_nothing_changes() {
        let mut history = History::new(Song::default());
        let set = |late| {
            let grid = GridSize::Sixteenth;
            Command::SetSwing(Swing { grid, late })
        };
        history.apply(set(6_720)).unwrap();
        history.end_step();
        assert_ne!(*history.song(), Song::default());
        // The same again is no step of its own.
        history.apply(set(6_720)).unwrap();
        history.end_step();
        history.undo();
        assert_eq!(*history.song(), Song::default());
        assert!(!history.can_undo());
        history.redo();
        assert_eq!(history.song().swing().late, 6_720);
        // Several within a step leave only one to take back.
        history.apply(set(1)).unwrap();
        history.apply(set(2)).unwrap();
        history.end_step();
        history.undo();
        assert_eq!(history.song().swing().late, 6_720);
    }
}
