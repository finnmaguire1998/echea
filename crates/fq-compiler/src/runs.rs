//! Works out what a track of sound plays, from its clips.

use fq_engine::sample::{Edge, LAYERS, LongSound, Run};
use fq_model::{ClipId, TakeId, Track};
use fq_time::Tempo;

use crate::Sounds;

/// A clip that starts this close to where the one before it would have gone on, in samples of
/// the file, carries straight on from it. Both places are rounded to whole samples.
const NEAR: f64 = 2.0;

/// Two that cross and play the same file less than this apart, in seconds, count as the same
/// sound.
const SAME_SECONDS: f64 = 0.000_5;

/// A stretch of one file that plays somewhere in the song.
struct Piece<'a> {
    file: &'a str,
    sound: &'a LongSound,
    /// Where it starts, in samples of the song. Not rounded.
    at: f64,
    /// The first sample of the file that it plays, and the first that it does not.
    from: u64,
    to: u64,
    gain: f32,
    /// How long it takes to come in over the one before it, in samples of the song.
    fade: f64,
    /// Somebody recorded it here. Its file begins and ends in the middle of what they played.
    is_recorded: bool,
    /// What people call the file.
    name: &'a str,
    /// Another clip cuts it here, if it reaches so far.
    limit: i64,
}

/// A run that later pieces may still carry on.
struct Open<'a> {
    run: Run,
    layer: usize,
    file: &'a str,
    /// Where it starts, as in [`Piece`], and its first sample of the file.
    at: f64,
    from: u64,
    /// The first sample of the file that it does not reach.
    to: u64,
    /// What the file is called, if somebody recorded it here.
    recorded: Option<&'a str>,
}

/// What a track of sound plays at this tempo and sample rate, in order. Clips that carry
/// straight on from each other become one run, so a cut that changes nothing is never heard.
/// Two regions of a comp that cross are on different layers.
///
/// A file that is not in `sounds` is silent. One clip can play one of its takes `alone`.
pub(crate) fn runs(
    track: &Track,
    tempo: Tempo,
    sounds: &Sounds,
    sample_rate: u32,
    alone: Option<(ClipId, TakeId)>,
) -> [Vec<Run>; LAYERS] {
    let mut runs = [const { Vec::new() }; LAYERS];
    let mut open: Option<Open<'_>> = None;
    for piece in pieces(track, tempo, sounds, sample_rate, alone) {
        let Some(piece) = piece else {
            close(&mut runs, open.take());
            continue;
        };
        let step = f64::from(piece.sound.sample_rate()) / f64::from(sample_rate);
        // The players round in the same way.
        let start = piece.at.round() as i64;
        if start >= piece.limit {
            continue;
        }
        let goes_on = |open: &Open<'_>| {
            let apart = open.from as f64 + (piece.at - open.at) * step - piece.from as f64;
            (open.file == piece.file).then_some(apart.abs())
        };
        let carries_on = |open: &Open<'_>| {
            goes_on(open).is_some_and(|apart| apart <= NEAR)
                && open.to as f64 + NEAR >= piece.from as f64
                && open.run.gain == piece.gain
        };
        let mut now = match open.take() {
            Some(open) if carries_on(&open) => Open {
                to: piece.to,
                ..open
            },
            mut before => {
                let mut run = Run {
                    sound: piece.sound.clone(),
                    start,
                    end: 0,
                    from: piece.from,
                    gain: piece.gain,
                    first: if piece.from > 0 || piece.is_recorded {
                        Edge::Cut
                    } else {
                        Edge::Open
                    },
                    last: Edge::Open,
                };
                let mut layer = 0;
                if let Some(before) = &mut before {
                    let apart = goes_on(before);
                    let is_same =
                        apart.is_some_and(|a| a < SAME_SECONDS * step * f64::from(sample_rate));
                    if cross(before, &mut run, &piece, step, sample_rate, is_same) {
                        layer = LAYERS - 1 - before.layer;
                    } else {
                        before.run.end = before.run.end.min(start);
                    }
                }
                if let Some(before) = &mut before
                    && goes_on_in(before, &run, &piece)
                {
                    (before.run.last, run.first) = (Edge::Open, Edge::Open);
                }
                close(&mut runs, before);
                Open {
                    run,
                    layer,
                    file: piece.file,
                    at: piece.at,
                    from: piece.from,
                    to: piece.to,
                    recorded: piece.is_recorded.then_some(piece.name),
                }
            }
        };
        // Counted from the start of the run, so that rounding never adds up.
        let frames = now.to.saturating_sub(now.from) as f64;
        let whole = (now.at.round() as i64).saturating_add((frames / step).ceil() as i64);
        now.run.end = whole.min(piece.limit);
        // Rounding may take the last sample, which is no cut.
        let is_part = now.to < piece.sound.frames() as u64;
        let is_cut = now.run.end + 1 < whole || is_part || piece.is_recorded;
        now.run.last = if is_cut { Edge::Cut } else { Edge::Open };
        open = Some(now).filter(|open| open.run.start < open.run.end);
    }
    close(&mut runs, open);
    runs
}

fn close(runs: &mut [Vec<Run>; LAYERS], open: Option<Open<'_>>) {
    if let Some(open) = open.filter(|open| open.run.start < open.run.end) {
        runs[open.layer].push(open.run);
    }
}

/// Whether a long recording, which is in several files, goes on in the next of them.
fn goes_on_in(before: &Open<'_>, run: &Run, piece: &Piece<'_>) -> bool {
    piece.is_recorded
        && before.recorded == Some(piece.name)
        && before.file != piece.file
        && before.to == before.run.sound.frames() as u64
        && piece.from == 0
        && before.run.end == run.start
        && before.run.gain == run.gain
}

/// Lets one run take over from the one before it, if they touch and their files have sound
/// around that place. Returns whether it did.
fn cross(
    before: &mut Open<'_>,
    run: &mut Run,
    piece: &Piece<'_>,
    step: f64,
    sample_rate: u32,
    same: bool,
) -> bool {
    let touches = (before.run.end - run.start).abs() <= 1;
    let fade = piece.fade.round() as i64;
    if !touches || fade < 1 {
        return false;
    }
    // Half of it comes before the boundary, as far as the new file goes back. Another clip may
    // cut it short.
    let early = ((piece.from as f64 / step).floor() as i64).min(fade / 2);
    let old = &before.run.sound;
    let old_step = f64::from(old.sample_rate()) / f64::from(sample_rate);
    let left = (old.frames() as u64).saturating_sub(before.to) as f64;
    let late = (left / old_step).floor() as i64;
    let length = (piece.to.saturating_sub(piece.from) as f64 / step).floor() as i64;
    let most = length.min(piece.limit - run.start);
    let late = late.min(fade - early).min(most).max(0);
    // What is missing at one side is made up for at the other, but never before the one before
    // has come in itself.
    let came_in = match before.run.first {
        Edge::Crossed { samples, .. } => before.run.start + i64::from(samples),
        Edge::Open | Edge::Cut => before.run.start,
    };
    let early = (fade - late).min((piece.from as f64 / step).floor() as i64);
    let early = early.min(run.start - came_in).max(0);
    let Some(samples) = u32::try_from(early + late).ok().filter(|count| *count > 0) else {
        return false;
    };
    let edge = Edge::Crossed { samples, same };
    before.run.end = run.start + late;
    before.run.last = edge;
    run.start -= early;
    run.from = piece.from - (early as f64 * step).round() as u64;
    run.first = edge;
    true
}

/// What every clip plays, in order. `None` stands for one that is silent.
fn pieces<'a>(
    track: &'a Track,
    tempo: Tempo,
    sounds: &'a Sounds,
    sample_rate: u32,
    alone: Option<(ClipId, TakeId)>,
) -> impl Iterator<Item = Option<Piece<'a>>> {
    let samples_per_tick = tempo.samples_per_tick(sample_rate.into());
    let mut clips = track.sound_clips().peekable();
    let all = std::iter::from_fn(move || {
        let (id, clip) = clips.next()?;
        let start = clip.times.start as f64 * samples_per_tick;
        let next = clips.peek().map(|(_, next)| next.times.start);
        let limit = next.map_or(i64::MAX, |next| {
            (next as f64 * samples_per_tick).round() as i64
        });
        let take = alone.and_then(|(clip, take)| (clip == id).then_some(take));
        let take = take.filter(|take| {
            let takes = clip.takes.as_ref();
            takes.is_some_and(|takes| takes.take(*take).is_some())
        });
        let scale = f64::from(sample_rate) / f64::from(clip.sample_rate().max(1));
        let parts = clip.parts(take).into_iter().map(move |part| {
            let sound = sounds.long(&part.sound.file)?;
            let (since, length) = (
                part.content.start - clip.times.from,
                part.content.end - part.content.start,
            );
            let own = f64::from(part.sound.sample_rate) / f64::from(clip.sample_rate().max(1));
            let takes = clip.takes.as_ref().zip(part.take);
            let take = takes.and_then(|(takes, id)| takes.take(id));
            Some(Piece {
                name: &part.sound.name,
                is_recorded: take.is_some_and(|take| take.captured.is_some()),
                file: &part.sound.file,
                sound,
                at: start + since as f64 * scale,
                from: part.from,
                to: part
                    .from
                    .saturating_add((length as f64 * own).round() as u64),
                gain: 10_f32.powf(part.gain_db / 20.0),
                fade: part.fade as f64 * scale,
                limit,
            })
        });
        Some(parts)
    });
    all.flatten()
}
