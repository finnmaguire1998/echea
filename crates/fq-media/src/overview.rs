//! Where a long sound is loud and where it is quiet, for drawing it.

use std::ops::Range;

use crate::{LongAudio, Samples};

/// How many samples of the sound one step of the finest level covers.
const FINE: usize = 256;
/// How many steps of a level the next one puts together.
const TOGETHER: usize = 16;

/// The lowest and the highest sample in each short stretch of a sound, on both sides together.
///
/// It takes less than 1 MB for 10 minutes, and finding what one pixel shows never looks at more
/// than a few hundred numbers, however much of the sound is in view.
#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    frames: usize,
    /// Each has one step for every [`TOGETHER`] of the one before. The first has one for every
    /// [`FINE`] samples.
    levels: Vec<Vec<Edges>>,
}

/// The lowest and the highest sample of a stretch. 32,767 is full level.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Edges {
    low: i16,
    high: i16,
}

impl Edges {
    fn of(decimals: (f32, f32)) -> Self {
        // The cast stops at the ends. Rounding away from the middle keeps quiet sounds in sight.
        let (low, high) = decimals;
        Self {
            low: (low * 32_767.0).floor() as i16,
            high: (high * 32_767.0).ceil() as i16,
        }
    }

    fn and(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }
}

impl Overview {
    pub fn new(sound: &LongAudio) -> Self {
        let mut first = steps(&sound.left);
        if let Some(right) = &sound.right {
            for (edges, other) in first.iter_mut().zip(steps(right)) {
                *edges = edges.and(other);
            }
        }
        let mut levels = vec![first];
        while let Some(last) = levels.last().filter(|last| last.len() > TOGETHER) {
            let together = last.chunks(TOGETHER);
            let next = together.filter_map(|steps| steps.iter().copied().reduce(Edges::and));
            levels.push(next.collect());
        }
        Self {
            frames: sound.left.len(),
            levels,
        }
    }

    /// How many samples the sound has.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The lowest and the highest sample in this part of the sound, where 1 is full level. It
    /// may count up to 255 samples more on each side. `None` if the sound has nothing there.
    pub fn edges(&self, part: Range<usize>) -> Option<(f32, f32)> {
        let end = part.end.min(self.frames);
        if part.start >= end {
            return None;
        }
        let (mut from, mut to) = (part.start / FINE, end.div_ceil(FINE));
        let mut all: Option<Edges> = None;
        let mut add = |steps: Option<&[Edges]>| {
            for edges in steps.unwrap_or_default() {
                all = Some(all.map_or(*edges, |all| all.and(*edges)));
            }
        };
        for (i, level) in self.levels.iter().enumerate() {
            let (up, down) = (from.next_multiple_of(TOGETHER), to / TOGETHER * TOGETHER);
            if i + 1 == self.levels.len() || up >= down {
                add(level.get(from..to));
                break;
            }
            // Only what the next level cannot tell, which is less than a step of it at each end.
            add(level.get(from..up));
            add(level.get(down..to));
            (from, to) = (up / TOGETHER, down / TOGETHER);
        }
        all.map(|edges| {
            let level = |edge: i16| (f32::from(edge) / 32_767.0).max(-1.0);
            (level(edges.low), level(edges.high))
        })
    }
}

fn steps(samples: &Samples) -> Vec<Edges> {
    match samples {
        Samples::Whole(samples) => find(samples, |sample| f32::from(*sample) / 32_768.0),
        Samples::Decimal(samples) => find(samples, |sample| *sample),
    }
}

fn find<S>(samples: &[S], decimal: impl Fn(&S) -> f32) -> Vec<Edges> {
    let edges = |step: &[S]| {
        let start = (f32::INFINITY, f32::NEG_INFINITY);
        let all = step.iter().map(&decimal);
        Edges::of(all.fold(start, |(low, high), s| (low.min(s), high.max(s))))
    };
    samples.chunks(FINE).map(edges).collect()
}
