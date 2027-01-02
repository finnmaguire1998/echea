//! Keep in a song with no notes: the song takes the tempo of what was played freely.

use fq_model::{Command, LoopRange, Song};
use fq_time::{Tempo, bar_at, bar_start};

use super::*;
use crate::tempo_guess;

/// The two steps of such a Keep. The first adds the notes at the song's own tempo, and the
/// second changes the tempo and moves them, so that one Undo leaves them sounding as played.
struct Steps {
    notes: Vec<Command>,
    tempo: Vec<Command>,
    last: (ClipId, u8),
    bpm: f64,
}

fn steps(song: &Song, old: &Kept, new: &Kept, from: i64, bpm: f64) -> Option<Steps> {
    let tempo = Tempo::new(bpm)?;
    let plain = into_song(song, old).ok()?;
    // Take the first step back on a copy, after the new tempo.
    let mut copy = History::new(song.clone());
    let mut undone = Vec::new();
    for command in &plain.commands {
        undone.push(copy.apply(command.clone()).ok()?);
    }
    let mut commands = vec![Command::SetTempo(tempo)];
    commands.extend(undone.into_iter().rev());
    // The loop is the whole bars that hold what was played. A last key that was let go a
    // little late adds no bar.
    let notes = new.recorded.iter().filter_map(|recorded| match recorded {
        Recorded::Note(note) => {
            let end = note.start + note.length - TICKS_PER_SIXTEENTH;
            Some(end.max(note.start) - from)
        }
        Recorded::Moves(_) => None,
    });
    let bars = bar_at(notes.max()?) + 1;
    commands.push(Command::SetLoop(LoopRange {
        start: from,
        length: bar_start(bars),
        on: true,
    }));
    for command in &commands {
        copy.apply(command.clone()).ok()?;
    }
    let added = into_song(copy.song(), new).ok()?;
    commands.extend(added.commands);
    Some(Steps {
        notes: plain.commands,
        tempo: commands,
        last: added.last?,
        bpm,
    })
}

impl<O: Output> Studio<O> {
    /// Keeps what was played at its own tempo, if the song has no notes, was not playing, and
    /// the tempo can be told. `None` leaves it to an ordinary Keep.
    pub(super) fn keep_at_played_tempo(&mut self, text: &mut TextSystem) -> Option<bool> {
        let song = self.history.song();
        let has_sound = song.tracks().any(|(_, t)| t.sound_clips().next().is_some());
        if song.notes().next().is_some() || has_sound {
            return None;
        }
        let now = self.live.input_time;
        let old_tempo = song.tempo();
        let starts = self.live.memory.free_starts(now, old_tempo)?;
        let bpm = tempo_guess::guess(&starts)?;
        let from = bar_start(bar_at(self.start_place()));
        let mut memory = self.live.memory.clone();
        let old = memory.clone().take(now, from, None, old_tempo)?;
        let new = memory.take(now, from, None, Tempo::new(bpm)?)?;
        song.track(new.track)?;
        let steps = steps(song, &old, &new, from, bpm)?;
        self.history.end_step();
        for commands in [&steps.notes, &steps.tempo] {
            if self.history.apply_to(None, commands).is_err() {
                return None;
            }
            self.history.end_step();
        }
        self.live.memory = memory;
        let (clip, pitch) = steps.last;
        let mut message = format!("Set the tempo to {}.", steps.bpm);
        if self.live.can_keep() {
            message += " Press Keep again for what you played before that.";
        }
        self.show_song();
        self.choose_clip(new.track, Some(clip), text);
        self.roll().follow();
        self.tracks.list.timeline().follow();
        self.show_notes();
        self.show_played(pitch);
        self.note_message = Some(message);
        Some(true)
    }
}
