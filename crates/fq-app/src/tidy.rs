//! Turns a line that was drawn freely into a few points.

/// The places in `line` to keep, so that straight lines between them are never further than
/// `near` above or below any part of it. `line` goes from left to right. With too many to
/// keep, those that matter most are kept, up to `most`.
pub fn tidied(line: &[(f64, f64)], near: f64, most: usize) -> Vec<usize> {
    if line.len() < 3 {
        return (0..line.len()).collect();
    }
    let furthest = |from: usize, to: usize| {
        let ([a, b], [c, d]) = ([line[from].0, line[from].1], [line[to].0, line[to].1]);
        let off = |i: usize| {
            let (x, y) = line[i];
            let share = if c > a { (x - a) / (c - a) } else { 0.0 };
            (y - (b + (d - b) * share)).abs()
        };
        let worst = (from + 1..to).map(|i| (off(i), i));
        worst.max_by(|a, b| a.0.total_cmp(&b.0))
    };
    let mut kept = vec![0, line.len() - 1];
    // What is furthest off between each pair that is kept.
    let mut worst = vec![furthest(0, line.len() - 1)];
    while kept.len() < most {
        let (mut place, mut found) = (0, None);
        for (i, off) in worst.iter().enumerate() {
            if let Some((off, at)) = off
                && *off > near
                && found.is_none_or(|(most, _)| *off > most)
            {
                (place, found) = (i, Some((*off, *at)));
            }
        }
        let Some((_, at)) = found else { break };
        kept.insert(place + 1, at);
        worst[place] = furthest(kept[place], at);
        worst.insert(place + 1, furthest(at, kept[place + 2]));
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_straight_line_keeps_only_its_ends() {
        let line: Vec<_> = (0..100)
            .map(|i| (f64::from(i), f64::from(i) * 2.0))
            .collect();
        assert_eq!(tidied(&line, 5.0, 64), [0, 99]);
    }

    #[test]
    fn it_stays_near_the_drawing() {
        let line: Vec<_> = (0..500)
            .map(|i| (f64::from(i), (f64::from(i) / 20.0).sin() * 300.0))
            .collect();
        let kept = tidied(&line, 5.0, 4096);
        assert!(kept.len() < 250, "{}", kept.len());
        for pair in kept.windows(2) {
            let ((a, b), (c, d)) = (line[pair[0]], line[pair[1]]);
            for (x, y) in &line[pair[0]..pair[1]] {
                assert!((y - (b + (d - b) * (x - a) / (c - a))).abs() <= 5.0);
            }
        }
        assert_eq!(tidied(&line, 5.0, 8).len(), 8);
    }
}
