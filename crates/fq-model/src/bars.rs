//! Adding bars to the whole song, or taking them out. Every track, and the words, move
//! together.
//!
//! Adding bars splits a clip that crosses the place. Taking the same bars out again joins the
//! two halves, so that the song is exactly as it was. Two halves are joined when they hold the
//! same things and the second carries on where the first stops, because then one clip sounds
//! the same as both.

use std::ops::Range;

use crate::arrange::NewIds;
use crate::{
    Clip, ClipId, ClipTimes, Command, EditError, Mark, Note, NoteMoves, Song, SoundClip,
    SoundTimes, TrackId, WordLine, words::Splice,
};

/// A piece of a clip of notes or of sound, as it will be.
struct Piece<T> {
    /// The clip that it is, or `None` for a new one.
    id: Option<ClipId>,
    /// The clip that it comes from.
    from: ClipId,
    times: T,
}

impl Song {
    /// The commands that move everything from `at` on later by `length`, and leave that much
    /// empty. A clip that crosses `at` is split there. Nothing changes until they are applied.
    pub fn add_time(&self, at: i64, length: i64) -> Result<Vec<Command>, EditError> {
        self.check_span(at, length)?;
        let mut commands = Commands::default();
        let mut ids = self.new_ids();
        for (track, held) in self.tracks() {
            let clips: Vec<_> = held.clips().collect();
            for (place, &(id, clip)) in clips.iter().enumerate() {
                let times = clip.times();
                // A part too short to be a clip goes with the rest.
                if times.start > at - ClipTimes::SHORTEST && times.end() > at {
                    let moved = shifted(times, length)?;
                    commands.shift(Command::ChangeClip(id, track, moved), place);
                } else if times.end() >= at + ClipTimes::SHORTEST {
                    let left = times.with_edges(times.start, at);
                    let right = times.with_edges(at, times.end());
                    let (Some(left), Some(right)) = (left, right) else {
                        return Err(EditError::BadTimes);
                    };
                    commands.trim.push(Command::ChangeClip(id, track, left));
                    let right = ids.copy(clip, shifted(right, length)?)?;
                    let add = Command::AddClip(track, ids.next_clip()?, Box::new(right));
                    commands.add.push(add);
                }
            }
            let sounds: Vec<_> = held.sound_clips().collect();
            for (place, &(id, clip)) in sounds.iter().enumerate() {
                let times = clip.times;
                let next = sounds.get(place + 1).map(|(_, next)| next.times.start);
                let end = clip.whole_end(self.tempo());
                let end = next.map_or(end, |next| end.min(next));
                let first = self.samples_in(clip, at - times.start);
                let rest = times.length.saturating_sub(first);
                let splits = times.start < at
                    && end > at
                    && first >= SoundTimes::SHORTEST
                    && rest >= SoundTimes::SHORTEST;
                if splits {
                    let left = SoundTimes {
                        length: first,
                        ..times
                    };
                    let left = Command::ChangeSoundClip(id, track, left);
                    commands.trim.push(left);
                    let right = SoundClip {
                        sound: clip.sound.clone(),
                        times: SoundTimes {
                            start: at + length,
                            from: times.from + first,
                            length: rest,
                        },
                    };
                    let add = Command::AddSoundClip(track, ids.next_clip()?, Box::new(right));
                    commands.add.push(add);
                } else if times.start >= at || (end > at && first < SoundTimes::SHORTEST) {
                    let moved = SoundTimes {
                        start: times.start + length,
                        ..times
                    };
                    commands.shift(Command::ChangeSoundClip(id, track, moved), place);
                }
            }
        }
        // The last moves first, so that each goes to a place that is free.
        commands.moves.sort_by_key(|(place, _)| usize::MAX - place);
        let words = self.moved_words(|line| match line {
            Some(line) if line >= at => Some(line + length),
            other => other,
        });
        let marks = self.moved_marks(|mark| if mark >= at { mark + length } else { mark });
        commands.finish(words, marks)
    }

    /// The commands that take out `length` from `at` on, and move everything later back to
    /// close the gap. Clips are trimmed where they cross its edges. Nothing changes until
    /// they are applied.
    pub fn remove_time(&self, at: i64, length: i64) -> Result<Vec<Command>, EditError> {
        self.check_span(at, length)?;
        let mut commands = Commands::default();
        let mut ids = self.new_ids();
        let gone = at..at + length;
        for (track, held) in self.tracks() {
            self.remove_from_notes(
                track,
                held.clips().collect(),
                &gone,
                &mut ids,
                &mut commands,
            )?;
            let sounds = held.sound_clips().collect();
            self.remove_from_sounds(track, sounds, &gone, &mut ids, &mut commands)?;
        }
        let words = self.moved_words(|line| match line {
            // A line whose bar has gone waits for a new one.
            Some(line) if gone.contains(&line) => None,
            Some(line) if line >= gone.end => Some(line - length),
            other => other,
        });
        // A mark whose bar has gone is still something to look at, where the gap closes.
        let marks = self.moved_marks(|mark| {
            if mark >= gone.end {
                mark - length
            } else {
                mark.min(gone.start)
            }
        });
        commands.finish(words, marks)
    }

    fn remove_from_notes(
        &self,
        track: TrackId,
        clips: Vec<(ClipId, &Clip)>,
        gone: &Range<i64>,
        ids: &mut NewIds,
        commands: &mut Commands,
    ) -> Result<(), EditError> {
        let (at, end) = (gone.start, gone.end);
        let length = end - at;
        let mut pieces: Vec<Piece<ClipTimes>> = Vec::new();
        for &(id, clip) in &clips {
            let times = clip.times();
            let whole = |times| Piece {
                id: Some(id),
                from: id,
                times,
            };
            if times.start >= end {
                pieces.push(whole(shifted(times, -length)?));
                continue;
            }
            if times.end() <= at {
                pieces.push(whole(times));
                continue;
            }
            // One that only just reaches into the part that goes moves with what is after it.
            let clear = pieces.last().map_or(0, |last| last.times.end());
            if times.start > end - ClipTimes::SHORTEST
                && times.start - length >= clear
                && times.end() > end
            {
                pieces.push(whole(shifted(times, -length)?));
                continue;
            }
            let mut left = None;
            if times.start < at {
                left = times.with_edges(times.start, at);
                // A tail too short to be a clip stays, if nothing moves onto it.
                let next = clips.iter().map(|(_, other)| other.times().start);
                let next = next.filter(|start| *start >= times.end()).min();
                if times.end() < at + ClipTimes::SHORTEST
                    && next.is_none_or(|next| next - length >= times.end())
                {
                    left = Some(times);
                }
                if let Some(left) = left {
                    pieces.push(whole(left));
                }
            }
            if times.end() > end {
                let right = times.with_edges(times.start.max(end), times.end());
                if let Some(right) = right {
                    pieces.push(Piece {
                        id: left.is_none().then_some(id),
                        from: id,
                        times: shifted(right, -length)?,
                    });
                }
            }
        }

        // Join the two halves of what was split at the place.
        let mut joined = None;
        let seam = pieces.windows(2).position(|pair| {
            let (left, right) = (&pair[0], &pair[1]);
            left.times.start < at && left.times.end() == at && right.times.start == at
        });
        if let Some(seam) = seam {
            let (left, right) = (&pieces[seam], &pieces[seam + 1]);
            let find = |id| clips.iter().find(|(other, _)| *other == id).map(|c| c.1);
            let next = left.times.offset + left.times.length;
            // Two copies side by side also carry on, each from where the other's content
            // ends. Only a clip that repeats its content is taken to have been split there.
            let repeats = left.times.pass_count() > 1 || right.times.pass_count() > 1;
            let carries_on = left.times.in_content(next) == Some(right.times.offset)
                && (next < left.times.content_end() || repeats)
                && (left.times.loop_start, left.times.loop_length)
                    == (right.times.loop_start, right.times.loop_length);
            let alike = match (find(left.from), find(right.from)) {
                (Some(one), Some(other)) => holds_the_same(one, other),
                _ => false,
            };
            if carries_on && alike {
                let right = pieces.remove(seam + 1);
                let left = &mut pieces[seam];
                left.times.length += right.times.length;
                joined = left.id;
                if let Some(id) = right.id.filter(|id| Some(*id) != left.id) {
                    commands.remove.push(Command::RemoveClip(id));
                }
            }
        }

        for &(id, clip) in &clips {
            let old = clip.times();
            let piece = pieces.iter().find(|piece| piece.id == Some(id));
            let Some(piece) = piece else {
                // One that was joined onto another is removed already.
                if !commands.removes(id) {
                    commands.remove.push(Command::RemoveClip(id));
                }
                continue;
            };
            if piece.times == old {
                continue;
            }
            let change = Command::ChangeClip(id, track, piece.times);
            if joined == Some(id) {
                // Into the room that the others leave.
                if old.end() > at {
                    let trimmed = old.with_edges(old.start, at).ok_or(EditError::BadTimes)?;
                    commands.trim.push(Command::ChangeClip(id, track, trimmed));
                }
                commands.grow.push(change);
            } else if piece.times.start == old.start {
                commands.trim.push(change);
            } else {
                commands.moves.push((0, change));
            }
        }
        for piece in pieces.iter().filter(|piece| piece.id.is_none()) {
            let Some(&(_, clip)) = clips.iter().find(|(id, _)| *id == piece.from) else {
                continue;
            };
            let new = ids.copy(clip, piece.times)?;
            let add = Command::AddClip(track, ids.next_clip()?, Box::new(new));
            commands.add.push(add);
        }
        Ok(())
    }

    fn remove_from_sounds(
        &self,
        track: TrackId,
        clips: Vec<(ClipId, &SoundClip)>,
        gone: &Range<i64>,
        ids: &mut NewIds,
        commands: &mut Commands,
    ) -> Result<(), EditError> {
        let (at, end) = (gone.start, gone.end);
        let length = end - at;
        // What is left of the clip that crosses the place, if it keeps its start.
        let mut left: Option<(ClipId, &SoundClip, SoundTimes)> = None;
        for (place, &(id, clip)) in clips.iter().enumerate() {
            let times = clip.times;
            let next = clips.get(place + 1).map(|(_, next)| next.times.start);
            let heard = clip.whole_end(self.tempo());
            let heard = next.map_or(heard, |next| heard.min(next));
            if times.start >= end {
                let new = SoundTimes {
                    start: times.start - length,
                    ..times
                };
                let joins = left.is_some_and(|(_, other, kept)| {
                    new.start == at
                        && other.sound == clip.sound
                        && kept.from + kept.length == times.from
                });
                if let Some((first, _, kept)) = left.filter(|_| joins) {
                    commands.remove.push(Command::RemoveClip(id));
                    let both = SoundTimes {
                        length: kept.length + times.length,
                        ..kept
                    };
                    let both = Command::ChangeSoundClip(first, track, both);
                    commands.grow.push(both);
                    left = None;
                } else {
                    let change = Command::ChangeSoundClip(id, track, new);
                    commands.moves.push((0, change));
                }
                continue;
            }
            if heard <= at {
                if times.start < at {
                    left = Some((id, clip, times));
                }
                continue;
            }
            let before = self.samples_in(clip, at - times.start);
            let kept = (times.start < at && before >= SoundTimes::SHORTEST).then(|| SoundTimes {
                length: before.min(times.length),
                ..times
            });
            if let Some(kept) = kept {
                if kept != times {
                    let change = Command::ChangeSoundClip(id, track, kept);
                    commands.trim.push(change);
                }
                left = Some((id, clip, kept));
            }
            let skipped = self.samples_in(clip, end - times.start);
            let rest = times.length.saturating_sub(skipped);
            let right = (heard > end && rest >= SoundTimes::SHORTEST).then(|| SoundTimes {
                start: at,
                from: times.from + skipped,
                length: rest,
            });
            match (kept, right) {
                (Some(_), Some(right)) => {
                    let right = SoundClip {
                        sound: clip.sound.clone(),
                        times: right,
                    };
                    let add = Command::AddSoundClip(track, ids.next_clip()?, Box::new(right));
                    commands.add.push(add);
                    left = None;
                }
                (None, Some(right)) => {
                    let change = Command::ChangeSoundClip(id, track, right);
                    commands.moves.push((0, change));
                }
                (None, None) => commands.remove.push(Command::RemoveClip(id)),
                (Some(_), None) => {}
            }
        }
        Ok(())
    }

    fn check_span(&self, at: i64, length: i64) -> Result<(), EditError> {
        let good = at >= 0
            && length >= ClipTimes::SHORTEST
            && at
                .checked_add(length)
                .is_some_and(|end| end <= Song::LONGEST);
        good.then_some(()).ok_or(EditError::BadTimes)
    }

    fn new_ids(&self) -> NewIds {
        NewIds {
            clip: self.new_clip_id(),
            note: self.new_note_id(),
        }
    }

    /// How many samples of this clip's file pass in so many ticks. Rounded down.
    fn samples_in(&self, clip: &SoundClip, ticks: i64) -> u64 {
        (ticks.max(0) as f64 * clip.samples_per_tick(self.tempo())).floor() as u64
    }

    /// The marks at these places instead, if any of them moves.
    fn moved_marks(&self, place: impl Fn(i64) -> i64) -> Option<Vec<Mark>> {
        let mut marks = self.marks().to_vec();
        for mark in &mut marks {
            mark.at = place(mark.at).min(Song::LONGEST - 1);
        }
        (marks != self.marks()).then_some(marks)
    }

    /// The change to the words that gives every line this place, if any moves.
    fn moved_words(&self, place: impl Fn(Option<i64>) -> Option<i64>) -> Option<Splice> {
        let old = self.words();
        let new: Vec<_> = old
            .iter()
            .map(|line| {
                let at = place(line.at).filter(|at| *at < Song::LONGEST);
                WordLine::new(line.text.clone(), at)
            })
            .collect();
        let changed = new != old;
        changed.then_some(Splice {
            at: 0,
            remove: old.len(),
            insert: new,
        })
    }
}

/// The same times, later by `by`. Refused if they would leave the song.
fn shifted(times: ClipTimes, by: i64) -> Result<ClipTimes, EditError> {
    let times = ClipTimes {
        start: times.start + by,
        ..times
    };
    let good = times.start >= 0 && times.end() <= Song::LONGEST;
    good.then_some(times).ok_or(EditError::BadTimes)
}

/// Whether two clips have the same notes, movements, timing and key, whatever their ids.
fn holds_the_same(one: &Clip, other: &Clip) -> bool {
    let notes = |clip: &Clip| {
        let mut notes: Vec<(Note, Option<NoteMoves>)> = clip
            .notes()
            .map(|(id, note)| (note, clip.note_moves(id).cloned()))
            .collect();
        notes.sort_by_key(|(note, _)| (note.pitch, note.start));
        notes
    };
    one.moves == other.moves
        && one.timing() == other.timing()
        && one.own_key() == other.own_key()
        && notes(one) == notes(other)
}

/// The commands, in an order that never puts one clip in the way of another.
#[derive(Default)]
struct Commands {
    remove: Vec<Command>,
    trim: Vec<Command>,
    /// Each with its place in its track.
    moves: Vec<(usize, Command)>,
    grow: Vec<Command>,
    add: Vec<Command>,
}

impl Commands {
    fn shift(&mut self, command: Command, place: usize) {
        self.moves.push((place, command));
    }

    fn removes(&self, id: ClipId) -> bool {
        self.remove.contains(&Command::RemoveClip(id))
    }

    fn finish(
        self,
        words: Option<Splice>,
        marks: Option<Vec<Mark>>,
    ) -> Result<Vec<Command>, EditError> {
        let mut all = self.remove;
        all.extend(self.trim);
        all.extend(self.moves.into_iter().map(|(_, command)| command));
        all.extend(self.grow);
        all.extend(self.add);
        all.extend(words.map(Command::SpliceWords));
        all.extend(marks.map(Command::SetMarks));
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

    use super::*;
    use crate::tests::random_numbers;
    use crate::{History, MoveKind, Track, TrackInfo};

    const BAR: i64 = 16 * STEP;

    fn apply(song: &mut Song, commands: Vec<Command>) {
        for command in commands {
            let done = song.apply(command.clone());
            assert!(done.is_ok(), "{command:?}: {done:?}");
        }
    }

    fn add_bars(song: &mut Song, bar: i64, bars: i64) {
        let commands = song.add_time(bar_start(bar), bar_start(bars)).unwrap();
        apply(song, commands);
    }

    fn remove_bars(song: &mut Song, bar: i64, bars: i64) {
        let commands = song.remove_time(bar_start(bar), bar_start(bars)).unwrap();
        apply(song, commands);
    }

    /// Where every clip of notes is, and the song time of each note that is heard.
    fn heard(song: &Song) -> Vec<(usize, i64, u8)> {
        let mut heard = Vec::new();
        for (place, (_, track)) in song.tracks().enumerate() {
            for (_, clip) in track.clips() {
                for pass in clip.times().passes() {
                    for (_, note) in clip.notes() {
                        if pass.content.contains(&note.start) {
                            let at = pass.at + note.start - pass.content.start;
                            heard.push((place, at, note.pitch));
                        }
                    }
                }
            }
        }
        heard.sort_unstable();
        heard
    }

    /// One track with a clip from bar 1 to bar 5 that has a note on every beat and the pedal
    /// down, and a second track with a short clip in bar 6.
    fn song() -> Song {
        let mut song = Song::default();
        let (track, _) = song.tracks().next().unwrap();
        let clip = song.first_clip(track).unwrap().0;
        apply(
            &mut song,
            vec![Command::ChangeClip(
                clip,
                track,
                ClipTimes::new(0, bar_start(4)),
            )],
        );
        for beat in 0..16 {
            let note = Note {
                pitch: 60 + beat as u8,
                start: beat * 4 * STEP,
                length: 2 * STEP,
                velocity: 100,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            apply(&mut song, vec![add]);
        }
        let pedal = Command::SetMoves(
            clip,
            MoveKind::Pedal,
            0..bar_start(4),
            vec![(BAR, 1), (3 * BAR, 0)],
        );
        apply(&mut song, vec![pedal]);
        let other = Track::new(TrackInfo::first(), song.new_device_id())
            .with_clip(song.new_clip_id(), Clip::new(ClipTimes::new(5 * BAR, BAR)));
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(other));
        apply(&mut song, vec![add]);
        song.apply(Command::SpliceWords(Splice {
            at: 0,
            remove: 0,
            insert: vec![
                WordLine::new("one", Some(0)),
                WordLine::new("two", Some(2 * BAR)),
            ],
        }))
        .unwrap();
        song
    }

    #[test]
    fn adding_bars_moves_every_track_and_splits_what_crosses() {
        let before = song();
        let mut song = before.clone();
        add_bars(&mut song, 2, 2);
        let starts: Vec<Vec<_>> = song
            .tracks()
            .map(|(_, track)| {
                let clips = track.clips();
                clips
                    .map(|(_, clip)| (clip.times().start, clip.times().end()))
                    .collect()
            })
            .collect();
        let expected = [
            vec![(0, 2 * BAR), (4 * BAR, 6 * BAR)],
            vec![(7 * BAR, 8 * BAR)],
        ];
        assert_eq!(starts, expected);
        let moved: Vec<_> = heard(&before)
            .into_iter()
            .map(|(track, at, pitch)| {
                let later = if at >= 2 * BAR { 2 * BAR } else { 0 };
                (track, at + later, pitch)
            })
            .collect();
        assert_eq!(heard(&song), moved);
        let words: Vec<_> = song.words().iter().map(|line| line.at).collect();
        assert_eq!(words, [Some(0), Some(4 * BAR)]);
    }

    #[test]
    fn marks_move_with_their_bars_and_one_in_a_removed_bar_stays_at_the_seam() {
        let mut song = song();
        let mark = |at| Mark {
            at,
            ..Mark::default()
        };
        let marks = vec![mark(BAR), mark(2 * BAR + STEP), mark(5 * BAR)];
        song.apply(Command::SetMarks(marks)).unwrap();
        let places = |song: &Song| song.marks().iter().map(|m| m.at).collect::<Vec<_>>();
        add_bars(&mut song, 2, 2);
        assert_eq!(places(&song), [BAR, 4 * BAR + STEP, 7 * BAR]);
        remove_bars(&mut song, 4, 1);
        assert_eq!(places(&song), [BAR, 4 * BAR, 6 * BAR]);
    }

    #[test]
    fn copies_side_by_side_stay_two_clips_and_a_stretched_loop_is_one_again() {
        // Each is a place and a length, and plays the same bar, round and round.
        let with = |clips: &[(i64, i64)]| {
            let mut song = Song::default();
            let track = song.tracks().next().unwrap().0;
            let old: Vec<_> = song
                .tracks()
                .next()
                .unwrap()
                .1
                .clips()
                .map(|c| c.0)
                .collect();
            for id in old {
                song.apply(Command::RemoveClip(id)).unwrap();
            }
            for &(start, length) in clips {
                let times = ClipTimes {
                    start,
                    length,
                    ..ClipTimes::new(0, BAR)
                };
                let clip = Box::new(Clip::new(times));
                let add = Command::AddClip(track, song.new_clip_id(), clip);
                song.apply(add).unwrap();
            }
            song
        };
        for before in [with(&[(0, BAR), (BAR, BAR)]), with(&[(0, 4 * BAR)])] {
            for bar in [1, 2, 3] {
                let mut song = before.clone();
                add_bars(&mut song, bar, 2);
                remove_bars(&mut song, bar, 2);
                assert_eq!(song, before, "bar {bar}");
            }
        }
    }

    #[test]
    fn adding_bars_and_removing_them_gives_back_the_same_song() {
        for bar in [0, 1, 2, 3, 4, 5, 6, 9] {
            for bars in [1, 2, 7] {
                let before = song();
                let mut song = before.clone();
                add_bars(&mut song, bar, bars);
                remove_bars(&mut song, bar, bars);
                assert_eq!(song, before, "bar {bar}, {bars} bars");
            }
        }
    }

    #[test]
    fn removing_bars_takes_out_what_is_in_them_and_closes_the_gap() {
        let before = song();
        let mut song = before.clone();
        remove_bars(&mut song, 1, 2);
        let expected: Vec<_> = heard(&before)
            .into_iter()
            .filter(|(_, at, _)| !(BAR..3 * BAR).contains(at))
            .map(|(track, at, pitch)| {
                let earlier = if at >= 3 * BAR { 2 * BAR } else { 0 };
                (track, at - earlier, pitch)
            })
            .collect();
        assert_eq!(heard(&song), expected);
        // The line in the bars that went waits for a new bar.
        let words: Vec<_> = song.words().iter().map(|line| line.at).collect();
        assert_eq!(words, [Some(0), None]);
    }

    #[test]
    fn each_is_one_step_of_undo() {
        let before = song();
        for commands in [
            before.add_time(BAR, BAR).unwrap(),
            before.remove_time(BAR, BAR).unwrap(),
        ] {
            let mut history = History::new(before.clone());
            history.apply_to(None, &commands).unwrap();
            assert!(*history.song() != before);
            assert!(history.undo());
            assert_eq!(*history.song(), before);
            assert!(!history.undo());
        }
    }

    #[test]
    fn a_clip_of_sound_is_split_and_joined_again() {
        let mut song = Song::default();
        let sound = crate::zone::tests::sound(1, 480_000);
        let track = Track::new(TrackInfo::first(), song.new_device_id()).with_kind(Track::SOUND);
        let id = song.new_track_id();
        apply(
            &mut song,
            vec![Command::AddTrack(id, usize::MAX, Box::new(track))],
        );
        let clip = SoundClip {
            times: SoundTimes::whole(BAR / 2 + 77, &sound),
            sound,
        };
        let add = Command::AddSoundClip(id, song.new_clip_id(), Box::new(clip));
        apply(&mut song, vec![add]);
        let before = song.clone();
        add_bars(&mut song, 1, 3);
        let sounds: Vec<_> = song.track(id).unwrap().sound_clips().collect();
        assert_eq!(sounds.len(), 2);
        assert_eq!(sounds[1].1.times.start, 4 * BAR);
        assert_eq!(sounds[0].1.times.length + sounds[1].1.times.length, 480_000);
        remove_bars(&mut song, 1, 3);
        assert_eq!(song, before);
        // Taking bars out of the middle skips that much of the file.
        remove_bars(&mut song, 1, 1);
        let lengths: u64 = (song.track(id).unwrap().sound_clips())
            .map(|(_, clip)| clip.times.length)
            .sum();
        // A bar is two seconds.
        assert_eq!(lengths, 480_000 - 88_200);
    }

    #[test]
    fn random_songs_come_back_whatever_their_clips_are_like() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        for turn in 0..2_000 {
            let mut song = Song::default();
            let (track, _) = song.tracks().next().unwrap();
            let first = song.first_clip(track).unwrap().0;
            apply(&mut song, vec![Command::RemoveClip(first)]);
            let mut at = 0;
            for _ in 0..1 + below(4) {
                at += below(3) as i64 * below(40) as i64 * STEP / 2;
                let length = STEP + below(60) as i64 * STEP / 3;
                let loop_length = STEP * (1 + below(20) as i64);
                let times = ClipTimes {
                    start: at,
                    length,
                    offset: below(loop_length as u64) as i64,
                    loop_start: 0,
                    loop_length,
                };
                let id = song.new_clip_id();
                apply(
                    &mut song,
                    vec![Command::AddClip(track, id, Box::new(Clip::new(times)))],
                );
                let note = Note {
                    pitch: below(100) as u8,
                    start: 0,
                    length: STEP,
                    velocity: 90,
                };
                let add = Command::AddNote(id, song.new_note_id(), note);
                apply(&mut song, vec![add]);
                at += length;
            }
            let before = song.clone();
            let (bar, bars) = (below(6) as i64, 1 + below(3) as i64);
            add_bars(&mut song, bar, bars);
            remove_bars(&mut song, bar, bars);
            assert_eq!(song, before, "turn {turn}: bar {bar}, {bars} bars");
            // Taking bars out of any song never fails.
            remove_bars(&mut song, bar, bars);
        }
    }
}
