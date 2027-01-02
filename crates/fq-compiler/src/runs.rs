//! Works out what a track of sound plays, from its clips.

use fq_engine::sample::Run;
use fq_model::{SoundTimes, Track};
use fq_time::Tempo;

use crate::Sounds;

/// A clip that starts this close to where the one before it would have gone on, in samples of
/// the file, carries straight on from it. Both places are rounded to whole samples.
const NEAR: f64 = 2.0;

/// A run that later clips may still carry on.
struct Open<'a> {
    run: Run,
    file: &'a str,
    /// Where the clip that began it starts, in ticks, and how many samples of the file have
    /// passed from there to `run.from`, as the file repeats.
    tick: i64,
    passed: u64,
    /// The sample of the song at `tick`.
    base: i64,
    /// The first sample of the file that it does not reach. Past the end of the file, it
    /// goes on from the start.
    to: u64,
    level: i16,
}

/// What a track of sound plays at this tempo and sample rate, in order. Clips that carry
/// straight on from each other become one run, so a cut that changes nothing is never heard.
///
/// A clip whose file is not in `sounds` is silent.
pub(crate) fn runs(track: &Track, tempo: Tempo, sounds: &Sounds, sample_rate: u32) -> Vec<Run> {
    let samples_per_tick = tempo.samples_per_tick(sample_rate.into());
    // The players round in the same way.
    let sample = |tick: i64| (tick as f64 * samples_per_tick).round() as i64;
    let mut runs = Vec::new();
    let mut open: Option<Open<'_>> = None;
    let mut clips = track.sound_clips().peekable();
    while let Some((_, clip)) = clips.next() {
        let (file, times) = (clip.sound.file.as_str(), clip.times);
        let Some(sound) = sounds.long(file) else {
            runs.extend(open.take().map(|open| open.run));
            continue;
        };
        let frames = (sound.frames() as u64).max(1);
        let step = f64::from(sound.sample_rate()) / f64::from(sample_rate);
        // The song can say that its file is longer than it is, so this counts the real one.
        let length = times
            .length
            .min(frames.saturating_mul(SoundTimes::MOST_REPEATS));
        // How many samples to add to the clip's own places in the file to count them as the
        // open run does, if the clip carries straight on from it.
        let carries_on = |open: &Open<'_>| {
            let since = (times.start - open.tick) as f64 * samples_per_tick * step;
            // Where in the file it would be by now.
            let here = open.run.from as f64 + since - open.passed as f64;
            // One of them can have started the file again when the other has not.
            let turns = ((here - times.from as f64) / frames as f64).round();
            let turns = turns.clamp(0.0, SoundTimes::MOST_REPEATS as f64);
            let turned = turns as u64 * frames;
            let apart = here - (times.from + turned) as f64;
            let reaches = open.to as f64 + NEAR >= here;
            (open.file == file && open.level == times.level && apart.abs() <= NEAR && reaches)
                .then_some(turned)
        };
        let before = open.take();
        let carried = before.as_ref().and_then(carries_on);
        let mut now = match (before, carried) {
            (Some(open), Some(turned)) => Open {
                to: times.from.saturating_add(turned).saturating_add(length),
                ..open
            },
            (before, _) => {
                runs.extend(before.map(|open| open.run));
                Open {
                    run: Run {
                        sound: sound.clone(),
                        start: sample(times.start),
                        end: 0,
                        from: times.from,
                        fades_in: times.from > 0,
                        fades_out: false,
                        gain: times.gain(),
                    },
                    file,
                    tick: times.start,
                    passed: 0,
                    base: sample(times.start),
                    to: times.from.saturating_add(length),
                    level: times.level,
                }
            }
        };
        let next = clips.peek().map(|(_, next)| sample(next.times.start));
        let next = next.unwrap_or(i64::MAX);
        // One run for each time through the file.
        loop {
            // Counted from where it began, so that rounding never adds up.
            let reach = now.to.min(frames).saturating_sub(now.run.from);
            let end = now.base + ((now.passed + reach) as f64 / step).ceil() as i64;
            if now.to <= frames || end >= next {
                let whole = now.base
                    + ((now.passed + now.to.saturating_sub(now.run.from)) as f64 / step).ceil()
                        as i64;
                now.run.end = end.min(next);
                // Rounding may take the last sample, which is no cut.
                let is_cut = now.run.end + 1 < whole;
                now.run.fades_out = is_cut || now.to < frames;
                break;
            }
            now.run.end = end;
            now.run.fades_out = false;
            if now.run.start < now.run.end {
                runs.push(now.run.clone());
            }
            now.passed += reach;
            now.to -= frames;
            now.run.from = 0;
            now.run.start = end;
            now.run.fades_in = false;
        }
        open = Some(now).filter(|open| open.run.start < open.run.end);
    }
    runs.extend(open.map(|open| open.run));
    runs
}
