//! The parts of the window that this app draws itself.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle};
use fq_ui::{
    accesskit,
    icon::Icon,
    look::{self, Theme, ring},
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

use crate::sound::Column;

/// Draws these words with their middle `height / 2` below `y`.
pub(super) fn words(
    scene: &mut Scene,
    layout: &TextLayout,
    x: f32,
    y: f32,
    height: f32,
    color: Color,
) {
    scene.push(Primitive::Text {
        layout: layout.clone(),
        origin: [x, y + (height - layout.height()) / 2.0],
        color,
    });
}

/// A dashed box.
fn dashed(area: Rect, color: Color, width: f32, scene: &mut Scene) {
    let (dash, gap) = (4.0, 3.0);
    let along = |length: f32| {
        let count = ((length + gap) / (dash + gap)).floor().max(0.0) as usize;
        (0..count).map(move |i| i as f32 * (dash + gap))
    };
    for offset in along(area.w) {
        for y in [area.y, area.y + area.h - width] {
            scene.fill(Rect::new(area.x + offset, y, dash, width), 0.0, color);
        }
    }
    for offset in along(area.h) {
        for x in [area.x, area.x + area.w - width] {
            scene.fill(Rect::new(x, area.y + offset, width, dash), 0.0, color);
        }
    }
}

pub(super) fn pressed_by_key(event: &Event) -> bool {
    matches!(
        event,
        Event::KeyDown { key: Key::Enter | Key::Space, modifiers, repeat: false }
            if !modifiers.command
    )
}

/// A box that is ticked or not, in this square of 14 by 14.
pub(super) fn tick_box(scene: &mut Scene, theme: Theme, square: Rect, on: bool) {
    if on {
        scene.fill(square, 3.0, theme.accent());
        let ink = theme.on_accent();
        let at = |x: f32, y: f32| [square.x + x, square.y + y];
        for (from, to) in [
            (at(3.0, 7.0), at(6.0, 10.0)),
            (at(6.0, 10.0), at(11.0, 4.0)),
        ] {
            scene.push(Primitive::Line {
                from,
                to,
                width: 1.6,
                color: ink,
            });
        }
    } else {
        scene.fill(square, 3.0, theme.control());
    }
}

const BOX: f32 = 14.0;
const BOX_GAP: f32 = 8.0;

/// A box that is ticked or not, with its name. Sends [`Action::Pressed`].
pub struct Check {
    label: &'static str,
    pub on: bool,
    shaped: Option<TextLayout>,
}

impl Check {
    pub fn new(label: &'static str, on: bool) -> Self {
        Self {
            label,
            on,
            shaped: None,
        }
    }
}

impl Widget for Check {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let label = self.label;
        let shaped = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(label, look::TEXT, None));
        let width = BOX + BOX_GAP + shaped.width() + 4.0;
        Size::new(width.min(max.w), look::CONTROL_HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                ctx.emit(Action::Pressed);
            }
            _ if pressed_by_key(event) => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let square = Rect::new(area.x + 2.0, area.y + (area.h - BOX) / 2.0, BOX, BOX);
        tick_box(scene, theme, square, self.on);
        if ctx.shows_ring() {
            ring(scene, theme, square, 3.0);
        }
        if let Some(label) = &self.shaped {
            let x = square.x + BOX + BOX_GAP;
            words(scene, label, x, area.y, area.h, theme.text());
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::CheckBox);
        node.set_label(self.label);
    }
}

const DOT: f32 = 10.0;

/// The dot that turns a card off or on. Sends [`Action::Pressed`].
pub struct Dot {
    about: &'static str,
    pub on: bool,
}

impl Dot {
    pub fn new(about: &'static str) -> Self {
        Self { about, on: true }
    }
}

impl Widget for Dot {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        Size::new(28.0_f32.min(max.w), look::CONTROL_HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                ctx.emit(Action::Pressed);
            }
            _ if pressed_by_key(event) => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let dot = Rect::new(
            area.x + (area.w - DOT) / 2.0,
            area.y + (area.h - DOT) / 2.0,
            DOT,
            DOT,
        );
        let fill = if self.on {
            theme.accent()
        } else {
            theme.control()
        };
        scene.fill(dot, DOT / 2.0, fill);
        if ctx.shows_ring() {
            ring(scene, theme, dot, DOT / 2.0);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::CheckBox);
        node.set_label(self.about);
    }
}

const PLAY: Size = Size { w: 32.0, h: 28.0 };

/// The button that plays and stops. Sends [`Action::Pressed`].
#[derive(Default)]
pub struct PlayButton {
    pub playing: bool,
    /// There is nothing to play.
    pub faint: bool,
}

impl Widget for PlayButton {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.faint {
            ctx.accept_focus();
        }
        Size::new(PLAY.w.min(max.w), PLAY.h.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            _ if self.faint => return Handled::No,
            Event::PointerDown { .. } => {
                ctx.request_focus();
                ctx.emit(Action::Pressed);
            }
            _ if pressed_by_key(event) => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let fill = if ctx.hovered() && !self.faint {
            theme.control_hovered()
        } else {
            theme.control()
        };
        scene.fill(area, look::RADIUS, fill);
        if ctx.shows_ring() {
            ring(scene, theme, area, look::RADIUS);
        }
        let icon = if self.playing { Icon::Stop } else { Icon::Play };
        let color = if self.faint {
            theme.faint_text()
        } else {
            theme.text()
        };
        icon.paint(scene, [area.x + area.w / 2.0, area.y + area.h / 2.0], color);
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(if self.playing { "Stop" } else { "Play" });
    }
}

const HEADER: f32 = 40.0;
const ROW: f32 = 48.0;
const SIDE: f32 = 8.0;
const FOOTER: f32 = 56.0;
/// How far the pointer moves before a press becomes a drag.
const DRAG: f32 = 5.0;

/// What a row of the list shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: u64,
    pub name: String,
    pub from: String,
    /// The finished loudness, or a sign that it is not known.
    pub loudness: String,
}

/// What someone did in the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pick {
    Choose(u64),
    /// Put this song at this place, from 0.
    Move(u64, usize),
    /// Open the menu of this song, at this place in the list.
    Menu(u64, [f32; 2]),
}

struct Shaped {
    number: TextLayout,
    name: TextLayout,
    from: TextLayout,
    loudness: TextLayout,
}

/// The songs of the release, in order.
#[derive(Default)]
pub struct List {
    lines: Vec<Line>,
    chosen: Option<u64>,
    scrolled: f32,
    /// How tall the rows' area is.
    room: f32,
    picks: Vec<Pick>,
    /// The song that is pressed, where, and the place that it is dragged to.
    held: Option<(u64, f32, Option<usize>)>,
    /// Files are held over the window.
    pub over: bool,
    shaped: Vec<Shaped>,
    title: Option<[TextLayout; 3]>,
}

impl List {
    #[cfg(test)]
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub fn show(&mut self, lines: Vec<Line>, chosen: Option<u64>) {
        if lines != self.lines {
            self.lines = lines;
            self.shaped.clear();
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
        if self.room < ROW {
            return;
        }
        let top = at as f32 * ROW;
        self.scrolled = self.scrolled.min(top).max(top + ROW - self.room);
        self.scrolled = self.scrolled.clamp(0.0, self.most_scrolled());
    }

    fn row_at(&self, y: f32) -> Option<usize> {
        if !(HEADER..HEADER + self.room).contains(&y) {
            return None;
        }
        let row = ((y - HEADER + self.scrolled) / ROW) as usize;
        (row < self.lines.len()).then_some(row)
    }

    /// The place that a song dragged to this height goes to.
    fn place_at(&self, y: f32) -> usize {
        let row = ((y - HEADER + self.scrolled) / ROW).floor().max(0.0) as usize;
        row.min(self.lines.len().saturating_sub(1))
    }

    /// Where the row of this song is, from the top of the list.
    #[cfg(test)]
    pub fn middle_of(&self, place: usize) -> f32 {
        HEADER + place as f32 * ROW + ROW / 2.0 - self.scrolled
    }
}

impl Widget for List {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        self.room = (max.h - HEADER - FOOTER).max(0.0);
        self.scrolled = self.scrolled.clamp(0.0, self.most_scrolled());
        let mut text = |words: &str, style| ctx.text.layout(words, style, None);
        if self.title.is_none() {
            self.title = Some([
                text("Songs", look::TEXT),
                text("LUFS", look::SMALL_TEXT),
                text("Drop more songs here", look::SMALL_TEXT),
            ]);
        }
        if self.shaped.len() != self.lines.len() {
            self.shaped = self
                .lines
                .iter()
                .enumerate()
                .map(|(i, line)| Shaped {
                    number: text(&(i + 1).to_string(), look::SMALL_TEXT),
                    name: text(&line.name, look::TEXT),
                    from: text(&line.from, look::SMALL_TEXT),
                    loudness: text(&line.loudness, look::TEXT),
                })
                .collect();
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                let Some(row) = self.row_at(point[1]) else {
                    return Handled::No;
                };
                ctx.request_focus();
                let id = self.lines[row].id;
                self.held = Some((id, point[1], None));
                self.picks.push(Pick::Choose(id));
            }
            Event::SecondaryDown { point, .. } => {
                let Some(row) = self.row_at(point[1]) else {
                    return Handled::No;
                };
                ctx.request_focus();
                let id = self.lines[row].id;
                self.picks.push(Pick::Choose(id));
                self.picks.push(Pick::Menu(id, point));
            }
            Event::PointerMove { point } => {
                let Some((id, from, to)) = self.held else {
                    return Handled::No;
                };
                if to.is_none() && (point[1] - from).abs() < DRAG {
                    return Handled::Yes;
                }
                self.held = Some((id, from, Some(self.place_at(point[1]))));
            }
            Event::PointerUp { .. } => {
                if let Some((id, _, Some(place))) = self.held.take() {
                    self.picks.push(Pick::Move(id, place));
                }
            }
            Event::PointerCancel => self.held = None,
            Event::Scroll { delta, .. } => {
                let before = self.scrolled;
                self.scrolled = (self.scrolled + delta[1]).clamp(0.0, self.most_scrolled());
                if before == self.scrolled {
                    return Handled::No;
                }
            }
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat: false,
            } if !modifiers.command => {
                let now = self.lines.iter().position(|l| Some(l.id) == self.chosen);
                let Some(now) = now else {
                    return Handled::No;
                };
                let below = HEADER + (now + 1) as f32 * ROW - self.scrolled;
                self.picks
                    .push(Pick::Menu(self.lines[now].id, [SIDE + 34.0, below]));
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command && !modifiers.word => {
                let now = self.lines.iter().position(|l| Some(l.id) == self.chosen);
                let next = match (key, now) {
                    (Key::Up, Some(now)) => now.saturating_sub(1),
                    (Key::Down, Some(now)) => now + 1,
                    _ => return Handled::No,
                };
                let Some(line) = self.lines.get(next) else {
                    return Handled::No;
                };
                self.picks.push(Pick::Choose(line.id));
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let right = area.x + area.w - SIDE - 12.0;
        if let Some([title, unit, _]) = &self.title {
            words(
                scene,
                title,
                area.x + SIDE + 12.0,
                area.y,
                HEADER,
                theme.text(),
            );
            words(
                scene,
                unit,
                right - unit.width(),
                area.y,
                HEADER,
                theme.faint_text(),
            );
        }
        let rows = Rect::new(area.x, area.y + HEADER, area.w, self.room);
        scene.push_clip(rows);
        for (i, (line, shaped)) in self.lines.iter().zip(&self.shaped).enumerate() {
            let y = rows.y + i as f32 * ROW - self.scrolled;
            if y + ROW < rows.y || y > rows.y + rows.h {
                continue;
            }
            let row = Rect::new(area.x + SIDE, y, area.w - 2.0 * SIDE, ROW - 2.0);
            if Some(line.id) == self.chosen {
                scene.fill(row, look::RADIUS, theme.chosen_row());
                if ctx.shows_ring() {
                    ring(scene, theme, row, look::RADIUS);
                }
            }
            let faint = theme.faint_text();
            words(scene, &shaped.number, row.x + 10.0, row.y, 26.0, faint);
            let x = row.x + 34.0;
            let loudness = right - shaped.loudness.width();
            words(scene, &shaped.loudness, loudness, row.y, 26.0, faint);
            scene.push_clip(Rect::new(x, row.y, (loudness - 8.0 - x).max(0.0), row.h));
            words(scene, &shaped.name, x, row.y, 26.0, theme.text());
            scene.pop_clip();
            scene.push_clip(Rect::new(x, row.y, (right - x).max(0.0), row.h));
            words(scene, &shaped.from, x, row.y + 22.0, 18.0, faint);
            scene.pop_clip();
        }
        if let Some((_, _, Some(place))) = self.held {
            let from = self.lines.iter().position(|l| Some(l.id) == self.chosen);
            // Below the row that is there, if the song comes from above it.
            let after = usize::from(from.is_some_and(|from| from < place));
            let y = rows.y + (place + after) as f32 * ROW - self.scrolled - 2.0;
            scene.fill(
                Rect::new(area.x + SIDE, y, area.w - 2.0 * SIDE, 2.0),
                1.0,
                theme.accent(),
            );
        }
        scene.pop_clip();
        let drop = Rect::new(
            area.x + 10.0,
            area.y + area.h - FOOTER + 8.0,
            area.w - 20.0,
            FOOTER - 18.0,
        );
        let (color, width) = if self.over {
            (theme.accent(), 2.0)
        } else {
            (theme.field_edge(), 1.0)
        };
        dashed(drop, color, width, scene);
        if let Some([_, _, hint]) = &self.title {
            let x = drop.x + (drop.w - hint.width()) / 2.0;
            words(scene, hint, x, drop.y, drop.h, theme.faint_text());
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if matches!(self.held, Some((_, _, Some(_)))) {
            PointerShape::Grabbing
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Songs");
    }
}

/// Between the sides of the picture and the song's start and end.
pub const PICTURE_INSET: f32 = 20.0;
const BAR_STEP: f32 = 3.0;
const BAR: f32 = 2.0;
/// The limiter must turn the sound down by this much, in dB, to be marked.
const HELD: f32 = 0.5;

/// The song, before and after, and where the playing has got to.
#[derive(Default)]
pub struct Picture {
    pub original: Vec<Column>,
    pub finished: Vec<Column>,
    pub held: Vec<f32>,
    /// From 0 to 1.
    pub at: Option<f32>,
    /// Where it was clicked, from 0 to 1.
    clicked: Option<f32>,
    width: f32,
}

impl Picture {
    pub fn take_click(&mut self) -> Option<f32> {
        self.clicked.take()
    }
}

/// The part of a picture that one bar covers.
fn part<T>(all: &[T], bar: usize, bars: usize) -> &[T] {
    let from = bar * all.len() / bars;
    let to = ((bar + 1) * all.len() / bars).max(from + 1).min(all.len());
    all.get(from..to).unwrap_or_default()
}

impl Widget for Picture {
    fn layout(&mut self, _: &mut LayoutCtx, max: Size) -> Size {
        self.width = max.w;
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let Event::PointerDown { point, .. } = *event else {
            return Handled::No;
        };
        let inside = (self.width - 2.0 * PICTURE_INSET).max(1.0);
        self.clicked = Some(((point[0] - PICTURE_INSET) / inside).clamp(0.0, 1.0));
        ctx.emit(Action::Pressed);
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        scene.fill(area, 0.0, theme.black_keys());
        let inside = (area.w - 2.0 * PICTURE_INSET).max(0.0);
        let left = area.x + PICTURE_INSET;
        let middle = area.y + area.h / 2.0;
        let reach = (area.h / 2.0 - 16.0).max(0.0);
        let bars = (inside / BAR_STEP) as usize;
        let soft = theme.accent().with_opacity(0.55);
        let light = theme.accent().mix(theme.text(), 0.5);
        for (columns, color) in [(&self.finished, soft), (&self.original, light)] {
            if columns.is_empty() {
                continue;
            }
            for bar in 0..bars {
                let (low, high) = part(columns, bar, bars)
                    .iter()
                    .fold((0.0_f32, 0.0_f32), |(low, high), c| {
                        (low.min(c.low), high.max(c.high))
                    });
                let top = middle - high.min(1.0) * reach;
                let bottom = middle - low.max(-1.0) * reach;
                let x = left + bar as f32 * BAR_STEP;
                scene.fill(Rect::new(x, top, BAR, (bottom - top).max(1.0)), 0.0, color);
            }
        }
        for bar in 0..bars {
            if part(&self.held, bar, bars).iter().any(|db| *db > HELD) {
                let x = left + bar as f32 * BAR_STEP;
                scene.fill(
                    Rect::new(x, area.y + 5.0, BAR_STEP, 3.0),
                    0.0,
                    warning(theme),
                );
            }
        }
        if let Some(at) = self.at {
            let x = left + at.clamp(0.0, 1.0) * inside;
            scene.fill(
                Rect::new(x - 1.0, area.y, 2.0, area.h),
                0.0,
                theme.playhead(),
            );
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Image);
        node.set_label("The song");
    }
}

/// Amber, which marks what may be wrong.
pub fn warning(theme: Theme) -> Color {
    theme.track(3)
}

const HEADING: &str = "Drop your songs here";
const HEADING_TEXT: TextStyle = TextStyle {
    size: 17.0,
    weight: 500.0,
};
const EXPLANATION: [&str; 2] = [
    "Or choose “Finish this song” in Echea. Your songs and files",
    "are never changed.",
];
const DROP: Size = Size { w: 480.0, h: 156.0 };

/// The box with the words about what to do, while there is no song.
#[derive(Default)]
pub struct DropBox {
    /// Files are held over the window.
    pub over: bool,
    shaped: Option<[TextLayout; 3]>,
}

impl Widget for DropBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.shaped.is_none() {
            let mut text = |words: &str, style| ctx.text.layout(words, style, None);
            self.shaped = Some([
                text(HEADING, HEADING_TEXT),
                text(EXPLANATION[0], look::TEXT),
                text(EXPLANATION[1], look::TEXT),
            ]);
        }
        Size::new(DROP.w.min(max.w), DROP.h.min(max.h))
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let (edge, width) = if self.over {
            (theme.accent(), 2.0)
        } else {
            (theme.field_edge(), 1.0)
        };
        dashed(area, edge, width, scene);
        let Some(shaped) = &self.shaped else { return };
        let mut y = area.y + 44.0;
        for (i, line) in shaped.iter().enumerate() {
            let x = area.x + (area.w - line.width()) / 2.0;
            let color = if i == 0 {
                theme.text()
            } else {
                theme.faint_text()
            };
            words(scene, line, x, y, line.height(), color);
            y += line.height() + if i == 0 { 8.0 } else { 0.0 };
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_label(HEADING);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_list_says_what_to_do_in_the_agreed_words() {
        assert_eq!(
            format!("{HEADING}. {} {}", EXPLANATION[0], EXPLANATION[1]),
            "Drop your songs here. Or choose “Finish this song” in Echea. \
             Your songs and files are never changed."
        );
    }
}
