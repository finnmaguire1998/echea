//! Decides whether a note plays this time round.
//!
//! Nothing here knows the time of day, and nothing is remembered from one pass to the next. So
//! whoever asks the same question gets the same answer: the audio thread, an export and the
//! interface.

/// How likely a note is to play on each pass of the loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chance {
    percent: u8,
    /// Stands for the song, the note and the repeat of its clip.
    key: u64,
}

impl Chance {
    /// It always plays.
    pub const ALWAYS: Self = Self {
        percent: 100,
        key: 0,
    };

    /// `seed` is saved in the song, and `note` is the id of the note. `repeat` counts how often
    /// its clip has started again at this place of the song, so that each repeat decides for
    /// itself.
    pub fn new(percent: u8, seed: u32, note: u64, repeat: u64) -> Self {
        let key = [note, repeat]
            .iter()
            .fold(mixed(seed.into()), |key, part| mixed(key ^ mixed(*part)));
        Self { percent, key }
    }

    /// Whether the note plays on this pass, counted as in
    /// [`Place::pass`](crate::player::Place::pass). Real-time safe.
    pub fn plays(&self, pass: i64) -> bool {
        // The upper half, as a share of 100.
        let roll = mixed(self.key ^ mixed(pass as u64)) >> 32;
        (roll * 100) >> 32 < u64::from(self.percent)
    }

    pub fn is_always(&self) -> bool {
        self.percent >= 100
    }
}

/// How many notes in a row are looked at to find the one that sounds. Only notes that the pedal
/// holds over others can need more than one, and no one plays this many of them. So this only
/// stops a song that was made to do harm from holding up the sound.
const MOST_LOOKED_AT: usize = 256;

/// A note of a pattern, by the places of its events.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Line {
    pub pitch: u8,
    pub velocity: u8,
    /// Its place in the list that the pattern was made of.
    pub note: u32,
    /// The places of the events that start and end it.
    pub start: usize,
    pub end: usize,
    pub start_tick: i64,
    pub end_tick: i64,
}

/// A note of a pattern that sounds at some place on some pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UnderWay {
    pub note: u32,
    pub velocity: u8,
    /// When it ends, or the next of its pitch takes its place.
    pub until: i64,
}

/// The chances of the notes in a pattern, where any is below 100%.
///
/// A note that may not play can start while another of its pitch sounds, which goes on if it
/// does not. So what is under way depends on the pass.
#[derive(Debug, Default)]
pub(crate) struct Chances {
    /// Of each note.
    chances: Vec<Chance>,
    /// In order of pitch, and then of their start. Of each: whether one before it may still
    /// sound when it starts.
    lines: Vec<(Line, bool)>,
}

impl Chances {
    pub fn new(chances: &[Chance]) -> Self {
        Self {
            chances: chances.to_vec(),
            lines: Vec::new(),
        }
    }

    /// Call this whenever the events change. Not for the audio thread.
    pub fn set_lines(&mut self, mut lines: Vec<Line>) {
        lines.sort_by_key(|line| (line.pitch, line.start));
        self.lines.clear();
        let mut last = (None, 0);
        for line in lines {
            if last.0 != Some(line.pitch) {
                last = (Some(line.pitch), 0);
            }
            self.lines.push((line, line.start < last.1));
            last.1 = last.1.max(line.end);
        }
    }

    /// Real-time safe.
    pub fn plays(&self, note: u32, pass: i64) -> bool {
        let chance = self.chances.get(note as usize);
        chance.is_none_or(|chance| chance.plays(pass))
    }

    /// The note of this pitch that sounds on this pass, if `next` is the next event of all.
    /// Real-time safe.
    pub fn under_way(&self, next: usize, pitch: u8, pass: i64) -> Option<UnderWay> {
        let is_past = |(line, _): &(Line, bool)| (line.pitch, line.start) < (pitch, next);
        let after = self.lines.partition_point(is_past);
        let (past, coming) = self.lines.split_at_checked(after)?;
        // The last that started and plays is the only one that can sound.
        let mut found = None;
        for (line, joins) in past.iter().rev().take(MOST_LOOKED_AT) {
            if line.pitch != pitch {
                break;
            }
            if self.plays(line.note, pass) {
                found = Some(line).filter(|line| line.end >= next);
                break;
            }
            if !joins {
                break;
            }
        }
        let found = found?;
        let coming = coming.iter().take(MOST_LOOKED_AT).map(|(line, _)| line);
        let cuts = coming
            .take_while(|line| line.pitch == pitch && line.start < found.end)
            .find(|line| self.plays(line.note, pass));
        Some(UnderWay {
            note: found.note,
            velocity: found.velocity,
            until: cuts.map_or(found.end_tick, |line| line.start_tick),
        })
    }
}

/// Spreads a number over all 64 bits, so that neighbours have nothing in common. This is the
/// last step of SplitMix64, which anyone may use.
fn mixed(number: u64) -> u64 {
    let mut mixed = number.wrapping_add(0x9E37_79B9_7F4A_7C15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^ (mixed >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSES: i64 = 10_000;

    fn count(chance: Chance) -> usize {
        (0..PASSES).filter(|pass| chance.plays(*pass)).count()
    }

    #[test]
    fn a_note_plays_as_often_as_its_chance_says() {
        for (seed, note) in [(0, 0), (0, 1), (1, 0), (77, 12_345), (u32::MAX, 3)] {
            for repeat in [0, 1, 2] {
                let times = |percent| count(Chance::new(percent, seed, note, repeat));
                assert!((3_800..=4_200).contains(&times(40)), "{}", times(40));
                assert!((9_800..=9_999).contains(&times(99)), "{}", times(99));
                assert!((1..=200).contains(&times(1)), "{}", times(1));
                assert_eq!((times(0), times(100)), (0, 10_000));
            }
        }
        assert_eq!(count(Chance::ALWAYS), 10_000);
    }

    #[test]
    fn a_higher_chance_only_adds_passes() {
        for pass in 0..1_000 {
            let plays = |percent| Chance::new(percent, 5, 6, 0).plays(pass);
            let plays: Vec<_> = (0..=100).map(plays).collect();
            assert!(plays.is_sorted(), "{pass}");
        }
    }

    /// If two notes agreed more or less often than by chance, they would sound tied together.
    #[test]
    fn notes_repeats_and_songs_decide_for_themselves() {
        let first = Chance::new(50, 1, 1, 0);
        for other in [
            Chance::new(50, 1, 2, 0),
            Chance::new(50, 1, 1, 1),
            Chance::new(50, 2, 1, 0),
            Chance::new(50, 1, 0, 1),
        ] {
            let same = (0..PASSES).filter(|pass| first.plays(*pass) == other.plays(*pass));
            let same = same.count();
            assert!((4_750..=5_250).contains(&same), "{same}");
        }
        // And so does each pass, whatever the one before it did.
        let same = (0..PASSES).filter(|pass| first.plays(*pass) == first.plays(pass + 1));
        let same = same.count();
        assert!((4_750..=5_250).contains(&same), "{same}");
    }

    /// A song must sound the same in every later version of the app.
    #[test]
    fn what_is_decided_never_changes() {
        let plays = |pass| Chance::new(50, 7, 42, 3).plays(pass);
        let passes: Vec<_> = (0..24).filter(|pass| plays(*pass)).collect();
        assert_eq!(passes, [1, 2, 6, 9, 12, 13, 14, 15, 17, 18, 21, 22, 23]);
    }
}
