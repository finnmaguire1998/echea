//! Where the swing of the song puts a step that a device makes by itself.

use fq_engine::device::DeviceEvent;

/// The swing of [`DeviceEvent::Swing`]. All places are in quarter notes from the start of the
/// song. Real-time safe.
///
/// The steps go in pairs. The pairs never move, but the middle of each is heard late. Both halves
/// of a pair stretch or shrink evenly with it, so nothing ever passes anything else.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Swing {
    /// Above 0.
    step: f64,
    /// From 0, which is straight, to half a step.
    late: f64,
}

impl Swing {
    pub const STRAIGHT: Self = Self {
        step: 0.25,
        late: 0.0,
    };

    /// `None` if the event is another one, or makes no sense.
    pub fn of(event: DeviceEvent) -> Option<Self> {
        let DeviceEvent::Swing { step, late } = event else {
            return None;
        };
        (step.is_finite() && step > 0.0 && late.is_finite()).then(|| Self {
            step,
            late: late.clamp(0.0, step / 2.0),
        })
    }

    pub fn is_straight(&self) -> bool {
        self.late == 0.0
    }

    /// Where something written here is heard. Without swing, this is exactly the same place.
    pub fn heard(&self, place: f64) -> f64 {
        self.moved(place, self.step, self.step + self.late)
    }

    /// Where to write something so that it is heard here. The opposite of `heard`.
    pub fn written(&self, place: f64) -> f64 {
        self.moved(place, self.step + self.late, self.step)
    }

    /// Stretches both halves of a pair so that its middle goes from one place to another.
    fn moved(&self, place: f64, from: f64, to: f64) -> f64 {
        if self.is_straight() {
            return place;
        }
        let pair = 2.0 * self.step;
        let start = (place / pair).floor() * pair;
        let into = place - start;
        start
            + if into <= from {
                into * to / from
            } else {
                to + (into - from) * (pair - to) / (pair - from)
            }
    }
}
