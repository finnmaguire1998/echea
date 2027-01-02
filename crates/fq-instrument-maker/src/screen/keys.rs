//! The piano below the map, with the same scale. A press high on a key plays softly, and one
//! low on it plays loud.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    piano::{is_black, name},
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};

/// A black key, compared with a white one.
const BLACK_WIDTH: f32 = 0.6;
const BLACK_HEIGHT: f32 = 0.6;
/// The dot on a key that has a recording of its own.
const DOT: f32 = 5.0;

/// Something the pointer did to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    /// It went down on the key with this pitch. This also ends the last one.
    Down {
        pitch: u8,
        soft: bool,
    },
    Up,
}

/// Where each key is across an area, which the map above shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub low: u8,
    pub high: u8,
}

impl Default for Range {
    /// The keys of a piano.
    fn default() -> Self {
        Self { low: 21, high: 108 }
    }
}

impl Range {
    /// A piano's, and any further keys that are needed.
    pub fn with(keys: impl Iterator<Item = u8>) -> Self {
        keys.fold(Self::default(), |range, key| Self {
            low: range.low.min(key),
            high: range.high.max(key),
        })
    }

    fn whites(self, below: u8) -> f32 {
        (self.low..below).filter(|key| !is_black(*key)).count() as f32
    }

    fn white_width(self, width: f32) -> f32 {
        let count = (self.low..=self.high).filter(|key| !is_black(*key)).count();
        width / count.max(1) as f32
    }

    /// The area of one key, where all of them cover `whole`.
    pub fn key_rect(self, whole: Rect, key: u8) -> Rect {
        let white = self.white_width(whole.w);
        let left = whole.x + self.whites(key) * white;
        if is_black(key) {
            let narrow = white * BLACK_WIDTH;
            Rect::new(left - narrow / 2.0, whole.y, narrow, whole.h * BLACK_HEIGHT)
        } else {
            Rect::new(left, whole.y, white, whole.h)
        }
    }

    /// Where the keys from `low` to `high` begin and end across `whole`, for the map.
    pub fn span(self, whole: Rect, low: u8, high: u8) -> (f32, f32) {
        let edge = |key: u8| {
            if key <= self.low {
                whole.x
            } else if key > self.high {
                whole.x + whole.w
            } else {
                self.key_rect(whole, key).x
            }
        };
        (edge(low), edge(high.saturating_add(1)))
    }

    /// The key at a point, where all of them cover `whole`. Black ones lie on top.
    pub fn key_at(self, whole: Rect, point: [f32; 2]) -> Option<u8> {
        let keys = self.low..=self.high;
        let black = keys.clone().filter(|key| is_black(*key));
        let mut all = black.chain(keys.filter(|key| !is_black(*key)));
        all.find(|key| self.key_rect(whole, *key).contains(point))
    }
}

#[derive(Default)]
pub struct Keys {
    range: Range,
    /// The keys that are down, and those with a recording, one bit for each pitch.
    lit: u128,
    recorded: u128,
    /// The key under the pointer while its button is down. This is `Some(None)` when the
    /// pointer was dragged off the keys.
    pointed: Option<Option<u8>>,
    presses: Vec<Press>,
    /// The name of each C, from the lowest.
    octaves: Vec<TextLayout>,
}

impl Keys {
    pub fn show(&mut self, range: Range, recorded: u128) {
        self.range = range;
        self.recorded = recorded;
    }

    /// Lights the keys that are down. Returns whether that changed.
    pub fn light(&mut self, lit: u128) -> bool {
        std::mem::replace(&mut self.lit, lit) != lit
    }

    /// Takes what the pointer did since the last call, in order.
    pub fn take_presses(&mut self) -> Vec<Press> {
        std::mem::take(&mut self.presses)
    }

    fn point_at(&mut self, size: Size, point: [f32; 2]) {
        let area = size.area();
        let pitch = self.range.key_at(area, point);
        let before = self.pointed.replace(pitch).flatten();
        if before == pitch {
            return;
        }
        self.presses.push(match pitch {
            Some(pitch) => {
                let key = self.range.key_rect(area, pitch);
                let soft = point[1] < key.y + key.h / 2.0;
                Press::Down { pitch, soft }
            }
            None => Press::Up,
        });
    }

    fn let_go(&mut self) {
        if self.pointed.take().flatten().is_some() {
            self.presses.push(Press::Up);
        }
    }
}

impl Widget for Keys {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.octaves.is_empty() {
            let names = (0..=127).step_by(12);
            let names = names.map(|pitch| ctx.text.layout(&name(pitch), look::TINY_TEXT, None));
            self.octaves = names.collect();
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => self.point_at(ctx.size(), point),
            Event::PointerMove { point } if self.pointed.is_some() => {
                self.point_at(ctx.size(), point);
            }
            Event::PointerUp { .. } | Event::PointerCancel => self.let_go(),
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let whole = ctx.rect();
        let keys = self.range.low..=self.range.high;
        let whites = keys.clone().filter(|key| !is_black(*key));
        for pitch in whites.chain(keys.filter(|key| is_black(*key))) {
            let black = is_black(pitch);
            let mut key = self.range.key_rect(whole, pitch);
            if !black {
                key.w = (key.w - 1.0).max(0.0);
            }
            let bit = 1 << (pitch & 127);
            let fill = match (self.lit & bit != 0, black) {
                (true, _) => theme.accent(),
                (false, true) => theme.black_key(),
                (false, false) => theme.white_key(),
            };
            let edge = theme.white_key_edge().filter(|_| !black);
            scene.push(Primitive::Quad {
                rect: key,
                radius: 2.0,
                fill,
                border: if edge.is_some() { 1.0 } else { 0.0 },
                border_color: edge.unwrap_or(Color::TRANSPARENT),
            });
            if self.recorded & bit != 0 {
                let dot = Rect::new(key.x + (key.w - DOT) / 2.0, key.y + 5.0, DOT, DOT);
                scene.fill(dot, DOT / 2.0, theme.accent_pressed());
            }
            if pitch % 12 == 0
                && let Some(words) = self.octaves.get(usize::from(pitch / 12))
                && words.width() <= key.w + 4.0
            {
                let x = key.x + (key.w - words.width()) / 2.0;
                scene.push(Primitive::Text {
                    layout: words.clone(),
                    origin: [x, key.y + key.h - words.height() - 3.0],
                    color: theme.black_key(),
                });
            }
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Piano keys");
    }
}
