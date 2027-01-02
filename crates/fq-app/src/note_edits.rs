//! What an edit to some notes does to them and to the others. This knows nothing about the
//! screen.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Range, RangeInclusive},
    sync::Arc,
};

use fq_model::{ClipId, Command, MIDI_MAX, Note, NoteId, NoteMoves};
use fq_time::TICKS_PER_QUARTER;

/// The shortest that stretching a group makes a note, in ticks.
const SHORTEST_STRETCHED: i64 = 315;

/// The commands that put these notes where they are asked to be. They win over what is
/// beneath: a note that starts before one of them is shortened to end there, and one that
/// starts inside is removed.
///
/// `all` is every note in the clip, and has those in `placed` as they are now. Any that it
/// does not have are new. The placed notes must not overlap each other.
///
/// Notes that move are all removed before any is added again under the same id, so none
/// meets another that has yet to move.
///
/// Notes that start at `length` or later are hidden, and nothing may change them. So a placed
/// note that runs past the end stops where the next hidden one starts.
pub fn place(
    clip: ClipId,
    all: &[(NoteId, Note)],
    length: i64,
    placed: &[(NoteId, Note)],
) -> Vec<Command> {
    let is_hidden = |(_, note): &&(NoteId, Note)| note.start >= length;
    let hidden: BTreeSet<_> = all.iter().filter(is_hidden).map(|(id, _)| *id).collect();
    // The first of them on each pitch.
    let mut first = BTreeMap::new();
    for (_, note) in all.iter().filter(is_hidden) {
        let start = first.entry(note.pitch).or_insert(note.start);
        *start = note.start.min(*start);
    }
    let placed = placed.iter().filter(|(id, _)| !hidden.contains(id));
    let placed: Vec<_> = placed
        .map(|(id, note)| {
            let room = first.get(&note.pitch).map(|start| start - note.start);
            let length = room.map_or(note.length, |room| note.length.min(room));
            (*id, Note { length, ..*note })
        })
        .collect();
    let ids: BTreeSet<_> = placed.iter().map(|(id, _)| *id).collect();
    let mut in_order: Vec<_> = placed.iter().map(|(_, note)| *note).collect();
    in_order.sort_by_key(order);
    let mut commands = Vec::new();
    // Where each placed note is now.
    let mut old = BTreeMap::new();
    for (id, note) in all {
        if ids.contains(id) {
            old.insert(*id, *note);
            continue;
        }
        let after = in_order.partition_point(|other| order(other) <= order(note));
        let on_pitch = |other: &&Note| other.pitch == note.pitch;
        let before = after.checked_sub(1).map(|i| &in_order[i]).filter(on_pitch);
        let next = in_order.get(after).filter(on_pitch);
        if before.is_some_and(|other| other.end() > note.start) {
            commands.push(Command::RemoveNote(*id));
        } else if let Some(other) = next
            && other.start < note.end()
        {
            let length = other.start - note.start;
            commands.push(Command::ChangeNote(*id, Note { length, ..*note }));
        }
    }
    let changed = || placed.iter().filter(|(id, note)| old.get(id) != Some(note));
    let moved = changed().filter(|(id, _)| old.contains_key(id));
    commands.extend(moved.map(|(id, _)| Command::RemoveNote(*id)));
    commands.extend(changed().map(|(id, note)| Command::AddNote(clip, *id, *note)));
    commands
}

fn order(note: &Note) -> (u8, i64) {
    (note.pitch, note.start)
}

/// How far these notes can move together in time, in ticks, before one meets an end of the
/// loop.
pub fn time_to_move(notes: &[(NoteId, Note)], length: i64) -> RangeInclusive<i64> {
    let start = notes.iter().map(|(_, note)| note.start).min().unwrap_or(0);
    let end = notes.iter().map(|(_, note)| note.end()).max();
    // The limits must not cross, even if a note is too long.
    -start..=(length - end.unwrap_or(length)).max(0)
}

/// How far these notes can move together in pitch, in semitones.
pub fn pitch_to_move(notes: &[(NoteId, Note)]) -> RangeInclusive<i16> {
    let pitches = || notes.iter().map(|(_, note)| i16::from(note.pitch));
    let (lowest, highest) = (pitches().min(), pitches().max());
    -lowest.unwrap_or(0)..=i16::from(MIDI_MAX) - highest.unwrap_or(MIDI_MAX.into())
}

/// Moves all the notes by the same amount, as far as they can all go.
pub fn shift(
    notes: &[(NoteId, Note)],
    semitones: i16,
    ticks: i64,
    length: i64,
) -> Vec<(NoteId, Note)> {
    let (pitches, times) = (pitch_to_move(notes), time_to_move(notes, length));
    let semitones = semitones.clamp(*pitches.start(), *pitches.end());
    let ticks = ticks.clamp(*times.start(), *times.end());
    let moved = notes.iter().map(|(id, note)| {
        let pitch = u8::try_from(i16::from(note.pitch) + semitones);
        let note = Note {
            pitch: pitch.unwrap_or(note.pitch),
            start: note.start + ticks,
            ..*note
        };
        (*id, note)
    });
    moved.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

/// Moves one edge of each of these notes by the same amount. Each stops at the note beside
/// it in `all`, at the ends of the loop, and when `shortest` is left. One that is shorter
/// already stays so.
pub fn stretch(
    all: &[(NoteId, Note)],
    notes: &[(NoteId, Note)],
    edge: Edge,
    ticks: i64,
    shortest: i64,
    length: i64,
) -> Vec<(NoteId, Note)> {
    let mut in_order: Vec<_> = all.iter().map(|(_, note)| *note).collect();
    in_order.sort_by_key(order);
    let stretched = notes.iter().map(|(id, note)| {
        let on_pitch = |other: &&Note| other.pitch == note.pitch;
        let note = match edge {
            Edge::Start => {
                let before = in_order.partition_point(|other| order(other) < order(note));
                let before = before.checked_sub(1).map(|i| &in_order[i]);
                let first = before.filter(on_pitch).map_or(0, Note::end);
                let last = (note.end() - shortest).max(note.start);
                let start = note.start.saturating_add(ticks).min(last).max(first);
                Note {
                    start,
                    length: note.end() - start,
                    ..*note
                }
            }
            Edge::End => {
                let after = in_order.partition_point(|other| order(other) <= order(note));
                let next = in_order.get(after).filter(on_pitch);
                let last = next.map_or(length, |next| next.start);
                let first = (note.start + shortest).min(note.end());
                let end = note.end().saturating_add(ticks).max(first).min(last);
                Note {
                    length: end - note.start,
                    ..*note
                }
            }
        };
        (*id, note)
    });
    stretched.collect()
}

/// What a group of notes takes up: from the first start to the last end.
pub fn span(notes: &[(NoteId, Note)]) -> Range<i64> {
    let start = notes.iter().map(|(_, note)| note.start).min().unwrap_or(0);
    let end = notes.iter().map(|(_, note)| note.end()).max();
    start..end.unwrap_or(start)
}

/// A note as far from the end of the group that stays, which is `at`.
fn from_end(note: &Note, fixed: Edge, at: i64) -> (i64, i64) {
    let start = match fixed {
        Edge::Start => note.start - at,
        Edge::End => at - note.end(),
    };
    (start, note.length)
}

/// The least that stretching leaves of a note. One that is shorter already keeps its length.
fn least(length: i64) -> i64 {
    length.min(SHORTEST_STRETCHED)
}

/// The sizes that [`scale`] can give these notes, in ticks. `fixed` is the end of the group
/// that stays. Nothing leaves the loop, and notes of one pitch never meet.
pub fn sizes(notes: &[(NoteId, Note)], fixed: Edge, length: i64) -> RangeInclusive<i64> {
    let span = span(notes);
    let size = span.end - span.start;
    let (at, room) = match fixed {
        Edge::Start => (span.start, length - span.start),
        Edge::End => (span.end, span.end),
    };
    // The size that keeps at least `needs` ticks in what is `has` ticks now.
    let bound = |needs: i64, has: i64| {
        let has = i128::from(has.max(1));
        let bound = (i128::from(needs) * i128::from(size) + has - 1) / has;
        i64::try_from(bound).unwrap_or(size)
    };
    let mut in_order: Vec<_> = notes
        .iter()
        .map(|(_, note)| (note.pitch, from_end(note, fixed, at)))
        .collect();
    in_order.sort_unstable();
    let mut lowest = SHORTEST_STRETCHED;
    for (i, &(pitch, (start, long))) in in_order.iter().enumerate() {
        // The next of its pitch, or the far end, must stay clear of it.
        let next = in_order.get(i + 1).filter(|(other, _)| *other == pitch);
        let has = next.map_or(size, |(_, (next, _))| *next) - start;
        lowest = lowest.max(bound(least(long), has));
    }
    lowest.min(size)..=room.max(size)
}

/// These notes with their starts and lengths in proportion, so that together they take up
/// `size` ticks. `fixed` is the end of the group that stays. `size` must be one of
/// [`sizes`]. A hit on a drum is never made longer than `longest_hit`, or than it is.
pub fn scale(
    notes: &[(NoteId, Note)],
    fixed: Edge,
    size: i64,
    longest_hit: Option<i64>,
) -> Vec<(NoteId, Note)> {
    let span = span(notes);
    let was = i128::from((span.end - span.start).max(1));
    let to = |ticks: i64| {
        let ticks = i128::from(ticks) * i128::from(size) / was;
        i64::try_from(ticks).unwrap_or(0)
    };
    let at = match fixed {
        Edge::Start => span.start,
        Edge::End => span.end,
    };
    let scaled = notes.iter().map(|(id, note)| {
        let (start, long) = from_end(note, fixed, at);
        // Both ends are rounded the same way, so notes that only touch never overlap.
        let mut length = (to(start + long) - to(start)).max(least(long));
        if let Some(hit) = longest_hit {
            length = length.min(long.max(hit));
        }
        let start = match fixed {
            Edge::Start => at + to(start),
            Edge::End => at - to(start) - length,
        };
        let note = Note {
            start,
            length,
            ..*note
        };
        (*id, note)
    });
    scaled.collect()
}

/// How the part of a note moves that starts here and is this long. `moving` are those
/// that were cut.
pub fn moves_of_part(moving: &Moving, part: &Note) -> Option<NoteMoves> {
    let holds =
        |note: &Note| note.pitch == part.pitch && (note.start..note.end()).contains(&part.start);
    let (note, moves) = moving.iter().find(|(note, _)| holds(note))?;
    let (_, rest) = moves.split(part.start - note.start);
    let (moves, _) = rest.split(part.length);
    Some(moves)
}

/// New notes, and how many were left out because they would start after the end of the loop.
#[derive(Clone, Debug, PartialEq)]
pub struct Copies {
    pub notes: Vec<(NoteId, Note)>,
    pub left_out: usize,
    /// How many ticks later each starts than what it is a copy of.
    pub later: i64,
}

/// Copies of these notes, of which the earliest starts at a tick. Any that are too long are
/// cut. Their ids count up from `id`.
pub fn paste(copied: &[Note], at: i64, length: i64, id: NoteId) -> Copies {
    let earliest = copied.iter().map(|note| note.start).min().unwrap_or(0);
    copy_later(copied, at - earliest, length, id)
}

/// Copies of these notes that carry on after them. They count from the beat where the notes
/// start to the beat where they end, and the copies are that much later.
pub fn duplicate(notes: &[Note], length: i64, id: NoteId) -> Copies {
    let start = notes.iter().map(|note| note.start).min().unwrap_or(0);
    let end = notes.iter().map(Note::end).max().unwrap_or(0);
    let first = start.div_euclid(TICKS_PER_QUARTER);
    let last = (end + TICKS_PER_QUARTER - 1).div_euclid(TICKS_PER_QUARTER);
    copy_later(notes, (last - first) * TICKS_PER_QUARTER, length, id)
}

fn copy_later(notes: &[Note], ticks: i64, length: i64, id: NoteId) -> Copies {
    let moved = notes.iter().map(|note| Note {
        start: note.start + ticks,
        ..*note
    });
    let fits = moved.filter(|note| note.start < length);
    let cut = fits.map(|note| Note {
        length: note.length.min(length - note.start),
        ..note
    });
    let ids = (id.number()..).map(NoteId::new);
    let copies: Vec<_> = ids.zip(cut).collect();
    Copies {
        left_out: notes.len() - copies.len(),
        notes: copies,
        later: ticks,
    }
}

/// How the notes that move by themselves do so, each with the note itself.
pub type Moving = Vec<(Note, Arc<NoteMoves>)>;

/// Makes the commands that add these copies also add how the notes that they are copies of
/// move.
pub fn copy_moves(commands: &mut [Command], copies: &Copies, moving: &Moving) {
    if moving.is_empty() {
        return;
    }
    // No two notes of one pitch start together.
    let moving: BTreeMap<_, _> = moving.iter().map(|(note, m)| (order(note), m)).collect();
    let copied = copies.notes.iter().filter_map(|(id, copy)| {
        let moves = moving.get(&(copy.pitch, copy.start - copies.later))?;
        Some((*id, *moves))
    });
    let copied: BTreeMap<NoteId, &Arc<NoteMoves>> = copied.collect();
    add_moves(commands, |id, _| {
        copied.get(&id).map(|moves| NoteMoves::clone(moves))
    });
}

/// Makes the commands that add notes also add how each moves, for those where `of` says so.
pub fn add_moves(commands: &mut [Command], of: impl Fn(NoteId, &Note) -> Option<NoteMoves>) {
    for command in commands {
        if let Command::AddNote(clip, id, note) = command
            && let Some(moves) = of(*id, note)
        {
            *command = Command::AddMovingNote(*clip, *id, *note, Box::new(moves));
        }
    }
}

/// Two notes of a pitch that start no further apart than this are one, played twice. It is a
/// 64th note.
const TOGETHER: i64 = TICKS_PER_QUARTER / 16;
/// A note shorter than that and softer than this was not meant.
const SOFT: u8 = 30;

/// What tidying would take away.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Untidy {
    /// The softer of two equal notes, or the later if they are as loud.
    pub doubled: BTreeSet<NoteId>,
    pub short: BTreeSet<NoteId>,
}

/// Which of these notes are doubled or very short. Taking both away leaves nothing more to
/// find. Notes of one pitch never overlap in a song, so no note runs into the next.
pub fn untidy(notes: &[(NoteId, Note)]) -> Untidy {
    let short = notes.iter();
    let short = short.filter(|(_, note)| note.length < TOGETHER && note.velocity < SOFT);
    let short: BTreeSet<_> = short.map(|(id, _)| *id).collect();
    let mut in_order = notes.to_vec();
    in_order.sort_by_key(|(_, note)| order(note));
    let mut doubled = BTreeSet::new();
    let mut kept: Option<(NoteId, Note)> = None;
    for (id, note) in in_order {
        let equal = kept
            .filter(|(_, kept)| kept.pitch == note.pitch && note.start - kept.start <= TOGETHER);
        match equal {
            Some((other, kept_note)) if note.velocity > kept_note.velocity => {
                doubled.insert(other);
                kept = Some((id, note));
            }
            Some(_) => _ = doubled.insert(id),
            None => kept = Some((id, note)),
        }
    }
    Untidy { doubled, short }
}

#[cfg(test)]
mod tests {
    use fq_model::{History, Song};

    use super::*;

    const LOOP: i64 = 645_120;
    const BEAT: i64 = TICKS_PER_QUARTER;
    const CLIP: fn() -> ClipId = || ClipId::new(0);

    fn note(pitch: u8, start: i64, end: i64) -> Note {
        Note {
            pitch,
            start,
            length: end - start,
            velocity: 100,
        }
    }

    /// A song with these notes, whose ids count from 0.
    fn history(notes: &[Note]) -> History {
        let mut song = Song::default();
        assert_eq!(song.loop_length(), LOOP);
        for note in notes {
            let id = song.new_note_id();
            song.apply(Command::AddNote(CLIP(), id, *note)).unwrap();
        }
        History::new(song)
    }

    /// Drops these notes, and returns every note after that. Checks that undoing it gives
    /// back the same song.
    fn drop_on(history: &mut History, placed: &[(NoteId, Note)]) -> Vec<(u64, Note)> {
        let before = history.song().clone();
        let all: Vec<_> = before.notes().collect();
        let commands = place(CLIP(), &all, LOOP, placed);
        let made = history.apply_to(None, &commands);
        made.expect("the song accepts them");
        let after = history.song().clone();
        if !commands.is_empty() {
            assert!(history.undo());
            assert!(*history.song() == before);
            assert!(history.redo());
            assert!(*history.song() == after);
        }
        after
            .notes()
            .map(|(id, note)| (id.number(), note))
            .collect()
    }

    /// The first note is dropped here. Returns the others.
    fn drop_first(others: &[Note], to: Note) -> Vec<Note> {
        let mut notes = vec![note(20, 0, 10)];
        notes.extend(others);
        let after = drop_on(&mut history(&notes), &[(NoteId::new(0), to)]);
        assert_eq!(after[0], (0, to));
        after[1..].iter().map(|(_, note)| *note).collect()
    }

    #[test]
    fn the_louder_of_two_equal_notes_stays() {
        let close = TOGETHER;
        let soft = Note {
            velocity: 60,
            ..note(60, 0, close)
        };
        let loud = note(60, close, 5 * close);
        let found = untidy(&with_ids(&[soft, loud]));
        assert_eq!(found.doubled, BTreeSet::from([NoteId::new(0)]));
        assert_eq!(found.short, BTreeSet::new());
        // As loud as each other, the later goes. Further apart, or another pitch, both stay.
        let first = Note {
            velocity: 100,
            ..soft
        };
        let found = untidy(&with_ids(&[first, loud]));
        assert_eq!(found.doubled, BTreeSet::from([NoteId::new(1)]));
        let later = note(60, close + 1, 5 * close);
        let higher = note(61, close, 5 * close);
        assert_eq!(untidy(&with_ids(&[soft, later])), Untidy::default());
        assert_eq!(untidy(&with_ids(&[soft, higher])), Untidy::default());
    }

    #[test]
    fn very_short_means_short_and_soft() {
        let of = |length, velocity| Note {
            velocity,
            ..note(60, 0, length)
        };
        for (note, is) in [
            (of(TOGETHER - 1, 29), true),
            (of(TOGETHER, 29), false),
            (of(TOGETHER - 1, 30), false),
        ] {
            assert_eq!(untidy(&with_ids(&[note])).short.len(), usize::from(is));
        }
    }

    #[test]
    fn tidying_twice_changes_nothing_the_second_time() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut found_some = 0;
        for turn in 0..2_000 {
            let mut notes = Vec::new();
            let mut end = [0; 3];
            for _ in 0..40 {
                let pitch = random.below(3) as usize;
                let start = end[pitch] + random.below(TOGETHER);
                end[pitch] = start + 1 + random.below(2 * TOGETHER);
                let new = note(60 + pitch as u8, start, end[pitch]);
                notes.push(Note {
                    velocity: 1 + random.below(127) as u8,
                    ..new
                });
            }
            let mut notes = with_ids(&notes);
            let found = untidy(&notes);
            found_some += found.doubled.len() + found.short.len();
            notes.retain(|(id, _)| !found.doubled.contains(id) && !found.short.contains(id));
            assert_eq!(untidy(&notes), Untidy::default(), "turn {turn}");
        }
        assert!(found_some > 2_000, "{found_some}");
    }

    #[test]
    fn a_dropped_note_wins_over_what_is_beneath() {
        let other = note(60, 100, 200);
        // Over its start, the whole of it, and exactly on it.
        for (start, end) in [(50, 101), (50, 250), (100, 150), (100, 200)] {
            assert_eq!(drop_first(&[other], note(60, start, end)), []);
        }
        // Over its middle and its end. What would come after is not kept.
        for (start, end) in [(120, 150), (120, 200), (199, 300)] {
            let shorter = note(60, 100, start);
            assert_eq!(drop_first(&[other], note(60, start, end)), [shorter]);
        }
        // Only touching, and another pitch.
        for to in [note(60, 50, 100), note(60, 200, 210), note(61, 50, 250)] {
            assert_eq!(drop_first(&[other], to), [other]);
        }
    }

    #[test]
    fn a_dropped_note_never_changes_a_hidden_one() {
        // It starts after the end, or right on it.
        for away in [0, 50] {
            let hidden = [
                note(60, LOOP + away, LOOP + 100),
                note(60, LOOP + 100, LOOP + 200),
            ];
            let mut notes = vec![note(20, LOOP - 100, LOOP + 500)];
            notes.extend(hidden);
            let to = note(60, LOOP - 100, LOOP + 500);
            let after = drop_on(&mut history(&notes), &[(NoteId::new(0), to)]);
            let short = note(60, LOOP - 100, LOOP + away);
            let after: Vec<_> = after.into_iter().map(|(_, note)| note).collect();
            assert_eq!(after, [short, hidden[0], hidden[1]]);
        }
        // A chosen one that has since become hidden stays where it is.
        let notes = [note(60, LOOP, LOOP + 100)];
        let to = [(NoteId::new(0), note(62, LOOP, LOOP + 100))];
        assert_eq!(drop_on(&mut history(&notes), &to), [(0, notes[0])]);
    }

    #[test]
    fn a_dropped_note_can_cover_several() {
        let others = [
            note(60, 0, 100),
            note(60, 100, 200),
            note(60, 200, 300),
            note(60, 300, 400),
        ];
        let left = drop_first(&others, note(60, 50, 300));
        assert_eq!(left, [note(60, 0, 50), note(60, 300, 400)]);
    }

    #[test]
    fn a_note_that_stays_changes_nothing() {
        let (first, second) = (note(60, 0, 100), note(60, 100, 200));
        let all = [(NoteId::new(0), first), (NoteId::new(1), second)];
        assert_eq!(place(CLIP(), &all, LOOP, &all[..1]), []);
        assert_eq!(place(CLIP(), &all, LOOP, &[]), []);
    }

    #[test]
    fn several_notes_can_move_onto_each_others_places() {
        let run = [note(60, 100, 200), note(60, 200, 300), note(61, 200, 300)];
        for (time, pitch) in [(100, 0), (-100, 0), (50, 1), (-50, -1), (0, 1), (0, -1)] {
            let mut history = history(&run);
            let placed = (0..).map(NoteId::new).zip(run.map(|note| Note {
                pitch: note.pitch.checked_add_signed(pitch).unwrap(),
                start: note.start + time,
                ..note
            }));
            let placed: Vec<_> = placed.collect();
            let after = drop_on(&mut history, &placed);
            let expected: Vec<_> = placed.iter().map(|(id, n)| (id.number(), *n)).collect();
            assert_eq!(after, expected, "{time} {pitch}");
        }
    }

    fn with_ids(notes: &[Note]) -> Vec<(NoteId, Note)> {
        (0..).map(NoteId::new).zip(notes.iter().copied()).collect()
    }

    fn without_ids(notes: Vec<(NoteId, Note)>) -> Vec<Note> {
        notes.into_iter().map(|(_, note)| note).collect()
    }

    #[test]
    fn a_group_stops_together() {
        let notes = with_ids(&[note(60, 100, 200), note(67, 1_000, 1_150)]);
        let moved = |semitones, ticks| without_ids(shift(&notes, semitones, ticks, 2_000));
        assert_eq!(moved(2, 50), [note(62, 150, 250), note(69, 1_050, 1_200)]);
        let low = [note(0, 0, 100), note(7, 900, 1_050)];
        assert_eq!(moved(-99, -9_999), low);
        let high = [note(120, 950, 1_050), note(127, 1_850, 2_000)];
        assert_eq!(moved(99, 9_999), high);
        assert_eq!(shift(&[], 1, 1, 2_000), []);
    }

    #[test]
    fn each_note_stretches_until_something_is_in_its_way() {
        let all = with_ids(&[
            note(60, 100, 200),
            note(60, 230, 400),
            note(62, 100, 110),
            note(64, 500, 900),
        ]);
        let ends = |ticks| {
            let notes = stretch(&all, &all, Edge::End, ticks, 40, 1_000);
            without_ids(notes).iter().map(Note::end).collect::<Vec<_>>()
        };
        assert_eq!(ends(50), [230, 450, 160, 950]);
        assert_eq!(ends(9_999), [230, 1_000, 1_000, 1_000]);
        // The third is too short already.
        assert_eq!(ends(-9_999), [140, 270, 110, 540]);
        let starts = |ticks| {
            let notes = without_ids(stretch(&all, &all, Edge::Start, ticks, 40, 1_000));
            assert!(notes.iter().zip(&all).all(|(a, (_, b))| a.end() == b.end()));
            notes.iter().map(|note| note.start).collect::<Vec<_>>()
        };
        assert_eq!(starts(-50), [50, 200, 50, 450]);
        assert_eq!(starts(-9_999), [0, 200, 0, 0]);
        assert_eq!(starts(9_999), [160, 360, 100, 860]);
    }

    #[test]
    fn a_group_stretches_in_proportion() {
        let notes = with_ids(&[note(60, 1_000, 2_000), note(64, 2_000, 3_000)]);
        let right = without_ids(scale(&notes, Edge::Start, 4_000, None));
        assert_eq!(right, [note(60, 1_000, 3_000), note(64, 3_000, 5_000)]);
        let left = without_ids(scale(&notes, Edge::End, 1_000, None));
        assert_eq!(left, [note(60, 2_000, 2_500), note(64, 2_500, 3_000)]);
        assert_eq!(scale(&notes, Edge::Start, 2_000, None), notes);
        assert_eq!(sizes(&notes, Edge::Start, 10_000), 630..=9_000);
        assert_eq!(sizes(&notes, Edge::End, 10_000), 630..=3_000);
        // A hit keeps its length at most.
        let hits = without_ids(scale(&notes, Edge::Start, 4_000, Some(100)));
        assert_eq!(hits, [note(60, 1_000, 2_000), note(64, 3_000, 4_000)]);
        // Two of one pitch stop before they meet.
        let two = with_ids(&[note(60, 0, 1_000), note(60, 1_000, 2_000)]);
        assert_eq!(sizes(&two, Edge::Start, 10_000), 630..=10_000);
    }

    #[test]
    fn random_stretches_stay_in_the_loop_and_apart() {
        let mut random = Random(0x1F83_D9AB_FB41_BD6B);
        for turn in 0..10_000 {
            let mut song = history(&[]);
            let wanted = 2 + random.below(20);
            for _ in 0..4 * wanted {
                let start = random.below(LOOP);
                let longest = 1 + random.below(60_000);
                let end = (start + 1 + random.below(longest)).min(LOOP);
                let new = note(60 + random.below(4) as u8, start, end);
                let id = song.song().new_note_id();
                // One that meets another is refused.
                let _ = song.apply(Command::AddNote(CLIP(), id, new));
            }
            let mut chosen: Vec<_> = song.song().notes().collect();
            chosen.retain(|_| random.below(3) > 0);
            if chosen.is_empty() {
                continue;
            }
            let fixed = [Edge::Start, Edge::End][random.below(2) as usize];
            let allowed = sizes(&chosen, fixed, LOOP);
            let size = match random.below(4) {
                0 => *allowed.start(),
                1 => *allowed.end(),
                _ => allowed.start() + random.below(allowed.end() - allowed.start() + 1),
            };
            let placed = scale(&chosen, fixed, size, None);
            for ((_, old), (_, new)) in chosen.iter().zip(&placed) {
                assert!(new.start >= 0 && new.end() <= LOOP, "{new:?}, turn {turn}");
                assert!(new.length >= old.length.min(315), "{new:?}, turn {turn}");
            }
            let after = drop_on(&mut song, &placed);
            for (id, note) in &placed {
                assert!(after.contains(&(id.number(), *note)), "turn {turn}");
            }
            assert!(!has_overlap(&after), "turn {turn}");
        }
    }

    #[test]
    fn pasting_keeps_distances_and_cuts_at_the_end() {
        let copied = [note(64, 700, 800), note(60, 500, 650), note(67, 900, 950)];
        let id = NoteId::new(9);
        let all = paste(&copied, 1_000, 2_000, id);
        let expected = [
            (NoteId::new(9), note(64, 1_200, 1_300)),
            (NoteId::new(10), note(60, 1_000, 1_150)),
            (NoteId::new(11), note(67, 1_400, 1_450)),
        ];
        assert_eq!((&all.notes[..], all.left_out), (&expected[..], 0));
        let some = paste(&copied, 1_000, 1_200, id);
        assert_eq!(some.left_out, 2, "one that starts at the end is out too");
        assert_eq!(some.notes, [(id, note(60, 1_000, 1_150))]);
        let cut = paste(&copied, 1_000, 1_100, id);
        assert_eq!(cut.notes, [(id, note(60, 1_000, 1_100))]);
        assert_eq!(paste(&[], 1_000, 2_000, id).notes, []);
    }

    #[test]
    fn duplicating_counts_whole_beats() {
        let id = NoteId::new(5);
        for (start, end, by) in [
            (0, BEAT, 1),
            (0, BEAT + 1, 2),
            (BEAT - 1, BEAT, 1),
            (BEAT - 1, BEAT + 1, 2),
            (BEAT, 3 * BEAT, 2),
        ] {
            let copies = duplicate(&[note(60, start, end)], LOOP, id);
            let copy = note(60, start + by * BEAT, end + by * BEAT);
            assert_eq!(copies.notes, [(id, copy)], "{start} to {end}");
        }
        let whole = [note(60, 0, 10), note(62, LOOP - 10, LOOP)];
        let copies = duplicate(&whole, LOOP, id);
        assert_eq!((copies.notes.len(), copies.left_out), (0, 2));
    }

    /// The same numbers every time, from 0 up to a limit.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: i64) -> i64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % limit as u64) as i64
        }
    }

    #[test]
    fn random_drops_never_leave_an_overlap() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut history = history(&[]);
        for turn in 0..10_000 {
            // Keep it crowded, on few pitches.
            while history.song().notes().count() < 24 {
                let start = random.below(LOOP);
                let end = start + 1 + random.below(60_000);
                let new = note(60 + random.below(4) as u8, start, end.min(LOOP));
                let id = history.song().new_note_id();
                // It is refused if there is no room, and the next may fit.
                let _ = history.apply(Command::AddNote(CLIP(), id, new));
            }
            let notes: Vec<_> = history.song().notes().collect();
            let (id, old) = notes[random.below(24) as usize];
            let to = Note {
                pitch: 60 + random.below(4) as u8,
                start: random.below(LOOP - old.length + 1),
                ..old
            };
            let after = drop_on(&mut history, &[(id, to)]);
            assert!(after.contains(&(id.number(), to)), "turn {turn}");
            for (i, (_, a)) in after.iter().enumerate() {
                for (_, b) in &after[i + 1..] {
                    let apart = a.end() <= b.start || b.end() <= a.start;
                    assert!(a.pitch != b.pitch || apart, "{a:?} and {b:?}, turn {turn}");
                }
            }
        }
    }

    /// Whether two notes of one pitch meet.
    fn has_overlap(notes: &[(u64, Note)]) -> bool {
        let mut notes: Vec<_> = notes.iter().map(|(_, note)| *note).collect();
        notes.sort_by_key(order);
        let mut pairs = notes.windows(2);
        pairs.any(|pair| pair[0].pitch == pair[1].pitch && pair[0].end() > pair[1].start)
    }

    #[test]
    fn random_edits_to_several_notes_keep_their_shape() {
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let mut history = history(&[]);
        let mut kinds = [0; 5];
        for turn in 0..10_000 {
            if history.song().notes().count() > 60 {
                let ids: Vec<_> = history.song().notes().map(|(id, _)| id).collect();
                let some = ids.into_iter().step_by(2).map(Command::RemoveNote);
                history.apply_to(None, &some.collect::<Vec<_>>()).unwrap();
            }
            while history.song().notes().count() < 24 {
                let start = random.below(LOOP);
                let end = (start + 1 + random.below(60_000)).min(LOOP);
                let new = note(60 + random.below(6) as u8, start, end);
                let id = history.song().new_note_id();
                let _ = history.apply(Command::AddNote(CLIP(), id, new));
            }
            let all: Vec<_> = history.song().notes().collect();
            let mut chosen = all.clone();
            // Often only near the start, so that there is room for copies.
            let until = LOOP / (1 + random.below(6));
            chosen.retain(|(_, note)| note.end() <= until && random.below(3) > 0);
            let notes = without_ids(chosen.clone());
            let id = history.song().new_note_id();
            let ticks = random.below(2 * LOOP) - LOOP;
            let kind = random.below(5) as usize;
            let (placed, left_out) = match kind {
                0 => {
                    let semitones = random.below(9) as i16 - 4;
                    (shift(&chosen, semitones, ticks, LOOP), 0)
                }
                1 | 2 => {
                    let edge = [Edge::Start, Edge::End][kind - 1];
                    (stretch(&all, &chosen, edge, ticks / 8, 2_520, LOOP), 0)
                }
                3 => {
                    let copies = paste(&notes, random.below(LOOP), LOOP, id);
                    (copies.notes, copies.left_out)
                }
                _ => {
                    let copies = duplicate(&notes, LOOP, id);
                    (copies.notes, copies.left_out)
                }
            };
            assert_eq!(placed.len() + left_out, notes.len(), "turn {turn}");
            kinds[kind] += usize::from(!placed.is_empty());
            if matches!(kind, 0 | 3) || kind == 4 {
                // They may be fewer, but those that are there keep their distances.
                let mut kept = notes.clone();
                if let (true, Some((_, first))) = (left_out > 0, placed.first()) {
                    let earliest = |notes: &[Note]| notes.iter().map(|n| n.start).min();
                    let new = earliest(&without_ids(placed.clone()));
                    let by = new.unwrap() - earliest(&notes).unwrap();
                    kept.retain(|note| note.start + by < LOOP);
                    assert_eq!(first.start - by, kept[0].start, "turn {turn}");
                }
                for (pair, new) in kept.windows(2).zip(placed.windows(2)) {
                    let apart = |a: Note, b: Note| {
                        (b.start - a.start, i16::from(b.pitch) - i16::from(a.pitch))
                    };
                    let (old, new) = (apart(pair[0], pair[1]), apart(new[0].1, new[1].1));
                    assert_eq!(old, new, "turn {turn}");
                }
            }
            // This also checks that the song accepts them, and that one undo is enough.
            let after = drop_on(&mut history, &placed);
            for (id, note) in placed {
                assert!(after.contains(&(id.number(), note)), "turn {turn}");
            }
            assert!(!has_overlap(&after), "turn {turn}");
        }
        assert!(kinds.iter().all(|count| *count > 500), "{kinds:?}");
    }
}
