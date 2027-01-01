//! How much sound is prepared ahead: the choice in the sound output's list, the file that
//! remembers it on this computer, and the watch for gaps in the sound.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use fq_platform::audio::StreamStats;
use fq_ui::menu::MenuItem;

/// The sizes of a block that can be chosen, in samples. A bigger one is steadier, and is
/// heard later.
pub const SIZES: [(&str, u32); 4] = [
    ("Quickest", 128),
    ("Normal", 256),
    ("Steady", 512),
    ("Steadiest", 1024),
];
/// The size until someone chooses another.
pub const USUAL: u32 = 256;
pub const BROKE_UP: &str = "The sound broke up. Choose a steadier setting.";

const FILE: &str = "sound-delay.txt";

/// This many gaps within [`WINDOW`] are worth a message.
const ENOUGH: usize = 3;
const WINDOW: Duration = Duration::from_secs(10);
/// One stall is reported in several ways, a moment apart. They are one gap.
const SAME_GAP: Duration = Duration::from_millis(250);
/// A device often stumbles as it starts, which no setting would mend.
const SETTLING: Duration = Duration::from_secs(1);

/// The choice that was remembered, or the usual one.
pub fn load(folder: Option<&Path>) -> u32 {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    text.and_then(|text| text.trim().parse().ok())
        .filter(|frames| SIZES.iter().any(|(_, size)| size == frames))
        .unwrap_or(USUAL)
}

/// If this fails, the choice still holds, but only until the app closes.
pub fn save(folder: Option<&Path>, frames: u32) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old choice or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, frames.to_string()))
        .and_then(|()| fs::rename(&new, &file));
}

/// The choices for the menu, with the delay that each adds at this sample rate. `used` is
/// what the device really uses for the chosen one, once that is known.
pub fn items(chosen: u32, used: Option<u32>, sample_rate: u32) -> Vec<MenuItem> {
    let delay = |frames: u32| f64::from(frames) * 1000.0 / f64::from(sample_rate.max(1));
    SIZES
        .iter()
        .enumerate()
        .map(|(index, &(name, size))| {
            let label = match used.filter(|used| size == chosen && *used != size) {
                Some(used) => format!("{name} ({size}), uses {used}: {:.1} ms", delay(used)),
                None => format!("{name} ({size}), {:.1} ms delay", delay(size)),
            };
            let item = MenuItem::new(label).ticked(size == chosen);
            if index == 0 { item.line_above() } else { item }
        })
        .collect()
}

/// Watches the counts of a running stream for gaps that keep coming.
#[derive(Default)]
pub struct Gaps {
    seen: StreamStats,
    /// Nothing counts before this.
    settled: Option<Instant>,
    recent: VecDeque<Instant>,
    told: bool,
}

impl Gaps {
    /// The device has just opened, or the stream has moved to another one.
    pub fn settle(&mut self, now: Instant) {
        self.settled = Some(now + SETTLING);
        self.recent.clear();
    }

    /// Takes in the latest counts. Returns whether to say that the sound broke up, which
    /// happens once at most. Gaps that nobody can hear do not count.
    pub fn look(&mut self, stats: StreamStats, audible: bool, now: Instant) -> bool {
        // A count that went down belongs to a new stream, and says nothing yet.
        let more = stats.overloads > self.seen.overloads
            || stats.late_callbacks > self.seen.late_callbacks
            || stats.skipped_samples > self.seen.skipped_samples;
        self.seen = stats;
        if self.told || !more || !audible || self.settled.is_some_and(|at| now < at) {
            return false;
        }
        let last = self.recent.back();
        if last.is_some_and(|last| now.saturating_duration_since(*last) < SAME_GAP) {
            return false;
        }
        self.recent.push_back(now);
        while self
            .recent
            .front()
            .is_some_and(|first| now.saturating_duration_since(*first) > WINDOW)
        {
            self.recent.pop_front();
        }
        self.told = self.recent.len() >= ENOUGH;
        self.told
    }

    /// Acts as if the device has been open for a while.
    #[cfg(test)]
    pub fn finish_settling(&mut self) {
        self.settled = None;
    }

    /// Acts as if all that has been counted happened a while ago.
    #[cfg(test)]
    pub fn pretend_later(&mut self, by: Duration) {
        for time in &mut self.recent {
            *time = time.checked_sub(by).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::file_tests::Folder;

    fn skipped(samples: u64) -> StreamStats {
        StreamStats {
            skipped_samples: samples,
            ..StreamStats::default()
        }
    }

    /// Looks once for each time, with one more gap each time, and says when it spoke.
    fn spoke(times: &[u64]) -> Vec<bool> {
        let (mut gaps, start) = (Gaps::default(), Instant::now());
        times
            .iter()
            .zip(1..)
            .map(|(time, count)| {
                let now = start + Duration::from_millis(*time);
                gaps.look(skipped(count), true, now)
            })
            .collect()
    }

    #[test]
    fn it_takes_three_gaps_and_it_speaks_once() {
        assert_eq!(spoke(&[0]), [false]);
        assert_eq!(
            spoke(&[0, 1_000, 2_000, 3_000]),
            [false, false, true, false]
        );
    }

    #[test]
    fn gaps_far_apart_or_all_at_once_are_not_repeated_gaps() {
        assert_eq!(spoke(&[0, 11_000, 22_000]), [false; 3]);
        assert_eq!(spoke(&[0, 100, 200]), [false; 3]);
    }

    #[test]
    fn late_blocks_and_reports_from_the_device_are_gaps_too() {
        let (mut gaps, start) = (Gaps::default(), Instant::now());
        let later = |seconds| start + Duration::from_secs(seconds);
        let mut stats = StreamStats {
            late_callbacks: 1,
            ..StreamStats::default()
        };
        assert!(!gaps.look(stats, true, later(0)));
        stats.overloads = 1;
        assert!(!gaps.look(stats, true, later(1)));
        // Nothing new.
        assert!(!gaps.look(stats, true, later(2)));
        stats.overloads = 2;
        assert!(gaps.look(stats, true, later(3)));
    }

    #[test]
    fn nothing_counts_while_silent_or_settling_or_after_the_counts_start_again() {
        let (mut gaps, start) = (Gaps::default(), Instant::now());
        let later = |millis| start + Duration::from_millis(millis);
        for count in 1..5 {
            assert!(!gaps.look(skipped(count), false, later(count * 1_000)));
        }
        gaps.settle(later(10_000));
        for count in 5..8 {
            assert!(!gaps.look(skipped(count), true, later(10_000 + count * 40)));
        }
        // A new stream starts from nothing.
        for at in [20_000, 21_000, 22_000] {
            assert!(!gaps.look(skipped(0), true, later(at)));
        }
    }

    #[test]
    fn each_choice_shows_its_delay() {
        let labels = |chosen, used, rate| {
            let items = items(chosen, used, rate);
            let ticked: Vec<_> = items.iter().map(MenuItem::is_ticked).collect();
            let labels: Vec<_> = items.iter().map(|item| item.label().to_owned()).collect();
            (labels, ticked)
        };
        let (shown, ticked) = labels(256, Some(256), 48_000);
        assert_eq!(
            shown,
            [
                "Quickest (128), 2.7 ms delay",
                "Normal (256), 5.3 ms delay",
                "Steady (512), 10.7 ms delay",
                "Steadiest (1024), 21.3 ms delay",
            ]
        );
        assert_eq!(ticked, [false, true, false, false]);
        let (shown, _) = labels(128, Some(256), 44_100);
        assert_eq!(shown[0], "Quickest (128), uses 256: 5.8 ms");
        assert_eq!(shown[1], "Normal (256), 5.8 ms delay");
    }

    #[test]
    fn the_choice_is_written_down_and_read_again() {
        let folder = Folder::new();
        let here = folder.join("not there yet");
        assert_eq!(load(Some(&here)), USUAL);
        for (_, size) in SIZES {
            save(Some(&here), size);
            assert_eq!(load(Some(&here)), size);
        }
        for other in ["", "100", "lots"] {
            fs::write(here.join(FILE), other).unwrap();
            assert_eq!(load(Some(&here)), USUAL, "{other:?}");
        }
        save(None, 128);
        assert_eq!(load(None), USUAL);
    }
}
