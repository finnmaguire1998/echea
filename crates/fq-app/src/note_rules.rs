//! Which notes are alike. Rules take notes and give the ids of those that fit them all, so
//! they can be checked without a window. Choosing notes never changes the song.

use std::{collections::BTreeSet, ops::RangeInclusive};

use fq_model::{Note, NoteId};
use fq_time::{bar_at, bar_start};

/// What a note must be like. Rules that are left as they are let every note through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    /// One bit for each MIDI pitch that fits, or any pitch.
    pub pitches: Option<u128>,
    pub loudness: RangeInclusive<u8>,
    /// In ticks.
    pub length: RangeInclusive<i64>,
    /// Keeps every nth note of those that fit the other rules, and which of them is first,
    /// counted from 0. Notes are counted by when they start, the lowest first.
    pub every: Option<(usize, usize)>,
    /// Where in its bar a note must start, in ticks from the start of the bar. The end is not
    /// included.
    pub within: Option<(i64, i64)>,
    /// Chooses exactly the notes that the other rules do not.
    pub turned: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            pitches: None,
            loudness: 0..=u8::MAX,
            length: 0..=i64::MAX,
            every: None,
            within: None,
            turned: false,
        }
    }
}

impl Rules {
    /// The ids of the notes that fit.
    pub fn matching<'a>(
        &self,
        notes: impl IntoIterator<Item = &'a (NoteId, Note)>,
    ) -> BTreeSet<NoteId> {
        let notes: Vec<_> = notes.into_iter().collect();
        let mut fit: Vec<_> = notes.iter().filter(|(_, note)| self.fits(note)).collect();
        if let Some((every, first)) = self.every {
            fit.sort_by_key(|(id, note)| (note.start, note.pitch, *id));
            fit = fit.into_iter().skip(first).step_by(every.max(1)).collect();
        }
        let fit: BTreeSet<_> = fit.into_iter().map(|(id, _)| *id).collect();
        if !self.turned {
            return fit;
        }
        let ids = notes.iter().map(|(id, _)| *id);
        ids.filter(|id| !fit.contains(id)).collect()
    }

    /// Whether a note fits every rule that it can be judged by on its own.
    fn fits(&self, note: &Note) -> bool {
        let pitch = self
            .pitches
            .is_none_or(|pitches| note.pitch < 128 && pitches & (1 << note.pitch) != 0);
        let place = note.start - bar_start(bar_at(note.start));
        pitch
            && self.loudness.contains(&note.velocity)
            && self.length.contains(&note.length)
            && self
                .within
                .is_none_or(|(from, to)| (from..to).contains(&place))
    }
}

#[cfg(test)]
mod tests {
    use fq_time::TICKS_PER_QUARTER;

    use super::*;

    const BAR: i64 = 4 * TICKS_PER_QUARTER;

    /// A small generator of numbers that are always the same.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }
    }

    fn part(numbers: &mut Numbers) -> Vec<(NoteId, Note)> {
        let count = numbers.below(60);
        (0..count)
            .map(|id| {
                let note = Note {
                    pitch: 48 + numbers.below(30) as u8,
                    velocity: 1 + numbers.below(127) as u8,
                    start: numbers.below(64) as i64 * BAR / 16,
                    length: (1 + numbers.below(16) as i64) * BAR / 16,
                };
                (NoteId::new(id), note)
            })
            .collect()
    }

    fn rules(numbers: &mut Numbers) -> Rules {
        let mut rules = Rules::default();
        if numbers.below(2) == 0 {
            let pitches = (0..8).map(|_| 1_u128 << (48 + numbers.below(30)));
            rules.pitches = Some(pitches.fold(0, |all, one| all | one));
        }
        if numbers.below(2) == 0 {
            let low = numbers.below(100) as u8;
            rules.loudness = low..=low + numbers.below(60) as u8;
        }
        if numbers.below(2) == 0 {
            let low = (1 + numbers.below(8) as i64) * BAR / 16;
            rules.length = low..=low + numbers.below(8) as i64 * BAR / 16;
        }
        if numbers.below(2) == 0 {
            let every = [2, 3, 4, 8][numbers.below(4) as usize];
            rules.every = Some((every, numbers.below(every as u64) as usize));
        }
        if numbers.below(2) == 0 {
            let from = numbers.below(4) as i64 * BAR / 4;
            rules.within = Some((from, from + BAR / 4));
        }
        rules.turned = numbers.below(2) == 0;
        rules
    }

    /// The same, written out as plainly as can be.
    fn check(rules: &Rules, notes: &[(NoteId, Note)]) -> BTreeSet<NoteId> {
        let mut ordered = notes.to_vec();
        ordered.sort_by_key(|(id, note)| (note.start, note.pitch, *id));
        let mut counted = 0;
        let mut chosen = BTreeSet::new();
        for (id, note) in ordered {
            let mut fits = true;
            if let Some(pitches) = rules.pitches {
                fits &= pitches >> note.pitch & 1 == 1;
            }
            fits &= note.velocity >= *rules.loudness.start();
            fits &= note.velocity <= *rules.loudness.end();
            fits &= note.length >= *rules.length.start();
            fits &= note.length <= *rules.length.end();
            if let Some((from, to)) = rules.within {
                let place = note.start % BAR;
                fits &= place >= from && place < to;
            }
            if fits && let Some((every, first)) = rules.every {
                fits = counted >= first && (counted - first) % every == 0;
                counted += 1;
            }
            if fits != rules.turned {
                chosen.insert(id);
            }
        }
        chosen
    }

    #[test]
    fn a_thousand_random_parts_give_what_a_plain_check_finds() {
        let mut numbers = Numbers(0x9e37_79b9);
        for part_number in 0..1000 {
            let notes = part(&mut numbers);
            let rules = rules(&mut numbers);
            assert_eq!(
                rules.matching(&notes),
                check(&rules, &notes),
                "part {part_number}: {rules:?}"
            );
        }
    }

    #[test]
    fn turning_round_twice_gives_the_first_choice_back() {
        let mut numbers = Numbers(7);
        for _ in 0..1000 {
            let notes = part(&mut numbers);
            let mut rules = rules(&mut numbers);
            let first = rules.matching(&notes);
            rules.turned = !rules.turned;
            let other = rules.matching(&notes);
            assert!(first.is_disjoint(&other));
            assert_eq!(first.len() + other.len(), notes.len());
            rules.turned = !rules.turned;
            assert_eq!(rules.matching(&notes), first);
        }
    }

    #[test]
    fn four_thousand_notes_are_matched_within_a_frame() {
        let mut numbers = Numbers(11);
        let notes: Vec<_> = (0..4096)
            .map(|id| {
                let mut note = part(&mut Numbers(id + 1)).first().map_or(
                    Note {
                        pitch: 60,
                        velocity: 80,
                        start: 0,
                        length: BAR,
                    },
                    |(_, note)| *note,
                );
                note.start = numbers.below(4096) as i64 * BAR / 16;
                (NoteId::new(id), note)
            })
            .collect();
        let rules = Rules {
            every: Some((2, 0)),
            ..Rules::default()
        };
        let start = std::time::Instant::now();
        let chosen = rules.matching(&notes);
        let took = start.elapsed();
        println!("4096 notes matched in {took:?}");
        assert_eq!(chosen.len(), 2048);
        assert!(took.as_millis() < 16, "{took:?}");
    }

    #[test]
    fn plain_rules_choose_every_note() {
        let notes = part(&mut Numbers(3));
        assert_eq!(Rules::default().matching(&notes).len(), notes.len());
    }
}
