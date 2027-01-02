//! Which low notes sit so close together that they sound muddy, and the small file that
//! remembers whether they are marked. That belongs to the app, and not to any song.
//!
//! The limits follow the arranging guideline called low interval limits. Published tables
//! differ, so these are our own starting numbers, to be judged by ear.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::Path,
};

use fq_compiler::track_notes;
use fq_devices::controls::MOST_WAVES;
use fq_engine::player::PatternNote;
use fq_model::{ClipId, Note, NoteId, Song, Swing, Track, TrackId};
use fq_time::TICKS_PER_SIXTEENTH;

use crate::synth_panels::{State, WAVE_CONTROLS, value, wave_state};

/// Notes this long together, or longer, count as sounding at the same time.
const TOGETHER: i64 = TICKS_PER_SIXTEENTH;
const OCTAVE: u8 = 12;
/// A wave this much quieter than the loudest is not what is heard as the pitch.
const QUIETER_DB: f32 = 12.0;

/// A note as it sounds: its track, its place in the song, and its pitch with the synth's tuning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sounding {
    pub track: TrackId,
    pub pitch: i16,
    pub start: i64,
    pub end: i64,
}

/// Whether two pitches this low are too close to sound clear.
pub fn is_crowded(a: i16, b: i16) -> bool {
    let below = match a.abs_diff(b) {
        1 | 2 => 52,
        3 | 4 => 48,
        5 | 6 => 46,
        7..=11 => 36,
        _ => return false,
    };
    a.min(b) < below
}

/// Calls `found` with each two notes that sound together for long enough, as places in `notes`.
fn together(notes: &[Sounding], mut found: impl FnMut(usize, usize)) {
    let mut order: Vec<_> = (0..notes.len())
        .filter(|&i| notes[i].end - notes[i].start >= TOGETHER)
        .collect();
    order.sort_unstable_by_key(|&i| notes[i].start);
    let mut sounding: Vec<usize> = Vec::new();
    for i in order {
        let start = notes[i].start;
        // Nothing that ends sooner can reach this one, or any that starts later.
        sounding.retain(|&other| notes[other].end >= start + TOGETHER);
        for &other in &sounding {
            found(other, i);
        }
        sounding.push(i);
    }
}

/// Each pair that is too close, lower first, as places in `notes`.
pub fn pairs(notes: &[Sounding]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    together(notes, |a, b| {
        let (a_pitch, b_pitch) = (notes[a].pitch, notes[b].pitch);
        if is_crowded(a_pitch, b_pitch) {
            pairs.push(if a_pitch < b_pitch { (a, b) } else { (b, a) });
        }
    });
    pairs
}

/// How many semitones a synth sounds above its notes: the tuning of its lowest wave that is on
/// and not much quieter than the loudest.
fn shift(track: &Track) -> i16 {
    let (_, sound) = track.instrument();
    let on = (0..MOST_WAVES).filter(|wave| wave_state(*wave, sound) == State::On);
    let waves = on.map(|wave| {
        let [_, tuning, _, level] = WAVE_CONTROLS[wave];
        (value(sound, tuning), value(sound, level))
    });
    let waves: Vec<_> = waves.collect();
    let loudest = waves.iter().map(|(_, level)| *level);
    let loudest = loudest.fold(f32::NEG_INFINITY, f32::max);
    let heard = waves
        .iter()
        .filter(|(_, level)| *level >= loudest - QUIETER_DB);
    let lowest = heard
        .map(|(tuning, _)| *tuning)
        .fold(f32::INFINITY, f32::min);
    lowest.round() as i16
}

/// Only synths play notes at a pitch that the app knows, and a muted track is silent.
fn counts(track: &Track) -> bool {
    track.kind() == Track::SYNTH && !track.info().muted
}

/// What Open up did, or could not do.
#[derive(Debug, Default, PartialEq)]
pub struct Opened {
    /// The notes of the open part that move, as they become.
    pub moved: Vec<(NoteId, Note)>,
    /// How many stay, because the place an octave up is taken.
    pub stayed: usize,
    /// The track of a higher note that crowds, if it is not the open one.
    pub elsewhere: Option<TrackId>,
}

/// The notes of the open part, and everything that sounds with them.
#[derive(Debug, Default)]
pub struct Crowding {
    /// The open part's notes, once for each time that they are heard.
    sounding: Vec<Sounding>,
    /// The note of each of the first of `sounding`.
    ids: Vec<NoteId>,
    /// Pairs in `sounding` that are too close, lower first, with one of them in the open part.
    pairs: Vec<(usize, usize)>,
    /// The open part's notes that are in one of those.
    marked: BTreeSet<NoteId>,
    /// The name of each other track that sounds.
    names: BTreeMap<TrackId, String>,
}

impl Crowding {
    /// Nothing, unless the clip is on a synth track that is not muted.
    pub fn of(song: &Song, track: TrackId, clip: Option<ClipId>) -> Self {
        let mut crowding = Self::default();
        let open = song.track(track).filter(|open| counts(open));
        let (Some(open), Some(clip)) = (open, clip.and_then(|id| song.clip(id))) else {
            return crowding;
        };
        // Which note of the part starts at each pitch and place in the song. The latest wins: the
        // others ended before it, or swing leaves nothing of them.
        let mut timed = clip.heard_notes();
        timed.sort_by_key(|(_, note)| note.start);
        let swing = song.swing_of(track);
        let mut starting = HashMap::new();
        for pass in clip.times().passes() {
            for (id, note) in &timed {
                if note.start >= pass.content.end {
                    continue;
                }
                let start = note.start.max(pass.content.start);
                let at = swing.heard(pass.at + (start - pass.content.start));
                // One that ended before this repeat counts only if the pedal holds it into it.
                starting.insert((note.pitch, at), *id);
            }
        }
        let open_shift = shift(open);
        // Swing makes every second step shorter, but that alone is no reason to lose a mark. So
        // this counts how long notes are together as they are written. Going back and forth can
        // take a tick off each end.
        let sounding = |track, shift, note: &PatternNote| {
            // Each track may be heard with a swing of its own.
            let swing = song.swing_of(track);
            let spare = if swing == Swing::STRAIGHT { 0 } else { 2 };
            Sounding {
                track,
                pitch: i16::from(note.pitch) + shift,
                start: swing.written(note.start),
                end: swing.written(note.start + note.length) + spare,
            }
        };
        // These have their length with the pedal.
        for note in track_notes(song, track) {
            let Some(id) = starting.get(&(note.pitch, note.start)) else {
                continue;
            };
            crowding.sounding.push(sounding(track, open_shift, &note));
            crowding.ids.push(*id);
        }
        let span = clip.times().start..clip.times().end();
        for (other, theirs) in song.tracks() {
            if other == track || !counts(theirs) {
                continue;
            }
            let shift = shift(theirs);
            let notes = track_notes(song, other);
            let near = notes.iter().map(|note| sounding(other, shift, note));
            let near = near.filter(|note| note.start < span.end && note.end > span.start);
            crowding.sounding.extend(near);
            let name = crate::track_list::short_name(theirs.info());
            crowding.names.insert(other, name);
        }
        let open = crowding.ids.len();
        let mut found = pairs(&crowding.sounding);
        found.retain(|&(lower, upper)| lower < open || upper < open);
        let places = found.iter().flat_map(|&(a, b)| [a, b]);
        crowding.marked = places
            .filter_map(|i| crowding.ids.get(i).copied())
            .collect();
        crowding.pairs = found;
        crowding
    }

    /// The notes of the open part to mark.
    pub fn marked(&self) -> &BTreeSet<NoteId> {
        &self.marked
    }

    /// Whether [`open_up`](Self::open_up) would move any of `targets`, or say why not.
    pub fn can_open(&self, targets: &BTreeSet<NoteId>) -> bool {
        self.pairs.iter().any(|&(lower, upper)| {
            let id = self.ids.get(upper).or_else(|| self.ids.get(lower));
            id.is_some_and(|id| targets.contains(id))
        })
    }

    /// The other track's name, or nothing for the open one.
    pub fn name(&self, track: TrackId) -> Option<&str> {
        self.names.get(&track).map(String::as_str)
    }

    /// The pitch of the note that crowds this one most closely, its track if that is not the
    /// open one, and whether it is below.
    pub fn neighbour(&self, id: NoteId) -> Option<(i16, Option<&str>, bool)> {
        let mine = |i: usize| self.ids.get(i) == Some(&id);
        let others = self.pairs.iter().filter_map(|&(lower, upper)| {
            let (this, that) = if mine(upper) {
                (upper, lower)
            } else if mine(lower) {
                (lower, upper)
            } else {
                return None;
            };
            let (this, that) = (self.sounding[this], self.sounding[that]);
            let distance = this.pitch.abs_diff(that.pitch);
            let below = that.pitch < this.pitch;
            let name = self.name(that.track);
            // The one below matters most, then one in this part, then the nearest.
            Some((
                (!below, name.is_some(), distance),
                (that.pitch, name, below),
            ))
        });
        others
            .min_by_key(|(order, _)| *order)
            .map(|(_, other)| other)
    }

    /// Moves the upper note of each crowded pair up an octave, from the lowest upwards, and
    /// looks again after each move, so that no more moves than it must. Only `targets` move.
    /// `notes` are the open part's notes.
    pub fn open_up(&self, notes: &[(NoteId, Note)], targets: &BTreeSet<NoteId>) -> Opened {
        let open = self.ids.len();
        let mut pitches: Vec<i16> = self.sounding.iter().map(|note| note.pitch).collect();
        let mut notes: BTreeMap<NoteId, Note> = notes.iter().copied().collect();
        // Which places each note of the open part has.
        let mut places: BTreeMap<NoteId, Vec<usize>> = BTreeMap::new();
        // One that has gone since this was worked out is left alone.
        for (i, id) in self.ids.iter().enumerate() {
            places.entry(*id).or_default().push(i);
        }
        // Times do not change, so only pitches need to be looked at again.
        let mut near = Vec::new();
        together(&self.sounding, |a, b| {
            if a < open || b < open {
                near.push((a, b));
            }
        });
        let mut moved = BTreeSet::new();
        let mut stayed = BTreeSet::new();
        let mut elsewhere = None;
        loop {
            let next = near
                .iter()
                .filter_map(|&(a, b)| {
                    let (lower, upper) = if pitches[a] < pitches[b] {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    if !is_crowded(pitches[lower], pitches[upper]) {
                        return None;
                    }
                    let key = (pitches[lower], pitches[upper]);
                    match self.ids.get(upper) {
                        Some(id) => {
                            (targets.contains(id) && !stayed.contains(id) && notes.contains_key(id))
                                .then_some((key, *id))
                        }
                        None => {
                            if targets.contains(&self.ids[lower]) {
                                elsewhere = elsewhere.or(Some((key, self.sounding[upper].track)));
                            }
                            None
                        }
                    }
                })
                .min();
            let Some((_, id)) = next else { break };
            let note = notes[&id];
            let up = note.pitch.checked_add(OCTAVE).filter(|pitch| *pitch <= 127);
            let free = up.filter(|pitch| {
                notes.iter().all(|(other, there)| {
                    *other == id
                        || there.pitch != *pitch
                        || there.start >= note.end()
                        || there.end() <= note.start
                })
            });
            let Some(pitch) = free else {
                stayed.insert(id);
                continue;
            };
            notes.insert(id, Note { pitch, ..note });
            for &i in &places[&id] {
                pitches[i] += i16::from(OCTAVE);
            }
            moved.insert(id);
        }
        Opened {
            moved: moved.iter().map(|id| (*id, notes[id])).collect(),
            stayed: stayed.len(),
            elsewhere: elsewhere.map(|(_, track)| track),
        }
    }
}

/// Whether the marks show, which they do unless the file says otherwise.
const FILE: &str = "crowded.txt";

pub fn load(folder: Option<&Path>) -> bool {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    text.is_none_or(|text| text.trim() != "off")
}

/// If this fails, the marks still change, but that is not remembered.
pub fn save(folder: Option<&Path>, marks: bool) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old word or the new one, and never half of it.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, if marks { "on" } else { "off" }))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::{hint::black_box, time::Instant};

    use super::*;

    const S: i64 = TICKS_PER_SIXTEENTH;

    fn note(pitch: i16, start: i64, end: i64) -> Sounding {
        Sounding {
            track: TrackId::new(0),
            pitch,
            start,
            end,
        }
    }

    #[test]
    fn each_distance_has_its_limit() {
        // The distance, and the pitch that the lower note must be below.
        for (distances, below) in [
            (&[1, 2][..], 52),
            (&[3, 4], 48),
            (&[5, 6], 46),
            (&[7, 8, 9, 10, 11], 36),
        ] {
            for &distance in distances {
                let low = below - 1;
                assert!(is_crowded(low, low + distance), "{distance} from {low}");
                assert!(is_crowded(low + distance, low), "either way round");
                assert!(
                    !is_crowded(below, below + distance),
                    "{distance} from {below}"
                );
            }
        }
        for distance in [0, 12, 13, 14, 24] {
            assert!(!is_crowded(20, 20 + distance), "{distance}");
        }
    }

    #[test]
    fn notes_that_only_touch_or_barely_overlap_are_not_a_pair() {
        let first = note(36, 0, 4 * S);
        for (start, end, expected) in [
            (4 * S, 8 * S, false),
            (3 * S + 1, 8 * S, false),
            (3 * S, 8 * S, true),
            (0, S - 1, false),
            (0, S, true),
        ] {
            let found = pairs(&[first, note(38, start, end)]);
            assert_eq!(!found.is_empty(), expected, "{start} to {end}");
        }
    }

    #[test]
    fn the_lower_note_comes_first_whatever_the_order() {
        let notes = [
            note(40, 0, S),
            note(36, 0, S),
            note(48, 0, S),
            note(36, 2 * S, 3 * S),
        ];
        assert_eq!(pairs(&notes), [(1, 0)]);
    }

    /// Sixteen tracks of a thousand notes, as chords and single notes from C1 to C6.
    fn a_big_song() -> Vec<Sounding> {
        let tracks = (0..16_i64).flat_map(|track| {
            (0..1_000_i64).map(move |i| {
                let chord = i / 3;
                let pitch = 24 + (track * 7 + chord * 5 + (i % 3) * 4) % 60;
                let start = chord * 2 * S;
                note(pitch as i16, start, start + 2 * S)
            })
        });
        tracks.collect()
    }

    #[test]
    #[ignore = "a measurement, to run in a release build"]
    fn finding_the_pairs_of_a_big_song_is_quick() {
        let notes = a_big_song();
        let mut times: Vec<_> = (0..100)
            .map(|_| {
                let begin = Instant::now();
                black_box(pairs(black_box(&notes)));
                begin.elapsed()
            })
            .collect();
        times.sort_unstable();
        let median = (times[49] + times[50]) / 2;
        println!(
            "{} notes, {} pairs, median of 100 runs: {median:?}",
            notes.len(),
            pairs(&notes).len()
        );
        assert!(median.as_micros() <= 5_000, "{median:?}");
    }

    #[test]
    fn the_marks_show_until_they_are_turned_off() {
        let folder = std::env::temp_dir().join(format!("fq-crowded-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        save(None, false);
        assert!(load(None));
        assert!(load(Some(&folder)));
        for marks in [false, true, false] {
            save(Some(&folder), marks);
            assert_eq!(load(Some(&folder)), marks);
        }
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        fs::write(folder.join(FILE), b"\xFF").unwrap();
        assert!(load(Some(&folder)), "a damaged file leaves the usual");
        fs::remove_dir_all(&folder).unwrap();
    }
}
