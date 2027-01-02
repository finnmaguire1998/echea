//! Compares peaks with a slow, obvious search.

use fq_media::peaks::Peaks;

/// Numbers that look random, and are the same every time.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % limit
    }

    fn sound(&mut self, frames: usize) -> Vec<f32> {
        let sample = |_| self.below(2_000_001) as f32 / 1_000_000.0 - 1.0;
        (0..frames).map(sample).collect()
    }
}

fn slow(left: &[f32], right: Option<&[f32]>, from: usize, to: usize) -> (f32, f32) {
    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
    for side in std::iter::once(left).chain(right) {
        for (i, sample) in side.iter().enumerate() {
            if i >= from && i < to {
                low = low.min(*sample);
                high = high.max(*sample);
            }
        }
    }
    if low > high { (0.0, 0.0) } else { (low, high) }
}

#[test]
fn every_range_agrees_with_a_slow_search() {
    let mut random = Random(1);
    let sizes = [1, 2, 63, 64, 65, 511, 512, 513, 4_096, 100_000];
    for round in 0..100 {
        let frames = match sizes.get(round / 2) {
            Some(size) => *size,
            None => 1 + random.below(100_000),
        };
        let left = random.sound(frames);
        let right = (round % 2 == 1).then(|| random.sound(frames));
        let right = right.as_deref();
        let peaks = Peaks::new(&left, right);
        for _ in 0..100 {
            let from = random.below(frames + 1);
            // Both short and long ones, and some that go past the end.
            let most = [10, 1_000, frames + 10][random.below(3)];
            let to = from + random.below(most);
            assert_eq!(
                peaks.range(&left, right, from, to),
                slow(&left, right, from, to),
                "{from} to {to} of {frames}"
            );
        }
        let all = peaks.range(&left, right, 0, frames);
        assert_eq!(all, slow(&left, right, 0, frames));
    }
}

#[test]
fn nothing_has_no_height() {
    let left = [0.5; 100];
    let peaks = Peaks::new(&left, None);
    for (from, to) in [(5, 5), (9, 3), (100, 200), (usize::MAX, usize::MAX)] {
        assert_eq!(peaks.range(&left, None, from, to), (0.0, 0.0));
    }
    assert_eq!(peaks.range(&left, None, 0, usize::MAX), (0.5, 0.5));
    assert_eq!(Peaks::new(&[], None).range(&[], None, 0, 10), (0.0, 0.0));
}
