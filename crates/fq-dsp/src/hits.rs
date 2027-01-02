//! Finds where something is struck in a sound, such as each drum of a beat. Not for the audio
//! thread.
//!
//! A hit is where the sound gets suddenly stronger at some frequencies. The sound is looked at
//! in short overlapping windows, and each is compared with the one before. A hi-hat is then
//! found even while a louder kick drum still rings, because they are at different frequencies.

use crate::spectrum::Spectrum;

/// A window is about this long, and a new one starts every quarter of that.
const WINDOW_SECONDS: f64 = 0.021;
/// No two hits are closer than this.
const APART_SECONDS: f64 = 0.05;
/// How far to each side of a window the usual amount of change is taken from.
const AROUND_SECONDS: f64 = 0.1;
/// How strongly quiet frequencies count beside loud ones.
const LIFT: f64 = 10.0;
/// How far a window must stand out, as a share of the strongest in the sound, with the
/// sensitivity at its lowest and at its highest.
const STANDS_OUT: (f64, f64) = (0.5, 0.01);
/// The loudness is followed in steps of this long, to find where a hit begins.
const STEP_SECONDS: f64 = 0.001;

/// A sound that has been listened to. Listening takes the most time, so this is kept while
/// the sensitivity is tried.
pub struct Hits<'a> {
    sound: &'a [f32],
    listened: &'a Listened,
}

/// What listening to a sound found out.
pub struct Listened {
    rate: f64,
    hop: usize,
    window: usize,
    change: Vec<f64>,
}

impl Listened {
    pub fn new(sound: &[f32], rate: u32) -> Self {
        let rate = f64::from(rate.max(1));
        let window = ((WINDOW_SECONDS * rate) as usize)
            .next_power_of_two()
            .max(64);
        let hop = window / 4;
        let change = change(sound, rate, window, hop);
        Self {
            rate,
            hop,
            window,
            change,
        }
    }

    /// The places where something is struck, as samples from the start, in order. `sound` is
    /// the one that was listened to. `sensitivity` goes from 0, which finds only the clearest
    /// hits, to 1, which finds the faintest too.
    pub fn hits(&self, sound: &[f32], sensitivity: f32) -> Vec<usize> {
        Hits {
            sound,
            listened: self,
        }
        .pick(sensitivity)
    }
}

/// Listens to a sound and picks its hits in one go. See [`Listened::hits`].
pub fn find(sound: &[f32], rate: u32, sensitivity: f32) -> Vec<usize> {
    Listened::new(sound, rate).hits(sound, sensitivity)
}

impl Hits<'_> {
    fn pick(&self, sensitivity: f32) -> Vec<usize> {
        let sound = self.sound;
        let Listened {
            rate,
            hop,
            window,
            ref change,
        } = *self.listened;
        let strongest = change.iter().copied().fold(0.0, f64::max);
        if strongest <= 0.0 {
            return Vec::new();
        }
        let sensitivity = f64::from(if sensitivity.is_finite() {
            sensitivity.clamp(0.0, 1.0)
        } else {
            0.5
        });
        let (least, most) = STANDS_OUT;
        // Evenly as a ratio, so that every part of the slider does as much.
        let over = strongest * least * (most / least).powf(sensitivity);
        let windows = |seconds: f64| ((seconds * rate / hop as f64).round() as usize).max(1);
        let (apart, around) = (windows(APART_SECONDS), windows(AROUND_SECONDS));
        let mut hits: Vec<usize> = Vec::new();
        for (i, &here) in change.iter().enumerate() {
            let near = &change[i.saturating_sub(apart)..(i + apart + 1).min(change.len())];
            if near.iter().any(|&other| other > here) {
                continue;
            }
            let mut usual =
                change[i.saturating_sub(around)..(i + around + 1).min(change.len())].to_vec();
            usual.sort_by(f64::total_cmp);
            if here - usual[usual.len() / 2] < over {
                continue;
            }
            // The window begins before the sound does, by all but what is new in it.
            let end = ((i + 1) * hop).min(sound.len());
            let place = begins(sound, rate, end.saturating_sub(window), end);
            if hits
                .last()
                .is_none_or(|&last| place >= last + (APART_SECONDS * rate) as usize)
            {
                hits.push(place);
            }
        }
        hits
    }
}

/// How much stronger each window is than the one before it, added up over the frequencies.
/// Window `i` ends after `(i + 1) * hop` samples. Before the sound there is silence.
fn change(sound: &[f32], rate: f64, window: usize, hop: usize) -> Vec<f64> {
    let mut before: Vec<f64> = Vec::new();
    let mut samples = vec![0.0; window];
    // A window past the end would hear the sound stop, which is not a hit.
    let count = sound.len() / hop;
    (0..count)
        .map(|i| {
            let end = (i + 1) * hop;
            samples.fill(0.0);
            let from = end.saturating_sub(window);
            let part = &sound[from.min(sound.len())..end.min(sound.len())];
            let at = window - (end - from);
            samples[at..at + part.len()].copy_from_slice(part);
            let spectrum = Spectrum::new([&samples, &samples], rate, window, 0);
            let now: Vec<f64> = spectrum
                .power
                .iter()
                .map(|power| (1.0 + LIFT * power.sqrt()).ln())
                .collect();
            let rise = now
                .iter()
                .enumerate()
                .map(|(f, &now)| (now - before.get(f).copied().unwrap_or(0.0)).max(0.0))
                .sum();
            before = now;
            rise
        })
        .collect()
}

/// Where the hit that a window found begins: a millisecond before the sound first rises a
/// fifth of the way to its loudest there. Fast changes count for more than loudness, so that a
/// low drum that still rings does not hide the start of the next hit.
fn begins(sound: &[f32], rate: f64, from: usize, to: usize) -> usize {
    let step = ((STEP_SECONDS * rate) as usize).max(1);
    // A little further, to reach the loudest of a hit that has only just begun.
    let to = (to + 10 * step).min(sound.len());
    let loudest = |part: std::ops::Range<usize>| {
        part.fold(0.0_f32, |most, i| {
            let before = i.checked_sub(1).map_or(0.0, |i| sound[i]);
            most.max((sound[i] - before).abs() + 0.1 * sound[i].abs())
        })
    };
    let starts: Vec<usize> = (from.min(to)..to).step_by(step).collect();
    let levels: Vec<f32> = starts
        .iter()
        .map(|&at| loudest(at..(at + step).min(to)))
        .collect();
    let earlier = loudest(from.saturating_sub(5 * step)..from.min(sound.len()));
    let top = levels.iter().copied().fold(0.0, f32::max);
    let line = earlier + (top - earlier) * 0.2;
    // The sharpest rise past the line, so that the tail of the hit before does not count.
    let mut last = earlier;
    for (&at, &level) in starts.iter().zip(&levels) {
        if level > line && level > last * 1.5 {
            return at.saturating_sub(step);
        }
        last = level;
    }
    let first = levels.iter().position(|&level| level > line);
    first.map_or(from, |i| starts[i].saturating_sub(step))
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    const RATE: u32 = 48_000;

    /// Bursts of a tone that die away, at these places and of these strengths.
    fn bursts(hits: &[(usize, f32, f32)], length: usize) -> Vec<f32> {
        let mut sound = vec![0.0; length];
        for &(at, hertz, size) in hits {
            for (i, sample) in sound[at..].iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                *sample += size * (-t * 30.0).exp() * (TAU * hertz * t).cos();
            }
        }
        sound
    }

    fn near(found: &[usize], places: &[usize]) -> bool {
        // Within 10 ms.
        found.len() == places.len() && found.iter().zip(places).all(|(a, b)| a.abs_diff(*b) <= 480)
    }

    #[test]
    fn each_hit_is_found_where_it_begins() {
        let places = [4_800, 16_800, 28_800, 40_800];
        let sound = bursts(&places.map(|at| (at, 200.0, 0.8)), 48_000);
        let found = find(&sound, RATE, 0.5);
        assert!(near(&found, &places), "{found:?}");
        assert!(
            found.iter().zip(places).all(|(&found, at)| found <= at),
            "a cut after its hit would lose its start: {found:?}"
        );
    }

    #[test]
    fn a_quiet_high_hit_is_found_while_a_low_one_rings() {
        let mut sound = bursts(&[(2_400, 60.0, 0.9)], 24_000);
        // A hi-hat is noise.
        let mut state = 1_u32;
        for (i, sample) in sound[5_400..].iter_mut().enumerate() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            *sample += 0.15 * (-(i as f32) / 900.0).exp() * noise;
        }
        let found = find(&sound, RATE, 0.7);
        assert!(near(&found, &[2_400, 5_400]), "{found:?}");
    }

    #[test]
    fn a_higher_sensitivity_finds_fainter_hits() {
        let hits = [(4_800, 300.0, 0.8), (24_000, 300.0, 0.03)];
        let sound = bursts(&hits, 48_000);
        assert_eq!(find(&sound, RATE, 0.0).len(), 1);
        assert_eq!(find(&sound, RATE, 1.0).len(), 2);
    }

    #[test]
    fn silence_and_a_steady_tone_have_no_hits_after_the_start() {
        assert!(find(&vec![0.0; 48_000], RATE, 1.0).is_empty());
        assert!(find(&[], RATE, 0.5).is_empty());
        let tone: Vec<f32> = (0..48_000)
            .map(|i| 0.5 * (TAU * 440.0 * i as f32 / RATE as f32).sin())
            .collect();
        let found = find(&tone, RATE, 0.5);
        assert!(found.iter().all(|&at| at < 480), "{found:?}");
    }
}
