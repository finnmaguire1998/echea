//! Where things are in the picture of an equaliser, for the apps that draw one. Places go
//! from 0 to 1, from the bottom left.

use crate::equaliser::{Point, response};

/// Where 100 Hz, 1 kHz and 10 kHz are from left to right.
pub const MARKS: &[(f32, &str)] = &[(0.23299, "100"), (0.56632, "1k"), (0.89966, "10k")];
/// The marks from the bottom to the top.
pub const HEIGHTS: &[(f32, &str)] = &[(0.8, "+12"), (0.5, ""), (0.2, "−12")];
/// The height of 0 dB.
pub const MIDDLE: f32 = 0.5;
/// How far the picture goes up and down, in dB.
pub const MOST_DB: f32 = 20.0;
/// The curves are worked out for this, the usual rate of a sound device. At 44.1 kHz only
/// the very top differs a little.
pub const CURVE_RATE: f32 = 48_000.0;
/// Enough for a narrow point between two steps.
const STEPS: usize = 320;
/// Where the picture starts, in hertz, and how many times ten it goes up from there.
pub const LOWEST: f32 = 20.0;
const OCTAVES_TEN: f32 = 3.0;

/// The frequency this far from left to right.
pub fn hertz_at(x: f32) -> f32 {
    LOWEST * 10_f32.powf(OCTAVES_TEN * x)
}

/// Where a frequency is from left to right.
pub fn across(hertz: f32) -> f32 {
    (hertz / LOWEST).log10() / OCTAVES_TEN
}

/// To a tenth of a dB, which is finer than anyone hears.
pub fn rounded(db: f32) -> f32 {
    (db * 10.0).round() / 10.0
}

/// How high a gain is.
pub fn height(db: f32) -> f32 {
    (MIDDLE + db / (2.0 * MOST_DB)).clamp(0.0, 1.0)
}

/// The gain at a height, to a tenth of a dB.
pub fn db_at(height: f32) -> f32 {
    rounded((height - MIDDLE) * 2.0 * MOST_DB)
}

/// Whether a point of this type can be turned up or down. The others take their part of the
/// sound away. A number that is no type counts as the last one.
pub fn has_gain(shape: f32) -> bool {
    shape < 3.0
}

/// Where a point is in the picture.
pub fn place_of(point: Point) -> [f32; 2] {
    let db = if has_gain(point.shape) {
        point.gain_db
    } else {
        0.0
    };
    [across(point.hertz), height(db)]
}

/// The points of a line through what `height` gives at each frequency, and through those in
/// `also`, where the curve turns sharply.
pub fn curve(
    steps: usize,
    also: impl IntoIterator<Item = f32>,
    height: impl Fn(f32) -> f32,
) -> Vec<[f32; 2]> {
    let mut line: Vec<_> = (0..=steps)
        .map(|i| {
            let x = i as f32 / steps as f32;
            [x, height(hertz_at(x))]
        })
        .collect();
    for hertz in also {
        let x = across(hertz);
        if (0.0..=1.0).contains(&x) {
            let place = line.partition_point(|point| point[0] < x);
            line.insert(place, [x, height(hertz)]);
        }
    }
    line
}

/// The line of all the points together, exactly as it is heard, without Level.
pub fn line(points: &[Point]) -> Vec<[f32; 2]> {
    let heard = response(points, CURVE_RATE);
    let middles = points.iter().map(|point| point.hertz);
    curve(STEPS, middles, |hertz| height(heard(hertz)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frequency_and_its_place_agree() {
        for hertz in [20.0, 100.0, 1_000.0, 20_000.0] {
            let there = hertz_at(across(hertz));
            assert!((there - hertz).abs() < hertz * 1e-5, "{hertz}: {there}");
        }
        for (at, word) in MARKS {
            let hertz = hertz_at(*at);
            let wanted = match *word {
                "100" => 100.0,
                "1k" => 1_000.0,
                _ => 10_000.0,
            };
            assert!((hertz - wanted).abs() < wanted * 0.001, "{word}");
        }
    }

    #[test]
    fn a_height_and_its_gain_agree_and_stay_in_the_picture() {
        assert_eq!(height(0.0), MIDDLE);
        assert_eq!(db_at(height(7.5)), 7.5);
        assert_eq!((height(99.0), height(-99.0)), (1.0, 0.0));
    }

    #[test]
    fn the_line_of_no_points_is_level() {
        assert!(line(&[]).iter().all(|point| point[1] == MIDDLE));
        let bell = Point {
            shape: 0.0,
            hertz: 1_000.0,
            gain_db: 6.0,
            octaves: 1.0,
        };
        let line = line(&[bell]);
        let top = line.iter().fold(0.0_f32, |top, point| top.max(point[1]));
        assert!((top - height(6.0)).abs() < 0.001);
        assert_eq!(place_of(bell)[1], height(6.0));
    }
}
