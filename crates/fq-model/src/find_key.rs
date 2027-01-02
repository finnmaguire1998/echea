//! Which key the notes of a song are most likely in.

use std::collections::BTreeSet;

use crate::{Key, NoteId, Scale, Song, TrackId};

/// The fewest different notes, by name, that say anything about the key.
const FEWEST: usize = 4;
/// The most keys that are offered.
const OFFERED: usize = 3;

/// A key that the notes could be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LikelyKey {
    pub key: Key,
    /// How many notes are not in it.
    pub outside: usize,
}

/// A note that is heard, where it is heard in the song.
struct Heard {
    id: NoteId,
    class: u8,
    pitch: u8,
    start: i64,
    end: i64,
}

/// The notes that are heard, on the tracks that `ignored` does not say, once for each time
/// that a clip repeats them.
fn heard(song: &Song, ignored: impl Fn(TrackId) -> bool) -> Vec<Heard> {
    let mut all = Vec::new();
    for (track, contents) in song.tracks() {
        if ignored(track) {
            continue;
        }
        for (_, clip) in contents.clips() {
            for pass in clip.times().passes() {
                for (id, note) in clip.notes() {
                    if !pass.content.contains(&note.start) || !clip.is_on(id) {
                        continue;
                    }
                    let start = pass.at + (note.start - pass.content.start);
                    let length = note.end().min(pass.content.end) - note.start;
                    all.push(Heard {
                        id,
                        class: note.pitch % 12,
                        pitch: note.pitch,
                        start,
                        end: start + length,
                    });
                }
            }
        }
    }
    all
}

/// Up to three major and minor keys, the likeliest first. Longer notes count for more. Empty
/// if there are too few different notes to tell.
pub fn likely_keys(song: &Song, ignored: impl Fn(TrackId) -> bool) -> Vec<LikelyKey> {
    let notes = heard(song, ignored);
    // How long each of the twelve is heard.
    let mut weight = [0i64; 12];
    for note in &notes {
        weight[usize::from(note.class)] += note.end - note.start;
    }
    let total: i64 = weight.iter().sum();
    if weight.iter().filter(|weight| **weight > 0).count() < FEWEST {
        return Vec::new();
    }
    // A tune starts on its lowest first note and comes to rest on its lowest last one.
    let first = notes.iter().min_by_key(|note| (note.start, note.pitch));
    let last = notes
        .iter()
        .max_by_key(|note| (note.end, u8::MAX - note.pitch));
    let (first, last) = (first.map(|note| note.class), last.map(|note| note.class));

    let keys = [Scale::Major, Scale::Minor]
        .into_iter()
        .flat_map(|scale| (0..12).map(move |root| Key::new(root, scale)));
    let mut scored: Vec<_> = keys
        .map(|key| {
            let home = key.root();
            let third = if key.scale == Scale::Major { 4 } else { 3 };
            let of = |above: u8| weight[usize::from((home + above) % 12)];
            let inside: i64 = (0..12)
                .filter(|class| key.contains(*class))
                .map(|class| weight[usize::from(class)])
                .sum();
            // Twentieths of the whole: notes in and out, then how much the home chord is
            // heard, then how the tune begins and ends.
            let mut score = 20 * (inside - (total - inside)) + 10 * of(0);
            score += 5 * (of(third) + of(7));
            score += if first == Some(home) { 2 * total } else { 0 };
            score += if last == Some(home) { 6 * total } else { 0 };
            let rests = inside == total && last == Some(home);
            (rests, score, key)
        })
        .collect();
    // Stable, so of two that are as likely, the major and then the lower comes first.
    scored.sort_by_key(|(rests, score, _)| std::cmp::Reverse((*rests, *score)));
    let offered = scored.into_iter().take(OFFERED).map(|(_, _, key)| {
        let outside = notes.iter().filter(|note| !key.contains(note.class));
        let outside = outside.map(|note| note.id).collect::<BTreeSet<_>>().len();
        LikelyKey { key, outside }
    });
    offered.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, ClipTimes, Command, History, Note, Track};
    use fq_time::TICKS_PER_QUARTER;

    /// A song with one track, with these pitches one after another. Each lasts so many
    /// quarters.
    fn tune(notes: &[(u8, i64)]) -> History {
        let mut history = History::default();
        add_track(&mut history, notes);
        history
    }

    fn add_track(history: &mut History, notes: &[(u8, i64)]) -> (TrackId, Vec<NoteId>) {
        let song = history.song();
        let (track, clip) = (song.new_track_id(), song.new_clip_id());
        let synth = song.new_device_id();
        let length: i64 = notes.iter().map(|(_, quarters)| quarters).sum();
        let times = ClipTimes::new(0, length.max(1) * TICKS_PER_QUARTER);
        let new = Track::new(song.new_track_info(), synth).with_clip(clip, Clip::new(times));
        let place = song.tracks().count();
        history
            .apply(Command::AddTrack(track, place, Box::new(new)))
            .unwrap();
        let mut start = 0;
        let ids = notes.iter().map(|(pitch, quarters)| {
            let note = Note {
                pitch: *pitch,
                start,
                length: quarters * TICKS_PER_QUARTER,
                velocity: 100,
            };
            start += note.length;
            let id = history.song().new_note_id();
            history.apply(Command::AddNote(clip, id, note)).unwrap();
            id
        });
        (track, ids.collect())
    }

    fn names(history: &History) -> Vec<String> {
        let keys = likely_keys(history.song(), |_| false);
        let named = keys.iter().map(|likely| likely.key.name());
        named.collect()
    }

    #[test]
    fn a_tune_in_one_key_that_ends_on_its_home_note_puts_it_first() {
        for root in 0..12 {
            for (scale, steps) in [
                (Scale::Major, [0, 2, 4, 5, 7, 9, 11]),
                (Scale::Minor, [0, 2, 3, 5, 7, 8, 10]),
            ] {
                let mut notes: Vec<_> = steps.map(|step| (60 + root + step, 1)).into();
                notes.reverse();
                let history = tune(&notes);
                let first = likely_keys(history.song(), |_| false)[0];
                assert_eq!(first.key, Key::new(root, scale), "{root} {scale:?}");
                assert_eq!(first.outside, 0);
            }
        }
    }

    #[test]
    fn longer_notes_count_for_more() {
        // F♯ held for long outweighs a short F that is played more often.
        let history = tune(&[
            (67, 2),
            (65, 1),
            (65, 1),
            (65, 1),
            (66, 8),
            (62, 2),
            (71, 2),
            (67, 2),
        ]);
        assert_eq!(names(&history)[0], "G major");
    }

    #[test]
    fn each_key_says_how_many_notes_are_outside_it() {
        let history = tune(&[(60, 4), (64, 4), (67, 4), (61, 1), (62, 2), (60, 4)]);
        let first = likely_keys(history.song(), |_| false)[0];
        assert_eq!((first.key.name().as_str(), first.outside), ("C major", 1));
        assert_eq!(names(&history).len(), 3);
    }

    #[test]
    fn too_few_different_notes_say_nothing() {
        assert!(names(&tune(&[(60, 4), (64, 4), (67, 4), (72, 4)])).is_empty());
        assert!(names(&History::default()).is_empty());
    }

    #[test]
    fn ignored_tracks_and_switched_off_notes_do_not_count() {
        let mut history = tune(&[(60, 1), (64, 1), (67, 1)]);
        let (drums, ids) = add_track(&mut history, &[(61, 8), (63, 8)]);
        assert!(likely_keys(history.song(), |id| id == drums).is_empty());
        // C, C♯, E♭, E and G are five names. With both of the second track off, three.
        assert_eq!(names(&history).len(), 3);
        for id in ids {
            history.apply(Command::SwitchNote(id, false)).unwrap();
        }
        assert!(names(&history).is_empty());
    }
}
