//! A picture of the chosen recording, and what is known about it beside it.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    tree::{LayoutCtx, PaintCtx, Size, Widget},
};

const PADDING: [f32; 2] = [16.0, 12.0];
const FACTS_WIDTH: f32 = 330.0;
const LABEL_WIDTH: f32 = 82.0;
const FACT_HEIGHT: f32 = 26.0;
/// One bar of the picture for each of these points across.
const BAR: f32 = 2.0;
const LABELS: [&str; 4] = ["Note", "Played", "Tuning", "Loudness"];

/// What is shown of one recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub file: String,
    /// In the order of [`LABELS`].
    pub values: [String; 4],
    pub length: String,
    pub picture: Vec<f32>,
}

#[derive(Default)]
pub struct Detail {
    facts: Facts,
    labels: Vec<TextLayout>,
    /// The values, the file's name and the length.
    words: Vec<TextLayout>,
}

impl Detail {
    pub fn show(&mut self, facts: Facts) {
        if facts != self.facts {
            self.facts = facts;
            self.words.clear();
        }
    }

    #[cfg(test)]
    pub fn facts(&self) -> &Facts {
        &self.facts
    }
}

impl Widget for Detail {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.labels.is_empty() {
            let labels = LABELS.map(|words| ctx.text.layout(words, look::TEXT, None));
            self.labels = labels.into();
        }
        if self.words.is_empty() {
            let facts = &self.facts;
            let words = facts.values.iter().chain([&facts.file, &facts.length]);
            let words = words.map(|words| ctx.text.layout(words, look::SMALL_TEXT, None));
            self.words = words.collect();
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        scene.fill(area, 0.0, theme.window());
        scene.fill(
            Rect::new(area.x, area.y, area.w, 1.0),
            0.0,
            theme.field_edge(),
        );
        let [side, top] = PADDING;
        let split = area.x + (area.w - FACTS_WIDTH).max(0.0);
        scene.fill(
            Rect::new(split, area.y, 1.0, area.h),
            0.0,
            theme.field_edge(),
        );
        let text = |scene: &mut Scene, words: Option<&TextLayout>, x: f32, y: f32, color| {
            if let Some(words) = words {
                scene.push(Primitive::Text {
                    layout: words.clone(),
                    origin: [x, y],
                    color,
                });
            }
        };
        let picture = Rect::new(
            area.x + side,
            area.y + top,
            (split - area.x - 2.0 * side).max(0.0),
            (area.h - 2.0 * top - 24.0).max(0.0),
        );
        scene.fill(picture, look::RADIUS, theme.panel());
        let parts = self.facts.picture.len();
        let bars = (picture.w / BAR) as usize;
        if parts > 0 {
            for bar in 0..bars {
                let range = bar * parts / bars..((bar + 1) * parts).div_ceil(bars).min(parts);
                let levels = self.facts.picture.get(range).unwrap_or_default();
                let level = levels.iter().copied().fold(0.0, f32::max);
                let height = (level * (picture.h - 24.0)).max(1.0);
                let x = picture.x + bar as f32 * BAR;
                let y = picture.y + (picture.h - height) / 2.0;
                scene.fill(
                    Rect::new(x, y, BAR - 1.0, height),
                    0.0,
                    theme.track(if self.facts.values[1] == "Soft" { 4 } else { 1 }),
                );
            }
        }
        let below = picture.y + picture.h + 8.0;
        let [values @ .., file, length] = &self.words[..] else {
            return;
        };
        scene.push_clip(Rect::new(
            picture.x,
            below,
            (picture.w - length.width() - 12.0).max(0.0),
            24.0,
        ));
        text(scene, Some(file), picture.x, below, theme.faint_text());
        scene.pop_clip();
        let x = picture.x + picture.w - length.width();
        text(scene, Some(length), x, below, theme.faint_text());
        for (i, (label, value)) in self.labels.iter().zip(values).enumerate() {
            let y = area.y + top + i as f32 * FACT_HEIGHT;
            text(scene, Some(label), split + side, y, theme.faint_text());
            text(
                scene,
                Some(value),
                split + side + LABEL_WIDTH,
                y + 1.0,
                theme.text(),
            );
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        let values = LABELS.iter().zip(&self.facts.values);
        let values: Vec<_> = values
            .map(|(label, value)| format!("{label} {value}"))
            .collect();
        node.set_label(format!("{}. {}", self.facts.file, values.join(", ")));
    }
}
