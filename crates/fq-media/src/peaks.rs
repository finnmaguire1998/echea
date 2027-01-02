//! How far a sound goes down and up, for pictures of it.

/// How many samples are in each of the smallest stretches.
const SMALLEST: usize = 64;
/// How many stretches are in each of the next size.
const TIMES: usize = 8;

/// The lowest and highest sample of a stretch. The first is above the second if it is empty.
type Ends = (f32, f32);

const NOTHING: Ends = (f32::INFINITY, f32::NEG_INFINITY);

/// The lowest and highest sample in every stretch of a sound, at several sizes. It does not
/// keep the sound, so it is small.
pub struct Peaks {
    /// From the smallest stretches to the largest. The last stretch of each can be shorter.
    sizes: Vec<Box<[Ends]>>,
}

impl Peaks {
    /// Not for the main thread. `right` is as long as `left`.
    pub fn new(left: &[f32], right: Option<&[f32]>) -> Self {
        let mut first: Vec<_> = left.chunks(SMALLEST).map(ends).collect();
        if let Some(right) = right {
            for (both, right) in first.iter_mut().zip(right.chunks(SMALLEST)) {
                *both = join(*both, ends(right));
            }
        }
        let mut sizes = vec![first.into_boxed_slice()];
        while let Some(last) = sizes.last().filter(|last| last.len() > TIMES) {
            let next = last.chunks(TIMES).map(join_all).collect();
            sizes.push(next);
        }
        Self { sizes }
    }

    /// The lowest and highest sample of both sides, from `from` up to `to`. Give it the sound
    /// that [`new`](Self::new) got, which it reads only near the two ends. (0, 0) if there is
    /// nothing between them.
    pub fn range(&self, left: &[f32], right: Option<&[f32]>, from: usize, to: usize) -> (f32, f32) {
        let to = to.min(left.len());
        let samples = |from: usize, to: usize| {
            let part = |side: &[f32]| side.get(from..to).map_or(NOTHING, ends);
            join(part(left), right.map_or(NOTHING, part))
        };
        // Whole stretches are in the middle, and single samples on both sides of them.
        let (mut first, mut last) = (from.div_ceil(SMALLEST), to / SMALLEST);
        let mut found = if first < last {
            let before = samples(from, first * SMALLEST);
            join(before, samples(last * SMALLEST, to))
        } else {
            (first, last) = (0, 0);
            samples(from, to)
        };
        // The same again with larger stretches, for as long as there are any between.
        for (i, size) in self.sizes.iter().enumerate() {
            let (next_first, next_last) = (first.div_ceil(TIMES), last / TIMES);
            if next_first >= next_last || i + 1 == self.sizes.len() {
                found = join(found, join_all(&size[first..last]));
                break;
            }
            found = join(found, join_all(&size[first..next_first * TIMES]));
            found = join(found, join_all(&size[next_last * TIMES..last]));
            (first, last) = (next_first, next_last);
        }
        if found.0 > found.1 { (0.0, 0.0) } else { found }
    }
}

fn join(a: Ends, b: Ends) -> Ends {
    (a.0.min(b.0), a.1.max(b.1))
}

fn join_all(all: &[Ends]) -> Ends {
    all.iter().fold(NOTHING, |found, ends| join(found, *ends))
}

fn ends(samples: &[f32]) -> Ends {
    // Several at once, which a processor does much faster.
    const TOGETHER: usize = 8;
    let (groups, rest) = samples.as_chunks::<TOGETHER>();
    let (mut low, mut high) = ([NOTHING.0; TOGETHER], [NOTHING.1; TOGETHER]);
    for group in groups {
        for i in 0..TOGETHER {
            low[i] = low[i].min(group[i]);
            high[i] = high[i].max(group[i]);
        }
    }
    let rest = rest.iter().map(|sample| (*sample, *sample));
    low.into_iter().zip(high).chain(rest).fold(NOTHING, join)
}
