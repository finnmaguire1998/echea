//! Works out how single notes of a song bend, brighten and swell as it plays.

use std::ops::Range;

use fq_engine::device::NoteControl;
use fq_engine::player::PatternSlide;
use fq_model::{NoteMoveKind, NoteMoves};

/// Where a note is heard. Ticks of the song, and ticks from the start of the note.
pub(crate) struct Heard {
    pub pitch: u8,
    /// The first tick in the song.
    pub at: i64,
    /// Which part of the note this is. It can go on for longer than the note, if the pedal
    /// holds it.
    pub part: Range<i64>,
    /// How long the note itself is. After that it does not move.
    pub length: i64,
}

fn control(kind: NoteMoveKind) -> NoteControl {
    match kind {
        NoteMoveKind::Pitch => NoteControl::Pitch,
        NoteMoveKind::Brightness => NoteControl::Brightness,
        NoteMoveKind::Loudness => NoteControl::Loudness,
        NoteMoveKind::Pressure => NoteControl::Pressure,
    }
}

/// How many of the units that a clip counts in are 1 for `control`: cents in a semitone, percent
/// in a whole, or steps from no pressure to all of it.
fn units(kind: NoteMoveKind) -> f64 {
    match kind {
        NoteMoveKind::Pitch | NoteMoveKind::Brightness | NoteMoveKind::Loudness => 100.0,
        NoteMoveKind::Pressure => 127.0,
    }
}

/// Adds the lines along which one note moves. Where it stays as it is, there is none, unless
/// it starts away from rest.
pub(crate) fn add_slides(heard: &Heard, moves: &NoteMoves, slides: &mut Vec<PatternSlide>) {
    let Range { start, end } = heard.part;
    let note_end = heard.at + (end - start);
    for kind in NoteMoveKind::ALL {
        let points = moves.points(kind);
        if points.is_empty() {
            continue;
        }
        // Values are in the units of `control`, and ticks are from the start of the note.
        let slide = |from: i64, to: i64| PatternSlide {
            pitch: heard.pitch,
            control: control(kind),
            tick: heard.at + (from - start).max(0),
            until: heard.at + (to - start).max(0),
            from: 0.0,
            to: 0.0,
            note_end,
        };
        // Only where the note is cut, the value lies between two points.
        let units = units(kind);
        let at = |tick: i64, point: (i64, i16)| {
            if tick == point.0 {
                f32::from(point.1) / units as f32
            } else {
                (moves.at(kind, tick) / units) as f32
            }
        };
        let last = end.min(heard.length);
        let first = start.min(heard.length);
        let begin = at(first, points[0]);
        if begin != 0.0 {
            slides.push(PatternSlide {
                from: begin,
                to: begin,
                ..slide(first, first)
            });
        }
        // From the last point that is over when the note is first heard.
        let next = points.partition_point(|(tick, _)| *tick <= first);
        for pair in points[next.saturating_sub(1)..].windows(2) {
            let (from, to) = (pair[0].0.max(first), pair[1].0.min(last));
            if from >= last {
                break;
            }
            if pair[0].1 != pair[1].1 && from < to {
                slides.push(PatternSlide {
                    from: at(from, pair[0]),
                    to: at(to, pair[1]),
                    ..slide(from, to)
                });
            }
        }
        // The pedal holds the note from here on, and nobody presses its key any more.
        if kind == NoteMoveKind::Pressure && end > heard.length {
            slides.push(slide(last.max(first), last.max(first)));
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_model::{Clip, ClipTimes, Command, MoveKind, Note, NoteId, Song, TrackId};
    use fq_time::TICKS_PER_SIXTEENTH as STEP;

    use super::*;
    use crate::band::heard_notes;
    use NoteMoveKind::{Brightness, Loudness, Pitch, Pressure};

    /// A slide as control, both ticks and both values.
    type Short = (NoteControl, i64, i64, f32, f32);

    fn slides(times: ClipTimes, note: (i64, i64), moves: &NoteMoves, pedal: bool) -> Vec<Short> {
        let note = Note {
            pitch: 60,
            start: note.0,
            length: note.1,
            velocity: 100,
        };
        let id = NoteId::new(5);
        let mut clip = Clip::new(times).with_notes([(id, note)]);
        if pedal {
            clip = clip.with_moves(MoveKind::Pedal, [(0, 1)]);
        }
        let mut song = Song::default();
        let (track, old) = {
            let (id, track) = song.tracks().next().unwrap();
            (id, track.clips().next().unwrap().0)
        };
        song.apply(Command::RemoveClip(old)).unwrap();
        let clip = Box::new(clip.with_note_moves(id, moves.clone()));
        song.apply(Command::AddClip(track, song.new_clip_id(), clip))
            .unwrap();
        let (notes, slides) = heard_notes(&song, track);
        for slide in &slides {
            let is_in = |note: &&fq_engine::player::PatternNote| {
                (note.start..=note.start + note.length).contains(&slide.tick)
            };
            // The later one, if two notes touch.
            let note = notes.iter().rfind(is_in).expect("it is in a note");
            assert_eq!(slide.note_end, note.start + note.length);
            assert!(slide.until <= slide.note_end);
        }
        let short = |s: PatternSlide| (s.control, s.tick, s.until, s.from, s.to);
        slides.into_iter().map(short).collect()
    }

    fn bars(count: i64) -> ClipTimes {
        ClipTimes::new(0, count * 16 * STEP)
    }

    #[test]
    fn lines_go_from_point_to_point() {
        let moves = NoteMoves::default()
            .with(
                Pitch,
                vec![(0, 0), (100, 0), (200, 150), (300, 150), (400, -50)],
            )
            .with(Brightness, vec![(50, 100)])
            .with(Loudness, vec![(0, 0), (90, 0)]);
        assert_eq!(
            slides(bars(1), (1_000, 2_000), &moves, false),
            [
                (NoteControl::Pitch, 1_100, 1_200, 0.0, 1.5),
                (NoteControl::Pitch, 1_300, 1_400, 1.5, -0.5),
                (NoteControl::Brightness, 1_000, 1_000, 1.0, 1.0),
            ]
        );
    }

    #[test]
    fn points_after_the_end_are_not_heard() {
        let moves = NoteMoves::default().with(Pitch, vec![(0, 100), (100, 100), (300, 300)]);
        let line = |end, to| {
            [
                (NoteControl::Pitch, 0, 0, 1.0, 1.0),
                (NoteControl::Pitch, 100, end, 1.0, to),
            ]
        };
        assert_eq!(slides(bars(1), (0, 200), &moves, false), line(200, 2.0));
        assert_eq!(slides(bars(1), (0, 100), &moves, false), line(0, 0.0)[..1]);
        // The pedal makes it sound for longer, but it does not move on.
        assert_eq!(slides(bars(1), (0, 200), &moves, true), line(200, 2.0));
    }

    #[test]
    fn pressure_ends_with_its_key_even_if_the_pedal_holds_the_note() {
        let moves = NoteMoves::default().with(Pressure, vec![(0, 0), (100, 127)]);
        let line = [
            (NoteControl::Pressure, 0, 100, 0.0, 1.0),
            (NoteControl::Pressure, 200, 200, 0.0, 0.0),
        ];
        assert_eq!(slides(bars(1), (0, 200), &moves, false), line[..1]);
        assert_eq!(slides(bars(1), (0, 200), &moves, true), line);
    }

    #[test]
    fn a_note_that_is_cut_starts_where_its_line_is() {
        let moves = NoteMoves::default().with(Pitch, vec![(0, 0), (8 * STEP, 800)]);
        // The clip starts 2 steps into the note, and repeats from step 6 to 10.
        let times = ClipTimes {
            start: 100 * STEP,
            length: 12 * STEP,
            offset: 2 * STEP,
            loop_start: 6 * STEP,
            loop_length: 4 * STEP,
        };
        let line = |at: i64, until: i64, from, to| {
            let (at, until) = ((100 + at) * STEP, (100 + until) * STEP);
            (NoteControl::Pitch, at, until, from, to)
        };
        assert_eq!(
            slides(times, (0, 8 * STEP), &moves, false),
            [
                line(0, 0, 2.0, 2.0),
                line(0, 6, 2.0, 8.0),
                line(8, 8, 6.0, 6.0),
                line(8, 10, 6.0, 8.0),
            ]
        );
        // The pedal still holds the note where the second repeat starts, though it was over
        // long before.
        let short = slides(times, (0, STEP), &moves, true);
        assert_eq!(short, [line(0, 0, 1.0, 1.0), line(8, 8, 1.0, 1.0)]);
    }

    /// As the definition says, one tick at a time.
    #[test]
    fn random_lines_are_as_if_worked_out_slowly() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = move |limit: i64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit as u64) as i64
        };
        for round in 0..300 {
            let mut tick = 0;
            let points = (0..below(6)).map(|_| {
                tick += 1 + below(9);
                (tick - 1, below(5) as i16 * 100 - 200)
            });
            let points: Vec<_> = points.collect();
            let moves = NoteMoves::default().with(Pitch, points.clone());
            let (start, part) = (below(30), 1 + below(30));
            let heard = Heard {
                pitch: 60,
                at: 1_000,
                part: start..start + part,
                length: 1 + below(40),
            };
            let mut slides = Vec::new();
            add_slides(&heard, &moves, &mut slides);
            for tick in 0..part {
                let song = 1_000 + tick;
                let now = slides.iter().rfind(|slide| slide.tick <= song);
                let now = now.map_or(0.0, |slide| {
                    let length = (slide.until - slide.tick) as f64;
                    let done = ((song - slide.tick) as f64 / length.max(1.0)).min(1.0);
                    let done = if length == 0.0 { 1.0 } else { done };
                    f64::from(slide.from) + f64::from(slide.to - slide.from) * done
                });
                let expected = moves.at(Pitch, (start + tick).min(heard.length)) / 100.0;
                let context = format!("round {round}, tick {tick}: {points:?} {slides:?}");
                assert!((now - expected).abs() < 1e-5, "{now} {expected} {context}");
            }
            let ends = slides.iter().all(|slide| slide.note_end == 1_000 + part);
            assert!(ends && slides.is_sorted_by_key(|slide| slide.tick));
        }
    }

    #[test]
    fn a_track_that_is_missing_has_none() {
        assert!(heard_notes(&Song::default(), TrackId::new(99)).1.is_empty());
    }
}
