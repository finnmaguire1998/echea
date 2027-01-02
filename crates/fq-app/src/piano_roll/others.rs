//! The notes of other tracks, shown faintly behind the part that is being written. They are
//! only to look at: nothing that edits notes can reach them.

use fq_model::{ClipId, Song, TrackId};

use super::*;

/// The most that are shown, so that the view stays within its drawing limit.
pub(super) const MOST_BEHIND: usize = 4096;

/// A note of another track, placed in the time of the part that is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Behind {
    pub track: TrackId,
    pub clip: ClipId,
    pub note: Note,
}

/// What other tracks play while this part plays for the first time, without drums.
pub(super) fn behind(song: &Song, track: TrackId, clip: ClipId, length: i64) -> Vec<Behind> {
    let Some(here) = song.clip(clip) else {
        return Vec::new();
    };
    // Where the content of this part begins in the song.
    let base = here.times().start - here.times().offset;
    let seen = base..base.saturating_add(length);
    let mut behind = Vec::new();
    for (other, of) in song.tracks() {
        if other == track || Rows::of(of).are_drums() {
            continue;
        }
        for (id, clip) in of.clips() {
            let times = clip.times();
            if times.end() <= seen.start || times.start >= seen.end {
                continue;
            }
            for pass in times.passes() {
                let passed = pass.content.end - pass.content.start;
                if pass.at + passed <= seen.start || pass.at >= seen.end {
                    continue;
                }
                for (note_id, mut note) in clip.notes() {
                    if !clip.is_on(note_id) || !pass.content.contains(&note.start) {
                        continue;
                    }
                    let at = pass.at + (note.start - pass.content.start);
                    // As long as it sounds in this pass.
                    let end = at + note.length.min(pass.content.end - note.start);
                    let (at, end) = (at.max(seen.start), end.min(seen.end));
                    if at >= end {
                        continue;
                    }
                    (note.start, note.length) = (at - base, end - at);
                    behind.push(Behind {
                        track: other,
                        clip: id,
                        note,
                    });
                    if behind.len() == MOST_BEHIND {
                        return behind;
                    }
                }
            }
        }
    }
    behind
}

impl PianoRoll {
    /// Whether other tracks' notes show behind this part.
    pub fn shows_others(&self) -> bool {
        self.show_others
    }

    /// The note that the pointer is holding, which is heard until it is let go, as its pitch
    /// and loudness.
    pub fn held_note(&self) -> Option<(u8, u8)> {
        let drag = self.drag.as_ref()?;
        let heard = matches!(drag.kind, DragKind::Move | DragKind::Draw);
        heard.then_some((drag.now.pitch, drag.now.velocity))
    }

    /// The part that was asked for by a click on one of its faint notes, or from the menu.
    pub fn take_asked_part(&mut self) -> Option<(TrackId, ClipId)> {
        self.asked_part.take()
    }

    /// Whether other parts can be seen here. Drum rows mean nothing to other instruments.
    pub(super) fn can_show_others(&self) -> bool {
        !self.is_drums()
    }

    /// Those that show now.
    pub(super) fn seen_behind(&self) -> impl Iterator<Item = &Behind> {
        let shows = self.show_others && self.can_show_others();
        self.behind.iter().filter(move |_| shows)
    }

    #[cfg(test)]
    pub fn behind_count(&self) -> usize {
        self.seen_behind().count()
    }

    /// The part of the faint note at this pitch and tick. The one that starts last is on top.
    pub(super) fn behind_at(&self, pitch: u8, tick: i64) -> Option<(TrackId, ClipId)> {
        let at = |behind: &&Behind| {
            let note = behind.note;
            note.pitch == pitch && (note.start..note.end()).contains(&tick)
        };
        let found = self.seen_behind().filter(at);
        let top = found.max_by_key(|behind| behind.note.start)?;
        Some((top.track, top.clip))
    }

    /// Goes to the part of the faint note at the keyboard's place, or of the first one.
    pub(super) fn ask_for_part(&mut self) {
        let first = self.seen_behind().next();
        let first = first.map(|behind| (behind.track, behind.clip));
        self.asked_part = self.behind_at(self.pitch, self.tick).or(first);
    }

    pub(super) fn paint_behind(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        let color = theme.faint_text().with_opacity(0.3);
        for behind in self.seen_behind() {
            self.paint_note(grid, behind.note, color, scene);
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_model::{Clip, ClipTimes, Command};
    use fq_time::TICKS_PER_SIXTEENTH as STEP;

    use super::*;

    fn add_track(song: &mut Song, kind: &str, times: ClipTimes, start: i64) -> TrackId {
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
        let id = song.new_track_id();
        song.apply(Command::AddTrack(id, 1, Box::new(track)))
            .unwrap();
        let clip = song.new_clip_id();
        song.apply(Command::AddClip(id, clip, Box::new(Clip::new(times))))
            .unwrap();
        let note = Note {
            pitch: 36,
            velocity: 80,
            start,
            length: STEP,
        };
        song.apply(Command::AddNote(clip, song.new_note_id(), note))
            .unwrap();
        id
    }

    #[test]
    fn a_looping_clip_shows_each_time_it_plays_and_drums_do_not() {
        let mut song = Song::default();
        // One bar that plays twice, beside the first clip of two bars.
        let looped = ClipTimes {
            length: 32 * STEP,
            loop_length: 16 * STEP,
            ..ClipTimes::new(0, 16 * STEP)
        };
        let bass = add_track(&mut song, Track::SYNTH, looped, 2 * STEP);
        add_track(&mut song, drum_kit::ID, ClipTimes::new(0, 32 * STEP), 0);
        let first = song.tracks().next().map(|(id, _)| id).unwrap();
        assert_eq!(first, TrackId::new(0));
        let behind = behind(&song, first, ClipId::new(0), 32 * STEP);
        let seen: Vec<_> = behind
            .iter()
            .map(|behind| (behind.track, behind.note.start / STEP))
            .collect();
        assert_eq!(seen, [(bass, 2), (bass, 18)]);
    }

    #[test]
    fn no_more_than_the_most_show_behind() {
        let mut song = Song::default();
        let times = ClipTimes::new(0, 32 * STEP);
        add_track(&mut song, Track::SYNTH, times, 0);
        let clip = song.tracks().nth(1).unwrap().1.clips().next().unwrap().0;
        for n in 0..i64::try_from(MOST_BEHIND).unwrap() {
            let note = Note {
                pitch: (n / 32) as u8,
                velocity: 80,
                start: (n % 32) * STEP,
                length: STEP,
            };
            // One of these is where the first note already is.
            let _ = song.apply(Command::AddNote(clip, song.new_note_id(), note));
        }
        // Another track's note is one too many.
        add_track(&mut song, Track::SYNTH, times, 0);
        let first = TrackId::new(0);
        let behind = behind(&song, first, ClipId::new(0), 32 * STEP);
        assert_eq!(behind.len(), MOST_BEHIND);
    }
}
