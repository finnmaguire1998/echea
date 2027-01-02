//! How clips move after an edit: a copy comes out from its original, and a dragged clip rises
//! on a soft shadow and settles when let go.

use std::time::Instant;

use fq_gfx::{Color, Rect, Scene};
use fq_model::ClipId;
use fq_ui::{Glide, look::Theme, tree::Motion};

use super::*;
use crate::{
    glides::{Drawn, Glides, Offset},
    movement,
};

/// How far up a clip that is held rises.
const LIFT: f32 = 2.0;
/// How dark each of the layers of its shadow is.
const SHADOW: f32 = 0.1;

/// Where the original of a copy is: its track's place and its start. `None` if it is gone.
pub type Origin = Option<(usize, i64)>;

#[derive(Debug, Default)]
pub struct Clips {
    copies: Glides<ClipId>,
    /// The copies that the next [`show`](Timeline::show) brings, with their originals.
    coming: Vec<(ClipId, Origin)>,
    /// How far what is held has risen, from 0 to 1.
    rise: Option<(Glide, f32)>,
    /// Clips that were let go, and how far up each still is.
    settling: Vec<(ClipId, Glide, f32)>,
}

impl Clips {
    pub fn set_motion(&mut self, motion: Motion) {
        self.copies.set_motion(motion);
        self.rise = None;
        self.settling.clear();
    }

    pub fn clear(&mut self) {
        self.copies.clear();
        self.coming.clear();
        self.rise = None;
        self.settling.clear();
    }

    pub fn is_moving(&self) -> bool {
        let rising = self.rise.is_some_and(|(_, risen)| risen < 1.0);
        self.copies.is_moving() || rising || !self.settling.is_empty()
    }

    pub fn risen(&self) -> f32 {
        self.rise.map_or(0.0, |(_, risen)| risen)
    }

    /// These were let go after a drag.
    pub fn settle(&mut self, ids: impl Iterator<Item = ClipId>) {
        let risen = self.risen();
        self.rise = None;
        if self.copies.motion() != Motion::Off && risen > 0.0 {
            let settle = |id| (id, Glide::new(movement::SETTLE), risen);
            self.settling.extend(ids.map(settle));
        }
    }

    fn held_up(&self, id: ClipId) -> f32 {
        let found = self.settling.iter().find(|(other, ..)| *other == id);
        found.map_or(0.0, |(.., up)| *up)
    }
}

impl Timeline {
    /// Says that the next [`show`](Self::show) brings these copies.
    pub fn expect_copies(&mut self, copies: Vec<(ClipId, Origin)>) {
        self.clips.coming = copies;
    }

    pub(super) fn bring_out_copies(&mut self) {
        let seen = self.across.visible();
        for (id, from) in std::mem::take(&mut self.clips.coming) {
            let Some((row, times)) = self.find(id) else {
                continue;
            };
            let from = from.filter(|(_, start)| {
                (*start as f64) < seen.end && (start + times.length) as f64 > seen.start
            });
            let from = from.map(|(place, start)| {
                let by = (start - times.start) as f64;
                Offset {
                    start: by,
                    end: by,
                    row: place as f64 - row as f64,
                }
            });
            self.clips.copies.come_out(id, from);
        }
    }

    /// Takes what moves on to here. Returns whether anything moved.
    pub(super) fn follow_clips(&mut self, now: Instant) -> bool {
        let was_moving = self.clips.is_moving();
        let held = self.clip_drag.as_ref().is_some_and(|drag| drag.moved);
        let motion = self.clips.copies.motion();
        if held && motion != Motion::Off {
            let (glide, risen) = self
                .clips
                .rise
                .get_or_insert_with(|| (Glide::new(movement::RISE), 0.0));
            *risen = glide.progress(now);
        } else {
            self.clips.rise = None;
        }
        self.clips.settling.retain_mut(|(_, glide, up)| {
            let left = 1.0 - glide.progress(now);
            *up = (*up).min(left);
            left > 0.0
        });
        self.clips.copies.follow(now) || was_moving || self.clips.is_moving()
    }

    /// Whether a clip is drawn somewhere else than where it is.
    pub(super) fn is_away(&self, id: ClipId) -> bool {
        self.clips.copies.drawn(id) != Drawn::STILL || self.clips.held_up(id) > 0.0
    }

    /// Draws the shadow of a clip that is this far up, and returns where to draw the clip.
    /// It only moves up where things may slide.
    pub(super) fn lifted(
        &self,
        times: ClipTimes,
        view: lanes::View,
        up: f32,
        scene: &mut Scene,
    ) -> lanes::View {
        if up <= 0.0 {
            return view;
        }
        let under = Lane::area_of(lane_times(times), &view);
        for layer in 1..=3 {
            let out = layer as f32 * 1.5;
            let shadow = Rect::new(
                under.x - out,
                under.y - out + 2.0 * up,
                under.w + 2.0 * out,
                under.h + 2.0 * out,
            );
            let color = Color([0.0, 0.0, 0.0, SHADOW * up]);
            scene.fill(shadow, look::NOTE_RADIUS + out, color);
        }
        let mut view = view;
        if self.clips.copies.motion() == Motion::Full {
            view.area.y -= LIFT * up;
        }
        view
    }

    /// Draws the clips of a row that are on their way, over the rows.
    pub(super) fn paint_moving(
        &self,
        place: usize,
        area: Rect,
        theme: Theme,
        [hush, loop_on]: [f32; 2],
        scene: &mut Scene,
    ) {
        let Some(row) = self.rows.get(place) else {
            return;
        };
        let coming = row.ids.iter().enumerate();
        for (at, &id) in coming.filter(|(_, id)| self.is_away(**id)) {
            let drawn = self.clips.copies.drawn(id);
            let times = row.times[at];
            let start = times.start + drawn.offset.start.round() as i64;
            let times = ClipTimes { start, ..times };
            let mut view = self.view(area);
            view.area.y += drawn.offset.row as f32 * self.span(place).1;
            let view = self.lifted(times, view, self.clips.held_up(id), scene);
            let mut looks = Self::clip_look(theme, row, self.is_chosen(id), hush);
            let faded = |color: Color| color.with_opacity(drawn.opacity);
            looks.fill = faded(looks.fill);
            looks.marks = faded(looks.marks);
            looks.repeats = faded(looks.repeats);
            looks.edge = looks.edge.map(|(width, color)| (width, faded(color)));
            // Its loudness shape comes with it.
            let shade = self.shade(theme, row, id, hush).map(|mut shade| {
                shade.color = faded(shade.color);
                shade
            });
            row.lane
                .paint_moved(at, lane_times(times), &view, looks, shade, scene);
            // So do the picture and the name of a clip of sound.
            if let Some(sound) = row.sounds.get(at) {
                let chosen = self.is_chosen(id);
                let mut picture = self.drawn_sound(row, sound, times, chosen, theme, hush);
                picture.wave = faded(picture.wave);
                picture.words = faded(picture.words);
                picture.edge = picture.edge.map(faded);
                picture.paint(&view, Lane::area_of(lane_times(times), &view), scene);
            }
            // Outside the loop it is as dim as it will be when it arrives.
            let shown = Lane::area_of(lane_times(times), &view);
            scene.push_clip(shown);
            let across = Rect::new(area.x, shown.y, area.w, shown.h);
            self.paint_outside_loop(across, theme, loop_on, scene);
            scene.pop_clip();
        }
    }
}
