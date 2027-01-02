//! The picture of a cloud: the last two seconds of the sound that it takes pieces from, and
//! the pieces while they play.

use std::time::Instant;

use fq_engine::meter::{Piece, Reading};
use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    graph::{Drawing, WORDS, draw},
    look,
    tree::{LayoutCtx, PaintCtx, Size, Widget},
};

use crate::sound_history::{History, up};

/// As far back as Reach goes.
const SECONDS: f32 = fq_devices::cloud::LONGEST_REACH_SECONDS;
/// How many places of a [`History`] that is, of 1/60 s each.
const PLACES: usize = 120;
/// How much of the height a loud sound fills.
const WAVE_HEIGHT: f32 = 0.8;
/// How tall a piece is, and how far those that are an octave away are from the middle, as
/// parts of the height.
const TALL: f32 = 0.11;
const OCTAVE: f32 = 0.27;
/// How far a piece moves up or down for its place between the speakers, so that two that play
/// at once are easy to tell apart.
const PAN: f32 = 0.07;
/// How strong the sound and a piece are.
const SOFT: f32 = 0.04;
const STRONG: f32 = 0.8;
const ENDS: [&str; 2] = ["2 seconds ago", "Now"];
const NOTHING_HEARD: &str = "Play to see the sound here";

/// A piece that plays, and when it started.
struct Playing {
    piece: Piece,
    since: Instant,
}

/// Where a piece is in the picture, in parts of its width and height, and how strong it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub left: f32,
    pub right: f32,
    /// From the top.
    pub middle: f32,
    pub strength: f32,
}

/// The sound drifts to the left. Each piece is a mark on the part that it came from, which
/// fades in and out as the piece does.
#[derive(Default)]
pub struct CloudPicture {
    history: History,
    playing: Vec<Playing>,
    now: Option<Instant>,
    /// The place of a track, which gives the colour.
    track: u8,
    shaped_ends: Option<[TextLayout; 2]>,
    shaped_nothing: Option<TextLayout>,
}

impl CloudPicture {
    /// Returns whether that is a change.
    pub fn show(&mut self, track: u8) -> bool {
        std::mem::replace(&mut self.track, track) != track
    }

    /// Takes in what was heard, and the pieces that started, since the last time. Returns
    /// whether the picture moved.
    pub fn hear(&mut self, reading: Reading, pieces: Vec<Piece>, now: Instant) -> bool {
        let moved = self.history.hear(reading, now);
        let count = self.playing.len() + pieces.len();
        let started = pieces
            .into_iter()
            .map(|piece| Playing { piece, since: now });
        self.playing.extend(started);
        self.playing.retain(|it| it.part(now) < 1.0);
        self.now = Some(now);
        moved || count > 0
    }

    /// Stands still, without pieces. Returns whether that is a change.
    pub fn pause(&mut self) -> bool {
        self.history.pause();
        let had = !self.playing.is_empty();
        self.playing.clear();
        had
    }

    /// Returns whether there was anything in it.
    pub fn clear(&mut self) -> bool {
        self.pause() | self.history.clear()
    }

    pub fn has_sound(&self) -> bool {
        self.history.latest(PLACES).any(|level| level > 0.0)
    }

    /// Where the pieces are now.
    pub fn marks(&self) -> Vec<Mark> {
        let Some(now) = self.now else {
            return Vec::new();
        };
        let marks = self.playing.iter().map(|it| it.mark(now));
        marks.filter(|mark| mark.right > mark.left).collect()
    }
}

impl Playing {
    /// How much of it has played, from 0 to 1.
    fn part(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.since).as_secs_f32() / self.piece.length.max(1e-3)
    }

    fn mark(&self, now: Instant) -> Mark {
        let piece = self.piece;
        let part = self.part(now).min(1.0);
        // What it came from drifts away with the rest of the sound.
        let start = piece.back + part * piece.length;
        let long = piece.length * f32::from(piece.octave).exp2();
        let (from, to) = if piece.backwards {
            (start + long, start)
        } else {
            (start, start - long)
        };
        let at = |back: f32| (1.0 - back / SECONDS).clamp(0.0, 1.0);
        Mark {
            left: at(from),
            right: at(to),
            middle: 0.5 - f32::from(piece.octave) * OCTAVE + piece.pan * PAN,
            strength: (part * std::f32::consts::PI).sin().max(0.0),
        }
    }
}

impl Widget for CloudPicture {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let mut shape = |words: &str| ctx.text.layout(words, look::SMALL_TEXT, None);
        self.shaped_ends.get_or_insert_with(|| ENDS.map(&mut shape));
        self.shaped_nothing
            .get_or_insert_with(|| shape(NOTHING_HEARD));
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let whole = ctx.rect();
        let area = Rect::new(whole.x, whole.y, whole.w, (whole.h - WORDS).max(0.0));
        if area.w <= 0.0 || area.h <= 0.0 {
            return;
        }
        let back = theme.window();
        let color = theme.track(self.track);
        scene.fill(area, look::RADIUS, back);
        let mut words = |layout: &TextLayout, [x, y]: [f32; 2]| {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [x, y],
                color: theme.faint_text(),
            });
        };
        if let Some([left, right]) = &self.shaped_ends {
            let y = area.y + area.h + (WORDS - left.height()) / 2.0 + 1.0;
            words(left, [area.x, y]);
            words(right, [area.x + area.w - right.width(), y]);
        }
        if !self.has_sound() {
            if let Some(nothing) = &self.shaped_nothing {
                let x = area.x + (area.w - nothing.width()) / 2.0;
                let y = area.y + (area.h - nothing.height()) / 2.0;
                words(nothing, [x, y]);
            }
            return;
        }
        scene.push_clip(area);
        let heights = self.history.latest(PLACES);
        let heights = heights.map(|level| up(20.0 * level.log10()) * WAVE_HEIGHT);
        let soft = back.mix(color, SOFT);
        draw(scene, &Drawing::Wave(heights.collect()), area, soft, soft);
        let tall = (TALL * area.h).max(4.0);
        for mark in self.marks() {
            // At least round, even for the shortest.
            let wide = ((mark.right - mark.left) * area.w).max(tall);
            let y = area.y + mark.middle * area.h - tall / 2.0;
            let rect = Rect::new(area.x + mark.left * area.w, y, wide, tall);
            scene.fill(rect, tall / 2.0, color.with_opacity(STRONG * mark.strength));
        }
        scene.pop_clip();
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Image);
        node.set_label("The last moments, and the pieces that play");
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const PIECE: Piece = Piece {
        back: 1.0,
        length: 0.2,
        octave: 0,
        backwards: false,
        pan: 0.0,
    };

    fn heard(piece: Piece, after: f32) -> Vec<Mark> {
        let start = Instant::now();
        let mut picture = CloudPicture::default();
        picture.hear(Reading::default(), vec![piece], start);
        let now = start + Duration::from_secs_f32(after);
        picture.hear(Reading::default(), Vec::new(), now);
        picture.marks()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn a_piece_is_where_its_sound_came_from_and_drifts_away_with_it() {
        let mark = heard(PIECE, 0.0)[0];
        // The start of it was a second ago, which is the middle of the picture.
        assert!(near(mark.left, 0.5) && near(mark.right, 0.6), "{mark:?}");
        let mark = heard(PIECE, 0.1)[0];
        assert!(near(mark.left, 0.45) && near(mark.right, 0.55), "{mark:?}");
    }

    #[test]
    fn a_piece_fades_in_and_out_and_then_it_is_gone() {
        assert!(near(heard(PIECE, 0.0)[0].strength, 0.0));
        assert!(near(heard(PIECE, 0.1)[0].strength, 1.0));
        assert!(heard(PIECE, 0.19)[0].strength < 0.2);
        assert!(heard(PIECE, 0.21).is_empty());
    }

    #[test]
    fn a_higher_piece_is_higher_up_and_takes_twice_as_much_sound() {
        let higher = heard(Piece { octave: 1, ..PIECE }, 0.0)[0];
        let lower = heard(
            Piece {
                octave: -1,
                ..PIECE
            },
            0.0,
        )[0];
        assert!(higher.middle < 0.5 && lower.middle > 0.5);
        assert!(near(higher.right - higher.left, 0.2));
        assert!(near(lower.right - lower.left, 0.05));
        let backwards = Piece {
            backwards: true,
            ..PIECE
        };
        let mark = heard(backwards, 0.0)[0];
        assert!(near(mark.left, 0.4) && near(mark.right, 0.5), "{mark:?}");
    }

    #[test]
    fn nothing_is_drawn_outside() {
        for back in [0.0, 0.05, 2.0] {
            for octave in [-1, 0, 1] {
                for backwards in [false, true] {
                    for pan in [-1.0, 1.0] {
                        let piece = Piece {
                            back,
                            length: 0.4,
                            octave,
                            backwards,
                            pan,
                        };
                        for mark in heard(piece, 0.2) {
                            assert!(mark.left >= 0.0 && mark.right <= 1.0);
                            let (top, low) = (mark.middle - TALL / 2.0, mark.middle + TALL / 2.0);
                            assert!(top >= 0.0 && low <= 1.0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_pause_takes_the_pieces_away_and_keeps_the_sound() {
        let mut picture = CloudPicture::default();
        let loud = Reading {
            level: 0.5,
            ..Reading::default()
        };
        assert!(!picture.has_sound());
        picture.hear(loud, vec![PIECE], Instant::now());
        assert!(picture.pause());
        assert!(picture.has_sound() && picture.marks().is_empty());
        assert!(!picture.pause());
        assert!(picture.clear() && !picture.has_sound());
        assert!(!picture.clear());
    }
}
