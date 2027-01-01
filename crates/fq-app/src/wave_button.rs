//! A button in the top line of a synth's panel, which makes the panel change both waves or only
//! one of them.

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

use crate::song_area::draw_text;

/// At each side of the words.
const PADDING: f32 = 8.0;
const HEIGHT: f32 = 24.0;

/// What each says, and what the box beside the pointer says. In the order of the choice.
const WAVES: [(&str, &str); 3] = [
    ("Both", "Both waves"),
    ("Wave 1", "Only Wave 1"),
    ("Wave 2", "Only Wave 2"),
];

/// How many there are.
pub const COUNT: usize = WAVES.len();

pub struct WaveButton {
    /// Its place among the three.
    place: usize,
    /// Of the track.
    color: u8,
    pub chosen: bool,
    /// The panel is off.
    faint: bool,
    /// Knows when it is pressed.
    button: Button,
    shaped: Option<TextLayout>,
}

impl WaveButton {
    /// Adds all three, in order.
    pub fn add(tree: &mut Tree, card: WidgetId) -> [WidgetId; COUNT] {
        [0, 1, 2].map(|place| {
            let button = Self {
                place,
                color: 0,
                chosen: place == 0,
                faint: false,
                button: Button::new(WAVES[place].1),
                shaped: None,
            };
            tree.add(card, button)
        })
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
        let words = WAVES[self.place].0;
        let shaped = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(words, look::SMALL_TEXT, None));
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
        let color = match self.place.checked_sub(1) {
            _ if self.faint || !self.chosen => theme.faint_text(),
            Some(wave) => theme.wave(self.color, wave),
            None => theme.text(),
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
            name: WAVES[self.place].1.into(),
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
