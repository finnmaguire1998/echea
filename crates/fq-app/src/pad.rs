//! A drum to press. It shows the shape of its sound.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    graph::{Drawing, draw},
    look,
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};

use crate::song_area::draw_text;

const PADDING: f32 = 12.0;
/// At the bottom, for the name.
const NAME: f32 = 24.0;

/// How far its colour moves towards that of text while it is pressed.
const PRESS: f32 = 0.4;

pub struct Pad {
    name: String,
    /// The place of the track, which gives the colour.
    track: u8,
    shape: Drawing,
    /// Its controls show.
    chosen: bool,
    button: Button,
    /// See [`take_holds`](Self::take_holds).
    holds: Vec<bool>,
    shaped: Option<TextLayout>,
}

impl Pad {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            track: 0,
            shape: Drawing::Empty,
            chosen: false,
            button: Button::new(name),
            holds: Vec::new(),
            shaped: None,
        }
    }

    /// Returns whether anything changed.
    pub fn show(&mut self, track: u8, shape: Drawing, chosen: bool) -> bool {
        let same = (self.track, &self.shape, self.chosen) == (track, &shape, chosen);
        (self.track, self.shape, self.chosen) = (track, shape, chosen);
        !same
    }

    /// When the pointer went down on the pad and came up, since the last call.
    pub fn take_holds(&mut self) -> Vec<bool> {
        std::mem::take(&mut self.holds)
    }

    #[cfg(test)]
    pub fn is_chosen(&self) -> bool {
        self.chosen
    }
}

impl Widget for Pad {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        self.shaped
            .get_or_insert_with(|| ctx.text.layout(&self.name, look::STRONG_TEXT, None));
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::PointerDown { .. } => self.holds.push(true),
            Event::PointerUp { .. } | Event::PointerCancel => self.holds.push(false),
            _ => {}
        }
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let (color, quiet) = (theme.track(self.track), theme.clip(self.track));
        let (back, shape, words) = if self.chosen {
            (color, color.mix(theme.panel(), 0.6), theme.panel())
        } else if ctx.hovered() {
            (quiet.mix(color, 0.15), color.mix(quiet, 0.3), theme.text())
        } else {
            (quiet, color.mix(quiet, 0.3), theme.text())
        };
        // A drum that is chosen already also shows that it was pressed.
        let back = back.mix(theme.text(), PRESS * self.button.pressed(ctx));
        scene.fill(area, look::RADIUS, back);
        let padding = PADDING.min(area.h * 0.1);
        let wave = Rect::new(
            area.x + padding,
            area.y + padding,
            area.w - 2.0 * padding,
            area.h - 2.0 * padding - NAME,
        );
        if wave.w > 0.0 && wave.h > 0.0 {
            draw(scene, &self.shape, wave, shape, shape);
        }
        if let Some(name) = &self.shaped {
            let bottom = area.y + area.h - padding;
            let line = Rect::new(area.x + PADDING, bottom - NAME + 4.0, area.w, NAME);
            draw_text(scene, name, line, words);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.button.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}
