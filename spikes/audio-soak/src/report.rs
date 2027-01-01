//! Decides whether a run passed.

use std::time::Duration;

use fq_platform::audio::{StreamConfig, StreamStats};

/// Memory settles during this time, and must then stay flat.
pub const SETTLE: Duration = Duration::from_secs(60);
/// Memory within this much of where it settled counts as flat. The system hands
/// out memory in pages, so a steady program still moves a little.
const FLAT_BYTES: u64 = 1 << 20;
/// How far the number of samples may be from what the time says. The device's
/// clock and the processor's always differ a little.
const CLOCK_TOLERANCE: f64 = 0.001;

/// How many blocks may pass between two callbacks. Callbacks do not arrive evenly,
/// but no device holds this much sound in reserve at small block sizes. This finds
/// gaps that the device hides by starting its clock again.
pub const LONGEST_GAP: u64 = 3;

/// Everything a run is judged on.
#[derive(Clone, Debug)]
pub struct Run {
    pub config: StreamConfig,
    pub stats: StreamStats,
    /// Samples the device asked for before the last callback, and the time from
    /// the first callback to the last.
    pub samples: u64,
    pub played: Duration,
    /// How long the run was meant to be.
    pub wanted: Duration,
    /// Blocks that began more than [`LONGEST_GAP`] blocks after the one before.
    pub long_gaps: u64,
    /// How long before the end of the run the last block began.
    pub quiet_end: Duration,
    /// Device changes, stalls and anything else that should not happen.
    pub events: Vec<String>,
    pub edits: u32,
    pub failed_edits: u32,
    pub edits_per_second: u32,
    pub worker_failures: u32,
    /// The priorities of the callback and of each worker.
    pub callback_priority: Option<i32>,
    pub worker_priorities: Vec<Option<i32>>,
    pub peak: f32,
    /// When it was measured, and the memory in use in bytes.
    pub memory: Vec<(Duration, u64)>,
}

impl Run {
    /// Every limit that was broken. The run passed if there are none.
    pub fn failures(&self) -> Vec<String> {
        let mut failures = Vec::new();
        let mut check = |ok: bool, problem: String| {
            if !ok {
                failures.push(problem);
            }
        };
        let stats = self.stats;
        for (count, what) in [
            (stats.overloads, "overloads"),
            (stats.late_callbacks, "late callbacks"),
            (stats.skipped_samples, "skipped samples"),
            (self.long_gaps, "long gaps between callbacks"),
            (self.failed_edits.into(), "refused edits"),
            (self.worker_failures.into(), "worker failures"),
        ] {
            check(count == 0, format!("{count} {what}"));
        }
        for event in &self.events {
            check(false, format!("unexpected event: {event}"));
        }

        let played = self.played.as_secs_f64();
        let expected = played * f64::from(self.config.sample_rate);
        // One block either way, because callbacks do not arrive exactly on time.
        let tolerance = expected * CLOCK_TOLERANCE + f64::from(self.config.buffer_frames);
        check(
            self.samples > 0 && (self.samples as f64 - expected).abs() <= tolerance,
            format!(
                "{} samples in {played:.1} s, but expected about {expected:.0}",
                self.samples
            ),
        );
        // Starting the device may take up to a second.
        let wanted = self.wanted.as_secs_f64();
        check(
            played >= wanted - 1.0,
            format!("only played for {played:.1} s of {wanted:.1} s"),
        );
        let longest = Duration::from_nanos(self.config.block_nanos()) * LONGEST_GAP as u32;
        check(
            self.quiet_end <= longest,
            format!(
                "the last block was {:.1} ms before the end",
                self.quiet_end.as_secs_f64() * 1000.0
            ),
        );
        let edits = f64::from(self.edits);
        let edits_wanted = wanted * f64::from(self.edits_per_second);
        check(
            edits >= edits_wanted * 0.99 - 1.0,
            format!("only {edits} edits of {edits_wanted:.0}"),
        );
        check(self.peak > 0.0, "the song was silent".into());

        let callback = self.callback_priority;
        for (worker, priority) in self.worker_priorities.iter().enumerate() {
            check(
                callback.is_none() || (priority.is_some() && *priority == callback),
                format!("worker {worker} has priority {priority:?}, the callback {callback:?}"),
            );
        }
        check(
            callback.is_some(),
            "could not read the callback's priority".into(),
        );

        // The first reading after the first minute is what the others must match.
        let settled = self.memory.iter().filter(|(at, _)| *at >= SETTLE);
        let settled: Vec<_> = settled.map(|(_, bytes)| *bytes).collect();
        if let [base, later @ ..] = &settled[..]
            && let Some(most) = later.iter().max()
        {
            check(
                *most <= base + FLAT_BYTES,
                format!("memory grew from {base} to {most} bytes after the first minute"),
            );
        } else {
            check(
                self.wanted <= SETTLE,
                "memory was not measured twice after the first minute".into(),
            );
        }
        failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good() -> Run {
        let minutes = |m: u64| Duration::from_secs(m * 60);
        Run {
            config: StreamConfig {
                sample_rate: 48_000,
                buffer_frames: 64,
            },
            stats: StreamStats {
                callbacks: 1_350_000,
                worst_us: 700,
                ..Default::default()
            },
            samples: 86_400_000,
            played: minutes(30),
            wanted: minutes(30),
            long_gaps: 0,
            quiet_end: Duration::from_millis(1),
            events: vec![],
            edits: 36_000,
            failed_edits: 0,
            edits_per_second: 20,
            worker_failures: 0,
            callback_priority: Some(97),
            worker_priorities: vec![Some(97); 8],
            peak: 0.2,
            memory: vec![
                (minutes(0), 5 << 20),
                (minutes(1), 20 << 20),
                (minutes(30), 20 << 20),
            ],
        }
    }

    /// Breaks one thing and expects exactly one complaint, containing `word`.
    fn expect(word: &str, spoil: impl FnOnce(&mut Run)) {
        let mut run = good();
        spoil(&mut run);
        let failures = run.failures();
        assert_eq!(failures.len(), 1, "{word}: {failures:?}");
        assert!(failures[0].contains(word), "{word}: {failures:?}");
    }

    #[test]
    fn a_perfect_run_passes() {
        assert_eq!(good().failures(), Vec::<String>::new());
    }

    #[test]
    fn a_single_dropout_of_any_kind_fails() {
        expect("overload", |run| run.stats.overloads = 1);
        expect("late", |run| run.stats.late_callbacks = 1);
        expect("skipped", |run| run.stats.skipped_samples = 1);
        expect("gaps", |run| run.long_gaps = 1);
        // The sound can stop so late that nothing else has noticed yet.
        expect("end", |run| run.quiet_end = Duration::from_millis(50));
        expect("Stalled", |run| run.events.push("Stalled".into()));
    }

    #[test]
    fn a_stream_that_slows_or_stops_fails() {
        expect("samples", |run| run.samples -= 90_000);
        expect("samples", |run| run.samples = 0);
        expect("played", |run| {
            run.played = Duration::from_secs(20 * 60);
            run.samples = 57_600_000;
        });
    }

    #[test]
    fn a_test_that_did_not_test_enough_fails() {
        expect("edits", |run| run.edits = 35_000);
        expect("refused", |run| run.failed_edits = 1);
        expect("silent", |run| run.peak = 0.0);
        expect("worker", |run| run.worker_failures = 1);
        expect("priority", |run| run.worker_priorities[3] = Some(31));
        expect("priority", |run| run.worker_priorities[3] = None);
        expect("priority", |run| run.callback_priority = None);
    }

    #[test]
    fn memory_must_be_flat_after_the_first_minute() {
        expect("memory", |run| run.memory[2].1 += (1 << 20) + 1);
        // Growth in the middle counts, even if it goes away again.
        expect("memory", |run| {
            run.memory.insert(2, (Duration::from_secs(600), 30 << 20));
        });
        expect("memory", |run| run.memory.clear());
        // A single reading cannot show whether memory grows.
        expect("memory", |run| run.memory.truncate(2));
        // A short run ends before there is anything to compare.
        let mut run = good();
        run.wanted = Duration::from_secs(60);
        run.played = run.wanted;
        run.samples = 2_880_000;
        run.edits = 1_200;
        run.memory.truncate(1);
        assert_eq!(run.failures(), Vec::<String>::new());
    }
}
