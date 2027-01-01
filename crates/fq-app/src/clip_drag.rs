//! Where a clip, or the loop, lands after being moved. All in ticks. It knows nothing about the
//! screen.

use fq_model::{ClipTimes, Song};
use fq_time::grid::GridSize;

/// What of a stretch of time is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Start,
    End,
    Body,
}

/// Where a stretch of time is after one part of it moved this far. What moved lands on a line of
/// the grid unless `free`, and the stretch is never shorter than a sixteenth, nor outside the
/// song.
pub fn moved(
    part: Part,
    (start, length): (i64, i64),
    by: i64,
    grid: GridSize,
    free: bool,
) -> (i64, i64) {
    let shortest = ClipTimes::SHORTEST;
    let end = start + length;
    let land = |at: i64| {
        let at = at.clamp(0, Song::LONGEST);
        if free { at } else { grid.nearest(at) }
    };
    match part {
        Part::Body => {
            let start = land(start.saturating_add(by));
            (start.clamp(0, Song::LONGEST - length), length)
        }
        Part::Start => {
            let last = end - shortest;
            let last = if free { last } else { grid.before(last) };
            let start = land(start.saturating_add(by)).clamp(0, last.max(0));
            (start, end - start)
        }
        Part::End => {
            let first = start + shortest;
            let first = if free {
                first
            } else {
                grid.before(first - 1) + grid.ticks()
            };
            let end = land(end.saturating_add(by)).max(first).min(Song::LONGEST);
            (start, end - start)
        }
    }
}

/// A clip after one part of it was dragged this far. Its edges move, but not what is between
/// them. Past the end of its content, it repeats. `by` of 0 leaves it where it is, even if it is
/// off the grid.
pub fn dragged(old: ClipTimes, part: Part, by: i64, grid: GridSize, free: bool) -> ClipTimes {
    if by == 0 {
        return old;
    }
    let (start, length) = moved(part, (old.start, old.length), by, grid, free);
    match part {
        Part::Body => ClipTimes { start, ..old },
        _ => old.with_edges(start, start + length).unwrap_or(old),
    }
}

/// A new clip between two places, in either order. It plays once, and is at least one line of the
/// grid long.
pub fn drawn(from: i64, to: i64, grid: GridSize, free: bool) -> ClipTimes {
    let [from, to] = [from, to].map(|at| at.clamp(0, Song::LONGEST));
    let (low, high) = (from.min(to), from.max(to));
    let (start, end) = if free {
        let start = low.min(Song::LONGEST - ClipTimes::SHORTEST);
        (start, high.max(start + ClipTimes::SHORTEST))
    } else {
        let start = grid.before(low.min(Song::LONGEST - 1));
        let end = grid.before(high - 1) + grid.ticks();
        (start, end.max(start + grid.ticks()).min(Song::LONGEST))
    };
    let start = start.min(end - ClipTimes::SHORTEST);
    ClipTimes::new(start, end - start)
}

/// The line of the grid before or after a place, inside the song.
pub fn next_line(at: i64, later: bool, grid: GridSize) -> i64 {
    let line = if later {
        grid.before(at) + grid.ticks()
    } else {
        grid.before(at - 1)
    };
    line.clamp(0, Song::LONGEST)
}

/// A clip moved to the next line of the grid.
pub fn nudged(old: ClipTimes, later: bool, grid: GridSize) -> ClipTimes {
    let start = next_line(old.start, later, grid).min(Song::LONGEST - old.length);
    ClipTimes { start, ..old }
}

/// A clip with its end moved to the next line of the grid. `None` if it cannot move there.
pub fn resized(old: ClipTimes, later: bool, grid: GridSize) -> Option<ClipTimes> {
    let end = next_line(old.end(), later, grid);
    old.with_edges(old.start, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

    const STEP: i64 = TICKS_PER_SIXTEENTH;
    const BAR: GridSize = GridSize::Bar;

    fn bars(start: i64, end: i64) -> ClipTimes {
        ClipTimes::new(bar_start(start), bar_start(end - start))
    }

    #[test]
    fn a_body_lands_on_the_grid_and_stays_in_the_song() {
        let old = bars(2, 4);
        let to = |by| dragged(old, Part::Body, by, BAR, false);
        assert_eq!(to(bar_start(1) + 5), bars(3, 5));
        assert_eq!(to(-bar_start(9)), bars(0, 2));
        assert_eq!(to(i64::MAX), bars(998, 1_000));
        assert_eq!(
            dragged(old, Part::Body, 7, BAR, true).start,
            bar_start(2) + 7
        );
    }

    #[test]
    fn a_clip_that_did_not_move_stays_off_the_grid() {
        let old = ClipTimes::new(7, bar_start(1));
        assert_eq!(dragged(old, Part::Body, 0, BAR, false), old);
    }

    #[test]
    fn the_right_edge_past_the_content_repeats_it() {
        let old = bars(0, 2);
        let new = dragged(old, Part::End, bar_start(4), BAR, false);
        assert_eq!((new.length, new.loop_length), (bar_start(6), bar_start(2)));
        assert_eq!(new.passes().count(), 3);
    }

    #[test]
    fn the_left_edge_leaves_the_content_where_it_is() {
        let old = bars(2, 4);
        let trimmed = dragged(old, Part::Start, bar_start(1), BAR, false);
        assert_eq!(
            (trimmed.start, trimmed.offset),
            (bar_start(3), bar_start(1))
        );
        let extended = dragged(old, Part::Start, -bar_start(1), BAR, false);
        assert_eq!(
            (extended.start, extended.offset),
            (bar_start(1), bar_start(1))
        );
        assert_eq!(extended.content_at(bar_start(2)), Some(0));
    }

    #[test]
    fn edges_that_pass_each_other_leave_one_grid_line() {
        let old = bars(2, 4);
        assert_eq!(
            dragged(old, Part::End, -bar_start(9), BAR, false).length,
            bar_start(1)
        );
        assert_eq!(
            dragged(old, Part::Start, bar_start(9), BAR, false).start,
            bar_start(3)
        );
        assert_eq!(
            dragged(old, Part::End, -bar_start(9), BAR, true).length,
            STEP
        );
        assert_eq!(
            dragged(old, Part::Start, bar_start(9), BAR, true).length,
            STEP
        );
    }

    #[test]
    fn a_drawn_clip_is_at_least_one_grid_line() {
        let bar = bar_start(1);
        assert_eq!(drawn(bar + 5, bar + 9, BAR, false), bars(1, 2));
        assert_eq!(drawn(bar_start(3) - 5, bar + 9, BAR, false), bars(1, 3));
        assert_eq!(drawn(bar, bar, BAR, false), bars(1, 2));
        assert_eq!(drawn(50, 40, BAR, true), ClipTimes::new(40, STEP));
        assert_eq!(drawn(-9, -1, BAR, false), bars(0, 1));
        let end = drawn(Song::LONGEST, Song::LONGEST + 9, BAR, false);
        assert_eq!(end.end(), Song::LONGEST);
        assert!(end.length >= STEP);
        assert_eq!(
            drawn(Song::LONGEST, Song::LONGEST, BAR, true).end(),
            Song::LONGEST
        );
    }

    #[test]
    fn keys_move_by_one_grid_line() {
        let old = ClipTimes::new(bar_start(1) + 5, bar_start(1));
        assert_eq!(nudged(old, true, BAR).start, bar_start(2));
        assert_eq!(nudged(old, false, BAR).start, bar_start(1));
        assert_eq!(nudged(bars(0, 1), false, BAR), bars(0, 1));
        assert_eq!(nudged(bars(999, 1_000), true, BAR), bars(999, 1_000));
        assert_eq!(
            resized(bars(0, 2), true, BAR).map(|t| t.length),
            Some(bar_start(3))
        );
        assert_eq!(
            resized(bars(0, 2), false, BAR).map(|t| t.length),
            Some(bar_start(1))
        );
        assert_eq!(resized(bars(0, 1), false, BAR), None);
    }
}
