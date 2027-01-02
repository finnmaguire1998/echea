//! Putting clips of sound where others may already be.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::arrange::NewIds;
use crate::{ClipId, Command, EditError, Song, SoundClip, SoundFile, SoundTimes, TrackId};

/// A clip of sound to put in the song with [`Song::place_all`].
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedSound {
    /// A sound track.
    pub track: TrackId,
    pub times: SoundTimes,
    pub what: WhatSound,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WhatSound {
    /// A clip that is in the song.
    Move(ClipId),
    /// A new clip of this file.
    Add(SoundFile),
}

/// Where each clip that moves goes to.
type Moving = BTreeMap<ClipId, (TrackId, SoundTimes)>;

impl Song {
    /// The commands that put these here, and first trim, split or remove whatever is beneath.
    /// How much that is follows from the tempo.
    pub(crate) fn place_sounds(
        &self,
        items: &[PlacedSound],
        ids: &mut NewIds,
    ) -> Result<Vec<Command>, EditError> {
        let mut moving = Moving::new();
        let mut added = Vec::new();
        let mut covered = BTreeMap::<TrackId, Vec<Range<i64>>>::new();
        for PlacedSound { track, times, what } in items {
            let on = self.track(*track).ok_or(EditError::MissingTrack)?;
            if !on.is_sound() {
                return Err(EditError::NotesOrSound);
            }
            let sound = match what {
                WhatSound::Move(id) => {
                    let clip = self.sound_clip(*id).ok_or(EditError::MissingClip)?;
                    if moving.insert(*id, (*track, *times)).is_some() {
                        return Err(EditError::IdInUse);
                    }
                    &clip.sound
                }
                WhatSound::Add(sound) => sound,
            };
            let clip = SoundClip {
                sound: sound.clone(),
                times: *times,
            };
            clip.check()?;
            let end = clip.whole_end(self.tempo);
            covered.entry(*track).or_default().push(times.start..end);
            if let WhatSound::Add(_) = what {
                let add = Command::AddSoundClip(*track, ids.next_clip()?, Box::new(clip));
                added.push(add);
            }
        }
        for covered in covered.values_mut() {
            covered.sort_by_key(|range| range.start);
            if covered
                .windows(2)
                .any(|pair| pair[0].start == pair[1].start)
            {
                return Err(EditError::ClipOverlap);
            }
            // As in the song, each stops where the next one starts.
            for i in 1..covered.len() {
                covered[i - 1].end = covered[i - 1].end.min(covered[i].start);
            }
        }

        let mut commands = Vec::new();
        for (track, covered) in &covered {
            let on = self.track(*track).ok_or(EditError::MissingTrack)?;
            let clips = on.sound_clips();
            let staying: Vec<_> = clips.filter(|(id, _)| !moving.contains_key(id)).collect();
            for (i, (id, clip)) in staying.iter().enumerate() {
                let next = staying
                    .get(i + 1)
                    .map_or(Self::LONGEST, |n| n.1.times.start);
                let place = clip.times.start..clip.whole_end(self.tempo).min(next);
                let Some(left) = self.uncovered_sound(clip, place, covered) else {
                    continue;
                };
                let mut left = left.into_iter().peekable();
                // The first piece keeps the id. If it starts later than before, something that
                // is about to move may still be there.
                match left.next_if(|times| times.start == clip.times.start) {
                    Some(times) => commands.push(Command::ChangeSoundClip(*id, *track, times)),
                    None => {
                        commands.push(Command::RemoveClip(*id));
                        if let Some(times) = left.next() {
                            added.push(with_times(*track, *id, clip, times));
                        }
                    }
                }
                for times in left {
                    added.push(with_times(*track, ids.next_clip()?, clip, times));
                }
            }
        }

        let mut order = Order::new(self, &moving);
        for id in moving.keys() {
            order.visit(*id);
        }
        let (done, lifted) = (order.done, order.lifted);
        commands.extend(lifted.iter().map(|id| Command::RemoveClip(*id)));
        for id in done {
            let (track, times) = moving[&id];
            let clip = self.sound_clip(id).ok_or(EditError::MissingClip)?;
            if lifted.contains(&id) {
                added.push(with_times(track, id, clip, times));
            } else if (self.track_of(id), clip.times) != (Some(track), times) {
                commands.push(Command::ChangeSoundClip(id, track, times));
            }
        }
        commands.extend(added);
        Ok(commands)
    }

    /// The parts of a clip that are not covered, without any that are too short. `None` if
    /// nothing covers it. The ranges are in order, and do not overlap.
    fn uncovered_sound(
        &self,
        clip: &SoundClip,
        place: Range<i64>,
        covered: &[Range<i64>],
    ) -> Option<Vec<SoundTimes>> {
        let per_tick = clip.samples_per_tick(self.tempo);
        // A clip ends between two ticks, so neighbours can seem to share a part of a sample.
        let sample = (1.0 / per_tick).ceil() as i64;
        let mut left = Vec::new();
        let mut from = place.start;
        for range in covered {
            let is_beside = range.start != place.start
                && (place.end - range.start <= sample || range.end - place.start <= sample);
            if range.start < place.end && place.start < range.end && !is_beside {
                left.push((from..range.start, true));
                from = range.end;
            }
        }
        if left.is_empty() {
            return None;
        }
        left.push((from..place.end, false));
        let offset = |tick: i64| {
            let samples = ((tick - place.start) as f64 * per_tick).round();
            (samples as u64).min(clip.times.length)
        };
        let piece = |(ticks, is_cut): (Range<i64>, bool)| {
            let start = offset(ticks.start);
            // What was hidden behind the next clip stays as it was.
            let end = if is_cut {
                offset(ticks.end)
            } else {
                clip.times.length
            };
            let length = end.saturating_sub(start);
            let fits = ticks.start < ticks.end && length >= SoundTimes::SHORTEST;
            fits.then_some(SoundTimes {
                start: ticks.start,
                from: clip.times.after(start as i64, clip.sound.frames),
                length,
                level: clip.times.level,
            })
        };
        Some(left.into_iter().filter_map(piece).collect())
    }
}

fn with_times(track: TrackId, id: ClipId, clip: &SoundClip, times: SoundTimes) -> Command {
    let sound = clip.sound.clone();
    Command::AddSoundClip(track, id, Box::new(SoundClip { sound, times }))
}

/// The order to move clips in, so that no two ever start at the same place.
struct Order<'a> {
    moving: &'a Moving,
    /// Where each of them is now.
    at: BTreeMap<(TrackId, i64), ClipId>,
    seen: BTreeSet<ClipId>,
    done: Vec<ClipId>,
    /// These want each other's places. They have to be taken out first and put back last.
    lifted: BTreeSet<ClipId>,
}

impl<'a> Order<'a> {
    fn new(song: &Song, moving: &'a Moving) -> Self {
        let place = |id: &ClipId| {
            let start = song.sound_clip(*id)?.times.start;
            Some(((song.track_of(*id)?, start), *id))
        };
        Self {
            moving,
            at: moving.keys().filter_map(place).collect(),
            seen: BTreeSet::new(),
            done: Vec::new(),
            lifted: BTreeSet::new(),
        }
    }

    /// Puts whatever is in the way of a clip before it.
    fn visit(&mut self, id: ClipId) {
        let mut waiting = Vec::new();
        let mut next = Some(id);
        while let Some(id) = next.filter(|id| self.seen.insert(*id)) {
            waiting.push(id);
            let (track, times) = self.moving[&id];
            next = self.at.get(&(track, times.start)).copied();
            next = next.filter(|other| *other != id);
        }
        // It is waiting for one of these, so they go round in a circle.
        self.lifted.extend(next.filter(|id| waiting.contains(id)));
        self.done.extend(waiting.into_iter().rev());
    }
}

#[cfg(test)]
mod tests {
    use fq_time::Tempo;

    use super::*;
    use crate::sound_clip::tests::{add, clip, sound_track};
    use crate::tests::random_numbers;
    use crate::{ClipTimes, Placed, What};

    const BEAT: i64 = fq_time::TICKS_PER_QUARTER;
    /// Samples in a beat of the test files at 120 beats per minute.
    const SAMPLES: u64 = 22_050;

    /// What each clip of a track plays: its start, and the samples from and to. In beats.
    fn heard(song: &Song, track: TrackId) -> Vec<(f64, f64, f64)> {
        let beats = |samples: u64| samples as f64 / SAMPLES as f64;
        let clips = song.track(track).unwrap().sound_clips();
        clips
            .map(|(_, clip)| {
                let SoundTimes {
                    start,
                    from,
                    length,
                    ..
                } = clip.times;
                let start = start as f64 / BEAT as f64;
                (start, beats(from), beats(from + length))
            })
            .collect()
    }

    fn moved(song: &Song, id: ClipId, track: TrackId, beat: i64) -> PlacedSound {
        let times = SoundTimes {
            start: beat * BEAT,
            ..song.sound_clip(id).unwrap().times
        };
        PlacedSound {
            track,
            times,
            what: WhatSound::Move(id),
        }
    }

    fn new(number: u64, track: TrackId, beat: i64, beats: u64) -> PlacedSound {
        let clip = clip(number, beat, beats * SAMPLES);
        PlacedSound {
            track,
            times: clip.times,
            what: WhatSound::Add(clip.sound),
        }
    }

    /// Applies the commands, and checks that they can be taken back.
    fn place(song: &mut Song, items: &[PlacedSound]) -> Vec<Command> {
        let before = song.clone();
        let commands = song.place_all(&[], items).unwrap();
        let mut undo = Vec::new();
        for command in &commands {
            undo.push(song.apply(command.clone()).unwrap());
        }
        let mut back = song.clone();
        for command in undo.into_iter().rev() {
            back.apply(command).unwrap();
        }
        assert_eq!(back, before);
        commands
    }

    /// A song with clips of 4 beats at each of these beats, on a sound track of its own.
    fn song_with(beats: &[i64]) -> (Song, TrackId, Vec<ClipId>) {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let ids = beats.iter().zip(1..).map(|(beat, number)| {
            let clip = clip(number, *beat, 4 * SAMPLES);
            add(&mut song, track, clip).unwrap()
        });
        let ids = ids.collect();
        (song, track, ids)
    }

    #[test]
    fn a_new_clip_cuts_what_is_beneath() {
        let all = |at: f64| (at, 0.0, 4.0);
        for (beat, beats, left) in [
            (4, 4, vec![all(0.0), all(4.0)]),
            (2, 4, vec![(0.0, 0.0, 2.0), all(2.0)]),
            (
                1,
                1,
                vec![(0.0, 0.0, 1.0), (1.0, 0.0, 1.0), (2.0, 2.0, 4.0)],
            ),
            (0, 1, vec![(0.0, 0.0, 1.0), (1.0, 1.0, 4.0)]),
            (0, 4, vec![all(0.0)]),
            (0, 8, vec![(0.0, 0.0, 8.0)]),
        ] {
            let (mut song, track, ids) = song_with(&[0]);
            place(&mut song, &[new(9, track, beat, beats)]);
            assert_eq!(heard(&song, track), left, "{beat} {beats}");
            // What is left of it is still the same clip.
            assert_eq!(song.sound_clip(ids[0]).is_some(), beats < 4 || beat > 0);
        }
    }

    #[test]
    fn what_a_faster_tempo_hides_is_not_cut() {
        let (mut song, track, ids) = song_with(&[0, 4]);
        let tempo = |song: &mut Song, bpm| {
            let tempo = Tempo::new(bpm).unwrap();
            song.apply(Command::SetTempo(tempo)).unwrap();
        };
        tempo(&mut song, 240.0);
        // The first would go on beneath the second one, but that is not where this one goes.
        place(&mut song, &[new(9, track, 20, 1)]);
        assert_eq!(song.sound_clip(ids[0]).unwrap().times.length, 4 * SAMPLES);
        // Both move together, and stay as they were.
        let both = [
            moved(&song, ids[0], track, 2),
            moved(&song, ids[1], track, 6),
        ];
        place(&mut song, &both);
        tempo(&mut song, 120.0);
        let all = |at: f64| (at, 0.0, 4.0);
        assert_eq!(heard(&song, track), [all(2.0), all(6.0), (20.0, 0.0, 1.0)]);
    }

    #[test]
    fn clips_move_past_each_other_and_to_other_tracks() {
        let (mut song, track, ids) = song_with(&[0, 4, 8]);
        let other = sound_track(&mut song);
        // Each goes where the next one was, and the last to the first.
        let round = [
            moved(&song, ids[0], track, 4),
            moved(&song, ids[1], track, 8),
            moved(&song, ids[2], track, 0),
        ];
        place(&mut song, &round);
        let order: Vec<_> = song.track(track).unwrap().sound_clips().collect();
        let order: Vec<_> = order.into_iter().map(|(id, _)| id).collect();
        assert_eq!(order, [ids[2], ids[0], ids[1]]);
        // A shift takes one command for each.
        let shift = [
            moved(&song, ids[0], track, 8),
            moved(&song, ids[1], track, 12),
        ];
        assert_eq!(place(&mut song, &shift).len(), 2);
        let to_other = moved(&song, ids[0], other, 8);
        place(&mut song, &[to_other]);
        assert_eq!(song.track_of(ids[0]), Some(other));
        // Where it already is, there is nothing to do.
        let still = moved(&song, ids[0], other, 8);
        assert_eq!(place(&mut song, &[still]), []);
    }

    #[test]
    fn a_piece_of_a_split_clip_moves_away_and_back_without_a_trace() {
        for bpm in [73.0, 120.0, 161.8, 299.0] {
            let mut song = Song::default();
            let tempo = Tempo::new(bpm).unwrap();
            song.apply(Command::SetTempo(tempo)).unwrap();
            let track = sound_track(&mut song);
            let whole = clip(1, 0, 441_000);
            let cut = |tick: i64| (tick as f64 * whole.samples_per_tick(tempo)).round() as u64;
            let edges = [0, 30_007, 99_991];
            let pieces = edges.iter().zip([30_007, 99_991, 160_000]);
            let ids: Vec<_> = pieces
                .map(|(start, end)| {
                    let (from, end) = (cut(*start), cut(end));
                    let times = SoundTimes {
                        start: *start,
                        from,
                        length: end - from,
                        level: 0,
                    };
                    let sound = whole.sound.clone();
                    add(&mut song, track, SoundClip { sound, times }).unwrap()
                })
                .collect();
            let before = song.clone();
            for id in ids {
                let home = song.sound_clip(id).unwrap().times;
                let away = moved(&song, id, track, 100);
                place(&mut song, &[away]);
                let back = PlacedSound {
                    track,
                    times: home,
                    what: WhatSound::Move(id),
                };
                place(&mut song, &[back]);
                assert_eq!(song, before, "{bpm}");
            }
        }
    }

    #[test]
    fn a_cut_through_a_repeat_goes_on_from_the_same_place() {
        let (mut song, track, ids) = song_with(&[0]);
        let times = SoundTimes {
            length: 10 * SAMPLES,
            ..song.sound_clip(ids[0]).unwrap().times
        };
        song.apply(Command::ChangeSoundClip(ids[0], track, times))
            .unwrap();
        place(&mut song, &[new(9, track, 5, 1)]);
        // Beat 6 is 2 beats into the second time through the file of 4.
        assert_eq!(
            heard(&song, track),
            [(0.0, 0.0, 5.0), (5.0, 0.0, 1.0), (6.0, 2.0, 6.0)]
        );
    }

    #[test]
    fn what_cannot_be_placed_is_refused() {
        let (mut song, track, ids) = song_with(&[0]);
        let place = |items: &[PlacedSound]| song.place_all(&[], items).unwrap_err();
        let notes = TrackId(0);
        let good = new(1, track, 0, 1);
        assert_eq!(place(&[new(1, notes, 0, 1)]), EditError::NotesOrSound);
        assert_eq!(place(&[new(1, TrackId(99), 0, 1)]), EditError::MissingTrack);
        assert_eq!(place(&[good.clone(), good]), EditError::ClipOverlap);
        let gone = PlacedSound {
            what: WhatSound::Move(ClipId(99)),
            ..new(1, track, 0, 1)
        };
        assert_eq!(place(&[gone]), EditError::MissingClip);
        let twice = [
            moved(&song, ids[0], track, 1),
            moved(&song, ids[0], track, 9),
        ];
        assert_eq!(place(&twice), EditError::IdInUse);
        assert_eq!(place(&[new(1, track, -1, 1)]), EditError::BadSoundClip);
        let part = Placed {
            track,
            times: ClipTimes::new(0, BEAT),
            what: What::Add(Vec::new()),
        };
        assert_eq!(
            song.place(std::slice::from_ref(&part)),
            Err(EditError::NotesOrSound)
        );
        // Both kinds can go in one step, and no id is used twice.
        let part = Placed {
            track: notes,
            ..part
        };
        let both = song.place_all(&[part], &[new(2, track, 8, 1)]).unwrap();
        for command in both {
            song.apply(command).unwrap();
        }
    }

    #[test]
    fn any_clips_can_go_anywhere() {
        let mut below = random_numbers(0x5eed_50f7);
        for _ in 0..200 {
            let (mut song, first, _) = song_with(&[]);
            let tracks = [first, sound_track(&mut song)];
            for _ in 0..40 {
                let bpm = 20.0 + below(280) as f64;
                let tempo = Command::SetTempo(Tempo::new(bpm).unwrap());
                song.apply(tempo).unwrap();
                let here: Vec<_> = song.all_sound_clips().map(|(id, _)| *id).collect();
                let mut items = Vec::new();
                for id in here {
                    if below(3) == 0 {
                        let track = tracks[below(2) as usize];
                        items.push(moved(&song, id, track, below(12) as i64));
                    }
                }
                let track = tracks[below(2) as usize];
                let beat = below(12) as i64;
                items.push(new(below(5), track, beat, 1 + below(3)));
                // No two can start together.
                let mut starts = BTreeSet::new();
                items.retain(|item| starts.insert((item.track, item.times.start)));
                place(&mut song, &items);
                for item in &items {
                    let clips = song.track(item.track).unwrap().sound_clips();
                    let there = clips.filter(|(_, clip)| clip.times == item.times);
                    assert_eq!(there.count(), 1);
                }
            }
        }
    }
}
