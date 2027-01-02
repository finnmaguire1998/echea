//! The last two minutes of an armed track, in memory only.

use std::ops::Range;

/// Holds the latest frames, each under its place. See
/// [`fq_engine::record`](fq_engine::record#two-ways-to-count).
pub(super) struct History {
    /// Made once, so that it never holds more than it should.
    samples: Box<[f32]>,
    channels: usize,
    held: Range<i64>,
}

impl History {
    pub(super) fn new(frames: usize, channels: usize) -> Self {
        Self {
            samples: vec![0.0; frames.max(1) * channels].into(),
            channels,
            held: 0..0,
        }
    }

    pub(super) fn held(&self) -> Range<i64> {
        self.held.clone()
    }

    pub(super) fn most(&self) -> usize {
        self.samples.len() / self.channels
    }

    /// Overwrites everything with silence. The next frame has this place.
    pub(super) fn forget(&mut self, place: i64) {
        self.samples.fill(0.0);
        self.held = place..place;
    }

    /// Adds sound whose channels take turns. The oldest makes room for it.
    pub(super) fn add(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            self.add_frame(|side| frame[side]);
        }
    }

    pub(super) fn add_silence(&mut self, frames: usize) {
        for _ in 0..frames {
            self.add_frame(|_| 0.0);
        }
    }

    fn add_frame(&mut self, sample: impl Fn(usize) -> f32) {
        let at = self.index(self.held.end);
        for side in 0..self.channels {
            self.samples[at + side] = sample(side);
        }
        self.held.end += 1;
        let first = self.held.end - self.most() as i64;
        self.held.start = self.held.start.max(first);
    }

    fn index(&self, place: i64) -> usize {
        place.rem_euclid(self.most() as i64) as usize * self.channels
    }

    /// Adds these frames to `samples`, or silence for those that are not held.
    pub(super) fn read(&self, frames: Range<i64>, samples: &mut Vec<f32>) {
        for place in frames {
            let at = self.index(place);
            if self.held.contains(&place) {
                samples.extend_from_slice(&self.samples[at..at + self.channels]);
            } else {
                samples.extend(std::iter::repeat_n(0.0, self.channels));
            }
        }
    }

    fn level(&self, place: i64) -> f32 {
        let at = self.index(place);
        let frame = self.samples[at..at + self.channels].iter();
        frame.fold(0.0, |level, sample| level.max(sample.abs()))
    }

    /// The highest level in these frames, which must be held.
    pub(super) fn peak(&self, mut frames: Range<i64>) -> f32 {
        frames
            .by_ref()
            .map(|place| self.level(place))
            .fold(0.0, f32::max)
    }

    /// The first of these frames that is louder than this, if one is.
    pub(super) fn first_louder(&self, mut frames: Range<i64>, level: f32) -> Option<i64> {
        frames.find(|place| self.level(*place) > level)
    }

    #[cfg(test)]
    pub(super) fn is_silent(&self) -> bool {
        self.samples.iter().all(|sample| *sample == 0.0)
    }
}
