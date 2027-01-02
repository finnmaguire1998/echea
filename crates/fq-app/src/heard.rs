//! What was just heard, while it is looked at: the part that is chosen, and how it snaps to
//! the bars of the song.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use fq_engine::recent::Recent;

/// How many pairs the picture has.
const PAIRS: usize = 600;
/// How many whole bars are chosen at first.
const FIRST_BARS: usize = 4;
/// How much is chosen at first where no bars are known, and how far a key moves an edge then.
const FIRST_SECONDS: u64 = 10;

/// The last minutes of sound, frozen while this lasts.
pub struct Heard {
    recent: Arc<Recent>,
    span: Range<u64>,
    /// Where bar lines are heard, in order.
    bars: Vec<u64>,
    /// For each of them, whether it is a whole bar after the one before.
    whole: Vec<bool>,
    part: Range<u64>,
    /// The lowest and highest sample of each part of all of it.
    picture: Arc<[[f32; 2]]>,
}

impl Heard {
    /// Freezes what is kept. `latency` is how many samples late the song comes out. `None`,
    /// and nothing is frozen, if nothing has sounded yet.
    pub fn new(recent: Arc<Recent>, latency: u32) -> Option<Heard> {
        let span = recent.freeze();
        if span.is_empty() {
            recent.resume();
            return None;
        }
        let late = u64::from(latency);
        let marks = recent.bars(span.start.saturating_sub(late)..span.end);
        let (bars, whole): (Vec<u64>, Vec<bool>) = marks
            .iter()
            .map(|(mark, whole)| (mark + late, *whole))
            .filter(|(place, _)| (span.start..=span.end).contains(place))
            .unzip();
        let part = last_bars(&bars, &whole).unwrap_or_else(|| {
            let most = FIRST_SECONDS * u64::from(recent.sample_rate());
            span.end.saturating_sub(most).max(span.start)..span.end
        });
        let picture = picture(&recent, &span);
        Some(Heard {
            recent,
            span,
            bars,
            whole,
            part,
            picture,
        })
    }

    pub fn recent(&self) -> &Arc<Recent> {
        &self.recent
    }

    pub fn part(&self) -> Range<u64> {
        self.part.clone()
    }

    pub fn picture(&self) -> Arc<[[f32; 2]]> {
        Arc::clone(&self.picture)
    }

    /// How far along all of it this place is, from 0 to 1.
    pub fn along(&self, place: u64) -> f32 {
        let length = (self.span.end - self.span.start).max(1);
        let place = place.clamp(self.span.start, self.span.end);
        ((place - self.span.start) as f64 / length as f64) as f32
    }

    fn place(&self, along: f32) -> u64 {
        let length = self.span.end - self.span.start;
        let along = f64::from(along.clamp(0.0, 1.0));
        self.span.start + (along * length as f64).round() as u64
    }

    /// How far along each bar line is.
    pub fn bars_along(&self) -> Vec<f32> {
        self.bars.iter().map(|bar| self.along(*bar)).collect()
    }

    /// The places where an edge can be, if bars are known: the bar lines and the two ends.
    fn stops(&self) -> Vec<u64> {
        if self.bars.is_empty() {
            return Vec::new();
        }
        let mut stops = self.bars.clone();
        stops.extend([self.span.start, self.span.end]);
        stops.sort_unstable();
        stops.dedup();
        stops
    }

    fn snapped(&self, place: u64) -> u64 {
        let nearest = self
            .stops()
            .into_iter()
            .min_by_key(|stop| stop.abs_diff(place));
        nearest.unwrap_or(place)
    }

    /// The next place for an edge on from here, or back.
    fn step(&self, from: u64, on: bool) -> u64 {
        let stops = self.stops();
        if stops.is_empty() {
            let second = u64::from(self.recent.sample_rate());
            let to = if on {
                from.saturating_add(second)
            } else {
                from.saturating_sub(second)
            };
            return to.clamp(self.span.start, self.span.end);
        }
        let next = if on {
            stops.into_iter().find(|stop| *stop > from)
        } else {
            stops.into_iter().rev().find(|stop| *stop < from)
        };
        next.unwrap_or(from)
    }

    /// Chooses from one point to another, in either order. Both snap to bars. A part that
    /// would be empty is not chosen.
    pub fn choose(&mut self, from: f32, to: f32) {
        let [from, to] = [from, to].map(|along| self.snapped(self.place(along)));
        let part = from.min(to)..from.max(to);
        if !part.is_empty() {
            self.part = part;
        }
    }

    /// Moves the start here, or the end if `end`.
    pub fn move_edge(&mut self, end: bool, along: f32) {
        let place = self.snapped(self.place(along));
        self.set_edge(end, place);
    }

    /// Moves an edge by a bar, or by a second where no bars are known.
    pub fn step_edge(&mut self, end: bool, on: bool) {
        let from = if end { self.part.end } else { self.part.start };
        self.set_edge(end, self.step(from, on));
    }

    fn set_edge(&mut self, end: bool, place: u64) {
        if end && place > self.part.start {
            self.part.end = place;
        } else if !end && place < self.part.end {
            self.part.start = place;
        }
    }

    /// How long the chosen part is.
    pub fn seconds(&self) -> f64 {
        (self.part.end - self.part.start) as f64 / f64::from(self.recent.sample_rate())
    }

    /// The chosen part in words, such as "4 bars · 0:08".
    pub fn words(&self) -> String {
        // The nearest second, but never none.
        let seconds = (self.seconds().round() as u64).max(1);
        let time = format!("{}:{:02}", seconds / 60, seconds % 60);
        let line = |place| self.bars.binary_search(&place).ok();
        // Only where every bar in it is whole.
        let bars = line(self.part.start)
            .zip(line(self.part.end))
            .filter(|(from, to)| self.whole[from + 1..=*to].iter().all(|whole| *whole))
            .map(|(from, to)| to - from);
        match bars {
            Some(1) => format!("1 bar · {time}"),
            Some(bars) => format!("{bars} bars · {time}"),
            None => time,
        }
    }

    /// Writes the chosen part as a sound file with every sample as it was.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let mut out = BufWriter::new(File::create(path)?);
        let frames = usize::try_from(self.part.end - self.part.start).map_err(io::Error::other)?;
        fq_format::wav::write_decimals_from(&mut out, self.recent.sample_rate(), frames, |at| {
            self.recent.frame(self.part.start + at as u64)
        })?;
        out.flush()
    }
}

/// The last whole bars that follow each other, up to [`FIRST_BARS`], if there is one.
fn last_bars(bars: &[u64], whole: &[bool]) -> Option<Range<u64>> {
    let end = whole.iter().rposition(|whole| *whole)?;
    let mut start = end;
    while start > 0 && whole[start] && end - start < FIRST_BARS {
        start -= 1;
    }
    (start < end).then(|| bars[start]..bars[end])
}

/// The lowest and highest sample of each part of this span, and 0.
fn picture(recent: &Recent, span: &Range<u64>) -> Arc<[[f32; 2]]> {
    let length = span.end - span.start;
    let count = length.min(PAIRS as u64);
    (0..count)
        .map(|part| {
            let from = span.start + part * length / count;
            let to = span.start + (part + 1) * length / count;
            (from..to).fold([0.0_f32; 2], |[low, high], place| {
                let [left, right] = recent.frame(place);
                [low.min(left).min(right), high.max(left).max(right)]
            })
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use fq_engine::channel::MainOutput;
    use fq_engine::plan::{Node, Stereo, StereoMut};

    use super::*;

    /// A low rate, so that a minute is quick.
    pub const RATE: u32 = 1_000;

    /// This many frames of a sound that is different at every place, as if they had been
    /// heard.
    pub fn heard(recent: &Arc<Recent>, frames: usize) {
        let (mut main, controls) = MainOutput::new(recent.sample_rate().into(), 1.0);
        controls.keep(Arc::clone(recent));
        let sound: Vec<f32> = (0..frames)
            .map(|at| (at % 997) as f32 / 2_000.0 + 0.001)
            .collect();
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let input = Stereo {
            left: &sound,
            right: &sound,
        };
        let output = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        main.process(&[input], output);
    }

    fn kept(frames: usize) -> Arc<Recent> {
        let recent = Recent::new(RATE);
        heard(&recent, frames);
        recent
    }

    #[test]
    fn nothing_heard_gives_nothing_to_look_at() {
        assert!(Heard::new(Recent::new(RATE), 0).is_none());
    }

    #[test]
    fn without_bars_the_last_seconds_are_chosen_and_keys_move_by_a_second() {
        let mut heard = Heard::new(kept(15_000), 0).unwrap();
        assert_eq!(heard.part(), 5_000..15_000);
        assert_eq!(heard.words(), "0:10");
        heard.step_edge(false, false);
        heard.step_edge(true, false);
        assert_eq!(heard.part(), 4_000..14_000);
        heard.choose(0.5, 0.2);
        assert_eq!(heard.part(), 3_000..7_500);
        // An edge cannot pass the other one.
        heard.move_edge(false, 0.9);
        assert_eq!(heard.part(), 3_000..7_500);
    }

    #[test]
    fn the_part_snaps_to_bars() {
        let mut heard = Heard::new(kept(15_000), 0).unwrap();
        heard.bars = (0..7).map(|bar| 1_000 + bar * 2_000).collect();
        heard.whole = (0..7).map(|bar| bar > 0).collect();
        heard.choose(0.21, 0.48);
        assert_eq!(heard.part(), 3_000..7_000);
        assert_eq!(heard.words(), "2 bars · 0:04");
        heard.step_edge(true, true);
        assert_eq!(heard.words(), "3 bars · 0:06");
        heard.step_edge(false, true);
        assert_eq!(heard.part(), 5_000..9_000);
        // The ends of what is kept are places too.
        heard.move_edge(true, 1.0);
        assert_eq!(heard.part(), 5_000..15_000);
        assert_eq!(heard.words(), "0:10");
    }

    #[test]
    fn a_stretch_where_the_song_stopped_is_not_counted_as_a_bar() {
        let bars = [1_000, 3_000, 5_000, 9_000, 11_000];
        let whole = [false, true, true, false, true];
        assert_eq!(last_bars(&bars, &whole), Some(9_000..11_000));
        assert_eq!(last_bars(&bars[..4], &whole[..4]), Some(1_000..5_000));
        assert_eq!(last_bars(&bars[..1], &whole[..1]), None);
        let mut heard = Heard::new(kept(15_000), 0).unwrap();
        heard.bars = bars.to_vec();
        heard.whole = whole.to_vec();
        heard.part = 3_000..5_000;
        assert_eq!(heard.words(), "1 bar · 0:02");
        heard.part = 3_000..11_000;
        assert_eq!(heard.words(), "0:08");
    }

    #[test]
    fn the_file_holds_the_chosen_samples_exactly() {
        let mut heard = Heard::new(kept(3_000), 0).unwrap();
        heard.choose(0.1, 0.9);
        let path = std::env::temp_dir().join(format!("echea-heard-test-{}", std::process::id()));
        heard.write(&path).unwrap();
        let file = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let samples: Vec<u32> = file[file.len() - 2_400 * 8..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|four| u32::from_le_bytes(*four))
            .collect();
        let expected: Vec<u32> = (300..2_700)
            .flat_map(|place| heard.recent.frame(place).map(f32::to_bits))
            .collect();
        assert!(samples == expected);
    }
}
