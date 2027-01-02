//! Works out what a track of sound plays, from its clips.

use fq_engine::sample::Run;
use fq_model::Track;
use fq_time::Tempo;

use crate::Sounds;

/// A clip that starts this close to where the one before it would have gone on, in samples of
/// the file, carries straight on from it. Both places are rounded to whole samples.
const NEAR: f64 = 2.0;

/// A run that later clips may still carry on.
struct Open<'a> {
    run: Run,
    file: &'a str,
    /// Where it starts, in ticks.
    tick: i64,
    /// The first sample of the file that it does not reach.
    to: u64,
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
        let step = f64::from(sound.sample_rate()) / f64::from(sample_rate);
        let carries_on = |open: &Open<'_>| {
            let since = (times.start - open.tick) as f64 * samples_per_tick * step;
            let apart = open.run.from as f64 + since - times.from as f64;
            open.file == file && apart.abs() <= NEAR && open.to as f64 + NEAR >= times.from as f64
        };
        let to = times.from.saturating_add(times.length);
        let mut now = match open.take() {
            Some(open) if carries_on(&open) => Open { to, ..open },
            before => {
                runs.extend(before.map(|open| open.run));
                Open {
                    run: Run {
                        sound: sound.clone(),
                        start: sample(times.start),
                        end: 0,
                        from: times.from,
                        fades_in: times.from > 0,
                        fades_out: false,
                    },
                    file,
                    tick: times.start,
                    to,
                }
            }
        };
        // Counted from the start of the run, so that rounding never adds up.
        let frames = to.saturating_sub(now.run.from) as f64;
        let whole = now.run.start.saturating_add((frames / step).ceil() as i64);
        let next = clips.peek().map(|(_, next)| sample(next.times.start));
        now.run.end = next.map_or(whole, |next| whole.min(next));
        // Rounding may take the last sample, which is no cut.
        let is_cut = now.run.end + 1 < whole;
        now.run.fades_out = is_cut || to < sound.frames() as u64;
        open = Some(now).filter(|open| open.run.start < open.run.end);
    }
    runs.extend(open.map(|open| open.run));
    runs
}
