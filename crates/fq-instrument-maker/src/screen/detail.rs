//! The chosen recording: a picture of it whose edges cut silence off, and beside it what is
//! known about it. The controls that change it are widgets of their own, which the screen
//! places over [`Detail`].

use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    look::{self, ring},
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

const PADDING: [f32; 2] = [16.0, 12.0];
pub const FACTS_WIDTH: f32 = 330.0;
const LABEL_WIDTH: f32 = 72.0;
const ROW: f32 = 34.0;
/// Room for a value to the right of a slider.
const VALUE_WIDTH: f32 = 68.0;
const STEP_WIDTH: f32 = 30.0;
/// Room for the note's name between its buttons.
const NAME_WIDTH: f32 = 38.0;
/// Room under the picture for the name and length of the file.
const CAPTION: f32 = 24.0;
/// One bar of the picture for each of these points across.
const BAR: f32 = 2.0;
/// How near a press must be to an edge's handle, in points.
const REACH: f32 = 10.0;
const LABELS: [&str; 4] = ["Note", "Played", "Tuning", "Loudness"];

/// What is shown of one recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub file: String,
    /// In the order of [`LABELS`].
    pub values: [String; 4],
    /// The note's name alone.
    pub note: String,
    /// The note is not certain.
    pub ask: bool,
    pub soft: bool,
    /// How far the tuning and the loudness have been moved.
    pub tuning: f32,
    pub gain_db: f32,
    pub length: String,
    pub picture: Vec<f32>,
    /// Where the part that plays begins and ends, as parts of the whole.
    pub edges: [f32; 2],
}

/// Where the controls go, measured from the top left of an area of this size.
#[derive(Debug)]
pub struct Places {
    pub wave: Rect,
    pub down: Rect,
    pub up: Rect,
    pub yes: Rect,
    pub soft: Rect,
    pub loud: Rect,
    pub tuning: Rect,
    pub loudness: Rect,
}

pub fn places(size: Size) -> Places {
    let [side, top] = PADDING;
    let split = (size.w - FACTS_WIDTH).max(0.0);
    let x = split + side + LABEL_WIDTH;
    let control = |x: f32, row: f32, w: f32| {
        Rect::new(
            x,
            top + row * ROW + (ROW - look::CONTROL_HEIGHT) / 2.0,
            w,
            look::CONTROL_HEIGHT,
        )
    };
    let up = x + STEP_WIDTH + NAME_WIDTH;
    let slider = (size.w - side - VALUE_WIDTH - x).max(0.0);
    Places {
        wave: Rect::new(
            side,
            top,
            (split - 2.0 * side).max(0.0),
            (size.h - 2.0 * top - CAPTION).max(0.0),
        ),
        down: control(x, 0.0, STEP_WIDTH),
        up: control(up, 0.0, STEP_WIDTH),
        yes: control(up + STEP_WIDTH + 8.0, 0.0, 104.0),
        soft: control(x, 1.0, 56.0),
        loud: control(x + 58.0, 1.0, 56.0),
        tuning: control(x, 2.0, slider),
        loudness: control(x, 3.0, slider),
    }
}

/// The words of the panel, and its background.
#[derive(Default)]
pub struct Detail {
    facts: Facts,
    labels: Vec<TextLayout>,
    /// The note, the tuning, the loudness, the file's name and the length.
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
            let [_, _, tuning, loudness] = &facts.values;
            let words = [&facts.note, tuning, loudness, &facts.file, &facts.length];
            let words = words.map(|words| ctx.text.layout(words, look::SMALL_TEXT, None));
            self.words = words.into();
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
        let split = area.x + (area.w - FACTS_WIDTH).max(0.0);
        scene.fill(
            Rect::new(split, area.y, 1.0, area.h),
            0.0,
            theme.field_edge(),
        );
        let [note, tuning, loudness, file, length] = &self.words[..] else {
            return;
        };
        let text = |scene: &mut Scene, words: &TextLayout, x: f32, y: f32, color| {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [x, y],
                color,
            });
        };
        let at = places(Size::new(area.w, area.h));
        let middle =
            |rect: Rect, words: &TextLayout| area.y + rect.y + (rect.h - words.height()) / 2.0;
        for (label, rect) in self
            .labels
            .iter()
            .zip([at.down, at.soft, at.tuning, at.loudness])
        {
            let x = split + PADDING[0];
            text(scene, label, x, middle(rect, label), theme.faint_text());
        }
        let between = area.x + at.down.x + STEP_WIDTH + (NAME_WIDTH - note.width()) / 2.0;
        text(scene, note, between, middle(at.down, note), theme.text());
        let right = area.x + area.w - PADDING[0];
        for (value, rect) in [(tuning, at.tuning), (loudness, at.loudness)] {
            let x = right - value.width();
            text(scene, value, x, middle(rect, value), theme.faint_text());
        }
        let below = area.y + at.wave.y + at.wave.h + 8.0;
        let (left, width) = (area.x + at.wave.x, at.wave.w);
        scene.push_clip(Rect::new(
            left,
            below,
            (width - length.width() - 12.0).max(0.0),
            CAPTION,
        ));
        text(scene, file, left, below, theme.faint_text());
        scene.pop_clip();
        let x = left + width - length.width();
        text(scene, length, x, below, theme.faint_text());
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

/// The picture of the recording. Dragging an edge says where it was let go, with
/// [`Action::PointMoved`]: 0 for the start and 1 for the end, and the part of the whole. The
/// arrow keys move the start, and the end with Shift, with [`Action::PointStepped`].
#[derive(Default)]
pub struct Wave {
    picture: Vec<f32>,
    edges: [f32; 2],
    soft: bool,
    /// The edge being dragged, and where it is now.
    held: Option<(usize, f32)>,
}

impl Wave {
    pub fn show(&mut self, facts: &Facts) {
        if self.picture != facts.picture {
            // Another recording: a drag of the last one means nothing now.
            self.held = None;
            self.picture.clone_from(&facts.picture);
        }
        (self.edges, self.soft) = (facts.edges, facts.soft);
    }

    /// The edges as they are drawn.
    fn shown(&self) -> [f32; 2] {
        let mut edges = self.edges;
        if let Some((edge, place)) = self.held {
            edges[edge] = place;
        }
        edges
    }

    fn place(&self, edge: usize, x: f32, width: f32) -> f32 {
        let place = (x / width.max(1.0)).clamp(0.0, 1.0);
        match edge {
            0 => place.min(self.edges[1]),
            _ => place.max(self.edges[0]),
        }
    }
}

impl Widget for Wave {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let width = ctx.size().w;
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                let far = |edge: usize| (point[0] - self.edges[edge] * width).abs();
                let edge = usize::from(far(1) < far(0));
                if far(edge) <= REACH {
                    self.held = Some((edge, self.edges[edge]));
                }
            }
            Event::PointerMove { point } if self.held.is_some() => {
                let edge = self.held.map_or(0, |held| held.0);
                self.held = Some((edge, self.place(edge, point[0], width)));
            }
            Event::PointerUp { .. } if self.held.is_some() => {
                if let Some((edge, place)) = self.held.take()
                    && place != self.edges[edge]
                {
                    ctx.emit(Action::PointMoved(edge, [place, 0.0]));
                }
            }
            Event::PointerCancel => self.held = None,
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let step = match key {
                    Key::Left => -1,
                    Key::Right => 1,
                    _ => return Handled::No,
                };
                let edge = usize::from(modifiers.shift);
                ctx.emit(Action::PointStepped(edge, [step, 0]));
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        scene.fill(area, look::RADIUS, theme.panel());
        let [start, end] = self.shown().map(|edge| area.x + edge * area.w);
        let parts = self.picture.len();
        let bars = (area.w / BAR) as usize;
        if parts > 0 {
            let lit = theme.track(if self.soft { 4 } else { 1 });
            for bar in 0..bars {
                let range = bar * parts / bars..((bar + 1) * parts).div_ceil(bars).min(parts);
                let levels = self.picture.get(range).unwrap_or_default();
                let level = levels.iter().copied().fold(0.0, f32::max);
                let height = (level * (area.h - 24.0)).max(1.0);
                let x = area.x + bar as f32 * BAR;
                let y = area.y + (area.h - height) / 2.0;
                let color = if (start..=end).contains(&x) {
                    lit
                } else {
                    theme.field_edge()
                };
                scene.fill(Rect::new(x, y, BAR - 1.0, height), 0.0, color);
            }
        }
        for edge in [start, end] {
            let x = edge.clamp(area.x, area.x + area.w - 2.0);
            scene.fill(Rect::new(x, area.y, 2.0, area.h), 0.0, theme.text());
            let grip = (x - 3.0).clamp(area.x, area.x + area.w - 8.0);
            let middle = area.y + area.h / 2.0 - 9.0;
            scene.fill(Rect::new(grip, middle, 8.0, 18.0), 2.0, theme.text());
        }
        if ctx.shows_ring() {
            ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Sideways
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label("Where the recording starts and ends");
    }
}
