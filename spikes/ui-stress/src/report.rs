//! Judges frame measurements against the M0 limits.

/// At most one late frame in this many.
const LATE_LIMIT: f32 = 1000.0;
/// Leaves room for 120 frames per second.
const WORK_LIMIT_MS: f32 = 8.3;
/// Frames whose display time is unknown, before a run is rejected.
const UNKNOWN_LIMIT: f32 = 0.01;

/// One frame. Durations are in milliseconds.
#[derive(Clone, Default)]
pub struct Frame {
    /// Seconds into the run.
    pub at: f32,
    /// Whether this frame drew the nearly blank window.
    pub blank: bool,
    /// From the end of the last frame until the system asked for this one.
    pub asleep: f32,
    /// Deciding what to draw.
    pub build: f32,
    /// Waiting for the display to accept a frame.
    pub wait: f32,
    /// Preparing and submitting it.
    pub render: f32,
    /// A GPU time, if a new one arrived with this frame.
    pub gpu: Option<f32>,
    pub shapes: u32,
}

/// How long the previous picture stayed on screen before each frame replaced
/// it, in milliseconds, or `None` if that is unknown.
///
/// `shown` holds frame numbers, counted from 1, and the time in seconds each
/// reached the screen. Frame 0 means warm-up. A time of 0 means never shown.
pub fn display_gaps(frames: usize, shown: &[(u32, f64)]) -> Vec<Option<f32>> {
    let mut shown: Vec<_> = shown.iter().filter(|(_, time)| *time > 0.0).collect();
    shown.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut gaps = vec![None; frames];
    for pair in shown.windows(2) {
        let (frame, time) = *pair[1];
        if let Some(gap) = (frame as usize)
            .checked_sub(1)
            .and_then(|i| gaps.get_mut(i))
        {
            *gap = Some(((time - pair[0].1) * 1000.0) as f32);
        }
    }
    gaps
}

/// Counts display refreshes that passed without a new frame.
pub fn late_frames(gap_ms: f32, refresh_ms: f32) -> u32 {
    ((gap_ms / refresh_ms).round() as u32).saturating_sub(1)
}

/// The value that `percent` of samples do not exceed.
pub fn percentile(samples: &[f32], percent: f32) -> f32 {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f32::total_cmp);
    let rank = (percent / 100.0 * sorted.len() as f32).ceil() as usize;
    sorted
        .get(rank.saturating_sub(1))
        .copied()
        .unwrap_or(f32::NAN)
}

/// Prints the results and returns whether they pass. An error means the
/// measurement itself cannot be trusted.
///
/// Blank frames are reported beside the timeline, but only judged if the run
/// has no others.
pub fn judge(frames: &[Frame], gaps: &[Option<f32>], refresh_hz: f32) -> Result<bool, String> {
    let unknown = gaps.iter().filter(|gap| gap.is_none()).count();
    if frames.is_empty() || unknown as f32 > gaps.len() as f32 * UNKNOWN_LIMIT {
        let count = frames.len();
        return Err(format!("no display time for {unknown} of {count} frames"));
    }
    println!("{unknown} frames without a display time");
    let has_timeline = frames.iter().any(|frame| !frame.blank);
    let mut passed = true;
    for blank in [false, true] {
        let group: Vec<_> = frames
            .iter()
            .zip(gaps)
            .filter(|(frame, _)| frame.blank == blank)
            .collect();
        if group.is_empty() {
            continue;
        }
        println!("\n{}", if blank { "BLANK WINDOW" } else { "TIMELINE" });
        let result = judge_group(&group, 1000.0 / refresh_hz)?;
        if blank != has_timeline {
            passed = result;
        }
    }
    Ok(passed)
}

fn judge_group(group: &[(&Frame, &Option<f32>)], refresh_ms: f32) -> Result<bool, String> {
    let gaps: Vec<f32> = group.iter().filter_map(|(_, gap)| **gap).collect();
    let cpu: Vec<f32> = group.iter().map(|(f, _)| f.build + f.render).collect();
    let gpu: Vec<f32> = group.iter().filter_map(|(f, _)| f.gpu).collect();
    let shapes: Vec<f32> = group.iter().map(|(f, _)| f.shapes as f32).collect();
    let time_shown: f32 = gaps.iter().sum();
    if gpu.is_empty() {
        return Err("no GPU times arrived".into());
    }
    if time_shown < gaps.len() as f32 * refresh_ms * 0.95 {
        return Err("frames came faster than the display can show them".into());
    }

    let mut late = 0;
    for (frame, gap) in group {
        let missed = gap.map_or(0, |gap| late_frames(gap, refresh_ms));
        if missed > 0 {
            late += missed;
            println!(
                "{missed} late at {:>7.2} s: asleep {:.1} + build {:.1} + wait {:.1} + render {:.1} ms",
                frame.at, frame.asleep, frame.build, frame.wait, frame.render
            );
        }
    }
    let allowed = time_shown / refresh_ms / LATE_LIMIT;
    println!("{} frames, {late} late, {allowed:.1} allowed", group.len());
    println!("{} GPU readings", gpu.len());
    for (name, values) in [
        ("on screen ms", &gaps),
        ("cpu ms", &cpu),
        ("gpu ms", &gpu),
        ("shapes drawn", &shapes),
    ] {
        let at = |percent| percentile(values, percent);
        let (median, high, worst) = (at(50.0), at(99.0), at(100.0));
        println!("{name:<13} median {median:>8.2}   99% {high:>8.2}   worst {worst:>8.2}");
    }
    let checks = [
        ("late frames", late as f32 <= allowed),
        ("cpu work", percentile(&cpu, 99.0) < WORK_LIMIT_MS),
        ("gpu work", percentile(&gpu, 99.0) < WORK_LIMIT_MS),
    ];
    for (name, passed) in checks {
        println!("{} {name}", if passed { "PASS" } else { "FAIL" });
    }
    Ok(checks.iter().all(|(_, passed)| *passed))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: f32 = 60.0;
    const ON_TIME: Option<f32> = Some(1000.0 / HZ);

    fn frames(count: usize, blank: bool) -> Vec<Frame> {
        let frame = Frame {
            blank,
            build: 1.0,
            render: 1.0,
            gpu: Some(3.0),
            ..Default::default()
        };
        vec![frame; count]
    }

    #[test]
    fn percentile_picks_the_right_sample() {
        let samples: Vec<f32> = (1..=100).rev().map(|n| n as f32).collect();
        assert_eq!(percentile(&samples, 50.0), 50.0);
        assert_eq!(percentile(&samples, 99.0), 99.0);
        assert_eq!(percentile(&samples, 100.0), 100.0);
    }

    #[test]
    fn each_missed_refresh_counts_as_one_late_frame() {
        assert_eq!(late_frames(16.7, 16.67), 0);
        assert_eq!(late_frames(33.3, 16.67), 1);
        assert_eq!(late_frames(66.7, 16.67), 3);
    }

    #[test]
    fn gaps_follow_the_screen_and_not_the_order_reports_arrive() {
        let shown = [(0, 10.0), (2, 10.050), (1, 10.025), (3, 10.0625)];
        let gaps = display_gaps(4, &shown);
        let expected = [Some(25.0), Some(25.0), Some(12.5), None];
        for (gap, expected) in gaps.iter().zip(expected) {
            match (gap, expected) {
                (Some(a), Some(b)) => assert!((a - b).abs() < 0.01, "{gaps:?}"),
                (a, b) => assert_eq!(*a, b, "{gaps:?}"),
            }
        }
    }

    #[test]
    fn a_frame_that_never_reached_the_screen_has_no_gap() {
        let gaps = display_gaps(3, &[(1, 10.0), (2, 0.0), (3, 10.050)]);
        assert_eq!(gaps[1], None);
        assert!((gaps[2].unwrap() - 50.0).abs() < 0.01);
    }

    #[test]
    fn one_late_frame_in_a_thousand_passes_and_two_fail() {
        let frames = frames(1000, false);
        let mut gaps = vec![ON_TIME; 1000];
        gaps[500] = Some(2000.0 / HZ);
        assert_eq!(judge(&frames, &gaps, HZ), Ok(true));
        gaps[700] = Some(2000.0 / HZ);
        assert_eq!(judge(&frames, &gaps, HZ), Ok(false));
    }

    #[test]
    fn late_blank_frames_do_not_count_against_the_timeline() {
        let frames = [frames(1000, false), frames(1000, true)].concat();
        let mut gaps = vec![ON_TIME; 2000];
        gaps[1500..1520].fill(Some(2000.0 / HZ));
        assert_eq!(judge(&frames, &gaps, HZ), Ok(true));
        gaps[500..520].fill(Some(2000.0 / HZ));
        assert_eq!(judge(&frames, &gaps, HZ), Ok(false));
    }

    #[test]
    fn slow_work_fails() {
        let gaps = vec![ON_TIME; 1000];
        let mut slow = frames(1000, false);
        slow[..20].iter_mut().for_each(|f| f.build = 9.0);
        assert_eq!(judge(&slow, &gaps, HZ), Ok(false));
        let mut slow = frames(1000, false);
        slow[..20].iter_mut().for_each(|f| f.gpu = Some(9.0));
        assert_eq!(judge(&slow, &gaps, HZ), Ok(false));
    }

    #[test]
    fn missing_measurements_are_rejected() {
        let mut gaps = vec![ON_TIME; 1000];
        gaps[..20].fill(None);
        assert!(judge(&frames(1000, false), &gaps, HZ).is_err());
        let mut no_gpu = frames(1000, false);
        no_gpu.iter_mut().for_each(|f| f.gpu = None);
        assert!(judge(&no_gpu, &[ON_TIME; 1000], HZ).is_err());
        assert!(judge(&[], &[], HZ).is_err());
    }

    #[test]
    fn frames_faster_than_the_display_are_rejected() {
        let gaps = vec![Some(9.8); 1000];
        assert!(judge(&frames(1000, false), &gaps, HZ).is_err());
    }
}
