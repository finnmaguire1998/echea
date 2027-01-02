//! Places everything, and draws the areas, the lines and the words between the controls.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle};
use fq_ui::{
    accesskit, look,
    tree::{LayoutCtx, PaintCtx, Size, Widget, WidgetId},
};

use super::cards::{self, Cards};

pub const BAR_HEIGHT: f32 = 52.0;
const STATUS_HEIGHT: f32 = 32.0;
const BAR_MARGIN: f32 = 14.0;
const LIST_WIDTH: f32 = 236.0;
/// The part of the left column that has the aim.
const AIM_HEIGHT: f32 = 100.0;
const TRANSPORT_HEIGHT: f32 = 44.0;
const READINGS_HEIGHT: f32 = 40.0;
const SIDE: f32 = 20.0;
const LINE: f32 = 1.0;

/// The words that change.
#[derive(Clone, Default, PartialEq)]
pub struct Words {
    pub song: String,
    pub time: String,
    /// Each name and its value.
    pub readings: Vec<(String, String)>,
    pub aim: String,
    pub status: String,
}

/// The words, ready to draw, each with its place from the window's top left and whether it
/// is faint.
type Shaped = Vec<(TextLayout, [f32; 2], bool)>;

#[derive(Default)]
pub struct Layout {
    /// Width that the system's buttons cover in the top left corner.
    pub window_buttons: f32,
    /// There is no song yet.
    pub empty: bool,
    pub words: Words,
    shaped: Shaped,
    /// The cards, once they are made.
    pub cards: Option<Cards>,
    /// Where each card was placed.
    card_places: Option<[Rect; 4]>,
    /// The menu of a song, and where it was asked for.
    pub context: Option<(WidgetId, [f32; 2])>,
    /// The button that shows the exported folder, while it does.
    pub reveal: Option<WidgetId>,
    /// The button that goes back to Echea, while a song of its is chosen.
    pub open_in_echea: Option<WidgetId>,
    /// The panel to export with, while it is open.
    pub panel: Option<WidgetId>,
}

/// Puts words with their middle at `y`, and returns their width.
fn say(
    ctx: &mut LayoutCtx,
    shaped: &mut Shaped,
    words: &str,
    style: TextStyle,
    x: f32,
    y: f32,
    faint: bool,
) -> f32 {
    let layout = ctx.text.layout(words, style, None);
    let width = layout.width();
    let origin = [x, y - layout.height() / 2.0];
    shaped.push((layout, origin, faint));
    width
}

/// The names of the cards, and what each says below its controls.
fn card_words(ctx: &mut LayoutCtx, shaped: &mut Shaped, words: &cards::Words, cards: [Rect; 4]) {
    let says = ["", &words.compressor, &words.width, &words.loudness];
    for ((card, title), say_this) in cards.iter().zip(cards::TITLES).zip(says) {
        let middle = card.y + cards::HEADER / 2.0;
        say(
            ctx,
            shaped,
            title,
            look::STRONG_TEXT,
            card.x + 32.0,
            middle,
            false,
        );
        if !say_this.is_empty() {
            let width = (card.w - 2.0 * cards::GAP).max(1.0);
            let layout = ctx.text.layout(say_this, look::SMALL_TEXT, Some(width));
            let y = card.y + card.h - cards::WORDS;
            shaped.push((layout, [card.x + cards::GAP, y], true));
        }
    }
    let [eq, ..] = cards;
    if !words.equaliser.is_empty() {
        let layout = ctx.text.layout(&words.equaliser, look::SMALL_TEXT, None);
        let x = eq.x + eq.w - cards::GAP - layout.width();
        let y = eq.y + (cards::HEADER - layout.height()) / 2.0;
        shaped.push((layout, [x, y], true));
    }
}

impl Widget for Layout {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [
            name,
            equally,
            compare,
            export,
            list,
            aim,
            play,
            picture,
            drop_box,
            ..,
        ] = ctx.children()[..]
        else {
            return max;
        };
        // From the right, so that the release's name gets what is left.
        let mut right = max.w - BAR_MARGIN;
        for id in [export, compare, equally] {
            let size = ctx.layout_child(id, Size::new(max.w / 2.0, BAR_HEIGHT));
            right -= size.w;
            ctx.place_child(id, right, (BAR_HEIGHT - size.h) / 2.0);
            right -= BAR_MARGIN;
        }
        let left = BAR_MARGIN.max(self.window_buttons);
        let size = ctx.layout_child(name, Size::new((right - left).max(0.0), BAR_HEIGHT));
        ctx.place_child(name, left, (BAR_HEIGHT - size.h) / 2.0);

        let room = (max.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
        let bottom = BAR_HEIGHT + room;
        let mut shaped = Vec::new();
        self.card_places = None;
        if let Some((menu, [x, y])) = self.context {
            ctx.layout_child(menu, Size::new(0.0, 0.0));
            ctx.place_child(menu, x, y);
        }
        say(
            ctx,
            &mut shaped,
            &self.words.status,
            look::SMALL_TEXT,
            SIDE,
            bottom + STATUS_HEIGHT / 2.0,
            true,
        );
        if let Some(reveal) = self.reveal {
            let size = ctx.layout_child(reveal, Size::new(max.w / 3.0, STATUS_HEIGHT));
            let y = bottom + (STATUS_HEIGHT - size.h) / 2.0;
            ctx.place_child(reveal, max.w - BAR_MARGIN - size.w, y);
        }
        if let Some(panel) = self.panel {
            ctx.layout_child(panel, max);
            ctx.place_child(panel, 0.0, 0.0);
        }
        if self.empty {
            let size = ctx.layout_child(drop_box, Size::new(max.w, room));
            ctx.place_child(
                drop_box,
                ((max.w - size.w) / 2.0).round(),
                (BAR_HEIGHT + (room - size.h) / 2.0).round(),
            );
        } else {
            let list_height = (room - AIM_HEIGHT).max(0.0);
            ctx.layout_child(list, Size::new(LIST_WIDTH, list_height));
            ctx.place_child(list, 0.0, BAR_HEIGHT);
            let aim_top = BAR_HEIGHT + list_height;
            say(
                ctx,
                &mut shaped,
                "How loud the songs are",
                look::TEXT,
                20.0,
                aim_top + 20.0,
                false,
            );
            let size = ctx.layout_child(aim, Size::new(LIST_WIDTH - 24.0, look::CONTROL_HEIGHT));
            ctx.place_child(aim, ((LIST_WIDTH - size.w) / 2.0).round(), aim_top + 40.0);
            say(
                ctx,
                &mut shaped,
                &self.words.aim,
                look::SMALL_TEXT,
                20.0,
                aim_top + 82.0,
                true,
            );

            let middle = BAR_HEIGHT + TRANSPORT_HEIGHT / 2.0;
            if let Some(button) = self.open_in_echea {
                let size = ctx.layout_child(button, Size::new(max.w / 3.0, TRANSPORT_HEIGHT));
                ctx.place_child(button, max.w - BAR_MARGIN - size.w, middle - size.h / 2.0);
            }
            let size = ctx.layout_child(play, Size::new(TRANSPORT_HEIGHT, TRANSPORT_HEIGHT));
            let mut x = LIST_WIDTH + SIDE - 6.0;
            ctx.place_child(play, x, middle - size.h / 2.0);
            x += size.w + 12.0;
            if !self.words.time.is_empty() {
                x += say(
                    ctx,
                    &mut shaped,
                    &self.words.time,
                    look::TEXT,
                    x,
                    middle,
                    true,
                ) + 16.0;
            }
            say(
                ctx,
                &mut shaped,
                &self.words.song,
                look::STRONG_TEXT,
                x,
                middle,
                false,
            );

            let top = BAR_HEIGHT + TRANSPORT_HEIGHT;
            let cards_room = cards::HEIGHT + cards::GAP;
            let tall = (room - TRANSPORT_HEIGHT - READINGS_HEIGHT - cards_room).max(0.0);
            ctx.layout_child(picture, Size::new((max.w - LIST_WIDTH).max(0.0), tall));
            ctx.place_child(picture, LIST_WIDTH, top);
            let y = top + tall + READINGS_HEIGHT / 2.0;
            let mut x = LIST_WIDTH + SIDE;
            for (name, value) in &self.words.readings {
                x += say(ctx, &mut shaped, name, look::TEXT, x, y, true) + 6.0;
                x += say(ctx, &mut shaped, value, look::STRONG_TEXT, x, y, false) + 22.0;
            }
            if let Some(cards) = &self.cards {
                let top = bottom - cards_room;
                let area = Rect::new(LIST_WIDTH, top, max.w - LIST_WIDTH, cards::HEIGHT);
                let places = cards.place(ctx, area);
                card_words(ctx, &mut shaped, &cards.words, places);
                self.card_places = Some(places);
            }
        }
        self.shaped = shaped;
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let window = ctx.rect();
        let room = (window.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
        let bottom = window.y + BAR_HEIGHT + room;
        let middle = Rect::new(window.x, window.y + BAR_HEIGHT, window.w, room);
        let mut line = |x: f32, y: f32, w: f32, h: f32, color: Color| {
            scene.fill(Rect::new(x, y, w, h), 0.0, color);
        };
        if self.empty {
            line(middle.x, middle.y, middle.w, middle.h, theme.black_keys());
        } else {
            line(middle.x, middle.y, middle.w, middle.h, theme.panel());
        }
        let edge = theme.field_edge();
        for y in [window.y + BAR_HEIGHT - LINE, bottom] {
            line(window.x, y, window.w, LINE, edge);
        }
        if !self.empty {
            let x = window.x + LIST_WIDTH;
            line(x - LINE, middle.y, LINE, middle.h, edge);
            line(window.x, bottom - AIM_HEIGHT, LIST_WIDTH, LINE, edge);
            line(
                x,
                middle.y + TRANSPORT_HEIGHT - LINE,
                window.w - x,
                LINE,
                edge,
            );
            let readings = bottom - cards::HEIGHT - cards::GAP - READINGS_HEIGHT;
            line(x, readings, window.w - x, LINE, edge);
        }
        for card in self.card_places.into_iter().flatten() {
            let card = Rect::new(window.x + card.x, window.y + card.y, card.w, card.h);
            scene.fill(card, look::RADIUS, theme.window());
        }
        for (layout, [x, y], faint) in &self.shaped {
            let color = if *faint {
                theme.faint_text()
            } else {
                theme.text()
            };
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [window.x + x, window.y + y],
                color,
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}
