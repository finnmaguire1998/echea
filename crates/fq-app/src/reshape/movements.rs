//! Slide and Wobble, which change only how notes move by themselves.

use std::{cmp::Reverse, collections::BTreeMap, f64::consts::TAU};

use fq_model::{Note, NoteId, NoteMoves};
use fq_time::TICKS_PER_QUARTER;

use super::{
    Change, Chosen, Random,
    curves::{TOGETHER, chords},
};

/// Slides each note to the pitch of the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slide {
    /// Where the slide starts, in percent of the note.
    pub begins: u32,
    /// Above 0 it moves late, and below 0 early.
    pub curve: i32,
}

impl Default for Slide {
    fn default() -> Self {
        Self {
            begins: 75,
            curve: 0,
        }
    }
}

/// The shape of a wobble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waveform {
    Sine,
    Triangle,
    Square,
    /// Another level for each wobble.
    Random,
}

/// What Wobble moves.
pub use fq_model::NoteMoveKind as Moving;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wobble {
    pub what: Moving,
    pub shape: Waveform,
    /// 0 for one wobble in a bar, then each twice as fast, up to 6 for 64 in a bar.
    pub speed: u32,
    pub triplet: bool,
    /// In cents or percent.
    pub amount: u32,
    pub centre: i32,
    /// Shares of the note, in percent. Together never more than 100.
    pub fade_in: u32,
    pub fade_out: u32,
    /// In percent of one wobble.
    pub shift: i32,
}

impl Default for Wobble {
    fn default() -> Self {
        Self {
            what: Moving::Pitch,
            shape: Waveform::Sine,
            speed: 4,
            triplet: false,
            amount: 30,
            centre: 0,
            fade_in: 25,
            fade_out: 0,
            shift: 0,
        }
    }
}

/// What the status line says when a note would need more points than it can hold.
pub const TOO_FAST: &str = "Some notes are too long to wobble this fast.";
/// The furthest that two points may be apart in pitch, in cents.
const FURTHEST: i32 = 4_800;
/// How far a stored line may be from the true shape where it is checked. Rounding and what
/// lies between the checks make up the rest of 1 cent or percent.
const NEARLY: f64 = 0.75;

/// Whether some note starts after another, so that there is somewhere to slide to.
pub fn has_next(notes: &[Note]) -> bool {
    let starts = || notes.iter().map(|note| note.start);
    let first = starts().min().unwrap_or(0);
    starts().any(|start| start - first > TOGETHER)
}

/// 5 milliseconds in ticks, which is long enough not to click.
fn click(tempo: f64) -> i64 {
    (tempo / 60.0 * TICKS_PER_QUARTER as f64 * 0.005) as i64
}

/// Adds the points that follow `value` closely up to the last of these times. The first
/// point must be there already. `false` if there would be too many.
fn follow(
    points: &mut Vec<(i64, i16)>,
    times: impl Iterator<Item = i64>,
    value: impl Fn(i64) -> f64,
) -> bool {
    let Some(&(mut from, mut low)) = points.last() else {
        return false;
    };
    // The slopes that stay close to every time since the last point.
    let (mut least, mut most) = (f64::NEG_INFINITY, f64::INFINITY);
    let mut before = None;
    for tick in times {
        if tick <= from {
            continue;
        }
        let here = value(tick);
        let slope = |to: f64, from: i64, low: i16| (to - f64::from(low)) / (tick - from) as f64;
        let straight = slope(here.round(), from, low);
        if let Some(end) = before
            && !(least..=most).contains(&straight)
        {
            points.push(end);
            (from, low) = end;
            (least, most) = (f64::NEG_INFINITY, f64::INFINITY);
        }
        least = least.max(slope(here - NEARLY, from, low));
        most = most.min(slope(here + NEARLY, from, low));
        before = Some((tick, here.round() as i16));
        if points.len() >= NoteMoves::MOST {
            return false;
        }
    }
    points.extend(before);
    points.len() <= NoteMoves::MOST
}

/// Takes out the points that say nothing.
fn tidy(points: Vec<(i64, i16)>) -> Vec<(i64, i16)> {
    let mut kept: Vec<(i64, i16)> = Vec::with_capacity(points.len());
    for point in points {
        while let [.., a, b] = kept[..] {
            let rise = |to: (i64, i16)| i128::from(to.1) - i128::from(a.1);
            let run = |to: (i64, i16)| i128::from(to.0 - a.0);
            if rise(b) * run(point) != rise(point) * run(b) {
                break;
            }
            kept.pop();
        }
        kept.push(point);
    }
    // Before the first point and after the last, the value is already what they say.
    while kept.len() > 1 && kept[0].1 == kept[1].1 {
        kept.remove(0);
    }
    while let [.., a, b] = kept[..] {
        if a.1 != b.1 {
            break;
        }
        kept.pop();
    }
    if let [(_, 0)] = kept[..] {
        kept.clear();
    }
    kept
}

/// The points of one slide, by `cents`, over a note of this length.
fn slide_points(length: i64, cents: i16, slide: Slide, click: i64) -> Vec<(i64, i16)> {
    if cents == 0 {
        return Vec::new();
    }
    let begins = length * i64::from(slide.begins) / 100;
    let begins = begins.min(length - click).max(0);
    let span = (length - begins) as f64;
    let bend = 4.0_f64.powf(f64::from(slide.curve) / 100.0);
    let value = |tick: i64| f64::from(cents) * ((tick - begins) as f64 / span).powf(bend);
    let mut points = vec![(begins, 0)];
    if slide.curve == 0 {
        points.push((length, cents));
    } else {
        // Times at which the value has changed by a quarter of a cent.
        let count = 4 * i64::from(cents.unsigned_abs());
        let times = (1..=count).map(|i| {
            let share = (i as f64 / count as f64).powf(1.0 / bend);
            begins + (share * span).round() as i64
        });
        // At most 4,800 cents make far fewer points than a note can hold.
        let fits = follow(&mut points, times, value);
        debug_assert!(fits);
    }
    points
}

/// `notes` are in order of start.
pub(super) fn slide(notes: &[(NoteId, Note)], chosen: &Chosen, slide: Slide) -> Change {
    let chords = chords(notes).map(|chord| {
        let mut chord = chord.to_vec();
        // From the top down.
        chord.sort_by_key(|(_, note)| (Reverse(note.pitch), note.start));
        chord
    });
    let chords: Vec<_> = chords.collect();
    let click = click(chosen.tempo);
    let mut change = Change::default();
    for pair in chords.windows(2) {
        let [from, to] = pair else { continue };
        for ((id, note), (_, next)) in from.iter().zip(to) {
            let cents = (i32::from(next.pitch) - i32::from(note.pitch)) * 100;
            let cents = cents.clamp(-FURTHEST, FURTHEST) as i16;
            let length = note.length.min(chosen.end - note.start);
            let points = slide_points(length, cents, slide, click);
            change.moves.push((*id, Moving::Pitch, points));
        }
    }
    change
}

/// One wobble of a note, in ticks.
fn wave_of(wobble: Wobble) -> f64 {
    let bar = 4.0 * TICKS_PER_QUARTER as f64;
    let wave = bar / f64::from(1_u32 << wobble.speed.min(6));
    if wobble.triplet {
        wave * 2.0 / 3.0
    } else {
        wave
    }
}

/// The level of one wobble of the random shape, from -1 to 1.
fn level(seed: u64, wave: i64) -> f64 {
    const WHOLE: i64 = 1 << 20;
    let start = Random(seed).next().wrapping_add(wave as u64);
    Random(start).around(WHOLE) as f64 / WHOLE as f64
}

/// The points of the wobble of a note of this length. `None` if there would be too many.
fn wobble_points(length: i64, wobble: Wobble, chosen: &Chosen) -> Option<Vec<(i64, i16)>> {
    let range = wobble.what.values();
    let (lowest, highest) = (f64::from(*range.start()), f64::from(*range.end()));
    let amount = f64::from(wobble.amount);
    let centre = f64::from(wobble.centre);
    if wobble.amount == 0 {
        let centre = centre.clamp(lowest, highest) as i16;
        return Some(tidy(vec![(0, centre)]));
    }
    let wave = wave_of(wobble);
    let waves = (length as f64 / wave).ceil() as i64;
    if waves > NoteMoves::MOST as i64 {
        return None;
    }
    let shift = f64::from(wobble.shift) / 100.0;
    let edge = (click(chosen.tempo) as f64 / wave).min(0.25);
    let shape = |tick: i64| {
        let phase = tick as f64 / wave + shift;
        let part = phase - phase.floor();
        let triangle = if part < 0.25 {
            4.0 * part
        } else if part < 0.75 {
            2.0 - 4.0 * part
        } else {
            4.0 * part - 4.0
        };
        match wobble.shape {
            Waveform::Sine => (TAU * part).sin(),
            Waveform::Triangle => triangle,
            Waveform::Square => (triangle / (2.0 * edge)).clamp(-1.0, 1.0),
            // It holds, and at the end moves to the next.
            Waveform::Random => {
                let now = phase.floor() as i64;
                let held = level(chosen.seed, now);
                let moved = ((part - (1.0 - edge)) / edge).max(0.0);
                held + (level(chosen.seed, now + 1) - held) * moved
            }
        }
    };
    let ramp = |from_edge: i64, share: u32| {
        let over = length as f64 * f64::from(share) / 100.0;
        if over > 0.0 {
            (from_edge as f64 / over).min(1.0)
        } else {
            1.0
        }
    };
    let value = |tick: i64| {
        let fades = ramp(tick, wobble.fade_in) * ramp(length - tick, wobble.fade_out);
        (centre + amount * shape(tick) * fades).clamp(lowest, highest)
    };
    // Where the line has a corner, so that a point belongs there.
    let corners: &[f64] = match wobble.shape {
        Waveform::Sine => &[],
        Waveform::Triangle => &[0.25, 0.75],
        Waveform::Square => &[
            edge / 2.0,
            0.5 - edge / 2.0,
            0.5 + edge / 2.0,
            1.0 - edge / 2.0,
        ],
        Waveform::Random => &[0.0, 1.0 - edge],
    };
    let mut stops = vec![
        length,
        length * i64::from(wobble.fade_in) / 100,
        length - length * i64::from(wobble.fade_out) / 100,
    ];
    for k in -2..=waves + 1 {
        let ticks = corners
            .iter()
            .map(|corner| (k as f64 + corner - shift) * wave);
        stops.extend(ticks.map(|tick| tick.round() as i64));
    }
    stops.retain(|tick| (1..=length).contains(tick));
    stops.sort_unstable();
    stops.dedup();
    // Close enough together that the value changes by about 1 from one to the next.
    let in_a_wave = (7.0 * amount).max(64.0);
    let apart = ((wave / in_a_wave) as i64).max(1);
    let mut points = vec![(0, value(0).round() as i16)];
    let mut from = 0;
    for stop in stops {
        let count = (stop - from + apart - 1) / apart;
        let times = (1..=count).map(|i| (from + i * apart).min(stop));
        if !follow(&mut points, times, value) {
            return None;
        }
        from = stop;
    }
    Some(tidy(points))
}

pub(super) fn wobble(notes: &[(NoteId, Note)], chosen: &Chosen, wobble: Wobble) -> Change {
    let mut change = Change::default();
    // Equal notes wobble alike, so each length is worked out once.
    let mut made = BTreeMap::new();
    for (id, note) in notes {
        let length = note.length.min(chosen.end - note.start);
        let points = made
            .entry(length)
            .or_insert_with(|| wobble_points(length, wobble, chosen));
        match points {
            Some(points) => change.moves.push((*id, wobble.what, points.clone())),
            None => change.notice = Some(TOO_FAST),
        }
    }
    change
}

#[cfg(test)]
mod tests;
