//! The small window where a loop is cut into pieces for drum pads: how to cut it, a picture
//! of it with a line at each cut, and the buttons. It only says what someone asked for. The
//! studio does it.

use fq_gfx::{Color, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    menu::{MenuButton, MenuItem},
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

use crate::{slicing::Method, song_area::draw_text, track_list::shorten};

const WIDTH: f32 = 560.0;
const HEAD: f32 = 44.0;
const LINE: f32 = 36.0;
const PICTURE: f32 = 128.0;
const WORDS: f32 = 22.0;
const FOOT: f32 = 52.0;
const INSET: f32 = 20.0;
const GAP: f32 = 8.0;
/// How near a press must be to a cut to take hold of it.
const REACH: f32 = 6.0;
/// How far the arrows move a cut, as a share of the whole picture.
const STEP: f32 = 1.0 / 400.0;
/// How many upright lines the picture of the sound has, at most.
pub const COLUMNS: usize = 520;
const ENDINGS: [&str; 2] = ["Each piece stops at its end", "Each piece plays on"];
const HINT: &str = "Click adds a cut. Drag moves one. Right-click or Delete removes it.";

/// What someone asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Method(Method),
    PlayOn(bool),
    Sensitivity(f32),
    /// A cut here, as a share of the whole loop.
    Add(f32),
    /// The cut at this place in the list goes there.
    Move(usize, f32),
    Remove(usize),
    /// This cut is the one that the keys act on.
    Choose(usize),
    Slice,
    Close,
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The file's name.
    pub name: String,
    pub method: Option<Method>,
    pub play_on: bool,
    pub sensitivity: f32,
    /// Where each cut is, as a share of the whole loop, in order.
    pub cuts: Vec<f32>,
    pub chosen: Option<usize>,
    /// The lowest and highest sample of each upright line of the picture.
    pub shape: Vec<[f32; 2]>,
    /// Why it cannot be sliced, if it cannot.
    pub refusal: Option<String>,
}

#[derive(Clone, Copy)]
pub struct SliceWindow {
    id: WidgetId,
    pub method: WidgetId,
    pub ending: WidgetId,
    pub sensitivity: WidgetId,
    pub picture: WidgetId,
    pub close: WidgetId,
    pub slice: WidgetId,
}

impl SliceWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, Window::default());
        let names = Method::ALL.map(|method| MenuItem::new(method.name()));
        let method = tree.add(id, MenuButton::choice("Cut", names.into(), None));
        let endings = ENDINGS.map(MenuItem::new);
        let ending = tree.add(id, MenuButton::choice("Endings", endings.into(), Some(0)));
        let sensitivity = tree.add(
            id,
            Slider::new("Sensitivity", "%", 0.0..=100.0, 1.0, 50.0).one_line(),
        );
        let picture = tree.add(id, Picture::default());
        let close = tree.add(id, Button::new("Cancel"));
        let slice = tree.add(id, Button::new("Slice to pads").primary());
        Self {
            id,
            method,
            ending,
            sensitivity,
            picture,
            close,
            slice,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Where the keyboard goes when it opens.
    pub fn first(&self) -> WidgetId {
        self.method
    }

    pub fn show(&self, tree: &mut Tree, view: View) {
        if let Some(menu) = tree.get_mut::<MenuButton>(self.method) {
            let place = view
                .method
                .and_then(|method| Method::ALL.iter().position(|other| *other == method));
            menu.set_chosen(place);
        }
        if let Some(menu) = tree.get_mut::<MenuButton>(self.ending) {
            menu.set_chosen(Some(usize::from(view.play_on)));
        }
        if let Some(slider) = tree.get_mut::<Slider>(self.sensitivity) {
            slider.set_value(f64::from(view.sensitivity) * 100.0);
            slider.set_disabled(view.method != Some(Method::Hits));
        }
        if let Some(button) = tree.get_mut::<Button>(self.slice) {
            button.set_disabled(view.refusal.is_some());
        }
        if let Some(picture) = tree.get_mut::<Picture>(self.picture) {
            picture.cuts.clone_from(&view.cuts);
            picture.chosen = view.chosen;
            picture.shape.clone_from(&view.shape);
        }
        if let Some(window) = tree.get_mut::<Window>(self.id) {
            let pieces = view.cuts.len() + 1;
            let words = view.refusal.clone().unwrap_or_else(|| {
                if pieces == 1 {
                    "1 piece".into()
                } else {
                    format!("{pieces} pieces")
                }
            });
            (window.name, window.words, window.shaped) = (view.name, words, None);
        }
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id {
            return (*action == Action::Closed).then_some(Asked::Close);
        }
        if id == self.method {
            return match *action {
                Action::Chosen(i) => Method::ALL.get(i).copied().map(Asked::Method),
                _ => None,
            };
        }
        if id == self.ending {
            return match *action {
                Action::Chosen(i) => Some(Asked::PlayOn(i == 1)),
                _ => None,
            };
        }
        if id == self.sensitivity {
            return match *action {
                Action::ValueChanged(value) => Some(Asked::Sensitivity(value as f32 / 100.0)),
                _ => None,
            };
        }
        if id == self.picture {
            let cuts = &tree.get::<Picture>(id)?.cuts;
            return match *action {
                Action::PointAdded([x, _]) => Some(Asked::Add(x)),
                Action::PointMoved(i, [x, _]) => Some(Asked::Move(i, x)),
                Action::PointStepped(i, [way, _]) => cuts
                    .get(i)
                    .map(|cut| Asked::Move(i, cut + f32::from(way) * STEP)),
                Action::PointReset(i) => Some(Asked::Remove(i)),
                // Halfway to the next cut.
                Action::PointAddedBeside(i) => {
                    let from = cuts.get(i).copied().unwrap_or(0.0);
                    let to = cuts.get(i + 1).copied().unwrap_or(1.0);
                    Some(Asked::Add((from + to) / 2.0))
                }
                Action::Selected(i) => Some(Asked::Choose(i)),
                _ => None,
            };
        }
        if *action != Action::Pressed {
            return None;
        }
        if id == self.slice {
            Some(Asked::Slice)
        } else {
            (id == self.close).then_some(Asked::Close)
        }
    }

    #[cfg(test)]
    pub fn words<'a>(&self, tree: &'a Tree) -> &'a str {
        &tree.get::<Window>(self.id).expect("the window").words
    }
}

struct Window {
    name: String,
    /// How many pieces there are, or why it cannot be sliced.
    words: String,
    card: Rect,
    /// Where the words are, from the top of the window.
    words_top: f32,
    hint_top: f32,
    shaped: Option<[TextLayout; 4]>,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            name: String::new(),
            words: String::new(),
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            words_top: 0.0,
            hint_top: 0.0,
            shaped: None,
        }
    }
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let inside = width - 2.0 * INSET;
        let full = HEAD + 2.0 * LINE + PICTURE + 2.0 * WORDS + FOOT;
        // A low window makes the picture lower, so that the buttons stay.
        let height = full.min(max.h);
        let picture = (PICTURE - (full - height)).max(32.0);
        let [x, y] = [(max.w - width) / 2.0, ((max.h - height) / 2.0).max(0.0)];
        self.card = Rect::new(x, y, width, height);
        if self.shaped.is_none() {
            let name = shorten(&self.name, look::SMALL_TEXT, inside * 0.6, ctx.text).1;
            self.shaped = Some([
                ctx.text.layout("Slice to pads", look::STRONG_TEXT, None),
                name,
                ctx.text.layout(&self.words, look::TEXT, Some(inside)),
                ctx.text.layout(HINT, look::SMALL_TEXT, Some(inside)),
            ]);
        }
        let children = ctx.children().to_vec();
        let [method, ending, sensitivity, shape, close, slice] = children[..] else {
            return max;
        };
        let half = (inside - GAP) / 2.0;
        let mut top = y + HEAD;
        for (child, left, wide) in [
            (method, x + INSET, half),
            (ending, x + INSET + half + GAP, half),
        ] {
            ctx.layout_child(child, Size::new(wide, look::CONTROL_HEIGHT));
            ctx.place_child(child, left, top);
        }
        top += LINE;
        ctx.layout_child(sensitivity, Size::new(inside, look::CONTROL_HEIGHT));
        ctx.place_child(sensitivity, x + INSET, top);
        top += LINE;
        ctx.layout_child(shape, Size::new(inside, picture));
        ctx.place_child(shape, x + INSET, top);
        top += picture;
        self.words_top = top + 4.0;
        self.hint_top = top + WORDS + 2.0;
        let foot = y + height - look::CONTROL_HEIGHT - 12.0;
        let mut right = x + width - INSET;
        for (child, wide) in [(slice, 132.0), (close, 84.0)] {
            ctx.layout_child(child, Size::new(wide, look::CONTROL_HEIGHT));
            right -= wide;
            ctx.place_child(child, right, foot);
            right -= GAP;
        }
        max
    }

    fn holds_focus(&self) -> bool {
        true
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Closed),
            // Nothing behind it is clicked. A click beside the card closes it.
            Event::PointerDown { point: [x, y], .. } => {
                if !self.card.contains([x, y]) {
                    ctx.emit(Action::Closed);
                }
            }
            Event::PointerUp { .. } | Event::PointerMove { .. } | Event::SecondaryDown { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let all = ctx.rect();
        scene.fill(all, 0.0, Color([0.0, 0.0, 0.0, 0.45]));
        let card = Rect::new(
            all.x + self.card.x,
            all.y + self.card.y,
            self.card.w,
            self.card.h,
        );
        let radius = 8.0;
        let edge = Rect::new(card.x - 1.0, card.y - 1.0, card.w + 2.0, card.h + 2.0);
        scene.fill(edge, radius + 1.0, theme.field_edge());
        scene.fill(card, radius, theme.panel());
        let Some([title, name, words, hint]) = &self.shaped else {
            return;
        };
        let mut say = |layout: &TextLayout, x: f32, y: f32, color| {
            let area = Rect::new(x, y, layout.width(), layout.height());
            draw_text(scene, layout, area, color);
        };
        let x = card.x + INSET;
        let middle = |layout: &TextLayout| card.y + (HEAD - layout.height()) / 2.0;
        say(title, x, middle(title), theme.text());
        let right = card.x + card.w - INSET - name.width();
        say(name, right, middle(name), theme.faint_text());
        say(words, x, all.y + self.words_top, theme.text());
        say(hint, x, all.y + self.hint_top, theme.faint_text());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Slice to pads");
    }
}

/// The shape of the loop with a line at each cut.
#[derive(Default)]
struct Picture {
    shape: Vec<[f32; 2]>,
    cuts: Vec<f32>,
    chosen: Option<usize>,
    /// The cut that the pointer holds.
    held: Option<usize>,
    /// The pointer went down away from every cut, so letting go adds one.
    adding: bool,
    size: Size,
}

impl Picture {
    fn share(&self, x: f32) -> f32 {
        (x / self.size.w.max(1.0)).clamp(0.0, 1.0)
    }

    /// The cut within reach of this point.
    fn cut_at(&self, x: f32) -> Option<usize> {
        let away = |cut: f32| (cut * self.size.w - x).abs();
        let cuts = self.cuts.iter().copied().enumerate();
        let near = cuts.filter(|&(_, cut)| away(cut) <= REACH);
        near.min_by(|a, b| away(a.1).total_cmp(&away(b.1)))
            .map(|(i, _)| i)
    }
}

impl Widget for Picture {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        self.size = max;
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point: [x, _], .. } => {
                ctx.request_focus();
                self.held = self.cut_at(x);
                self.adding = self.held.is_none();
                if let Some(cut) = self.held {
                    ctx.emit(Action::Selected(cut));
                }
            }
            Event::PointerMove { point: [x, _] } => {
                let Some(cut) = self.held else {
                    return Handled::No;
                };
                // Between the cuts beside it, so that it stays the one that is held.
                let least = cut
                    .checked_sub(1)
                    .and_then(|i| self.cuts.get(i))
                    .map_or(0.0, |c| *c);
                let most = self.cuts.get(cut + 1).copied().unwrap_or(1.0);
                let to = self.share(x).clamp(least, most);
                ctx.emit(Action::PointMoved(cut, [to, 0.0]));
            }
            Event::PointerUp { point: [x, _] } => {
                if self.adding && (0.0..=self.size.w).contains(&x) {
                    ctx.emit(Action::PointAdded([self.share(x), 0.0]));
                }
                (self.held, self.adding) = (None, false);
            }
            Event::PointerCancel => (self.held, self.adding) = (None, false),
            Event::SecondaryDown { point: [x, _], .. } => {
                if let Some(cut) = self.cut_at(x) {
                    ctx.emit(Action::PointReset(cut));
                }
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let count = self.cuts.len();
                let chosen = self.chosen.filter(|&i| i < count);
                let step = |way: i8| chosen.map(|i| Action::PointStepped(i, [way, 0]));
                let action = match key {
                    Key::Left if modifiers.shift => step(-1),
                    Key::Right if modifiers.shift => step(1),
                    Key::Left => count
                        .checked_sub(1)
                        .map(|last| Action::Selected(chosen.map_or(last, |i| i.saturating_sub(1)))),
                    Key::Right => count
                        .checked_sub(1)
                        .map(|last| Action::Selected(chosen.map_or(0, |i| (i + 1).min(last)))),
                    Key::Delete | Key::Backspace => chosen.map(Action::PointReset),
                    // With none yet, one in the middle.
                    Key::Enter => Some(
                        chosen.map_or(Action::PointAdded([0.5, 0.0]), Action::PointAddedBeside),
                    ),
                    _ => return Handled::No,
                };
                if let Some(action) = action {
                    ctx.emit(action);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        scene.fill(area, look::RADIUS, theme.control());
        let columns = self.shape.len().max(1) as f32;
        let (middle, half) = (area.y + area.h / 2.0, area.h / 2.0 - 2.0);
        for (i, &[low, high]) in self.shape.iter().enumerate() {
            let x = area.x + area.w * i as f32 / columns;
            let top = middle - high.clamp(-1.0, 1.0) * half;
            let bottom = middle - low.clamp(-1.0, 1.0) * half;
            let line = Rect::new(x, top, (area.w / columns).max(1.0), (bottom - top).max(1.0));
            scene.fill(line, 0.0, theme.faint_text());
        }
        for (i, &cut) in self.cuts.iter().enumerate() {
            let chosen = self.chosen == Some(i);
            let (wide, color) = if chosen {
                (3.0, theme.accent())
            } else {
                (1.0, theme.text())
            };
            let x = area.x + area.w * cut - wide / 2.0;
            scene.fill(Rect::new(x, area.y, wide, area.h), 0.0, color);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.held.is_some() || self.cut_at(at.point[0]).is_some() {
            PointerShape::Sideways
        } else {
            PointerShape::Hand
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Canvas);
        node.set_label("Cuts in the loop");
    }
}
