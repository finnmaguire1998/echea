//! The words of a song: lines of text, each of which can start at a place in it.
//!
//! They are kept in the order that they are read. A line with no place yet stays where it was
//! typed.

use fq_time::bar_at;

use crate::Song;

/// One line of the words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordLine {
    pub text: String,
    /// Where it starts, in ticks from the start of the song. `None` until it is given.
    pub at: Option<i64>,
}

impl WordLine {
    /// The most lines that a song keeps.
    pub const MOST: usize = 2000;
    /// The most characters in a line.
    pub const LONGEST: usize = 500;

    pub fn new(text: impl Into<String>, at: Option<i64>) -> Self {
        Self {
            text: text.into(),
            at,
        }
    }

    /// Whether a song can have this line.
    pub fn is_allowed(&self) -> bool {
        self.at.is_none_or(|at| (0..Song::LONGEST).contains(&at))
            && self.text.chars().count() <= Self::LONGEST
            && !self.text.chars().any(char::is_control)
    }

    /// The bar that it starts in, counted from 1.
    pub fn bar(&self) -> Option<i64> {
        self.at.map(|at| bar_at(at) + 1)
    }
}

/// A change to the words: at this place, take out this many lines and put these in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub remove: usize,
    pub insert: Vec<WordLine>,
}

/// The change that makes `old` read as `text`, and keeps each line's place with its words.
/// `None` if nothing changes. Lines and characters past the limits are left out. `caret` is
/// the line that the caret is in afterwards, which tells apart lines that read the same.
pub fn retyped(old: &[WordLine], text: &str, caret: usize) -> Option<Splice> {
    let typed = text.split('\n').filter(|_| !text.is_empty());
    let new: Vec<String> = typed
        .take(WordLine::MOST)
        .map(|line| line.chars().take(WordLine::LONGEST).collect())
        .collect();
    let pairs = old.iter().zip(&new);
    let same = pairs.take_while(|(old, new)| old.text == **new).count();
    // Nothing changed below the caret.
    let start = same.min(caret);
    let pairs = old[start..].iter().rev().zip(new[start..].iter().rev());
    let end = pairs.take_while(|(old, new)| old.text == **new).count();
    let removed = &old[start..old.len() - end];
    let added = &new[start..new.len() - end];
    if removed.is_empty() && added.is_empty() {
        return None;
    }
    // Lines that only moved keep their own places.
    let mut used = vec![false; removed.len()];
    let mut places: Vec<Option<Option<i64>>> = added
        .iter()
        .map(|text| {
            let same = (0..removed.len()).find(|i| !used[*i] && removed[*i].text == *text);
            same.map(|i| {
                used[i] = true;
                removed[i].at
            })
        })
        .collect();
    // The rest go to the lines that changed, in the same order.
    let mut left = removed.iter().zip(&used).filter(|(_, used)| !**used);
    for (place, text) in places.iter_mut().zip(added) {
        if place.is_none() && !text.is_empty() {
            *place = left.next().map(|(line, _)| line.at);
        }
    }
    let insert = added.iter().zip(places);
    let insert = insert.map(|(text, at)| WordLine::new(text.as_str(), at.flatten()));
    Some(Splice {
        at: start,
        remove: removed.len(),
        insert: insert.collect(),
    })
}

/// The change that starts a line at a place, and moves it so that the lines with places stay
/// in order. Returns where the line is then.
pub fn timed(lines: &[WordLine], line: usize, at: Option<i64>) -> Option<(Splice, usize)> {
    let mut moved = lines.get(line)?.clone();
    if moved.at == at {
        return None;
    }
    moved.at = at;
    let to = at.map_or(line, |at| {
        let later = |other: &WordLine| other.at.is_some_and(|other| other > at);
        let earlier = |other: &WordLine| other.at.is_some_and(|other| other < at);
        let up = lines[..line].iter().position(later);
        let down = || lines[line + 1..].iter().rposition(earlier);
        up.or_else(|| down().map(|down| line + 1 + down))
            .unwrap_or(line)
    });
    let first = line.min(to);
    let mut insert = lines[first..=line.max(to)].to_vec();
    insert.remove(line - first);
    insert.insert(to - first, moved);
    let remove = insert.len();
    let splice = Splice {
        at: first,
        remove,
        insert,
    };
    Some((splice, to))
}

/// The line that is sung at `tick`: the one whose place was last passed.
pub fn present(lines: &[WordLine], tick: i64) -> Option<usize> {
    let passed = lines.iter().enumerate().filter_map(|(i, line)| {
        let at = line.at.filter(|at| *at <= tick)?;
        Some((at, i))
    });
    passed.max().map(|(_, i)| i)
}

/// Up to `most` lines with words that come after `present`, or from the start.
pub fn next(lines: &[WordLine], present: Option<usize>, most: usize) -> Vec<usize> {
    let from = present.map_or(0, |present| present + 1);
    let after = lines.iter().enumerate().skip(from);
    let with_words = after.filter(|(_, line)| !line.text.trim().is_empty());
    with_words.take(most).map(|(i, _)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fq_time::bar_start;

    use crate::{Command, EditError, History};

    fn line(text: &str, bar: i64) -> WordLine {
        WordLine::new(text, (bar > 0).then(|| bar_start(bar - 1)))
    }

    fn after(old: &[WordLine], splice: &Splice) -> Vec<WordLine> {
        let mut lines = old.to_vec();
        lines.splice(splice.at..splice.at + splice.remove, splice.insert.clone());
        lines
    }

    fn retype(old: &[WordLine], text: &str) -> Vec<WordLine> {
        retyped(old, text, usize::MAX).map_or_else(|| old.to_vec(), |splice| after(old, &splice))
    }

    #[test]
    fn a_pasted_text_is_split_into_lines() {
        let lines = retype(&[], "one\ntwo\n\nthree");
        let texts: Vec<_> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["one", "two", "", "three"]);
        assert_eq!(retype(&lines, ""), []);
        assert_eq!(retyped(&lines, "one\ntwo\n\nthree", 0), None);
    }

    #[test]
    fn only_the_lines_that_differ_are_replaced() {
        let old = [line("one", 1), line("two", 2), line("three", 3)];
        let splice = retyped(&old, "one\ntwos\nthree", 1).unwrap();
        assert_eq!((splice.at, splice.remove), (1, 1));
        assert_eq!(splice.insert, [line("twos", 2)]);
    }

    #[test]
    fn a_place_stays_with_its_words() {
        let old = [line("one", 1), line("two", 5)];
        // A line typed above, and one split in two.
        assert_eq!(
            retype(&old, "zero\none\ntwo"),
            [line("zero", 0), line("one", 1), line("two", 5)]
        );
        assert_eq!(
            retype(&old, "one\nt\nwo")[1..],
            [line("t", 5), line("wo", 0)]
        );
        // A Return before a line moves it down with its place.
        assert_eq!(
            retype(&old, "one\n\ntwo")[1..],
            [line("", 0), line("two", 5)]
        );
        // Two joined into one keep the first place.
        assert_eq!(retype(&old, "onetwo"), [line("onetwo", 1)]);
    }

    #[test]
    fn lines_and_characters_past_the_limits_are_left_out() {
        let long = "é".repeat(WordLine::LONGEST + 5);
        assert_eq!(
            retype(&[], &long)[0].text.chars().count(),
            WordLine::LONGEST
        );
        let many = "a\n".repeat(WordLine::MOST + 5);
        assert_eq!(retype(&[], &many).len(), WordLine::MOST);
    }

    #[test]
    fn a_bar_past_the_next_line_changes_their_places() {
        let old = [line("a", 1), line("b", 3), line("c", 5)];
        let moved = |line_at: usize, bar: i64| {
            let (splice, to) = timed(&old, line_at, Some(bar_start(bar - 1))).unwrap();
            let lines = after(&old, &splice);
            let texts: String = lines.iter().map(|line| line.text.as_str()).collect();
            (texts, to, lines[to].bar())
        };
        assert_eq!(moved(0, 2), ("abc".into(), 0, Some(2)));
        assert_eq!(moved(0, 4), ("bac".into(), 1, Some(4)));
        assert_eq!(moved(0, 9), ("bca".into(), 2, Some(9)));
        assert_eq!(moved(2, 2), ("acb".into(), 1, Some(2)));
        assert_eq!(timed(&old, 1, old[1].at), None);
        assert_eq!(timed(&old, 3, None), None);
    }

    #[test]
    fn a_line_without_a_bar_stays_where_it_is() {
        let old = [line("a", 1), line("b", 0), line("c", 5)];
        let (splice, to) = timed(&old, 1, Some(bar_start(1))).unwrap();
        assert_eq!((splice.at, splice.remove, to), (1, 1, 1));
        let (splice, to) = timed(&old, 0, None).unwrap();
        assert_eq!((to, after(&old, &splice)[0].at), (0, None));
    }

    #[test]
    fn the_present_line_is_the_one_whose_bar_was_last_passed() {
        let lines = [line("a", 2), line("", 0), line("b", 3), line("c", 4)];
        assert_eq!(present(&lines, 0), None);
        assert_eq!(present(&lines, bar_start(1)), Some(0));
        assert_eq!(present(&lines, bar_start(2) - 1), Some(0));
        assert_eq!(present(&lines, bar_start(2)), Some(2));
        assert_eq!(present(&lines, bar_start(40)), Some(3));
        assert_eq!(next(&lines, None, 2), [0, 2]);
        assert_eq!(next(&lines, Some(0), 2), [2, 3]);
        assert_eq!(next(&lines, Some(3), 2), [] as [usize; 0]);
    }

    #[test]
    fn typing_is_undone_and_a_bad_change_is_refused() {
        let mut history = History::new(Song::default());
        let splice = |at, remove, insert| Command::SpliceWords(Splice { at, remove, insert });
        history.apply(splice(0, 0, vec![line("a", 1)])).unwrap();
        history.end_step();
        history.apply(splice(0, 1, vec![line("ab", 1)])).unwrap();
        history.apply(splice(0, 1, vec![line("abc", 1)])).unwrap();
        assert!(history.undo());
        assert_eq!(history.song().words(), [line("a", 1)]);
        assert!(history.redo());
        assert_eq!(history.song().words(), [line("abc", 1)]);
        let mut song = Song::default();
        for bad in [
            splice(1, 0, Vec::new()),
            splice(0, 1, Vec::new()),
            splice(0, 0, vec![WordLine::new("a\nb", None)]),
            splice(0, 0, vec![WordLine::new("a", Some(Song::LONGEST))]),
            splice(0, 0, vec![line("a", 0); WordLine::MOST + 1]),
        ] {
            assert_eq!(song.apply(bad), Err(EditError::BadWords));
        }
        assert_eq!(song, Song::default());
    }

    #[test]
    fn deleting_one_of_two_lines_that_read_the_same_keeps_the_other_ones_place() {
        let old = [
            WordLine::new("la", Some(0)),
            WordLine::new("la", Some(3840)),
            WordLine::new("end", None),
        ];
        for (caret, kept) in [(0, Some(3840)), (1, Some(0))] {
            let splice = retyped(&old, "la\nend", caret).unwrap();
            assert_eq!(after(&old, &splice)[0].at, kept);
        }
    }
}
