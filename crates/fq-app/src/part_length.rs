//! How many bars a part has before it repeats, and the loop with it. This works out the
//! changes, and knows nothing about the screen.

use fq_model::{ClipId, ClipTimes, Command, LoopRange, MoveKind, NoteId, Song, Track, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

/// The lengths that can be chosen, in bars.
pub const BARS: [i64; 8] = [1, 2, 3, 4, 6, 8, 12, 16];

const PER_BEAT: i64 = 4;

/// A length in sixteenths, as whole bars, beats and sixteenths.
fn split(length: i64) -> [i64; 3] {
    let sixteenths = length / TICKS_PER_SIXTEENTH;
    let per_bar = bar_start(1) / TICKS_PER_SIXTEENTH;
    let left = sixteenths % per_bar;
    [sixteenths / per_bar, left / PER_BEAT, left % PER_BEAT]
}

/// A length as it is typed: "2" for whole bars, and otherwise bars.beats.sixteenths, such
/// as "2.3.0".
pub fn typed(length: i64) -> String {
    match split(length) {
        [bars, 0, 0] => bars.to_string(),
        [bars, beats, sixteenths] => format!("{bars}.{beats}.{sixteenths}"),
    }
}

/// A length for a button or a menu: "2 bars", or "2.3.0" if it is not whole bars.
pub fn text(length: i64) -> String {
    match split(length) {
        [_, 0, 0] => words(length),
        _ => typed(length),
    }
}

/// A length in a sentence, such as "2 bars 3 beats".
pub fn words(length: i64) -> String {
    let parts = split(length).into_iter().zip(["bar", "beat", "sixteenth"]);
    let parts: Vec<String> = parts
        .filter(|(count, _)| *count > 0)
        .map(|(count, unit)| {
            let s = if count == 1 { "" } else { "s" };
            format!("{count} {unit}{s}")
        })
        .collect();
    parts.join(" ")
}

/// The length that was typed, as bars, bars.beats or bars.beats.sixteenths, counting each
/// from nothing. `None` if it is not one of those, or is no length at all.
pub fn parse(typed: &str) -> Option<i64> {
    let per_bar = bar_start(1) / TICKS_PER_SIXTEENTH;
    let mut units = [per_bar, PER_BEAT, 1].into_iter();
    let mut sixteenths = 0;
    for part in typed.trim().split('.') {
        let fits = (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
        if !fits {
            return None;
        }
        sixteenths += part.parse::<i64>().ok()? * units.next()?;
    }
    (sixteenths > 0).then(|| sixteenths * TICKS_PER_SIXTEENTH)
}

/// The times with a part this long. It begins where it did, if that is still in the
/// content, and otherwise where the repeat does. The song refuses one that is not allowed.
fn repeating(mut times: ClipTimes, part: i64) -> ClipTimes {
    times.loop_length = part;
    if times.offset >= times.content_end() {
        times.offset = times.loop_start;
    }
    times
}

/// Whether a clip starts and ends where the loop does, so that its length goes with it.
pub fn goes_with_loop(times: ClipTimes, range: LoopRange) -> bool {
    range.on && times.start == range.start && times.length == range.length
}

/// The commands that make a clip's part this long, and the loop with it. Empty if
/// there is nothing to change.
pub fn set_length(song: &Song, clip: ClipId, part: i64) -> Vec<Command> {
    let Some(times) = song.clip(clip).map(|clip| clip.times()) else {
        return Vec::new();
    };
    if part < TICKS_PER_SIXTEENTH {
        return Vec::new();
    }
    let range = song.loop_range();
    let clips: Vec<(ClipId, TrackId, ClipTimes)> = song
        .tracks()
        .flat_map(|(track, entry)| {
            let clips = entry.clips();
            clips.map(move |(id, other)| (id, track, other.times()))
        })
        .collect();
    let mut commands = Vec::new();
    if goes_with_loop(times, range) {
        let together = clips
            .iter()
            .filter(|(_, _, times)| goes_with_loop(*times, range));
        let longest = together
            .clone()
            .map(|(id, _, times)| if *id == clip { part } else { times.loop_length })
            .max();
        let length = longest.unwrap_or(part);
        for &(id, track, old) in together {
            let mut new = old;
            if id == clip {
                new = repeating(old, part);
            }
            new.length = length;
            if new != old {
                commands.push(Command::ChangeClip(id, track, new));
            }
        }
        if length != range.length {
            commands.push(Command::SetLoop(LoopRange { length, ..range }));
        }
    } else if let Some(&(id, track, old)) = clips.iter().find(|(id, ..)| *id == clip) {
        let mut new = repeating(old, part);
        // One that plays its part once stays that way. One that repeats keeps its place.
        if old.length <= old.content_end() - old.offset {
            new.length = (new.content_end() - new.offset).max(TICKS_PER_SIXTEENTH);
        }
        if new != old {
            commands.push(Command::ChangeClip(id, track, new));
        }
    }
    commands
}

/// Why [`double`] cannot make this clip's part twice as long. `None` if it can.
pub fn cannot_double(song: &Song, clip: ClipId) -> Option<&'static str> {
    const LONGEST: &str = "The song cannot be any longer.";
    let found = song.clip(clip)?;
    let times = found.times();
    let part = times.loop_length;
    if times.start + 2 * part > Song::LONGEST {
        return Some(LONGEST);
    }
    for command in set_length(song, clip, 2 * part) {
        let Command::ChangeClip(id, track, new) = command else {
            continue;
        };
        if new.end() > Song::LONGEST {
            return Some(LONGEST);
        }
        let clips = song.track(track).into_iter().flat_map(Track::clips);
        let mut after =
            clips.filter(|(other, clip)| *other != id && clip.times().start >= new.start);
        if after.any(|(_, clip)| clip.times().start < new.end()) {
            return Some("Another clip is in the way.");
        }
    }
    let starts = |from: i64, to: i64| {
        let notes = found.notes();
        notes
            .filter(|(_, note)| (from..to).contains(&note.start))
            .count()
    };
    let from = times.loop_start;
    let notes =
        song.notes().count() - starts(from + part, from + 2 * part) + starts(from, from + part);
    (notes > Song::MOST_NOTES).then_some("The song cannot hold any more notes.")
}

/// The commands that make a clip's part twice as long, as [`set_length`] does, with a copy of
/// it in the new half. What was hidden there is replaced. Empty if [`cannot_double`].
pub fn double(song: &Song, id: ClipId) -> Vec<Command> {
    let Some(clip) = song.clip(id) else {
        return Vec::new();
    };
    if cannot_double(song, id).is_some() {
        return Vec::new();
    }
    let (from, part) = (clip.times().loop_start, clip.times().loop_length);
    let end = from + part;
    let mut commands = set_length(song, id, 2 * part);
    // Only what starts in the part is heard in it, and no longer than to its end.
    let heard: Vec<_> = clip
        .notes()
        .filter(|(_, note)| (from..end).contains(&note.start))
        .collect();
    let hidden = clip
        .notes()
        .filter(|(_, note)| (end..end + part).contains(&note.start));
    commands.extend(hidden.map(|(note, _)| Command::RemoveNote(note)));
    let first = song.new_note_id().number();
    let mut cut = Vec::new();
    for &(note_id, mut note) in &heard {
        if note.end() > end {
            note.length = end - note.start;
            cut.push(Command::ChangeNote(note_id, note));
        }
    }
    commands.extend(cut);
    for (number, &(note_id, mut note)) in (first..).zip(&heard) {
        note.length = note.length.min(end - note.start);
        note.start += part;
        let new = NoteId::new(number);
        commands.push(match clip.note_moves(note_id) {
            Some(moves) => Command::AddMovingNote(id, new, note, Box::new(moves.clone())),
            None => Command::AddNote(id, new, note),
        });
    }
    commands.extend(MoveKind::ALL.into_iter().map(|kind| {
        // Each control starts the new half as it starts the part.
        let start = (end, clip.move_at(kind, from));
        let later = clip
            .moves(kind)
            .filter(|(tick, _)| (from + 1..end).contains(tick));
        let later = later.map(|(tick, value)| (tick + part, value));
        let moves = std::iter::once(start).chain(later).collect();
        Command::SetMoves(id, kind, end..end + part, moves)
    }));
    commands
}

/// As [`set_length`], for a drag of the end of the part. A clip that would run into the
/// next one stops there.
pub fn drag_length(song: &Song, clip: ClipId, part: i64) -> Vec<Command> {
    let mut commands = set_length(song, clip, part);
    for command in &mut commands {
        let Command::ChangeClip(id, track, times) = command else {
            continue;
        };
        let clips = song.track(*track).into_iter().flat_map(Track::clips);
        let next = clips
            .filter(|(other, clip)| other != id && clip.times().start > times.start)
            .map(|(_, clip)| clip.times().start)
            .min();
        if let Some(next) = next {
            times.length = times.length.min(next - times.start);
        }
    }
    commands
}

#[cfg(test)]
mod tests {
    use fq_model::{Clip, History, Note, TrackInfo};

    use super::*;

    /// A song with a track for each of these clips, given as start and part in bars, and
    /// bars of the clip. The loop is 2 bars from the start.
    fn song(clips: &[(i64, i64, i64)]) -> Song {
        let mut song = Song::default();
        for (place, &(start, part, length)) in clips.iter().enumerate() {
            let mut times = ClipTimes::new(bar_start(start), bar_start(length));
            times.loop_length = bar_start(part);
            if place == 0 {
                let (track, _) = song.tracks().next().unwrap();
                let id = song.tracks().next().unwrap().1.clips().next().unwrap().0;
                song.apply(Command::ChangeClip(id, track, times)).unwrap();
                continue;
            }
            let info = TrackInfo {
                name: format!("Track {place}"),
                ..song.new_track_info()
            };
            let track = Track::new(info, song.new_device_id())
                .with_clip(song.new_clip_id(), Clip::new(times));
            let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
            song.apply(add).unwrap();
        }
        song
    }

    fn clips(song: &Song) -> Vec<ClipId> {
        let tracks = song.tracks();
        tracks
            .flat_map(|(_, track)| track.clips().map(|(id, _)| id))
            .collect()
    }

    /// Makes the change, and returns each clip's part and length, and the loop, in bars.
    fn change(song: &mut Song, place: usize, bars: i64) -> (Vec<(i64, i64)>, i64) {
        for command in set_length(song, clips(song)[place], bar_start(bars)) {
            song.apply(command).unwrap();
        }
        let in_bars = |ticks: i64| ticks / bar_start(1);
        let times = clips(song).into_iter().map(|id| {
            let times = song.clip(id).unwrap().times();
            (in_bars(times.loop_length), in_bars(times.length))
        });
        (times.collect(), in_bars(song.loop_length()))
    }

    #[test]
    fn one_track_takes_the_loop_with_it() {
        let mut one = song(&[(0, 2, 2)]);
        assert_eq!(change(&mut one, 0, 4), (vec![(4, 4)], 4));
        assert_eq!(change(&mut one, 0, 1), (vec![(1, 1)], 1));
    }

    #[test]
    fn shorter_parts_repeat_to_fill_the_loop() {
        let mut two = song(&[(0, 2, 2), (0, 2, 2)]);
        // The bass and the loop are 4 bars, and the drums play their 2 bars twice.
        assert_eq!(change(&mut two, 1, 4), (vec![(2, 4), (4, 4)], 4));
        // The loop stays with the longest, and the drums play their bar four times.
        assert_eq!(change(&mut two, 0, 1), (vec![(1, 4), (4, 4)], 4));
        assert_eq!(change(&mut two, 1, 2), (vec![(1, 2), (2, 2)], 2));
    }

    #[test]
    fn a_clip_that_does_not_go_with_the_loop_changes_alone() {
        // One that played its part once, and one that repeats.
        let mut other = song(&[(0, 2, 2), (4, 2, 2), (4, 1, 4)]);
        assert_eq!(change(&mut other, 1, 3), (vec![(2, 2), (3, 3), (1, 4)], 2));
        assert_eq!(change(&mut other, 2, 2), (vec![(2, 2), (3, 3), (2, 4)], 2));
        // And with the loop off.
        let mut off = song(&[(0, 2, 2), (0, 2, 2)]);
        let range = off.loop_range();
        off.apply(Command::SetLoop(LoopRange { on: false, ..range }))
            .unwrap();
        assert_eq!(change(&mut off, 0, 4), (vec![(4, 4), (2, 2)], 2));
    }

    #[test]
    fn a_part_that_starts_elsewhere_still_changes_its_length() {
        let mut one = song(&[(0, 2, 2)]);
        assert_eq!(set_length(&one, clips(&one)[0], bar_start(2)), []);
        let id = clips(&one)[0];
        let (track, _) = one.tracks().next().unwrap();
        let mut times = ClipTimes::new(0, bar_start(2));
        times.offset = bar_start(1);
        one.apply(Command::ChangeClip(id, track, times)).unwrap();
        // It plays once from its second bar, and goes on doing that.
        times.length = bar_start(1);
        one.apply(Command::ChangeClip(id, track, times)).unwrap();
        for command in set_length(&one, id, bar_start(4)) {
            one.apply(command).unwrap();
        }
        let after = one.clip(id).unwrap().times();
        assert_eq!((after.offset, after.length), (bar_start(1), bar_start(3)));
    }

    #[test]
    fn lengths_say_their_bars_beats_and_sixteenths() {
        let sixteenth = TICKS_PER_SIXTEENTH;
        for (length, shown, typed_as, said) in [
            (bar_start(1), "1 bar", "1", "1 bar"),
            (bar_start(2), "2 bars", "2", "2 bars"),
            (bar_start(3) / 2, "1.2.0", "1.2.0", "1 bar 2 beats"),
            (13 * sixteenth, "0.3.1", "0.3.1", "3 beats 1 sixteenth"),
            (
                bar_start(2) + 2 * sixteenth,
                "2.0.2",
                "2.0.2",
                "2 bars 2 sixteenths",
            ),
        ] {
            assert_eq!(text(length), shown);
            assert_eq!(typed(length), typed_as);
            assert_eq!(words(length), said);
            assert_eq!(parse(typed_as), Some(length));
        }
    }

    #[test]
    fn typed_lengths_count_each_part_from_nothing() {
        for (input, length) in [
            (" 3 ", bar_start(3)),
            ("3.0.0", bar_start(3)),
            ("0.6", bar_start(1) + bar_start(1) / 2),
            ("0.0.1", TICKS_PER_SIXTEENTH),
        ] {
            assert_eq!(parse(input), Some(length), "{input}");
        }
        for input in ["", "0", "0.0.0", ".5", "5.", "+1", "1 2", "1,5", "10000"] {
            assert_eq!(parse(input), None, "{input}");
        }
    }

    #[test]
    fn a_song_takes_the_changes_or_refuses_them_all_and_loses_no_note() {
        let mut random = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = move |n: i64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % n as u64) as i64
        };
        for _ in 0..10_000 {
            let clips_in: Vec<_> = (0..1 + below(4))
                .map(|_| {
                    let (start, part) = (below(3) * 2, 1 + below(4));
                    let length = if below(2) == 0 { part } else { 2 };
                    (start, part, length)
                })
                .collect();
            let mut song = song(&clips_in);
            let ids = clips(&song);
            // A second clip on the first track can be in the way.
            if below(2) == 0 {
                let (track, _) = song.tracks().next().unwrap();
                let at = bar_start(2 + below(8));
                let clip = Clip::new(ClipTimes::new(at, bar_start(2)));
                let _ = song.apply(Command::AddClip(track, song.new_clip_id(), Box::new(clip)));
            }
            for &id in &ids {
                let note = Note {
                    pitch: 60,
                    start: below(8) * bar_start(1),
                    length: TICKS_PER_SIXTEENTH,
                    velocity: 100,
                };
                song.apply(Command::AddNote(id, song.new_note_id(), note))
                    .unwrap();
            }
            let before = song.clone();
            let notes = before.notes().count();
            let chosen = ids[below(ids.len() as i64) as usize];
            let commands = set_length(&song, chosen, bar_start(BARS[below(8) as usize]));
            let mut history = History::new(song);
            let made = history.apply_to(None, &commands);
            assert_eq!(history.song().notes().count(), notes);
            if made.is_ok() && !commands.is_empty() {
                assert!(history.undo());
            }
            assert_eq!(*history.song(), before);
        }
    }
}
