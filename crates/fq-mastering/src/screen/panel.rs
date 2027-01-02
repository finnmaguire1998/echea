//! The export button in the bar, and the small panel that it opens: the songs with a tick
//! for each, the kind of file, and what to look at first.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    look::{self, ring},
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

use super::widgets::{pressed_by_key, tick_box, words};

const BUTTON: Size = Size { w: 112.0, h: 28.0 };

/// Opens the panel, and while songs are written, cancels. Sends [`Action::Pressed`].
#[derive(Default)]
pub struct ExportButton {
    /// How far an export is, from 0 to 100, while one runs.
    pub percent: Option<u8>,
    /// There is nothing to export.
    pub faint: bool,
    shaped: Option<TextLayout>,
}

impl ExportButton {
    pub fn label(&self) -> String {
        match self.percent {
            Some(percent) => format!("Exporting {percent}%"),
            None => "Export…".into(),
        }
    }
}

impl Widget for ExportButton {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.faint {
            ctx.accept_focus();
        }
        self.shaped = Some(ctx.text.layout(&self.label(), look::TEXT, None));
        Size::new(BUTTON.w.min(max.w), BUTTON.h.min(max.h))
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
        let (fill, ink) = if self.faint {
            (theme.control(), theme.faint_text())
        } else if self.percent.is_some() {
            (theme.control(), theme.text())
        } else {
            (theme.accent(), theme.on_accent())
        };
        scene.fill(area, look::RADIUS, fill);
        if ctx.shows_ring() {
            ring(scene, theme, area, look::RADIUS);
        }
        if let Some(label) = &self.shaped {
            let x = area.x + (area.w - label.width()) / 2.0;
            words(scene, label, x, area.y, area.h, ink);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.label());
    }
}

const PANEL: f32 = 440.0;
const EDGE: f32 = 20.0;
const TITLE: f32 = 36.0;
const ROW: f32 = 26.0;
const NOTE: f32 = 18.0;
const FOOT: f32 = 52.0;
/// The most rows of songs that show at once.
const MOST_ROWS: usize = 12;
/// The most things to look at that are listed by name.
const MOST_NOTES: usize = 3;
const CANCEL: &str = "Cancel";
const CHOOSE: &str = "Choose a folder…";

/// A song in the panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: u64,
    pub name: String,
    pub ticked: bool,
}

/// Where the parts of the panel are, from the top left of the window.
#[derive(Clone, Copy)]
struct Places {
    panel: Rect,
    rows: Rect,
    cancel: Rect,
    choose: Rect,
}

impl Default for Places {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            panel: none,
            rows: none,
            cancel: none,
            choose: none,
        }
    }
}

struct Shaped {
    title: TextLayout,
    kind: TextLayout,
    rows: Vec<TextLayout>,
    notes: Vec<TextLayout>,
    cancel: TextLayout,
    choose: TextLayout,
}

/// The panel covers the window, so that nothing behind it can be pressed. It sends
/// [`Action::Pressed`] for "Choose a folder…", and [`Action::Closed`] for Cancel and Escape.
#[derive(Default)]
pub struct Panel {
    pub rows: Vec<Row>,
    /// What to look at before exporting, one sentence each.
    pub notes: Vec<String>,
    /// The row that the keyboard is on.
    cursor: usize,
    scrolled: usize,
    places: Places,
    shaped: Option<Shaped>,
}

impl Panel {
    pub fn open(&mut self, rows: Vec<Row>, notes: Vec<String>) {
        (self.rows, self.notes) = (rows, notes);
        (self.cursor, self.scrolled) = (0, 0);
        self.shaped = None;
    }

    fn visible(&self) -> usize {
        self.rows.len().min(MOST_ROWS)
    }

    fn can_choose(&self) -> bool {
        self.rows.iter().any(|row| row.ticked)
    }

    fn toggle(&mut self, row: usize) {
        if let Some(row) = self.rows.get_mut(row) {
            row.ticked = !row.ticked;
        }
    }

    fn follow_cursor(&mut self) {
        let visible = self.visible().max(1);
        self.scrolled = self.scrolled.min(self.cursor);
        self.scrolled = self.scrolled.max((self.cursor + 1).saturating_sub(visible));
    }

    #[cfg(test)]
    pub fn middle_of_row(&self, row: usize) -> [f32; 2] {
        let rows = self.places.rows;
        let y = rows.y + (row - self.scrolled) as f32 * ROW + ROW / 2.0;
        [rows.x + 10.0, y]
    }

    #[cfg(test)]
    pub fn buttons(&self) -> [Rect; 2] {
        [self.places.cancel, self.places.choose]
    }

    fn lines_of_notes(&self) -> Vec<String> {
        let mut notes: Vec<_> = self.notes.iter().take(MOST_NOTES).cloned().collect();
        if self.notes.len() > MOST_NOTES {
            notes.push(format!("And {} more.", self.notes.len() - MOST_NOTES));
        }
        notes
    }
}

impl Widget for Panel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let notes = self.lines_of_notes();
        let rows = self.visible() as f32 * ROW;
        let notes_tall = notes.len() as f32 * NOTE;
        let tall = TITLE + rows + NOTE + 8.0 + notes_tall + FOOT + EDGE;
        let panel = Rect::new(
            ((max.w - PANEL) / 2.0).round(),
            ((max.h - tall) / 2.0).round().max(0.0),
            PANEL,
            tall,
        );
        let inside = Rect::new(panel.x + EDGE, panel.y, panel.w - 2.0 * EDGE, panel.h);
        let mut text = |words: &str, style| ctx.text.layout(words, style, None);
        let shaped = Shaped {
            title: text("Export songs", look::STRONG_TEXT),
            kind: text(
                "WAV, 24-bit at 48 kHz, one file for each song.",
                look::SMALL_TEXT,
            ),
            rows: self
                .rows
                .iter()
                .map(|row| text(&row.name, look::TEXT))
                .collect(),
            notes: notes
                .iter()
                .map(|note| text(note, look::SMALL_TEXT))
                .collect(),
            cancel: text(CANCEL, look::TEXT),
            choose: text(CHOOSE, look::TEXT),
        };
        let y = panel.y + panel.h - FOOT;
        let wide = shaped.choose.width() + 28.0;
        let choose = Rect::new(inside.x + inside.w - wide, y + 8.0, wide, 28.0);
        let narrow = shaped.cancel.width() + 28.0;
        let cancel = Rect::new(choose.x - narrow - 10.0, y + 8.0, narrow, 28.0);
        self.places = Places {
            panel,
            rows: Rect::new(inside.x, panel.y + TITLE, inside.w, rows),
            cancel,
            choose,
        };
        self.shaped = Some(shaped);
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                let [x, y] = point;
                if self.places.cancel.contains(point) {
                    ctx.emit(Action::Closed);
                } else if self.places.choose.contains(point) {
                    if self.can_choose() {
                        ctx.emit(Action::Pressed);
                    }
                } else if self.places.rows.contains([x, y]) {
                    let row = self.scrolled + ((y - self.places.rows.y) / ROW) as usize;
                    self.cursor = row.min(self.rows.len().saturating_sub(1));
                    self.toggle(row);
                }
            }
            Event::Scroll { delta, .. } => {
                let most = self.rows.len().saturating_sub(self.visible());
                if delta[1] > 0.0 {
                    self.scrolled = (self.scrolled + 1).min(most);
                } else if delta[1] < 0.0 {
                    self.scrolled = self.scrolled.saturating_sub(1);
                }
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                match key {
                    Key::Escape => ctx.emit(Action::Closed),
                    Key::Enter if self.can_choose() => ctx.emit(Action::Pressed),
                    Key::Space => self.toggle(self.cursor),
                    Key::Up => self.cursor = self.cursor.saturating_sub(1),
                    Key::Down => {
                        self.cursor = (self.cursor + 1).min(self.rows.len().saturating_sub(1));
                    }
                    _ => return Handled::No,
                }
                self.follow_cursor();
            }
            // Nothing behind it may have these.
            Event::PointerMove { .. } | Event::PointerUp { .. } => {}
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let window = ctx.rect();
        let at = |rect: Rect| Rect::new(window.x + rect.x, window.y + rect.y, rect.w, rect.h);
        scene.fill(window, 0.0, theme.black_keys().with_opacity(0.6));
        let panel = at(self.places.panel);
        scene.fill(panel, look::RADIUS, theme.panel());
        let Some(shaped) = &self.shaped else { return };
        let x = panel.x + EDGE;
        words(scene, &shaped.title, x, panel.y, TITLE, theme.text());
        let rows = at(self.places.rows);
        scene.push_clip(rows);
        for (i, (row, name)) in self.rows.iter().zip(&shaped.rows).enumerate() {
            let Some(place) = i.checked_sub(self.scrolled) else {
                continue;
            };
            let y = rows.y + place as f32 * ROW;
            if y >= rows.y + rows.h {
                continue;
            }
            let square = Rect::new(rows.x + 2.0, y + 6.0, 14.0, 14.0);
            tick_box(scene, theme, square, row.ticked);
            if i == self.cursor && ctx.focused() {
                ring(scene, theme, square, 3.0);
            }
            words(scene, name, square.x + 24.0, y, ROW, theme.text());
        }
        scene.pop_clip();
        let mut y = rows.y + rows.h + 4.0;
        words(scene, &shaped.kind, x, y, NOTE, theme.faint_text());
        y += NOTE + 4.0;
        for note in &shaped.notes {
            words(scene, note, x, y, NOTE, theme.text());
            y += NOTE;
        }
        let buttons = [
            (
                &shaped.cancel,
                self.places.cancel,
                theme.control(),
                theme.text(),
            ),
            (
                &shaped.choose,
                self.places.choose,
                if self.can_choose() {
                    theme.accent()
                } else {
                    theme.control()
                },
                if self.can_choose() {
                    theme.on_accent()
                } else {
                    theme.faint_text()
                },
            ),
        ];
        for (label, place, fill, ink) in buttons {
            let place = at(place);
            scene.fill(place, look::RADIUS, fill);
            let x = place.x + (place.w - label.width()) / 2.0;
            words(scene, label, x, place.y, place.h, ink);
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Export songs");
    }
}
