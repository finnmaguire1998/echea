//! Where the swing of the song puts a step that a device makes by itself.

use fq_engine::device::DeviceEvent;

/// The swing of [`DeviceEvent::Swing`]. All places are in quarter notes from the start of the
/// song. Real-time safe.
///
/// The steps go in pairs. The pairs never move, but the middle of each is heard late. Both halves
/// of a pair stretch or shrink evenly with it, so nothing ever passes anything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Swing {
    /// In ticks, above 0.
    step: i64,
    /// In ticks, from 0, which is straight, to half a step.
    late: i64,
    ticks_per_quarter: i64,
}

/// No song has more ticks than this in a step or a quarter note. It keeps the sums small.
const MOST_TICKS: i64 = 1 << 24;

impl Swing {
    pub const STRAIGHT: Self = Self {
        step: 1,
        late: 0,
        ticks_per_quarter: 4,
    };

    /// `None` if the event is another one, or makes no sense.
    pub fn of(event: DeviceEvent) -> Option<Self> {
        let DeviceEvent::Swing {
            step,
            late,
            ticks_per_quarter,
        } = event
        else {
            return None;
        };
        let sensible = |ticks| (1..=MOST_TICKS).contains(&ticks);
        (sensible(step) && sensible(ticks_per_quarter)).then(|| Self {
            step,
            late: late.clamp(0, step / 2),
            ticks_per_quarter,
        })
    }

    pub fn is_straight(&self) -> bool {
        self.late == 0
    }

    /// Where something written here is heard. Without swing, this is exactly the same place.
    /// With it, both are whole ticks, rounded as written notes are.
    pub fn heard(&self, place: f64) -> f64 {
        self.moved(place, self.step, self.step + self.late)
    }

    /// Where to write something so that it is heard here. The opposite of `heard`, to within a
    /// tick.
    pub fn written(&self, place: f64) -> f64 {
        self.moved(place, self.step + self.late, self.step)
    }

    /// Stretches both halves of a pair so that its middle goes from one place to another.
    fn moved(&self, place: f64, from: i64, to: i64) -> f64 {
        if self.is_straight() {
            return place;
        }
        let per_quarter = self.ticks_per_quarter as f64;
        // Saturates far past the end of any song.
        let tick = ((place * per_quarter).round() as i64).clamp(0, i64::MAX / 2);
        let pair = 2 * self.step;
        let into = tick % pair;
        let nearest = |number: i64, by: i64| (2 * number + by) / (2 * by);
        let moved = if into <= from {
            nearest(into * to, from)
        } else {
            to + nearest((into - from) * (pair - to), pair - from)
        };
        (tick - into + moved) as f64 / per_quarter
    }
}
