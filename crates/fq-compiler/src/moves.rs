//! Works out what the pedals, both wheels and pressure of a song do to its sound.

use fq_devices::drum_kit;

use fq_engine::player::{Movement, PatternMove};
use fq_model::{Clip, MoveKind, Note, NoteId, Song, Swing, Track, TrackId};

/// Whether the pedal does anything to the notes of this track. Drums ring by themselves, so it
/// does nothing to them.
fn has_pedal(track: &Track) -> bool {
    ![drum_kit::ID, Track::RACK].contains(&track.kind())
}

/// Whether the pedal may make a note of this track longer.
pub(crate) fn uses_pedal(track: &Track) -> bool {
    let mut clips = track.clips();
    has_pedal(track) && clips.any(|(_, clip)| clip.moves(MoveKind::Pedal).next().is_some())
}

/// The notes of a clip as they sound, where each that ends while the pedal is down goes on
/// until the pedal comes up, or the next note of the same pitch starts. Nothing here knows of
/// the end of the clip, so a note may go on for ever.
pub(crate) fn held_notes(track: &Track, clip: &Clip, timed: &[(NoteId, Note)]) -> Vec<Note> {
    let mut notes: Vec<_> = timed.iter().map(|(_, note)| *note).collect();
    let pedal: Vec<_> = clip.moves(MoveKind::Pedal).collect();
    if pedal.is_empty() || !has_pedal(track) {
        return notes;
    }
    let mut starts: Vec<_> = notes.iter().map(|note| (note.pitch, note.start)).collect();
    starts.sort_unstable();
    for note in &mut notes {
        // The first change after the note ends.
        let next = pedal.partition_point(|(tick, _)| *tick <= note.end());
        let is_down = next > 0 && pedal[next - 1].1 != 0;
        if !is_down {
            continue;
        }
        let up = pedal.get(next).map_or(i64::MAX, |(tick, _)| *tick);
        let after = starts.partition_point(|start| *start <= (note.pitch, note.start));
        let again = starts.get(after).filter(|(pitch, _)| *pitch == note.pitch);
        let again = again.map_or(i64::MAX, |(_, start)| *start);
        note.length = up.min(again) - note.start;
    }
    notes
}

/// What both wheels, pressure and the swell do on a track, with every repeat written out. In
/// order, and in ticks from the start of the song. Each has at most one movement on each tick.
///
/// Where a clip or a repeat starts, each goes straight to where it is there. At the end of the
/// clip, it goes back to rest. Only the swell stays until the next clip starts, because what was
/// swelled away may still ring, and must not come back. The swing of the song moves all of them,
/// as it does the notes.
pub fn track_moves(song: &Song, track: TrackId) -> Vec<PatternMove> {
    let clips = song.track(track).into_iter().flat_map(Track::clips);
    let mut clips: Vec<_> = clips.map(|(_, clip)| clip).collect();
    // They never overlap.
    clips.sort_by_key(|clip| clip.times().start);
    let mut all = wheel_moves(&clips, song.swing(), MoveKind::Bend, Movement::Bend);
    all.extend(wheel_moves(
        &clips,
        song.swing(),
        MoveKind::Wheel,
        |value| {
            // The model allows nothing else.
            Movement::Wheel(u8::try_from(value).unwrap_or(0))
        },
    ));
    // Drums have no pressure.
    if song.track(track).is_some_and(has_pedal) {
        let pressure = |value| Movement::Pressure(u8::try_from(value).unwrap_or(0));
        all.extend(wheel_moves(
            &clips,
            song.swing(),
            MoveKind::Pressure,
            pressure,
        ));
    }
    let swell = |value| Movement::Swell(u16::try_from(value).unwrap_or(0));
    all.extend(wheel_moves(&clips, song.swing(), MoveKind::Swell, swell));
    all.sort_by_key(|new| new.tick);
    all
}

fn wheel_moves(
    clips: &[&Clip],
    swing: Swing,
    kind: MoveKind,
    movement: impl Fn(i16) -> Movement,
) -> Vec<PatternMove> {
    let mut points: Vec<(i64, i16)> = Vec::new();
    // Where two clips or repeats meet, or swing puts two on one tick, only the later counts.
    let mut add = |tick: i64, value: i16| {
        let tick = swing.heard(tick);
        if points.last().is_some_and(|last| last.0 == tick) {
            points.pop();
        }
        if points.last().map_or(kind.rest(), |last| last.1) != value {
            points.push((tick, value));
        }
    };
    for clip in clips {
        let moves: Vec<_> = clip.moves(kind).collect();
        if moves.is_empty() {
            if kind == MoveKind::Swell {
                add(clip.times().start, kind.rest());
            }
            continue;
        }
        for pass in clip.times().passes() {
            let content = pass.content;
            add(pass.at, clip.move_at(kind, content.start));
            let from = moves.partition_point(|(tick, _)| *tick <= content.start);
            let inside = moves[from..].iter();
            for (tick, value) in inside.take_while(|(tick, _)| *tick < content.end) {
                add(pass.at + (tick - content.start), *value);
            }
        }
        if kind != MoveKind::Swell {
            add(clip.times().end(), kind.rest());
        }
    }
    let moves = points.into_iter();
    let moves = moves.map(|(tick, value)| PatternMove {
        tick,
        movement: movement(value),
    });
    moves.collect()
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use fq_model::{ClipId, ClipTimes, Command, Timing};
    use fq_time::TICKS_PER_SIXTEENTH as STEP;
    use fq_time::grid::GridSize;

    use super::*;
    use crate::track_notes;
    use MoveKind::{Bend, Pedal, Wheel};
    use fq_engine::swell::FULL_SWELL;

    /// The first track of a new song, and its clip.
    fn first(song: &Song) -> (TrackId, ClipId) {
        let (track, contents) = song.tracks().next().unwrap();
        (track, contents.clips().next().unwrap().0)
    }

    /// A clip with these notes, as pitch, start and length in steps, and these pedal points.
    fn clip(times: ClipTimes, notes: &[(u8, i64, i64)], pedal: &[(i64, i16)]) -> Clip {
        let ids = (1000..).map(fq_model::NoteId::new);
        let notes = notes.iter().map(|&(pitch, start, length)| Note {
            pitch,
            start: start * STEP,
            length: length * STEP,
            velocity: 100,
        });
        let pedal = pedal.iter().map(|(at, value)| (at * STEP, *value));
        Clip::new(times)
            .with_notes(ids.zip(notes))
            .with_moves(Pedal, pedal)
    }

    /// A song whose first track has only these clips.
    fn song(clips: Vec<Clip>) -> Song {
        let mut song = Song::default();
        let (track, old) = first(&song);
        song.apply(Command::RemoveClip(old)).unwrap();
        for (i, clip) in (0..).zip(clips) {
            // Each has its own note ids.
            let notes = clip.notes().map(|(id, note)| {
                let id = fq_model::NoteId::new(id.number() + 1000 * i);
                (id, note)
            });
            let clip = Clip::new(clip.times())
                .with_notes(notes.collect::<Vec<_>>())
                .with_moves_of(&clip);
            song.apply(Command::AddClip(track, song.new_clip_id(), Box::new(clip)))
                .unwrap();
        }
        song
    }

    /// What is heard on the first track, as pitch, start and length in steps.
    fn heard(song: &Song) -> Vec<(u8, i64, i64)> {
        let track = song.tracks().next().unwrap().0;
        let notes = track_notes(song, track).into_iter();
        let mut notes: Vec<_> = notes
            .map(|note| {
                assert_eq!((note.start % STEP, note.length % STEP), (0, 0));
                (note.pitch, note.start / STEP, note.length / STEP)
            })
            .collect();
        notes.sort_unstable();
        notes
    }

    fn at_start(steps: i64) -> ClipTimes {
        ClipTimes::new(0, steps * STEP)
    }

    #[test]
    fn a_note_that_is_off_is_not_heard_and_changes_nothing_else() {
        let note = |pitch, start| Note {
            pitch,
            start,
            length: STEP,
            velocity: 100,
        };
        // Held by the pedal, and quantised, beside and against notes that are off.
        let song_with = |off: bool| {
            let mut song = Song::default();
            let (_, clip) = first(&song);
            let mut notes = vec![note(60, 10), note(64, 0), note(62, 4 * STEP)];
            if off {
                notes.extend([note(60, 2 * STEP), note(67, 0)]);
            }
            for new in notes {
                let id = song.new_note_id();
                song.apply(Command::AddNote(clip, id, new)).unwrap();
                if off && (new.start == 2 * STEP || new.pitch == 67) {
                    song.apply(Command::SwitchNote(id, false)).unwrap();
                }
            }
            let press = vec![(0, 1), (6 * STEP, 0)];
            song.apply(Command::SetMoves(clip, Pedal, 0..8 * STEP, press))
                .unwrap();
            let timing = Timing {
                grid: GridSize::Sixteenth,
                strength: 100,
            };
            song.apply(Command::SetTiming(clip, Some(timing))).unwrap();
            song
        };
        let heard = |song: &Song| {
            let track = song.tracks().next().unwrap().0;
            track_notes(song, track)
        };
        assert_eq!(heard(&song_with(true)), heard(&song_with(false)));
        assert_eq!(heard(&song_with(true)).len(), 3);
    }

    #[test]
    fn the_pedal_makes_a_note_longer_until_the_same_key() {
        let mut song = Song::default();
        let (track, clip) = first(&song);
        let note = |pitch, start| Note {
            pitch,
            start,
            length: STEP,
            velocity: 100,
        };
        for new in [note(60, 0), note(64, 0), note(60, 4 * STEP)] {
            song.apply(Command::AddNote(clip, song.new_note_id(), new))
                .unwrap();
        }
        let press = vec![(0, 1), (6 * STEP, 0)];
        song.apply(Command::SetMoves(clip, Pedal, 0..8 * STEP, press))
            .unwrap();
        let mut heard: Vec<_> = track_notes(&song, track)
            .iter()
            .map(|note| (note.pitch, note.start / STEP, note.length / STEP))
            .collect();
        heard.sort_unstable();
        assert_eq!(heard, [(60, 0, 4), (60, 4, 2), (64, 0, 6)]);
        // The song still has them as they were played.
        assert!(song.notes().all(|(_, note)| note.length == STEP));
    }

    #[test]
    fn only_a_note_that_ends_while_the_pedal_is_down_is_held() {
        let pedal = [(2, 1), (6, 0), (8, 1), (10, 0)];
        for (note, length) in [
            // It ends before.
            ((60, 0, 1), 1),
            // It ends just as the pedal goes down.
            ((60, 0, 2), 6),
            ((60, 0, 5), 6),
            // It ends just as the pedal comes up.
            ((60, 0, 6), 6),
            ((60, 0, 7), 7),
            ((60, 3, 1), 3),
            // The second press.
            ((60, 0, 8), 10),
            ((60, 0, 12), 12),
        ] {
            let song = song(vec![clip(at_start(16), &[note], &pedal)]);
            assert_eq!(heard(&song), [(note.0, note.1, length)], "{note:?}");
        }
    }

    #[test]
    fn a_held_note_ends_with_its_clip_or_repeat() {
        // Nobody lets go of the pedal.
        let notes = [(60, 0, 1), (64, 3, 1)];
        let once = song(vec![clip(at_start(8), &notes, &[(0, 1)])]);
        assert_eq!(heard(&once), [(60, 0, 8), (64, 3, 5)]);

        let times = ClipTimes {
            length: 20 * STEP,
            ..at_start(8)
        };
        let repeated = song(vec![clip(times, &notes, &[(0, 1)])]);
        assert_eq!(
            heard(&repeated),
            [
                (60, 0, 8),
                (60, 8, 8),
                (60, 16, 4),
                (64, 3, 5),
                (64, 11, 5),
                (64, 19, 1)
            ]
        );
    }

    #[test]
    fn a_note_from_before_the_clip_is_heard_if_the_pedal_holds_it() {
        let times = ClipTimes {
            offset: 4 * STEP,
            length: 4 * STEP,
            ..at_start(8)
        };
        let notes = [(60, 0, 1)];
        assert_eq!(heard(&song(vec![clip(times, &notes, &[])])), []);
        let song = song(vec![clip(times, &notes, &[(0, 1), (6, 0)])]);
        assert_eq!(heard(&song), [(60, 0, 2)]);
    }

    #[test]
    fn drums_take_no_notice_of_the_pedal() {
        for (kind, length) in [(drum_kit::ID, 1), (Track::RACK, 1), ("test.other", 8)] {
            let clip = clip(at_start(8), &[(60, 0, 1)], &[(0, 1)]);
            let mut song = Song::default();
            let new = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
            let track = song.new_track_id();
            song.apply(Command::AddTrack(track, 0, Box::new(new)))
                .unwrap();
            for old in song
                .track(track)
                .unwrap()
                .clips()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
            {
                song.apply(Command::RemoveClip(old)).unwrap();
            }
            song.apply(Command::AddClip(track, song.new_clip_id(), Box::new(clip)))
                .unwrap();
            assert_eq!(heard(&song), [(60, 0, length)], "{kind}");
            assert_eq!(uses_pedal(song.track(track).unwrap()), length > 1, "{kind}");
        }
    }

    /// As [`held_notes`], one tick at a time.
    #[test]
    fn random_notes_are_held_as_if_worked_out_slowly() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = move |limit: i64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit as u64) as i64
        };
        let mut longer = 0;
        for round in 0..300 {
            let end = 40;
            let mut notes = Vec::new();
            for pitch in 60..63 {
                let mut start = below(8);
                while start < end {
                    let length = 1 + below(6);
                    notes.push((pitch, start, length));
                    start += length + below(8);
                }
            }
            let mut pedal: Vec<_> = (0..below(8)).map(|_| (below(end), 0)).collect();
            pedal.sort_unstable();
            pedal.dedup();
            for (i, point) in pedal.iter_mut().enumerate() {
                point.1 = (i as i16 + 1) % 2;
            }
            let song = song(vec![clip(at_start(end), &notes, &pedal)]);
            let is_down = |at: i64| {
                let last = pedal.iter().rfind(|(tick, _)| *tick <= at);
                last.is_some_and(|(_, value)| *value == 1)
            };
            let mut expected: Vec<_> = notes
                .iter()
                .map(|&(pitch, start, length)| {
                    let mut until = start + length;
                    while until < end
                        && is_down(until)
                        && !notes.iter().any(|n| n.0 == pitch && n.1 == until)
                    {
                        until += 1;
                    }
                    let until = until.min(end);
                    longer += usize::from(until > start + length);
                    (pitch, start, until - start)
                })
                .collect();
            expected.sort_unstable();
            assert_eq!(heard(&song), expected, "round {round}");
        }
        assert!(longer > 500, "{longer}");
    }

    /// What the wheels do on the first track, in steps. A bend is `true`.
    fn wheels(song: &Song) -> Vec<(i64, bool, i16)> {
        let track = song.tracks().next().unwrap().0;
        let moves = track_moves(song, track).into_iter();
        let moves = moves.map(|new| {
            assert_eq!(new.tick % STEP, 0);
            match new.movement {
                Movement::Bend(value) => (new.tick / STEP, true, value),
                Movement::Wheel(value) => (new.tick / STEP, false, value.into()),
                _ => panic!("this test has no other movements"),
            }
        });
        moves.collect()
    }

    fn with(times: ClipTimes, kind: MoveKind, moves: &[(i64, i16)]) -> Clip {
        let moves = moves.iter().map(|(at, value)| (at * STEP, *value));
        Clip::new(times).with_moves(kind, moves)
    }

    #[test]
    fn a_wheel_goes_back_to_rest_at_the_end_of_its_clip() {
        let one = with(at_start(8), Bend, &[(1, 500), (3, -8192)]);
        let bend = |at, value| (at, true, value);
        assert_eq!(
            wheels(&song(vec![one.clone()])),
            [bend(1, 500), bend(3, -8192), bend(8, 0)]
        );
        // Unless the next one begins there, and has it somewhere else.
        let next = |start| with(ClipTimes::new(start * STEP, 8 * STEP), Bend, &[(0, 9)]);
        // The first clip in the song need not be the first in time.
        assert_eq!(
            wheels(&song(vec![next(8), one.clone()])),
            [bend(1, 500), bend(3, -8192), bend(8, 9), bend(16, 0)]
        );
        let same = with(ClipTimes::new(8 * STEP, 8 * STEP), Bend, &[(0, -8192)]);
        assert_eq!(
            wheels(&song(vec![one, same])),
            [bend(1, 500), bend(3, -8192), bend(16, 0)]
        );
    }

    #[test]
    fn a_wheel_goes_straight_to_its_place_at_each_start() {
        // It starts at step 2 of its content, and then repeats from step 4 to 8.
        let times = ClipTimes {
            start: 10 * STEP,
            length: 11 * STEP,
            offset: 2 * STEP,
            loop_start: 4 * STEP,
            loop_length: 4 * STEP,
        };
        let moves = [(1, 10), (3, 20), (6, 30), (8, 40), (9, 50)];
        let both = with(times, Wheel, &moves).with_moves(Bend, [(5 * STEP, 7)]);
        let wheel = |at, value| (at, false, value);
        let song = song(vec![both]);
        let (bends, turns): (Vec<_>, Vec<_>) = wheels(&song).into_iter().partition(|m| m.1);
        assert_eq!(
            turns,
            [
                wheel(10, 10),
                wheel(11, 20),
                wheel(14, 30),
                wheel(16, 20),
                wheel(18, 30),
                wheel(20, 20),
                wheel(21, 0)
            ]
        );
        let bend = |at, value| (at, true, value);
        assert_eq!(bends, [bend(13, 7), bend(16, 0), bend(17, 7), bend(20, 0)]);
        assert!(track_moves(&song, TrackId::new(99)).is_empty());
    }

    #[test]
    fn a_swell_stays_after_its_clip_until_the_next_one() {
        let moves = |kind, moves: &[(i64, i16)], track: Option<&str>| {
            let first = with(at_start(4), kind, moves);
            // The second clip has nothing of it, and comes a while later.
            let times = ClipTimes {
                start: 10 * STEP,
                ..at_start(4)
            };
            let mut song = song(vec![first, Clip::new(times)]);
            if let Some(kind) = track {
                let sound = fq_model::Instrument {
                    kind: kind.into(),
                    sound: fq_model::Sound::default(),
                    zone: None,
                    recorded: None,
                };
                let (track, _) = self::first(&song);
                let device = song.new_device_id();
                let change = Command::SetInstrument(track, device, Box::new(sound));
                song.apply(change).unwrap();
            }
            let moves = track_moves(&song, self::first(&song).0).into_iter();
            let moves = moves.map(|new| (new.tick / STEP, new.movement));
            moves.collect::<Vec<_>>()
        };
        let swells = [(1, Movement::Swell(500)), (10, Movement::Swell(FULL_SWELL))];
        let points = [(1, 500)];
        assert_eq!(moves(MoveKind::Swell, &points, None), swells);
        // Drums swell too, but have no pressure.
        assert_eq!(moves(MoveKind::Swell, &points, Some(drum_kit::ID)), swells);
        let points = [(1, 50)];
        assert_eq!(
            moves(MoveKind::Pressure, &points, None),
            [(1, Movement::Pressure(50)), (4, Movement::Pressure(0))]
        );
        assert_eq!(moves(MoveKind::Pressure, &points, Some(drum_kit::ID)), []);
    }

    #[test]
    fn a_movement_at_every_edge_fits_in_the_pattern() {
        let mut song = Song::default();
        let (track, clip) = first(&song);
        let end = song.clip(clip).unwrap().times().end();
        let all: Range<i64> = 0..end;
        song.apply(Command::SetMoves(
            clip,
            Bend,
            all,
            vec![(0, 5), (end - 1, 6)],
        ))
        .unwrap();
        let ticks: Vec<_> = track_moves(&song, track).iter().map(|m| m.tick).collect();
        assert_eq!(ticks, [0, end - 1, end]);
    }

    #[test]
    fn swing_moves_the_wheels_and_keeps_one_movement_on_each_tick() {
        let mut song = Song::default();
        let (track, clip) = first(&song);
        // In the second half of a pair, where several land on one tick. The latest counts.
        let points = (0..1_000).map(|i| (STEP + i, 1 + i as i16));
        let all = 0..song.loop_length();
        song.apply(Command::SetMoves(clip, Bend, all, points.collect()))
            .unwrap();
        song.apply(Command::SetSwing(fq_model::Swing {
            grid: GridSize::Sixteenth,
            late: STEP / 2,
        }))
        .unwrap();
        let moves = track_moves(&song, track);
        assert!(moves.windows(2).all(|pair| pair[0].tick < pair[1].tick));
        // 999 ticks at half the speed, and the one that goes back to rest.
        assert_eq!(moves[0].tick, STEP * 3 / 2);
        assert_eq!(moves.len(), 502);
        assert_eq!(moves[500].movement, Movement::Bend(1_000));
    }
}
