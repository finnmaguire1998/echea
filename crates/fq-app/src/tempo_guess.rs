//! Guesses the tempo of something that was played freely, from when its notes started. It knows
//! nothing about the screen or the song.

/// The tempos that it can find, in beats a minute.
const SLOWEST: u32 = 80;
const FASTEST: u32 = 160;
/// Notes this close together were meant as one chord. In seconds.
const CHORD: f64 = 0.05;
/// With fewer starts than this, there is no telling.
const FEWEST: usize = 4;
/// Steady playing is at most this far from the beat, in seconds: one note, and all of them
/// together as a root mean square.
const FURTHEST: f64 = 0.06;
const SPREAD: f64 = 0.026;
/// A grid that the playing is less likely with than this does not count.
const UNLIKELY: f64 = -1.4;

/// How unevenly a steady player starts notes, in seconds, as a standard deviation.
const UNEVEN: f64 = 0.018;

/// How usual it is for two notes to start this many sixteenths apart.
fn weight(sixteenths: i64) -> f64 {
    match sixteenths {
        4 => 1.0,
        2 => 0.8,
        8 => 0.45,
        1 => 0.8,
        6 => 0.2,
        3 => 0.15,
        16 => 0.1,
        12 => 0.08,
        _ => 0.005,
    }
}

/// A grid of sixteenths that was laid over the playing.
struct Fit {
    /// Seconds to a sixteenth.
    sixteenth: f64,
    /// How likely the playing is with this grid. Higher is better.
    score: f64,
    /// The root mean square of how far the notes are from the grid, in seconds.
    spread: f64,
    furthest: f64,
}

/// The slope and the value at 0 of the line that is nearest to these points.
fn line(places: &[f64], times: &[f64]) -> Option<(f64, f64)> {
    let count = places.len() as f64;
    let mean = |values: &[f64]| values.iter().sum::<f64>() / count;
    let (x, y) = (mean(places), mean(times));
    let over: f64 = places.iter().map(|p| (p - x) * (p - x)).sum();
    let both: f64 = places
        .iter()
        .zip(times)
        .map(|(p, t)| (p - x) * (t - y))
        .sum();
    (over > 0.0).then_some((both / over, y - both / over * x))
}

/// The likeliest places of the notes on a grid, in sixteenths, each after the one before.
/// A note is tried at the place nearest to it and at the one on each side of that.
fn places(times: &[f64], sixteenth: f64, start: f64) -> Option<(Vec<i64>, f64)> {
    let off = |time: f64, place: i64| {
        let off = (time - start - place as f64 * sixteenth) / UNEVEN;
        off * off / 2.0
    };
    // For each note and each of its three places: the best score up to there, the place, and
    // which of the three the note before was at.
    let mut table: Vec<[(f64, i64, usize); 3]> = Vec::with_capacity(times.len());
    for time in times {
        let nearest = ((time - start) / sixteenth).round() as i64;
        let row = std::array::from_fn(|choice| {
            let place = nearest + choice as i64 - 1;
            let Some(before) = table.last() else {
                // The first note is on a beat.
                let score = if place == 0 { 0.0 } else { f64::NEG_INFINITY };
                return (score - off(*time, place), place, 0);
            };
            let from = before.iter().enumerate().map(|(index, (score, last, _))| {
                let step = place - last;
                let usual = if step > 0 {
                    weight(step).ln()
                } else {
                    f64::NEG_INFINITY
                };
                (score + usual, index)
            });
            let (score, index) = from
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or((f64::NEG_INFINITY, 0));
            (score - off(*time, place), place, index)
        });
        table.push(row);
    }
    let last = table.last()?.iter().enumerate();
    let (mut choice, score) = last
        .map(|(index, (score, ..))| (index, *score))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut places = vec![0; times.len()];
    for (place, row) in places.iter_mut().zip(&table).rev() {
        (_, *place, choice) = row[choice];
    }
    score.is_finite().then_some((places, score))
}

/// Lays a grid over the notes, starting at this many seconds to a sixteenth, and then moves
/// it to where it suits them best.
fn fit(times: &[f64], first_guess: f64) -> Option<Fit> {
    let (mut sixteenth, mut start) = (first_guess, 0.0);
    for _ in 0..3 {
        let (found, _) = places(times, sixteenth, start)?;
        let found: Vec<f64> = found.into_iter().map(|place| place as f64).collect();
        (sixteenth, start) = line(&found, times)?;
        if sixteenth <= 0.0 {
            return None;
        }
    }
    let (found, score) = places(times, sixteenth, start)?;
    let off = found
        .iter()
        .zip(times)
        .map(|(place, time)| (time - start - *place as f64 * sixteenth).abs());
    let squares: f64 = off.clone().map(|off| off * off).sum();
    Some(Fit {
        sixteenth,
        score: score / times.len() as f64,
        spread: (squares / times.len() as f64).sqrt(),
        furthest: off.fold(0.0, f64::max),
    })
}

/// The tempo in whole beats a minute, between 80 and 160, of notes that started at these times.
/// Playing that is faster or slower comes out at half or twice its speed. `None` if it cannot
/// be told. The first note is taken to be on a beat.
pub fn guess(starts_nanos: &[u64]) -> Option<f64> {
    let mut times: Vec<f64> = Vec::new();
    let mut sorted = starts_nanos.to_vec();
    sorted.sort_unstable();
    let first = *sorted.first()?;
    for start in sorted {
        let time = (start - first) as f64 / 1e9;
        if times.last().is_none_or(|last| time - last > CHORD) {
            times.push(time);
        }
    }
    if times.len() < FEWEST {
        return None;
    }
    let tempos = (SLOWEST * 2..=FASTEST * 2).map(|half| f64::from(half) / 2.0);
    let fits = tempos.filter_map(|bpm| {
        let fit = fit(&times, 15.0 / bpm)?;
        let tempo = (15.0 / fit.sixteenth).round();
        let sensible = (f64::from(SLOWEST)..=f64::from(FASTEST)).contains(&tempo)
            && fit.score >= UNLIKELY
            && fit.spread <= SPREAD
            && fit.furthest <= FURTHEST;
        sensible.then_some((fit.score, tempo))
    });
    fits.max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, tempo)| tempo)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small repeatable source of unevenness, from -1 to 1.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 40) as f64 / f64::from(1 << 23) - 1.0
        }
    }

    /// Starts of notes of these lengths in beats, played round `times` times, each up to
    /// `uneven` seconds early or late.
    fn played(bpm: f64, beats: &[f64], times: usize, uneven: f64, seed: u64) -> Vec<u64> {
        let mut noise = Noise(seed);
        let mut at = 1.0;
        let mut starts = Vec::new();
        for length in beats.iter().cycle().take(beats.len() * times) {
            starts.push(((at + noise.next() * uneven) * 1e9) as u64);
            at += length * 60.0 / bpm;
        }
        starts
    }

    /// Quarters, eighths and a mix of both with longer ones.
    const RHYTHMS: [&[f64]; 4] = [
        &[1.0; 8],
        &[0.5; 16],
        &[1.0, 0.5, 0.5, 1.0, 1.0],
        &[1.5, 0.5, 1.0, 0.5, 0.5],
    ];

    /// How often to play a rhythm round to fill four bars.
    fn four_bars(beats: &[f64]) -> usize {
        (16.0 / beats.iter().sum::<f64>()).round() as usize
    }

    /// Whether the guess is the tempo, or half or twice it where that is the only way into
    /// the range.
    fn is_right(bpm: f64, found: Option<f64>) -> bool {
        let wanted = [bpm, bpm * 2.0, bpm / 2.0];
        let wanted = wanted.into_iter().find(|t| (80.0..=160.0).contains(t));
        found.zip(wanted).is_some_and(|(f, w)| (f - w).abs() <= 1.0)
    }

    #[test]
    fn steady_playing_gives_the_tempo() {
        for bpm in [70.0, 96.0, 128.0, 174.0] {
            for beats in RHYTHMS {
                let found = guess(&played(bpm, beats, four_bars(beats), 0.0, 0));
                assert!(is_right(bpm, found), "{bpm} {beats:?} gave {found:?}");
            }
        }
    }

    #[test]
    fn up_to_thirty_milliseconds_of_unevenness_still_passes() {
        let mut wrong = Vec::new();
        for bpm in [70.0, 96.0, 128.0, 174.0] {
            for beats in RHYTHMS {
                for seed in 0..200 {
                    let found = guess(&played(bpm, beats, four_bars(beats), 0.03, seed));
                    if !is_right(bpm, found) {
                        wrong.push((bpm, beats, seed, found));
                    }
                }
            }
        }
        // A few of the most uneven recordings cannot be told apart from another speed.
        assert!(wrong.len() <= 2, "{} of 3200: {wrong:?}", wrong.len());
    }

    #[test]
    fn a_chord_counts_once() {
        let mut starts = played(96.0, &[1.0; 8], 1, 0.0, 0);
        starts.extend(starts.clone().iter().map(|start| start + 10_000_000));
        assert_eq!(guess(&starts), Some(96.0));
    }

    #[test]
    fn too_little_or_too_uneven_playing_gives_none() {
        assert_eq!(guess(&[]), None);
        assert_eq!(guess(&played(96.0, &[1.0; 3], 1, 0.0, 0)), None);
        let mut told = 0;
        for seed in 0..200 {
            let mut noise = Noise(seed);
            let mut at = 0;
            let starts: Vec<u64> = (0..12)
                .map(|_| {
                    at += (550.0 + 450.0 * noise.next()) as u64 * 1_000_000;
                    at
                })
                .collect();
            told += usize::from(guess(&starts).is_some());
        }
        assert!(told <= 12, "{told} of 200 random ones were given a tempo");
    }
}
