//! The list of recordings at the left, each with its note and whether it is soft or loud.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    look::{self, ring},
    tree::{Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Widget},
};

use super::{
    choosing::{Pick, step},
    warning,
};

const HEADER: f32 = 40.0;
const ROW: f32 = 30.0;
const SIDE: f32 = 8.0;
/// From the left of the list to the words.
const INSET: f32 = 20.0;
/// Between the note and "Soft" or "Loud".
const NOTE_WIDTH: f32 = 38.0;
const DOT: f32 = 6.0;
const FOOTER: f32 = 60.0;

/// What a row shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: u64,
    pub note: String,
    pub soft: bool,
    /// The note is not certain.
    pub ask: bool,
}

#[derive(Default)]
pub struct List {
    lines: Vec<Line>,
    chosen: Option<u64>,
    /// How far down it is scrolled.
    scrolled: f32,
    /// How tall the rows' area is.
    room: f32,
    picks: Vec<Pick>,
    /// Files are held over the window.
    pub over: bool,
    words: Vec<(TextLayout, TextLayout)>,
    title: Option<TextLayout>,
    count: Option<TextLayout>,
    footer: Option<TextLayout>,
}

impl List {
    pub fn show(&mut self, lines: Vec<Line>, chosen: Option<u64>) {
        if lines != self.lines {
            self.lines = lines;
            self.words.clear();
            self.count = None;
        }
        if chosen != self.chosen {
            self.chosen = chosen;
            self.bring_into_view();
        }
    }

    pub fn take_picks(&mut self) -> Vec<Pick> {
        std::mem::take(&mut self.picks)
    }

    fn most_scrolled(&self) -> f32 {
        (self.lines.len() as f32 * ROW - self.room).max(0.0)
    }

    fn bring_into_view(&mut self) {
        let Some(at) = self.lines.iter().position(|l| Some(l.id) == self.chosen) else {
            return;
        };
        // Before the first layout there is nothing to scroll.
        if self.room < ROW {
            return;
        }
        let top = at as f32 * ROW;
        self.scrolled = self.scrolled.min(top).max(top + ROW - self.room);
        self.scrolled = self.scrolled.clamp(0.0, self.most_scrolled());
    }

    /// The row at this height, measured from the top of the list.
    fn row_at(&self, y: f32) -> Option<&Line> {
        if !(HEADER..HEADER + self.room).contains(&y) {
            return None;
        }
        self.lines
            .get(((y - HEADER + self.scrolled) / ROW) as usize)
    }
}

impl Widget for List {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        self.room = (max.h - HEADER - FOOTER).max(0.0);
        self.scrolled = self.scrolled.clamp(0.0, self.most_scrolled());
        let mut text = |words: &str, style| ctx.text.layout(words, style, None);
        if self.title.is_none() {
            self.title = Some(text("Recordings", look::TEXT));
            self.footer = Some(text("Drop more recordings here", look::SMALL_TEXT));
        }
        if self.count.is_none() {
            self.count = Some(text(&self.lines.len().to_string(), look::TEXT));
        }
        if self.words.len() != self.lines.len() {
            self.words = self
                .lines
                .iter()
                .map(|line| {
                    let strength = if line.soft { "Soft" } else { "Loud" };
                    (
                        text(&line.note, look::TEXT),
                        text(strength, look::SMALL_TEXT),
                    )
                })
                .collect();
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                if let Some(id) = self.row_at(point[1]).map(|line| line.id) {
                    ctx.request_focus();
                    self.picks.push(Pick::Play(id));
                }
            }
            Event::Scroll { delta, .. } => {
                let before = self.scrolled;
                self.scrolled = (self.scrolled + delta[1]).clamp(0.0, self.most_scrolled());
                if before == self.scrolled {
                    return Handled::No;
                }
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let ids: Vec<_> = self.lines.iter().map(|line| line.id).collect();
                let Some(id) = step(&ids, self.chosen, key, Key::Up, Key::Down) else {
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
        let area = ctx.rect();
        scene.fill(area, 0.0, theme.window());
        let edge = Rect::new(area.x + area.w - 1.0, area.y, 1.0, area.h);
        scene.fill(edge, 0.0, theme.field_edge());
        let mut text = |words: &TextLayout, x: f32, y: f32, height: f32, color| {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [x, y + (height - words.height()) / 2.0],
                color,
            });
        };
        if let (Some(title), Some(count)) = (&self.title, &self.count) {
            text(title, area.x + INSET, area.y, HEADER, theme.text());
            let x = area.x + area.w - SIDE - 4.0 - count.width();
            text(count, x, area.y, HEADER, theme.faint_text());
        }
        let rows = Rect::new(area.x, area.y + HEADER, area.w, self.room);
        scene.push_clip(rows);
        for (i, (line, (note, strength))) in self.lines.iter().zip(&self.words).enumerate() {
            let y = rows.y + i as f32 * ROW - self.scrolled;
            if y + ROW < rows.y || y > rows.y + rows.h {
                continue;
            }
            let row = Rect::new(area.x + SIDE, y, area.w - 2.0 * SIDE, ROW - 2.0);
            if Some(line.id) == self.chosen {
                scene.fill(row, look::RADIUS, theme.chosen_row());
                if ctx.shows_ring() {
                    let inner = Rect::new(row.x + 4.0, row.y + 4.0, row.w - 8.0, row.h - 8.0);
                    ring(scene, theme, inner, look::NOTE_RADIUS);
                }
            }
            let mut text = |words: &TextLayout, x: f32, color| {
                scene.push(Primitive::Text {
                    layout: words.clone(),
                    origin: [x, row.y + (row.h - words.height()) / 2.0],
                    color,
                });
            };
            text(note, area.x + INSET, theme.text());
            text(strength, area.x + INSET + NOTE_WIDTH, theme.faint_text());
            if line.ask {
                let x = row.x + row.w - 12.0 - DOT;
                let dot = Rect::new(x, row.y + (row.h - DOT) / 2.0, DOT, DOT);
                scene.fill(dot, DOT / 2.0, warning(theme));
            }
        }
        scene.pop_clip();
        let drop = Rect::new(
            area.x + 12.0,
            area.y + area.h - FOOTER + 8.0,
            area.w - 24.0,
            FOOTER - 20.0,
        );
        let (color, width) = if self.over {
            (theme.accent(), 2.0)
        } else {
            (theme.field_edge(), 1.0)
        };
        super::dashed(drop, color, width, scene);
        if let Some(words) = &self.footer {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [
                    drop.x + (drop.w - words.width()) / 2.0,
                    drop.y + (drop.h - words.height()) / 2.0,
                ],
                color: theme.faint_text(),
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Recordings");
    }
}
