//! Works out which notes of a song play on which pass of its loop.

use std::collections::BTreeSet;

use fq_engine::chance::Chance;
use fq_engine::player::Place;
use fq_model::{Clip, ClipId, NoteId, Song};

/// The chance of a note of this clip, on this repeat of what is in the clip, counted from 0.
pub(crate) fn chance_of(song: &Song, clip: &Clip, id: NoteId, repeat: usize) -> Chance {
    let (seed, repeat) = (song.chance_seed(), repeat as u64);
    Chance::new(clip.chance(id), seed, id.number(), repeat)
}

/// The notes of a clip that are left out by chance on the pass that is at this place. That is
/// one time through what is in the clip, so a clip that repeats has several in each pass of the
/// loop. Empty if the place is not in the clip.
///
/// [`Band::place`](crate::Band::place) says where a song is while it plays. Notes that are
/// switched off are not among these.
pub fn silent_notes(song: &Song, clip: ClipId, place: Place) -> BTreeSet<NoteId> {
    let Some(clip) = song.clip(clip) else {
        return BTreeSet::new();
    };
    let may_be_silent = |id| clip.is_on(id) && clip.chance(id) < 100;
    let uncertain = clip.moving_notes().map(|(id, _)| id);
    let mut uncertain = uncertain.filter(|id| may_be_silent(*id)).peekable();
    if uncertain.peek().is_none() {
        // Most clips have none, so this costs them little.
        return BTreeSet::new();
    }
    let swing = song.swing();
    let mut passes = clip.times().passes().enumerate();
    let repeat = passes.find(|(_, pass)| {
        let end = pass.at + (pass.content.end - pass.content.start);
        (swing.heard(pass.at)..swing.heard(end)).contains(&place.tick)
    });
    let Some((repeat, _)) = repeat else {
        return BTreeSet::new();
    };
    uncertain
        .filter(|id| !chance_of(song, clip, *id, repeat).plays(place.pass))
        .collect()
}

#[cfg(test)]
mod tests {
    use fq_engine::device::Device;
    use fq_model::{
        ClipTimes, Command, LoopRange, MoveKind, Note, NoteMoveKind, Swing, Track, TrackId,
    };
    use fq_time::TICKS_PER_SIXTEENTH as STEP;
    use fq_time::grid::GridSize;

    use super::*;
    use crate::{Sounds, render_offline, render_to_end};

    const RATE: u32 = 8_000;

    /// The clip that a new song has.
    fn first() -> ClipId {
        ClipId::new(0)
    }

    fn synth(_: TrackId, _: &Track) -> Box<dyn Device> {
        Box::new(fq_devices::synth::Synth::new())
    }

    fn add(song: &mut Song, pitch: u8, start: i64, length: i64, chance: u8) -> NoteId {
        let id = song.new_note_id();
        let note = Note {
            pitch,
            start: start * STEP,
            length: length * STEP,
            velocity: 100,
        };
        song.apply(Command::AddNote(first(), id, note)).unwrap();
        song.apply(Command::SetChance(id, chance)).unwrap();
        id
    }

    /// One bar of hats that repeats four times, in a loop of four bars.
    fn hats(chance: u8) -> (Song, Vec<NoteId>) {
        let mut song = Song::default();
        let track = song.tracks().next().unwrap().0;
        let times = ClipTimes::new(0, 16 * STEP).with_edges(0, 64 * STEP);
        song.apply(Command::ChangeClip(first(), track, times.unwrap()))
            .unwrap();
        let whole = LoopRange {
            start: 0,
            length: 64 * STEP,
            on: true,
        };
        song.apply(Command::SetLoop(whole)).unwrap();
        song.apply(Command::SetChanceSeed(77)).unwrap();
        let ids = (0..8).map(|i| add(&mut song, 60, i * 2, 1, chance));
        let ids = ids.collect();
        (song, ids)
    }

    fn export(song: &Song) -> crate::Sides {
        let sides = render_to_end(song, &Sounds::default(), synth, RATE, &mut |_| true);
        sides.unwrap().unwrap()
    }

    fn place(step: i64, pass: i64) -> Place {
        Place {
            tick: step * STEP,
            total: 0,
            pass,
        }
    }

    #[test]
    fn exports_are_the_same_each_time_and_as_playing_from_the_start() {
        let (song, _) = hats(40);
        let first = export(&song);
        assert!(export(&song) == first);
        assert!(first != export(&hats(100).0), "some notes are left out");
        assert!(first != export(&hats(0).0), "and some are not");
        // It loops, and this is less than one pass.
        let frames = 60_000;
        for block in [64, 256, 1_000] {
            let played = render_offline(&song, &Sounds::default(), 0, synth, RATE, block, frames);
            let (left, right) = played.unwrap();
            assert!(first.0[..frames] == left && first.1[..frames] == right);
        }
        let mut other = song.clone();
        other.apply(Command::SetChanceSeed(78)).unwrap();
        assert!(export(&other) != first, "the song's own number counts");
    }

    #[test]
    fn a_note_at_0_percent_sounds_as_if_it_were_not_there() {
        let (never, ids) = hats(0);
        let mut empty = never.clone();
        for id in ids {
            empty.apply(Command::RemoveNote(id)).unwrap();
        }
        assert!(export(&never) == export(&empty));
        // Under the pedal, it also does not end the one before it.
        let pedal = |song: &mut Song| {
            let press = vec![(0, 1), (12 * STEP, 0)];
            let range = 0..16 * STEP;
            song.apply(Command::SetMoves(first(), MoveKind::Pedal, range, press))
                .unwrap();
        };
        let mut alone = Song::default();
        add(&mut alone, 60, 0, 2, 100);
        pedal(&mut alone);
        let mut beside = alone.clone();
        let second = add(&mut beside, 60, 4, 2, 0);
        let bend = Command::SetNoteMoves(second, NoteMoveKind::Pitch, vec![(0, 200)]);
        beside.apply(bend).unwrap();
        assert!(export(&beside) == export(&alone));
        beside.apply(Command::SetChance(second, 100)).unwrap();
        assert!(export(&beside) != export(&alone));
    }

    /// Whatever the pass, it sounds like a song in which the silent notes are switched off.
    #[test]
    fn what_plays_is_what_the_interface_is_told() {
        let (mut song, mut ids) = hats(50);
        song.apply(Command::SetSwing(Swing {
            grid: GridSize::Sixteenth,
            late: STEP / 3,
        }))
        .unwrap();
        // The pedal holds them, and some move, so leaving one out changes what comes before.
        let press = vec![(0, 1), (7 * STEP, 0), (8 * STEP, 1), (15 * STEP, 0)];
        let set = Command::SetMoves(first(), MoveKind::Pedal, 0..16 * STEP, press);
        song.apply(set).unwrap();
        for id in [ids[1], ids[3], ids[4]] {
            let bend = vec![(0, 100), (STEP / 2, 300)];
            let set = Command::SetNoteMoves(id, NoteMoveKind::Pitch, bend);
            song.apply(set).unwrap();
        }
        song.apply(Command::SetChance(ids[0], 100)).unwrap();
        ids.push(add(&mut song, 64, 3, 9, 30));
        // Only one repeat and no loop, so that each of them is a song of its own.
        let track = song.tracks().next().unwrap().0;
        let one = ClipTimes::new(0, 16 * STEP);
        let mut different = BTreeSet::new();
        for seed in 0..20 {
            song.apply(Command::SetChanceSeed(seed)).unwrap();
            song.apply(Command::ChangeClip(first(), track, one))
                .unwrap();
            let silent = silent_notes(&song, first(), place(0, 0));
            let mut by_hand = song.clone();
            for id in &ids {
                by_hand.apply(Command::SetChance(*id, 100)).unwrap();
                let on = !silent.contains(id);
                by_hand.apply(Command::SwitchNote(*id, on)).unwrap();
            }
            assert!(export(&song) == export(&by_hand), "{seed}: {silent:?}");
            different.insert(silent);
        }
        assert!(different.len() > 15, "{}", different.len());
    }

    #[test]
    fn each_repeat_and_each_pass_has_notes_of_its_own() {
        let (song, ids) = hats(50);
        let silent = |step, pass| silent_notes(&song, first(), place(step, pass));
        let mut different = BTreeSet::new();
        for pass in 0..8 {
            for bar in 0..4 {
                let silent_now = silent(16 * bar, pass);
                assert!(silent_now.iter().all(|id| ids.contains(id)));
                assert_eq!(silent_now, silent(16 * bar + 15, pass));
                different.insert(silent_now);
            }
        }
        assert!(different.len() > 25, "{}", different.len());
        // After the clip, and in one that is not there.
        assert!(silent(64, 0).is_empty());
        assert!(silent_notes(&song, ClipId::new(99), place(0, 0)).is_empty());
        let (always, _) = hats(100);
        assert!(silent_notes(&always, first(), place(0, 0)).is_empty());
        let (mut never, ids) = hats(0);
        never.apply(Command::SwitchNote(ids[0], false)).unwrap();
        let silent = silent_notes(&never, first(), place(0, 5));
        assert!(silent.into_iter().eq(ids[1..].iter().copied()));
    }
}
