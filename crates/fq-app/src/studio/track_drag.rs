//! A track that is dragged into another place, and parts that are dragged below the last
//! track to make one.

use std::time::Instant;

use fq_model::{ClipId, ClipTimes, Command, Placed, TrackId, What};

use super::{tracks::copy_name, *};
use crate::{
    drop::Sign,
    edge_scroll,
    track_list::{FULL, LEFT, Landing, place_of},
};

const NEW_TRACK: &str = "New track";
const TOGETHER: &str = "Parts that play at the same time cannot go to one track.";

/// A track whose name is being dragged.
pub struct Lifted {
    track: TrackId,
    /// The height of the pointer in the window.
    y: f32,
    /// When the list last scrolled for it.
    scrolled_at: Option<Instant>,
}

impl<O: Output> Studio<O> {
    /// Follows the name of the track at this place, which is being dragged.
    pub(super) fn hold_track(&mut self, place: usize, event: Option<&Event>) {
        let Some(&Event::PointerMove { point }) = event else {
            return;
        };
        if self.tracks.lifted.is_none() {
            let Some(track) = self.track_at(place) else {
                return;
            };
            self.tracks.lifted = Some(Lifted {
                track,
                y: point[1],
                scrolled_at: None,
            });
        }
        if let Some(lifted) = &mut self.tracks.lifted {
            lifted.y = point[1];
        }
        self.show_gap();
    }

    fn show_gap(&mut self) {
        let list = &self.tracks.list;
        let gap = self.tracks.lifted.as_ref();
        let gap = gap.map(|lifted| list.gap_at(&self.tree, lifted.y));
        list.show_gap(&mut self.tree, gap);
    }

    /// Moves the dragged track to where the line is, as one step, unless `done` is false.
    pub(super) fn drop_track(&mut self, done: bool) {
        let Some(lifted) = self.tracks.lifted.take() else {
            return;
        };
        self.show_gap();
        let from = place_of(self.song(), lifted.track);
        let Some(from) = from.filter(|_| done) else {
            return;
        };
        let gap = self.tracks.list.gap_at(&self.tree, lifted.y);
        let to = if gap > from { gap - 1 } else { gap };
        if to == from {
            return;
        }
        self.history.end_step();
        self.apply(Command::MoveTrack(lifted.track, to));
        self.history.end_step();
        self.show_song();
    }

    /// Forgets a dragged track, and leaves the order as it is.
    pub(super) fn cancel_track_drag(&mut self) {
        if self.tracks.lifted.take().is_some() {
            self.show_gap();
        }
    }

    /// How fast the list scrolls because a dragged track is near its top or bottom.
    fn track_scroll_speed(&self) -> f32 {
        let Some(lifted) = &self.tracks.lifted else {
            return 0.0;
        };
        let view = self.tracks.list.viewport(&self.tree);
        let [up, down] = edge_scroll::speeds(lifted.y - view.y, view.h);
        down - up
    }

    /// Whether the list is scrolling under a dragged track, so another frame must follow.
    pub(super) fn track_drag_scrolls(&self) -> bool {
        self.track_scroll_speed() != 0.0
    }

    /// Scrolls the list for a track dragged near its top or bottom. Returns whether it did.
    pub(super) fn scroll_for_track(&mut self, now: Instant) -> bool {
        let speed = self.track_scroll_speed();
        let Some(lifted) = &mut self.tracks.lifted else {
            return false;
        };
        if speed == 0.0 {
            lifted.scrolled_at = None;
            return false;
        }
        let seconds = edge_scroll::step(&mut lifted.scrolled_at, now);
        let moved = self.tracks.list.scroll_by(&mut self.tree, speed * seconds);
        if moved {
            self.show_gap();
        }
        moved
    }

    /// Says that letting go of the parts makes a track, or why it cannot. Call after
    /// each layout.
    pub(super) fn show_new_track(&mut self, text: &mut TextSystem) {
        if !self.tracks.list.timeline().is_below() {
            if self.tracks.sign.take().is_some() {
                self.tracks.list.show_drop(&mut self.tree, None);
            }
            return;
        }
        let full = self.song().tracks().count() >= Song::MOST_TRACKS;
        let mut place = self.tracks.list.landing_area(&self.tree, Landing::New);
        // Beside the parts, which show where they would land. The reason needs the room.
        if !full {
            place.w = place.w.min(LEFT - 2.0 * GAP);
        }
        let label = if full { FULL } else { NEW_TRACK };
        let mut sign = Sign::new(label.into(), place);
        sign.shape(text);
        let landing = (!full).then_some(Landing::New);
        self.tracks.list.show_drop(&mut self.tree, landing);
        self.tracks.sign = Some(sign);
    }

    pub(super) fn paint_new_track(&self, scene: &mut Scene) {
        if let Some(sign) = &self.tracks.sign {
            sign.paint(self.tree.theme(), scene);
        }
    }

    /// Moves or copies these to a new track, as one step. It has the sound and effects of
    /// the track that the first one is on.
    pub(super) fn parts_to_new_track(&mut self, moves: &[(ClipId, ClipTimes)], copy: bool) {
        let song = self.history.song();
        if song.tracks().count() >= Song::MOST_TRACKS {
            self.note_message = Some(FULL.into());
            return;
        }
        let source = moves.first().and_then(|(id, _)| song.track_of(*id));
        let Some((source, track)) = source.and_then(|id| Some((id, song.track(id)?))) else {
            return;
        };
        let name = copy_name(song, &track.info().name);
        let made = song.copy_track_empty(source, name).and_then(|(new, add)| {
            let mut after = song.clone();
            after.apply(add.clone())?;
            let items = moves.iter().filter_map(|&(id, times)| {
                let what = if copy {
                    What::Copy(Box::new(song.clip(id)?.clone()))
                } else {
                    What::Move(id)
                };
                Some(Placed {
                    track: new,
                    times,
                    what,
                })
            });
            let mut commands = vec![add];
            commands.extend(after.place(&items.collect::<Vec<_>>())?);
            Ok((new, commands))
        });
        let (new, commands) = match made {
            Ok(made) => made,
            Err(EditError::ClipOverlap) => {
                self.note_message = Some(TOGETHER.into());
                return;
            }
            Err(error) => {
                self.note_message = Some(format!("That was not done, because {error}."));
                return;
            }
        };
        self.history.end_step();
        if let Err(error) = self.history.apply_to(None, &commands) {
            self.note_message = Some(format!("That was not done, because {error}."));
            return;
        }
        self.history.end_step();
        self.set_chosen(new);
        let clips = self.song().track(new).into_iter().flat_map(Track::clips);
        let ids: Vec<_> = clips.map(|(id, _)| id).collect();
        self.tracks.clip = ids.first().copied();
        self.tracks.reveal = true;
        self.show_song();
        self.tracks.list.timeline().set_others(ids);
    }

    #[cfg(test)]
    pub(super) fn new_track_label(&self) -> Option<&str> {
        self.tracks.sign.as_ref().map(|sign| sign.label.as_str())
    }
}
