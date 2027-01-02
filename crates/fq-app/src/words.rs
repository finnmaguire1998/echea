//! The widgets of the words: the panel where they are typed, and the large view that follows
//! the song.

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_ui::{
    SLIDE, accesskit, look,
    tree::{Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Widget},
};

/// Around the panel, and between its two halves.
const EDGE: f32 = 8.0;
/// How much of the panel the typing has.
const TYPING: f32 = 0.55;
/// The top of the large view, where its button and what it says are.
const HEAD: f32 = 30.0;
/// The same in the full window.
const FULL_HEAD: f32 = 48.0;
/// The button at the top right.
const BUTTON: f32 = 110.0;
/// The letters in the full window, if there is room for the present line.
const FULL_SIZES: (f32, f32) = (48.0, 96.0);
/// The letters beside the typing.
const SIZES: (f32, f32) = (18.0, 40.0);
/// Lines as long as this many letters fit across, where the size allows.
const ACROSS: f32 = 40.0;
/// The width of an average letter, as a part of the size.
const LETTER: f32 = 0.6;
/// The smallest that letters get, to show all of a very long line.
const LEAST: f32 = 9.0;
const LIGHT: f32 = 12.0;

/// What the large view shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// How far into the words the song is, so that the lines can glide.
    pub step: usize,
    /// The line that is sung now.
    pub present: Option<String>,
    /// The lines that come next.
    pub next: Vec<String>,
    /// The bar that the song is at.
    pub bar: i64,
    pub recording: bool,
}

struct Shaped {
    size: Size,
    /// The letters' size.
    letters: f32,
    /// Each line that fits, and whether it is the present one.
    lines: Vec<(TextLayout, bool)>,
}

/// The present line, large, with the next ones below it. Beside the typing, or over the whole
/// window, where it also says the bar and shows the record light. Over the window, it sends
/// [`Action::Closed`] on Escape, and its child is its button.
pub struct Stage {
    full: bool,
    shown: Shown,
    shaped: Option<Shaped>,
    head: Option<[TextLayout; 2]>,
}

impl Stage {
    pub fn new(full: bool) -> Self {
        Self {
            full,
            shown: Shown::default(),
            shaped: None,
            head: None,
        }
    }

    /// Returns whether anything is different.
    pub fn show(&mut self, shown: Shown) -> bool {
        let changed = self.shown != shown;
        if changed {
            (self.shown, self.shaped, self.head) = (shown, None, None);
        }
        changed
    }

    #[cfg(test)]
    pub fn shown(&self) -> &Shown {
        &self.shown
    }

    /// The letters' size, and how many of the lines fit, as of the last layout.
    #[cfg(test)]
    pub fn letters(&self) -> (f32, Vec<TextLayout>) {
        let shaped = self.shaped.as_ref().expect("it was laid out");
        let lines = shaped.lines.iter().map(|(line, _)| line.clone());
        (shaped.letters, lines.collect())
    }

    fn edge(&self) -> f32 {
        if self.full { 4.0 * EDGE } else { EDGE }
    }

    fn head_height(&self) -> f32 {
        if self.full { FULL_HEAD } else { HEAD }
    }

    /// Finds the largest letters with which the present line is all there, and then as many of
    /// the next lines as fit below it.
    fn shape(&self, size: Size, text: &mut TextSystem) -> Shaped {
        let width = (size.w - 2.0 * self.edge()).max(1.0);
        let height = (size.h - self.head_height() - self.edge()).max(1.0);
        let (least, most) = if self.full { FULL_SIZES } else { SIZES };
        let mut letters = (width / (ACROSS * LETTER)).clamp(least, most);
        loop {
            let style = |weight| TextStyle {
                size: letters,
                weight,
            };
            let mut lines = Vec::new();
            if let Some(present) = &self.shown.present {
                lines.push((text.layout(present, style(700.0), Some(width)), true));
            }
            let mut used: f32 = lines.iter().map(|(line, _)| line.height()).sum();
            // The first line shown is always whole.
            let first = lines.first().map(|(line, _)| line.height());
            let first = first.unwrap_or_else(|| {
                let next = self.shown.next.first();
                next.map_or(0.0, |next| {
                    text.layout(next, style(500.0), Some(width)).height()
                })
            });
            if first > height && letters > LEAST {
                letters = (letters * 0.85).max(LEAST);
                continue;
            }
            for next in &self.shown.next {
                let line = text.layout(next, style(500.0), Some(width));
                used += gap(letters) + line.height();
                if used > height && !lines.is_empty() {
                    break;
                }
                lines.push((line, false));
            }
            return Shaped {
                size,
                letters,
                lines,
            };
        }
    }
}

/// Between two lines.
fn gap(letters: f32) -> f32 {
    letters * 0.4
}

impl Widget for Stage {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.shaped.as_ref().is_none_or(|shaped| shaped.size != max) {
            self.shaped = Some(self.shape(max, ctx.text));
        }
        if self.full {
            ctx.accept_focus();
            if self.head.is_none() {
                let bar = format!("Bar {}", self.shown.bar);
                let style = TextStyle {
                    size: 20.0,
                    weight: 500.0,
                };
                self.head = Some([
                    ctx.text.layout(&bar, style, None),
                    ctx.text.layout("Recording", style, None),
                ]);
            }
            if let [close] = ctx.children()[..] {
                let room = Size::new(BUTTON.min(max.w), look::CONTROL_HEIGHT);
                ctx.layout_child(close, room);
                ctx.place_child(close, (max.w - room.w - EDGE).max(0.0), EDGE);
            }
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if !self.full {
            return Handled::No;
        }
        match event {
            Event::KeyDown {
                key: Key::Escape,
                repeat,
                ..
            } => {
                if !repeat {
                    ctx.emit(Action::Closed);
                }
                Handled::Yes
            }
            // Nothing behind gets the pointer, or the keyboard.
            Event::PointerDown { .. } => {
                ctx.request_focus();
                Handled::Yes
            }
            Event::Scroll { .. } | Event::SecondaryDown { .. } => Handled::Yes,
            Event::KeyDown {
                key: Key::Tab,
                modifiers,
                ..
            } if !modifiers.command => Handled::Yes,
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let edge = self.edge();
        if self.full {
            scene.fill(rect, 0.0, theme.window());
        }
        if let (true, Some([bar, recording])) = (self.full, &self.head) {
            let middle = |height: f32| rect.y + (FULL_HEAD - height) / 2.0;
            let mut x = rect.x + edge;
            if self.shown.recording {
                let light = Rect::new(x, middle(LIGHT), LIGHT, LIGHT);
                scene.fill(light, LIGHT / 2.0, theme.recording());
                x += LIGHT + EDGE;
                scene.push(Primitive::Text {
                    layout: recording.clone(),
                    origin: [x, middle(recording.height())],
                    color: theme.text(),
                });
                x += recording.width() + 3.0 * EDGE;
            }
            scene.push(Primitive::Text {
                layout: bar.clone(),
                origin: [x, middle(bar.height())],
                color: theme.faint_text(),
            });
        }
        let Some(shaped) = &self.shaped else { return };
        // The lines move up as the song goes on.
        let step = self.shown.step as f32;
        let came = (step - ctx.slide(0, step, SLIDE)).clamp(-1.0, 1.0);
        let first = shaped.lines.first().map_or(0.0, |(line, _)| line.height());
        let top = rect.y + self.head_height();
        let mut y = top + came * (first + gap(shaped.letters));
        scene.push_clip(Rect::new(
            rect.x,
            top,
            rect.w,
            (rect.h - self.head_height()).max(0.0),
        ));
        for (line, present) in &shaped.lines {
            let color = if *present {
                theme.text()
            } else {
                theme.faint_text()
            };
            scene.push(Primitive::Text {
                layout: line.clone(),
                origin: [rect.x + edge, y],
                color,
            });
            y += line.height() + gap(shaped.letters);
        }
        scene.pop_clip();
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_label("Words being sung");
        node.set_value(self.shown.present.as_deref().unwrap_or_default());
    }
}

/// Holds the typing, the large view beside it and the button for the full window, which are
/// its children in that order. It can have the keyboard, so that Space still plays.
pub struct WordsPanel;

impl Widget for WordsPanel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let [typing, stage, full] = ctx.children()[..] else {
            return max;
        };
        let width = (max.w - 3.0 * EDGE).max(0.0);
        let left = (width * TYPING).round();
        let height = (max.h - 2.0 * EDGE).max(0.0);
        ctx.layout_child(typing, Size::new(left, height));
        ctx.place_child(typing, EDGE, EDGE);
        let right = width - left;
        ctx.layout_child(stage, Size::new(right, height));
        ctx.place_child(stage, left + 2.0 * EDGE, EDGE);
        let button = BUTTON.min(right);
        ctx.layout_child(full, Size::new(button, look::CONTROL_HEIGHT.min(height)));
        ctx.place_child(full, max.w - button - EDGE, EDGE);
        max
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}
