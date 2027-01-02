use fq_time::TICKS_PER_SIXTEENTH as STEP;

use super::*;
use crate::recorder::RecordedNote;

const BAR: i64 = 16 * STEP;
fn track() -> TrackId {
    TrackId::new(1)
}

/// Plays into a memory. Times are in ticks, at a tempo of 120.
struct Player {
    memory: Memory,
    /// The part that repeats.
    repeat: Option<Range<i64>>,
    /// The tick at which Play started, if the song plays.
    from: Option<i64>,
    next_key: u64,
}

fn tempo() -> fq_time::Tempo {
    fq_time::Tempo::new(120.0).unwrap()
}

fn nanos(ticks: i64) -> u64 {
    (ticks as f64 * tempo().samples_per_tick(1e9)).round() as u64
}

impl Player {
    fn looping(length: i64) -> Self {
        Self {
            memory: Memory::default(),
            repeat: Some(0..length),
            from: Some(0),
            next_key: 0,
        }
    }

    fn stopped(repeat: Option<Range<i64>>) -> Self {
        Self {
            repeat,
            from: None,
            ..Self::looping(BAR)
        }
    }

    fn place(&self, at: i64) -> Option<Place> {
        let from = self.from?;
        let start = Place {
            tick: from,
            total: 0,
            pass: 0,
        };
        Some(after(start, at, self.repeat.as_ref()))
    }

    fn send(&mut self, key: u64, action: LiveAction, at: i64) {
        let note = LiveNote {
            key: LiveKey(key),
            time_nanos: nanos(at),
            action,
        };
        let played = Played::Note {
            note,
            place: self.place(at),
        };
        self.memory.played(track(), played, self.repeat.clone());
    }

    fn down(&mut self, pitch: u8, at: i64) -> u64 {
        self.next_key += 1;
        let action = LiveAction::Start {
            pitch,
            velocity: 100,
        };
        self.send(self.next_key, action, at);
        self.next_key
    }

    /// One note, `length` ticks long.
    fn note(&mut self, pitch: u8, at: i64, length: i64) {
        let key = self.down(pitch, at);
        self.send(key, LiveAction::End, at + length);
    }

    /// Keeps at this time, with Play starting at `from`, as pitch, start and length in
    /// sixteenths.
    fn keep_from(&mut self, at: i64, from: i64) -> Vec<(u8, i64, i64)> {
        let kept = self.memory.take(
            nanos(at),
            from,
            self.repeat.clone(),
            tempo().samples_per_tick(1e9),
        );
        let recorded = kept.map_or_else(Vec::new, |kept| kept.recorded);
        let notes = recorded.iter().filter_map(|item| match item {
            Recorded::Note(note) => Some((note.pitch, note.start / STEP, note.length / STEP)),
            Recorded::Moves(_) => None,
        });
        notes.collect()
    }

    fn keep(&mut self, at: i64) -> Vec<(u8, i64, i64)> {
        self.keep_from(at, 0)
    }
}

#[test]
fn nothing_is_there_to_keep_at_first() {
    let mut p = Player::looping(BAR);
    assert!(p.memory.is_empty());
    assert_eq!(p.keep(BAR), []);
}

#[test]
fn the_last_time_round_comes_first_and_then_the_one_before() {
    let mut p = Player::looping(BAR);
    p.note(48, 4 * STEP, STEP);
    p.note(50, BAR + 6 * STEP, STEP);
    assert_eq!(p.keep(BAR + 8 * STEP), [(50, 6, 1)]);
    assert_eq!(p.keep(BAR + 8 * STEP), [(48, 4, 1)]);
    assert!(p.memory.is_empty());
}

#[test]
fn a_chord_stays_whole() {
    let mut p = Player::looping(BAR);
    let keys = [p.down(48, STEP), p.down(52, STEP), p.down(55, STEP)];
    for key in keys {
        p.send(key, LiveAction::End, 3 * STEP);
    }
    assert_eq!(p.keep(BAR), [(48, 1, 2), (52, 1, 2), (55, 1, 2)]);
}

#[test]
fn a_held_note_ends_where_keep_was_pressed_and_is_not_remembered_again() {
    let mut p = Player::looping(BAR);
    let key = p.down(48, 2 * STEP);
    assert_eq!(p.keep(5 * STEP), [(48, 2, 3)]);
    p.send(key, LiveAction::End, 6 * STEP);
    assert!(p.memory.is_empty());
}

#[test]
fn a_loop_of_one_sixteenth_keeps_one_time_round() {
    let mut p = Player::looping(STEP);
    p.note(48, 0, STEP / 4);
    p.note(50, STEP, STEP / 4);
    let kept = p.keep(2 * STEP);
    assert_eq!(kept.iter().map(|note| note.0).collect::<Vec<_>>(), [50]);
}

#[test]
fn a_loop_that_starts_at_bar_5_keeps_the_notes_where_they_were_played() {
    let mut p = Player::looping(BAR);
    p.repeat = Some(4 * BAR..5 * BAR);
    p.from = Some(4 * BAR);
    p.note(48, 2 * STEP, STEP);
    p.note(50, BAR + 3 * STEP, STEP);
    assert_eq!(p.keep(2 * BAR), [(50, 67, 1)]);
}

#[test]
fn without_a_loop_it_is_everything_since_a_bar_of_silence() {
    let mut p = Player::looping(BAR);
    p.repeat = None;
    p.note(48, 0, STEP);
    p.note(50, 3 * BAR, STEP);
    p.note(52, 4 * BAR, 2 * BAR);
    // Held notes are no silence.
    p.note(53, 6 * BAR + 4 * STEP, STEP);
    assert_eq!(p.keep(8 * BAR), [(50, 48, 1), (52, 64, 32), (53, 100, 1)]);
    assert_eq!(p.keep(8 * BAR), [(48, 0, 1)]);
}

#[test]
fn past_the_end_of_the_loop_it_goes_by_silence_too() {
    let mut p = Player::looping(BAR);
    // Play started after the loop, so nothing comes round.
    p.from = Some(2 * BAR);
    p.note(48, 0, STEP);
    p.note(50, BAR, STEP);
    assert_eq!(p.keep(3 * BAR), [(48, 32, 1), (50, 48, 1)]);
}

#[test]
fn a_cursor_in_the_middle_of_the_loop_keeps_one_time_round_from_there() {
    let mut p = Player::looping(BAR);
    p.from = Some(8 * STEP);
    p.note(48, 0, STEP);
    p.note(50, 10 * STEP, STEP);
    p.note(52, 17 * STEP, STEP);
    assert_eq!(p.keep(2 * BAR), [(50, 2, 1), (52, 9, 1)]);
}

#[test]
fn playing_while_stopped_starts_where_play_would() {
    let mut p = Player::stopped(None);
    p.note(48, 100 * BAR, STEP);
    p.note(50, 100 * BAR + 4 * STEP, 2 * STEP);
    assert_eq!(p.keep_from(101 * BAR, 2 * BAR), [(48, 32, 1), (50, 36, 2)]);
}

#[test]
fn playing_while_stopped_goes_round_the_loop_that_play_would_start_in() {
    let mut p = Player::stopped(Some(0..BAR));
    p.note(48, 0, STEP);
    p.note(50, 10 * STEP, STEP);
    p.note(52, 18 * STEP, STEP);
    // Only the last loop length is taken, and it starts at the fifth sixteenth.
    assert_eq!(p.keep_from(3 * BAR, 4 * STEP), [(50, 4, 1), (52, 12, 1)]);
    assert_eq!(p.keep_from(3 * BAR, 4 * STEP), [(48, 4, 1)]);
}

#[test]
fn slow_and_fast_tempos_measure_silence_in_bars() {
    for bpm in [20.0, 300.0] {
        let tempo = fq_time::Tempo::new(bpm).unwrap();
        let at = |ticks: i64| (ticks as f64 * tempo.samples_per_tick(1e9)) as u64;
        let mut memory = Memory::default();
        for (key, start) in [(1, 0), (2, 3 * BAR), (3, 3 * BAR + STEP)] {
            for (action, at) in [
                (
                    LiveAction::Start {
                        pitch: 60,
                        velocity: 100,
                    },
                    at(start),
                ),
                (LiveAction::End, at(start + STEP / 2)),
            ] {
                let note = LiveNote {
                    key: LiveKey(key),
                    time_nanos: at,
                    action,
                };
                memory.played(track(), Played::Note { note, place: None }, None);
            }
        }
        let kept = memory
            .take(at(5 * BAR), 0, None, tempo.samples_per_tick(1e9))
            .unwrap();
        assert_eq!(kept.recorded.len(), 2, "{bpm}");
    }
}

#[test]
fn a_stop_a_jump_and_a_moved_loop_each_start_a_new_stretch() {
    let mut p = Player::looping(BAR);
    p.note(48, STEP, STEP);
    p.memory.played(
        track(),
        Played::Stopped {
            place: p.place(2 * STEP).unwrap(),
        },
        p.repeat.clone(),
    );
    p.note(50, 3 * STEP, STEP);
    p.repeat = Some(0..2 * BAR);
    p.note(52, 5 * STEP, STEP);
    p.memory.interrupt();
    p.note(53, 7 * STEP, STEP);
    for pitch in [53, 52, 50, 48] {
        let kept = p.keep(BAR);
        assert_eq!(kept.iter().map(|note| note.0).collect::<Vec<_>>(), [pitch]);
    }
}

#[test]
fn another_track_starts_a_new_stretch_and_a_late_end_finds_its_note() {
    let mut p = Player::looping(BAR);
    let held = p.down(48, STEP);
    let other = TrackId::new(2);
    let note = LiveNote {
        key: LiveKey(99),
        time_nanos: nanos(2 * STEP),
        action: LiveAction::Start {
            pitch: 72,
            velocity: 100,
        },
    };
    let played = Played::Note {
        note,
        place: p.place(2 * STEP),
    };
    p.memory.played(other, played, p.repeat.clone());
    p.send(held, LiveAction::End, 4 * STEP);
    let kept = p.memory.take(
        nanos(5 * STEP),
        0,
        p.repeat.clone(),
        tempo().samples_per_tick(1e9),
    );
    assert_eq!(kept.unwrap().track, other);
    assert_eq!(p.keep(5 * STEP), [(48, 1, 3)]);
}

#[test]
fn the_oldest_of_more_than_4096_notes_are_forgotten() {
    let mut p = Player::looping(BAR);
    p.repeat = None;
    for index in 0..5_000 {
        p.note((index % 128) as u8, index * STEP, STEP / 2);
    }
    let kept = p.keep(6_000 * STEP);
    assert_eq!(kept.len(), Memory::MOST_NOTES);
    assert_eq!(kept[0].1, 5_000 - 4_096);
    assert!(p.memory.is_empty());
}

#[test]
fn the_pedal_and_the_wheels_come_with_the_notes() {
    let mut p = Player::looping(BAR);
    // Down before the note, and lifted after it.
    p.send(0, LiveAction::Move(Movement::Pedal(true)), STEP);
    p.note(48, 4 * STEP, STEP);
    p.send(0, LiveAction::Move(Movement::Wheel(60)), 6 * STEP);
    p.send(0, LiveAction::Move(Movement::Pedal(false)), 8 * STEP);
    p.note(50, 9 * STEP, STEP);
    let kept = p.memory.take(
        nanos(12 * STEP),
        0,
        p.repeat.clone(),
        tempo().samples_per_tick(1e9),
    );
    let moves: Vec<_> = kept
        .unwrap()
        .recorded
        .into_iter()
        .filter_map(|item| match item {
            Recorded::Moves(moves) => {
                Some((moves.kind, moves.range.start / STEP, moves.range.end / STEP))
            }
            Recorded::Note(_) => None,
        })
        .collect();
    assert!(moves.contains(&(MoveKind::Pedal, 4, 8)), "{moves:?}");
    assert!(moves.contains(&(MoveKind::Wheel, 6, 10)), "{moves:?}");
}

/// Numbers that look random, the same each time.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: i64) -> i64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ((self.0 >> 33) % limit as u64) as i64
    }
}

#[test]
fn a_thousand_performances_come_out_as_if_record_had_been_on() {
    let mut random = Random(1);
    for round in 0..1_000 {
        let length = STEP * (1 + random.below(32));
        let mut p = Player::looping(length);
        let mut at = 0;
        // Each note: when it starts, its pitch and how long it is held.
        let notes: Vec<_> = (0..1 + random.below(12))
            .map(|_| {
                at += random.below(length / 2 + 1);
                (at, 60 + random.below(4) as u8, 1 + random.below(2 * length))
            })
            .collect();
        let mut events: Vec<_> = notes
            .iter()
            .enumerate()
            .flat_map(|(key, &(start, pitch, held))| {
                let action = LiveAction::Start {
                    pitch,
                    velocity: 100,
                };
                [(start, key, action), (start + held, key, LiveAction::End)]
            })
            .collect();
        events.sort_by_key(|event| event.0);
        for &(at, key, action) in &events {
            p.send(key as u64, action, at);
        }
        let now = events.last().unwrap().0;
        let kept = p
            .memory
            .take(
                nanos(now),
                0,
                p.repeat.clone(),
                tempo().samples_per_tick(1e9),
            )
            .unwrap();

        let limit = notes.last().unwrap().0 - length;
        let mut recorder = Recorder::new();
        recorder.set_speed(tempo().samples_per_tick(1e9), 0);
        let first = notes.iter().position(|note| note.0 > limit).unwrap();
        recorder.start(nanos(notes[first].0));
        for &(at, key, action) in &events {
            if key < first {
                continue;
            }
            let note = LiveNote {
                key: LiveKey(key as u64),
                time_nanos: nanos(at),
                action,
            };
            let played = Played::Note {
                note,
                place: p.place(at),
            };
            recorder.played(track(), played, p.repeat.clone(), nanos(at));
        }
        recorder.finish_held();
        let expected: Vec<RecordedNote> = std::iter::from_fn(|| recorder.next_recorded())
            .filter_map(|item| match item {
                Recorded::Note(note) => Some(note),
                Recorded::Moves(_) => None,
            })
            .collect();
        let got: Vec<RecordedNote> = kept
            .recorded
            .into_iter()
            .filter_map(|item| match item {
                Recorded::Note(note) => Some(note),
                Recorded::Moves(_) => None,
            })
            .collect();
        assert_eq!(got, expected, "performance {round}");
    }
}

#[test]
fn pressure_and_swells_come_with_the_notes() {
    let mut p = Player::looping(BAR);
    p.send(0, LiveAction::Move(Movement::Swell(3_000)), STEP);
    let start = LiveAction::Start {
        pitch: 48,
        velocity: 100,
    };
    p.send(7, start, 4 * STEP);
    p.send(7, LiveAction::Press(80), 5 * STEP);
    p.send(0, LiveAction::Move(Movement::Pressure(60)), 5 * STEP);
    p.send(0, LiveAction::Move(Movement::Pressure(0)), 6 * STEP);
    p.send(7, LiveAction::End, 7 * STEP);
    let kept = p.memory.take(
        nanos(12 * STEP),
        0,
        p.repeat.clone(),
        tempo().samples_per_tick(1e9),
    );
    let (mut pressed, mut moves) = (Vec::new(), Vec::new());
    for item in kept.unwrap().recorded {
        match item {
            Recorded::Note(note) => pressed.extend(note.pressure),
            Recorded::Moves(moved) => moves.push((moved.kind, moved.points[0].1)),
        }
    }
    assert_eq!(pressed.last().map(|last| last.1), Some(80), "{pressed:?}");
    assert!(moves.contains(&(MoveKind::Pressure, 60)), "{moves:?}");
    assert!(moves.contains(&(MoveKind::Swell, 3_000)), "{moves:?}");
}

/// Two people play two tracks at once. Each Keep takes the whole of one track.
#[test]
fn playing_on_two_tracks_at_once_is_not_cut_into_single_notes() {
    let mut p = Player::looping(BAR);
    let other = TrackId::new(2);
    for (at, on) in [(1, track()), (2, other), (3, track()), (4, other)] {
        // The same key, as from one keyboard that two tracks chose.
        for (action, tick) in [
            (
                LiveAction::Start {
                    pitch: 40 + at as u8,
                    velocity: 100,
                },
                at * STEP,
            ),
            (LiveAction::End, at * STEP + STEP),
        ] {
            let note = LiveNote {
                key: LiveKey(7),
                time_nanos: nanos(tick),
                action,
            };
            let place = p.place(tick);
            let played = Played::Note { note, place };
            p.memory.played(on, played, p.repeat.clone());
        }
    }
    assert_eq!(p.keep(BAR), [(42, 2, 1), (44, 4, 1)]);
    assert_eq!(p.keep(BAR), [(41, 1, 1), (43, 3, 1)]);
    assert!(p.memory.is_empty());
}
