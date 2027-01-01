//! A button that stands for one of the synth's waves, or for all of them. In the top line of a
//! panel, it makes the panel change that wave or not. On the map, it brings the wave into view.

use std::array;

use fq_devices::controls::MOST_WAVES;
use fq_gfx::{Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    help::Help,
    look,
    tree::{
        Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Tree, Widget,
        WidgetId,
    },
};

use crate::{song_area::draw_text, synth_panels::WAVE_NAMES};

/// At each side of the words.
const PADDING: f32 = 8.0;
const HEIGHT: f32 = 24.0;

/// What the one for every wave says, and what the box beside the pointer says.
const EVERY: [&str; 2] = ["All", "Every wave"];
const NUMBERS: [&str; MOST_WAVES] = ["1", "2", "3", "4"];
const ONLY: [&str; 2] = ["Only Wave 1", "Only Wave 2"];

/// What its words are drawn in while it is chosen.
#[derive(Clone, Copy)]
enum Ink {
    Words,
    /// The colour of the track.
    Track,
    /// The colour of this wave.
    Wave(usize),
}

pub struct WaveButton {
    words: &'static str,
    says: &'static str,
    ink: Ink,
    /// Of the track.
    color: u8,
    pub chosen: bool,
    /// What it stands for is off.
    faint: bool,
    /// Knows when it is pressed.
    button: Button,
    shaped: Option<TextLayout>,
}

/// The buttons in the top line of a panel, each starting with the one for every wave.
#[derive(Clone, Copy)]
pub struct WaveChoice {
    /// For a sound with Waves 1 and 2, of which one or both can be chosen.
    pub two: [WidgetId; 3],
    /// For a sound with more, of which any can be chosen.
    pub more: [WidgetId; 1 + MOST_WAVES],
}

impl WaveChoice {
    pub fn add(tree: &mut Tree, card: WidgetId) -> Self {
        let mut add = |words, says, ink| tree.add(card, WaveButton::new(words, says, ink));
        let two = [
            add("Both", "Both waves", Ink::Words),
            add(WAVE_NAMES[0], ONLY[0], Ink::Wave(0)),
            add(WAVE_NAMES[1], ONLY[1], Ink::Wave(1)),
        ];
        let more = array::from_fn(|place| match place.checked_sub(1) {
            Some(wave) => add(NUMBERS[wave], WAVE_NAMES[wave], Ink::Track),
            None => add(EVERY[0], EVERY[1], Ink::Words),
        });
        Self { two, more }
    }

    /// Which wave this button is for, where `None` is every wave. `None` if it is not one of
    /// these.
    pub fn place_of(&self, id: WidgetId) -> Option<Option<usize>> {
        let in_row = |row: &[WidgetId]| row.iter().position(|other| *other == id);
        let place = in_row(&self.two).or_else(|| in_row(&self.more))?;
        Some(place.checked_sub(1))
    }
}

impl WaveButton {
    fn new(words: &'static str, says: &'static str, ink: Ink) -> Self {
        Self {
            words,
            says,
            ink,
            color: 0,
            chosen: true,
            faint: false,
            button: Button::new(says),
            shaped: None,
        }
    }

    /// The number of a wave, for the map.
    pub fn number(wave: usize) -> Self {
        Self::new(NUMBERS[wave], WAVE_NAMES[wave], Ink::Words)
    }

    /// Returns whether anything changed.
    pub fn show(&mut self, color: u8, chosen: bool, faint: bool) -> bool {
        let before = (self.color, self.chosen, self.faint);
        (self.color, self.chosen, self.faint) = (color, chosen, faint);
        before != (color, chosen, faint)
    }
}

impl Widget for WaveButton {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let shaped = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(self.words, look::SMALL_TEXT, None));
        Size::new(shaped.width() + 2.0 * PADDING, HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        if self.chosen {
            scene.fill(area, look::RADIUS, theme.control());
        } else if ctx.hovered() {
            scene.fill(area, look::RADIUS, theme.control_hovered());
        }
        let color = match self.ink {
            _ if self.faint || !self.chosen => theme.faint_text(),
            Ink::Words => theme.text(),
            Ink::Track => theme.track(self.color),
            Ink::Wave(wave) => theme.wave(self.color, wave),
        };
        if let Some(text) = &self.shaped {
            let words = fq_gfx::Rect::new(area.x + PADDING, area.y, area.w, area.h);
            draw_text(scene, text, words, color);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn help(&self) -> Option<Help> {
        Some(Help {
            name: self.says.into(),
            ..Help::default()
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.button.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}
