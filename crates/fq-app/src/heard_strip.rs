//! The strip that shows what was just heard: its waveform, the part that is chosen, and
//! buttons to hear that part and to put it in the song.
//!
//! It only shows what the studio tells it to, and says what someone asks for.

use std::sync::Arc;

use fq_gfx::{Color, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

use crate::song_area::draw_text;

/// The whole strip, with the line below it.
pub const HEIGHT: f32 = 100.0;
const INSET: f32 = 12.0;
const HEAD: f32 = 40.0;
const WAVE: f32 = 50.0;
const GAP: f32 = 8.0;
const LISTEN_WIDTH: f32 = 72.0;
const ADD_WIDTH: f32 = 128.0;
const CLOSE_WIDTH: f32 = 68.0;
/// How near to an edge of the chosen part a press takes hold of it.
const REACH: f32 = 6.0;
/// How far the pointer moves before a press on the chosen part drags it.
const PULL: f32 = 4.0;
const NAME: &str = "What you just heard";

/// What someone asked for. Places along the sound run from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    /// Choose from one place to another.
    Choose(f32, f32),
    /// Move the start here, or the end.
    Edge {
        end: bool,
        to: f32,
    },
    /// Move the start by a step, or the end, on or back.
    Step {
        end: bool,
        on: bool,
    },
    /// Hear the chosen part, or stop.
    Listen,
    /// Put it in the song, as Return does with a file.
    Add,
    /// It is dragged, and is here, measured from the strip.
    Dragged([f32; 2]),
    /// It was let go, to stay where it is or not.
    Dropped(bool),
    Close,
}

/// What the strip shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub picture: Arc<[[f32; 2]]>,
    pub part: [f32; 2],
    pub bars: Vec<f32>,
    /// How far along the sound that is heard has got.
    pub playing: Option<f32>,
    /// About the chosen part, such as "4 bars · 0:08".
    pub words: String,
}

#[derive(Clone, Copy)]
pub struct HeardStrip {
    id: WidgetId,
    listen: WidgetId,
    add: WidgetId,
    close: WidgetId,
}

impl HeardStrip {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, Strip::default());
        let listen = tree.add(id, listen_button(false));
        let add = tree.add(id, Button::new("Put in the song").primary());
        let close = tree.add(id, Button::new("Close"));
        Self {
            id,
            listen,
            add,
            close,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Shows this. The button says "Stop" while the part is heard. Returns whether
    /// anything changed.
    pub fn show(&self, tree: &mut Tree, view: View) -> bool {
        let listening = view.playing.is_some();
        let strip = tree.get_mut::<Strip>(self.id);
        let strip = strip.expect("this widget is the strip");
        if strip.view == view {
            return false;
        }
        let turned = strip.view.playing.is_some() != listening;
        if strip.view.words != view.words {
            strip.words = None;
        }
        strip.view = view;
        if turned {
            let button = tree.get_mut::<Button>(self.listen);
            *button.expect("this widget is a button") = listen_button(listening);
        }
        true
    }

    #[cfg(test)]
    pub fn view<'a>(&self, tree: &'a Tree) -> &'a View {
        &tree.get::<Strip>(self.id).unwrap().view
    }

    /// "Listen", "Put in the song" and "Close".
    #[cfg(test)]
    pub fn buttons(&self) -> [WidgetId; 3] {
        [self.listen, self.add, self.close]
    }

    /// What an action of one of these widgets asks for.
    pub fn asked(&self, tree: &mut Tree, id: WidgetId, action: &Action) -> Vec<Asked> {
        if id == self.id {
            let strip = tree.get_mut::<Strip>(id);
            return std::mem::take(&mut strip.expect("this widget is the strip").asked);
        }
        let buttons = [
            (self.listen, Asked::Listen),
            (self.add, Asked::Add),
            (self.close, Asked::Close),
        ];
        let pressed = buttons.into_iter().filter(|(button, _)| *button == id);
        pressed
            .filter(|_| *action == Action::Pressed)
            .map(|(_, asked)| asked)
            .collect()
    }
}

fn listen_button(listening: bool) -> Button {
    Button::new(if listening { "Stop" } else { "Listen" })
}

/// What a press on the waveform does while the button is down.
#[derive(Clone, Copy)]
enum Press {
    /// Chooses from where it began.
    Choose(f32),
    Edge(bool),
    /// Drags the chosen part, once the pointer has moved from here.
    Pull([f32; 2], bool),
}

struct Strip {
    view: View,
    wave: Rect,
    press: Option<Press>,
    asked: Vec<Asked>,
    words: Option<(TextLayout, TextLayout)>,
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            view: View::default(),
            wave: Rect::new(0.0, 0.0, 0.0, 0.0),
            press: None,
            asked: Vec::new(),
            words: None,
        }
    }
}

impl Strip {
    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked.push(asked);
        ctx.emit(Action::Pressed);
    }

    /// How far along the waveform this is.
    fn along(&self, x: f32) -> f32 {
        ((x - self.wave.x) / self.wave.w.max(1.0)).clamp(0.0, 1.0)
    }

    /// Where a place along the sound is across the strip.
    fn across(&self, along: f32) -> f32 {
        self.wave.x + along * self.wave.w
    }

    /// What a press here would do.
    fn part_at(&self, [x, y]: [f32; 2]) -> Option<Press> {
        if !self.wave.contains([x, y]) {
            return None;
        }
        let [from, to] = self.view.part.map(|along| self.across(along));
        Some(if (x - to).abs() <= REACH {
            Press::Edge(true)
        } else if (x - from).abs() <= REACH {
            Press::Edge(false)
        } else if x > from && x < to {
            Press::Pull([x, y], false)
        } else {
            Press::Choose(self.along(x))
        })
    }
}

impl Widget for Strip {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = (max.w - 2.0 * INSET).max(0.0);
        self.wave = Rect::new(INSET, HEAD, width, WAVE);
        let children = ctx.children().to_vec();
        let mut right = max.w - INSET;
        let widths = [LISTEN_WIDTH, ADD_WIDTH, CLOSE_WIDTH];
        for (child, wide) in children.iter().zip(widths).rev() {
            ctx.layout_child(*child, Size::new(wide, look::CONTROL_HEIGHT));
            right -= wide;
            ctx.place_child(*child, right, (HEAD - look::CONTROL_HEIGHT) / 2.0);
            right -= GAP;
        }
        if self.words.is_none() {
            self.words = Some((
                ctx.text.layout(NAME, look::STRONG_TEXT, None),
                ctx.text.layout(&self.view.words, look::SMALL_TEXT, None),
            ));
        }
        Size::new(max.w, HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.press = self.part_at(point);
            }
            Event::PointerMove { point: [x, y] } => match self.press {
                Some(Press::Choose(from)) => {
                    let to = self.along(x);
                    self.ask(Asked::Choose(from, to), ctx);
                }
                Some(Press::Edge(end)) => {
                    let to = self.along(x);
                    self.ask(Asked::Edge { end, to }, ctx);
                }
                Some(Press::Pull(from, pulled)) => {
                    let far = (x - from[0]).hypot(y - from[1]) > PULL;
                    if pulled || far {
                        self.press = Some(Press::Pull(from, true));
                        self.ask(Asked::Dragged([x, y]), ctx);
                    }
                }
                None => ctx.redraw(),
            },
            Event::PointerUp { point } => {
                if let Some(Press::Pull(_, true)) = self.press.take() {
                    self.ask(Asked::Dragged(point), ctx);
                    self.ask(Asked::Dropped(true), ctx);
                }
            }
            Event::PointerCancel => {
                if let Some(Press::Pull(_, true)) = self.press.take() {
                    self.ask(Asked::Dropped(false), ctx);
                }
            }
            Event::KeyDown {
                key: Key::Escape, ..
            } => match self.press.take() {
                Some(Press::Pull(_, true)) => self.ask(Asked::Dropped(false), ctx),
                _ => self.ask(Asked::Close, ctx),
            },
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let end = modifiers.shift;
                let asked = match key {
                    Key::Left => Asked::Step { end, on: false },
                    Key::Right => Asked::Step { end, on: true },
                    Key::Space => Asked::Listen,
                    Key::Enter => Asked::Add,
                    _ => return Handled::No,
                };
                self.ask(asked, ctx);
            }
            Event::FocusGained | Event::FocusLost => ctx.redraw(),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        match self.press.or_else(|| self.part_at(at.point)) {
            Some(Press::Edge(_)) => PointerShape::Sideways,
            Some(Press::Pull(_, true)) => PointerShape::Grabbing,
            Some(Press::Pull(..)) => PointerShape::Grab,
            Some(Press::Choose(_)) => PointerShape::Cross,
            None => PointerShape::Usual,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let all = ctx.rect();
        scene.fill(all, 0.0, theme.panel());
        let line = Rect::new(all.x, all.y + all.h - 1.0, all.w, 1.0);
        scene.fill(line, 0.0, theme.field_edge());
        if let Some((name, words)) = &self.words {
            let row = Rect::new(all.x + INSET, all.y, name.width(), HEAD);
            draw_text(scene, name, row, theme.text());
            let after = Rect::new(row.x + row.w + GAP, all.y, words.width(), HEAD);
            draw_text(scene, words, after, theme.faint_text());
        }
        let wave = Rect::new(
            all.x + self.wave.x,
            all.y + self.wave.y,
            self.wave.w,
            self.wave.h,
        );
        let x = |along: f32| wave.x + along * wave.w;
        let [from, to] = self.view.part.map(x);
        let Color([red, green, blue, _]) = theme.accent();
        let chosen = Rect::new(from, wave.y, (to - from).max(1.0), wave.h);
        scene.fill(chosen, 3.0, Color([red, green, blue, 0.22]));
        for bar in &self.view.bars {
            let tick = Rect::new(x(*bar), wave.y, 1.0, wave.h);
            scene.fill(tick, 0.0, theme.field_edge());
        }
        // One line of sound for every two points across.
        let count = (wave.w / 2.0) as usize;
        let picture = &self.view.picture;
        let middle = wave.y + wave.h / 2.0;
        for place in 0..count {
            let first = place * picture.len() / count;
            let last = ((place + 1) * picture.len() / count).max(first + 1);
            let Some(pairs) = picture.get(first..last.min(picture.len())) else {
                continue;
            };
            let [low, high] = pairs.iter().fold([0.0_f32; 2], |[low, high], pair| {
                [low.min(pair[0]), high.max(pair[1])]
            });
            let left = wave.x + place as f32 * 2.0;
            let top = middle - high.min(1.0) * wave.h / 2.0;
            let height = (middle - low.max(-1.0) * wave.h / 2.0 - top).max(1.0);
            let inside = left >= from && left < to;
            let color = if inside {
                theme.text()
            } else {
                theme.faint_text()
            };
            scene.fill(Rect::new(left, top, 1.0, height), 0.0, color);
        }
        for edge in [from, to] {
            let grip = Rect::new(edge - 1.0, wave.y, 2.0, wave.h);
            scene.fill(grip, 1.0, theme.accent());
        }
        if let Some(playing) = self.view.playing {
            let cursor = Rect::new(x(playing), wave.y, 1.0, wave.h);
            scene.fill(cursor, 0.0, theme.text());
        }
        if ctx.focused() {
            let ring = Rect::new(all.x + INSET, all.y + all.h - 5.0, wave.w, 2.0);
            scene.fill(ring, 1.0, theme.accent());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label(NAME);
    }
}
