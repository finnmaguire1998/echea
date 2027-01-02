//! The map: each recording as a block over the keys that it plays, the loud ones in the upper
//! row and the soft ones in the lower.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    look::{self, ring},
    tree::{
        Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget,
    },
};

use super::{
    KEYS_LEFT, KEYS_RIGHT,
    choosing::{Pick, step},
    keys::Range,
    warning,
};

const LABEL_LEFT: f32 = 16.0;
/// Each row, as parts of the map's height.
const LOUD_ROW: [f32; 2] = [0.05, 0.43];
const SOFT_ROW: [f32; 2] = [0.52, 0.43];
const PADDING: [f32; 2] = [4.0, 5.0];
/// How thick the line of a recording's loudness is.
const LEVEL: f32 = 1.5;

/// What a block shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: u64,
    pub note: String,
    pub low: u8,
    pub high: u8,
    /// Which part of those keys' width it takes, and of how many.
    pub share: (u8, u8),
    pub soft: bool,
    /// The note is not certain.
    pub ask: bool,
    /// How loud it is beside the others, from 0 to 1.
    pub level: f32,
    /// A note is playing it.
    pub lit: bool,
}

#[derive(Default)]
pub struct Map {
    range: Range,
    /// By key, as in the list.
    blocks: Vec<Block>,
    chosen: Option<u64>,
    picks: Vec<Pick>,
    names: Vec<TextLayout>,
    labels: Vec<TextLayout>,
}

impl Map {
    /// How high the line of this recording's block is, from 0 to 1.
    #[cfg(test)]
    pub fn level(&self, id: u64) -> Option<f32> {
        let block = self.blocks.iter().find(|block| block.id == id)?;
        Some(block.level)
    }

    pub fn show(&mut self, range: Range, blocks: Vec<Block>, chosen: Option<u64>) {
        let same_names = blocks.len() == self.blocks.len()
            && blocks
                .iter()
                .zip(&self.blocks)
                .all(|(a, b)| a.note == b.note && a.ask == b.ask);
        if !same_names {
            self.names.clear();
        }
        (self.range, self.blocks, self.chosen) = (range, blocks, chosen);
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn take_picks(&mut self) -> Vec<Pick> {
        std::mem::take(&mut self.picks)
    }

    /// The area of a block, where the map covers `whole`.
    pub fn block_rect(&self, whole: Rect, block: &Block) -> Rect {
        let keys = Rect::new(
            whole.x + KEYS_LEFT,
            whole.y,
            (whole.w - KEYS_LEFT - KEYS_RIGHT).max(0.0),
            whole.h,
        );
        let (left, right) = self.range.span(keys, block.low, block.high);
        let (turn, count) = block.share;
        let width = (right - left) / f32::from(count.max(1));
        let [top, height] = if block.soft { SOFT_ROW } else { LOUD_ROW };
        Rect::new(
            left + width * f32::from(turn) + 1.0,
            whole.y + whole.h * top,
            (width - 2.0).max(1.0),
            whole.h * height,
        )
    }

    fn block_at(&self, size: Size, point: [f32; 2]) -> Option<u64> {
        let area = size.area();
        let mut blocks = self.blocks.iter();
        let under = blocks.find(|block| self.block_rect(area, block).contains(point));
        under.map(|block| block.id)
    }
}

impl Widget for Map {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.labels.is_empty() {
            let labels = ["Loud", "Soft"];
            let labels = labels.map(|words| ctx.text.layout(words, look::SMALL_TEXT, None));
            self.labels = labels.into();
        }
        if self.names.len() != self.blocks.len() {
            let names = self.blocks.iter().map(|block| {
                let mark = if block.ask { " ?" } else { "" };
                let words = format!("{}{mark}", block.note);
                ctx.text.layout(&words, look::TINY_TEXT, None)
            });
            self.names = names.collect();
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                if let Some(id) = self.block_at(ctx.size(), point) {
                    ctx.request_focus();
                    self.picks.push(Pick::Play(id));
                }
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let ids: Vec<_> = self.blocks.iter().map(|block| block.id).collect();
                let Some(id) = step(&ids, self.chosen, key, Key::Left, Key::Right) else {
                    return Handled::No;
                };
                self.picks.push(Pick::Play(id));
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let whole = ctx.rect();
        for (words, [top, height]) in self.labels.iter().zip([LOUD_ROW, SOFT_ROW]) {
            let y = whole.y + whole.h * (top + height / 2.0) - words.height() / 2.0;
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [whole.x + LABEL_LEFT, y],
                color: theme.faint_text(),
            });
        }
        for (block, name) in self.blocks.iter().zip(&self.names) {
            let area = self.block_rect(whole, block);
            let place = if block.soft { 4 } else { 1 };
            let fill = if block.lit {
                theme.accent()
            } else if block.ask {
                theme.resting(warning(theme), 0.25)
            } else {
                theme.clip(place)
            };
            let chosen = Some(block.id) == self.chosen;
            scene.push(Primitive::Quad {
                rect: area,
                radius: look::NOTE_RADIUS,
                fill,
                border: if chosen { 1.5 } else { 0.0 },
                border_color: theme.chosen_note(),
            });
            scene.push_clip(area);
            let low = (area.h - LEVEL - 2.0).max(0.0);
            // Under the name, however loud it is.
            let room = (low - name.height() - PADDING[0]).max(0.0);
            let line = area.y + low - room * block.level.clamp(0.0, 1.0);
            scene.fill(
                Rect::new(area.x, line, area.w, LEVEL),
                0.0,
                theme.track(place),
            );
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [area.x + PADDING[1], area.y + PADDING[0]],
                color: if block.lit {
                    theme.on_accent()
                } else {
                    theme.text()
                },
            });
            scene.pop_clip();
            if chosen && ctx.shows_ring() {
                ring(scene, theme, area, look::NOTE_RADIUS);
            }
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        match self.block_at(at.size, at.point) {
            Some(_) => PointerShape::Hand,
            None => PointerShape::Usual,
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Map of recordings");
    }
}
