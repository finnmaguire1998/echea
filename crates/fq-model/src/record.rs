//! Puts what somebody recorded in the song.
//!
//! Each pass becomes a take. Where the track has a clip already, the take joins it, and what
//! was there is still a take too. Elsewhere, it gets a clip of its own. What is new is heard,
//! and everything around it stays as it was.

use std::ops::Range;
use std::sync::Arc;

use crate::{
    Captured, ClipId, Command, EditError, Gap, PlacedSound, Song, SoundClip, SoundFile, SoundTimes,
    Take, TakeInfo, Takes, TrackId, WhatSound,
};

/// What was recorded on a track from Play to Stop.
#[derive(Clone, Debug, PartialEq)]
pub struct Performance {
    /// Where the sound is, in order. A long one is in several files, and each goes on where the
    /// one before it ends. All have the same sample rate. Places in everything below are
    /// counted from the start of the first one.
    pub files: Vec<SoundFile>,
    /// In the order they were played.
    pub passes: Vec<PlayedPass>,
    pub gaps: Vec<Gap>,
    /// Where the input reached full level.
    pub too_loud: Vec<u64>,
}

/// One time through the song, or through its loop.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayedPass {
    /// The samples that belong to it.
    pub shown: Range<u64>,
    /// Where it began in the song. `None` if the song was not playing.
    pub tick: Option<i64>,
    /// How many samples after that the first one belongs.
    pub skipped: u64,
    /// As in [`Captured`].
    pub captured: i64,
    pub correction: i64,
}

/// A part of a pass that is in one file, and the sample of the song where it belongs.
struct Piece {
    take: Take,
    at: i64,
    /// The tick that stands for exactly that, if it is known. Several can be on one sample.
    tick: Option<i64>,
    /// Nothing else in that file came before it.
    is_first: bool,
}

/// A clip that is there, or will be.
struct Working {
    /// `None` if it is new.
    id: Option<ClipId>,
    clip: SoundClip,
    has_changed: bool,
}

/// Turns ticks into samples of the song, at the rate of a recording.
#[derive(Clone, Copy)]
struct Grid(f64);

impl Grid {
    /// The engine rounds in the same way.
    fn sample(self, tick: i64) -> i64 {
        (tick as f64 * self.0).round() as i64
    }

    /// A tick on this sample, or the last one before it.
    fn tick(self, sample: i64) -> i64 {
        let tick = (sample as f64 / self.0).ceil() as i64;
        let mut before = (tick - 2..=tick + 1).rev();
        let tick = before.find(|tick| self.sample(*tick) <= sample);
        tick.unwrap_or(0).max(0)
    }
}

impl Performance {
    /// The passes as takes, in parts that are each in one file.
    fn pieces(&self, grid: Grid, free: i64) -> Vec<Piece> {
        let mut pieces = Vec::new();
        let mut start = 0;
        for file in &self.files {
            let end = start + file.frames;
            let old = pieces.len();
            for pass in &self.passes {
                let from = pass.shown.start.max(start);
                let to = pass.shown.end.min(end);
                if from >= to {
                    continue;
                }
                let (tick, skipped) = match pass.tick {
                    Some(tick) => (tick, pass.skipped as i64),
                    None => (free, 0),
                };
                let after = skipped + (from - pass.shown.start) as i64;
                pieces.push(Piece {
                    take: Take {
                        sound: file.clone(),
                        at: 0,
                        from: from - start,
                        length: to - from,
                        captured: Some(Arc::new(Captured {
                            place: pass.captured - start as i64,
                            correction: pass.correction,
                            ..Captured::default()
                        })),
                        info: TakeInfo::default(),
                    },
                    at: grid.sample(tick) + after,
                    tick: (after == 0).then_some(tick),
                    is_first: pieces.len() == old,
                });
            }
            self.share_out(start..end, &mut pieces[old..]);
            start = end;
        }
        pieces
    }

    /// Tells each take of one file what went wrong in it. The first also gets what came before
    /// it, and each what comes between it and the next.
    fn share_out(&self, file: Range<u64>, pieces: &mut [Piece]) {
        let starts: Vec<_> = pieces.iter().map(|piece| piece.take.from).collect();
        let owner = |at: u64| {
            starts
                .partition_point(|start| *start <= at)
                .saturating_sub(1)
        };
        let mut captured: Vec<_> = pieces
            .iter_mut()
            .filter_map(|piece| piece.take.captured.as_mut().map(Arc::make_mut))
            .collect();
        for gap in self.gaps.iter().filter(|gap| file.contains(&gap.at)) {
            let at = gap.at - file.start;
            if let Some(captured) = captured.get_mut(owner(at)) {
                captured.gaps.push(Gap { at, ..*gap });
            }
        }
        for at in self.too_loud.iter().filter(|at| file.contains(at)) {
            let at = at - file.start;
            if let Some(captured) = captured.get_mut(owner(at)) {
                captured.too_loud.push(at);
            }
        }
        for captured in captured {
            captured.gaps.truncate(Captured::MOST_PLACES);
            captured.too_loud.truncate(Captured::MOST_PLACES);
        }
    }
}

impl Song {
    /// The commands that put a recording on a track, as one undo step. What was played while
    /// the song was stopped goes to the tick `free`.
    ///
    /// Every sample plays where it was played. If the track keeps no takes, this keeps only
    /// what is heard.
    pub fn record(
        &self,
        track: TrackId,
        performance: &Performance,
        free: i64,
    ) -> Result<Vec<Command>, EditError> {
        let on = self.track(track).ok_or(EditError::MissingTrack)?;
        if !on.is_sound() {
            return Err(EditError::NotesOrSound);
        }
        let Some(rate) = performance.files.first().map(|file| file.sample_rate) else {
            return Ok(Vec::new());
        };
        if rate == 0
            || performance
                .files
                .iter()
                .any(|file| file.sample_rate != rate)
        {
            return Err(EditError::BadTakes);
        }
        let grid = Grid(self.tempo().samples_per_tick(rate.into()));
        let mut pieces = performance.pieces(grid, free);
        let replaces = on.input().replaces;
        let mut clips = Vec::new();
        if replaces {
            pieces = still_heard(pieces);
        } else {
            let old = on.sound_clips().map(|(id, clip)| Working {
                id: Some(id),
                clip: clip.clone(),
                has_changed: false,
            });
            clips.extend(old);
        }
        for piece in pieces {
            add(&mut clips, &piece, grid)?;
        }
        let commands = if replaces {
            let placed = clips.into_iter().map(|working| PlacedSound {
                track,
                times: working.clip.times,
                what: WhatSound::Copy(Box::new(working.clip)),
            });
            self.place_all(&[], &placed.collect::<Vec<_>>())?
        } else {
            let mut next = self.new_clip_id();
            let changed = clips.into_iter().filter(|clip| clip.has_changed);
            let commands = changed.map(|working| {
                let clip = Box::new(working.clip);
                match working.id {
                    Some(id) => Command::SetSoundClip(id, clip),
                    None => {
                        let id = next;
                        next = ClipId(next.0.saturating_add(1));
                        Command::AddSoundClip(track, id, clip)
                    }
                }
            });
            commands.collect()
        };
        // Everything that can be wrong is found here, so that nobody is left with half of it.
        let mut song = self.clone();
        for command in &commands {
            song.apply(command.clone())?;
        }
        Ok(commands)
    }
}

/// Only the latest of these, and as many before it as are still heard because a later one
/// stopped early.
fn still_heard(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut kept: Vec<Piece> = Vec::new();
    for piece in pieces.into_iter().rev() {
        let end = |piece: &Piece| piece.at + piece.take.length as i64;
        let near = i64::from(piece.take.sound.sample_rate / 100);
        let is_covered = kept.iter().any(|later| {
            later.at <= piece.at.saturating_add(near)
                && end(later).saturating_add(near) >= end(&piece)
        });
        if !is_covered {
            kept.push(piece);
        }
    }
    kept.reverse();
    kept
}

/// Adds a take to every clip that is where it belongs, or makes one for it.
fn add(clips: &mut Vec<Working>, piece: &Piece, grid: Grid) -> Result<(), EditError> {
    let rate = f64::from(piece.take.sound.sample_rate);
    let span = piece.at..piece.at.saturating_add(piece.take.length as i64);
    // Less than this is no more than the end of a fade.
    let near = i64::from(piece.take.sound.sample_rate / 100);
    clips.sort_by_key(|working| working.clip.times.start);
    let starts = clips.iter().map(|working| working.clip.times.start);
    let starts: Vec<_> = starts.map(|tick| grid.sample(tick)).collect();
    let next = |place: usize| starts.get(place + 1).copied().unwrap_or(i64::MAX);
    let mut has_joined = false;
    for (place, working) in clips.iter_mut().enumerate() {
        let clip = &working.clip;
        // How many samples of its content pass in one of the recording.
        let scale = f64::from(clip.sample_rate()) / rate;
        let old_start = starts[place];
        let length = (clip.times.length as f64 / scale).round() as i64;
        let old_end = old_start.saturating_add(length).min(next(place));
        let least = near.min(old_end - old_start).min(span.end - span.start);
        if old_end.min(span.end) - old_start.max(span.start) < least.max(1) {
            continue;
        }
        let in_content = |samples: i64| (samples as f64 * scale).round() as i64;
        let (mut tick, mut start) = (clip.times.start, old_start);
        if !has_joined && span.start < old_start {
            tick = piece.tick.unwrap_or(grid.tick(span.start));
            start = grid.sample(tick);
        }
        has_joined = true;
        let end = old_end.max(span.end.min(next(place)));
        let from = clip.times.from as i64 + in_content(start - old_start);
        let at = clip.times.from as i64 + in_content(span.start - old_start)
            - in_content(piece.take.from as i64);
        // Nothing can be before the start of the content. Whatever was recorded before a first
        // take can be drawn out later, so it must fit too.
        let least = if piece.is_first { from.min(at) } else { from };
        let by = least.min(0).unsigned_abs();
        let takes = room_for_one(&clip.as_takes().moved(by));
        let (takes, id) = takes.with_new(Take {
            at: at.saturating_add(by as i64),
            ..piece.take.clone()
        });
        let from = from.saturating_add(by as i64) as u64;
        let times = SoundTimes {
            start: tick,
            from,
            length: (in_content(end - start) as u64).min(takes.frames().saturating_sub(from)),
        };
        let takes = takes.hearing_new(id, &(from..from.saturating_add(times.length)));
        working.clip = SoundClip::with_takes(takes, times).ok_or(EditError::BadTakes)?;
        working.has_changed = true;
    }
    if !has_joined {
        let mut tick = piece.tick.unwrap_or(grid.tick(span.start));
        // Two never start together. This only happens beside a very short one.
        while clips.iter().any(|other| other.clip.times.start == tick) {
            tick += 1;
        }
        let early = span.start - grid.sample(tick);
        let at = (early - piece.take.from as i64).max(0);
        let from = at + piece.take.from as i64 - early;
        let take = Take {
            at,
            ..piece.take.clone()
        };
        let takes = Takes::new(take.sound.sample_rate, crate::TakeId(0), take);
        let times = SoundTimes {
            start: tick,
            from: from.max(0) as u64,
            length: (piece.take.length as i64 + early).max(1) as u64,
        };
        clips.push(Working {
            id: None,
            clip: SoundClip::with_takes(takes, times).ok_or(EditError::BadTakes)?,
            has_changed: true,
        });
    }
    Ok(())
}

/// The same takes, without the oldest that nobody needs if there is no room for another. Its
/// file still has it.
fn room_for_one(takes: &Takes) -> Takes {
    let mut takes = takes.clone();
    if takes.count() >= Takes::MOST {
        let spare = takes
            .all()
            .find(|(id, take)| take.info.stars == 0 && !takes.is_used(*id));
        let spare = spare.map(|(id, _)| id);
        if let Some(without) = spare.and_then(|id| takes.without(id)) {
            takes = without;
        }
    }
    takes
}

#[cfg(test)]
mod tests;
