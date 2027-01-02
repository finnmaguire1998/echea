//! The small window of "Surprise me": how much, what to keep, the versions and the blend.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId,
    },
};

use crate::{song_area::draw_text, vary::VERSIONS};

/// The most groups of controls that can be locked.
const GROUPS: usize = 16;
const COLUMNS: usize = 4;
const WIDTH: f32 = 540.0;
const HEAD: f32 = 40.0;
const LINE_HEIGHT: f32 = 34.0;
const GROUP_HEIGHT: f32 = 28.0;
const INSET: f32 = 20.0;
const GAP: f32 = 6.0;

const NOTE: &str = "Lit groups stay as they are.";
pub const NONE_LEFT: &str = "Nothing here could change without being too loud or quiet.";

/// What someone asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    /// How much, from 0 to 1.
    Amount(f32),
    /// Lock or unlock the group at this place.
    Lock(usize),
    /// Eight more, or the eight before.
    More,
    Back,
    /// 0 is the sound as it was, and 1 the first version.
    Hear(usize),
    Blend(f32),
    Keep,
    Cancel,
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub groups: Vec<(String, bool)>,
    pub versions: usize,
    /// Which is heard, from 0 for the sound as it was.
    pub at: usize,
    /// Which eight these are, from 1.
    pub set: u32,
    pub note: &'static str,
}

#[derive(Clone, Copy)]
pub struct SurpriseWindow {
    id: WidgetId,
    amount: WidgetId,
    groups: [WidgetId; GROUPS],
    back: WidgetId,
    more: WidgetId,
    versions: [WidgetId; VERSIONS + 1],
    blend: WidgetId,
    keep: WidgetId,
    cancel: WidgetId,
}

/// A button that is lit or not, which is a new one each time.
fn button(tree: &mut Tree, id: WidgetId, label: &str, lit: bool) {
    let new = Button::new(label);
    let new = if lit { new.primary() } else { new };
    if let Some(button) = tree.get_mut::<Button>(id) {
        *button = new;
    }
}

impl SurpriseWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, Window::new());
        let amount = Slider::new("How much", " %", 0.0..=100.0, 5.0, 35.0).one_line();
        let amount = tree.add(id, amount);
        let groups = [(); GROUPS].map(|()| tree.add(id, Button::new("")));
        let back = tree.add(id, Button::new("Back"));
        let more = tree.add(id, Button::new("Eight more"));
        let versions = std::array::from_fn(|place| {
            let label = match place {
                0 => "Start".to_owned(),
                place => place.to_string(),
            };
            tree.add(id, Button::new(label))
        });
        let blend = Slider::new("Blend", " %", 0.0..=100.0, 5.0, 100.0).one_line();
        let blend = tree.add(id, blend);
        let keep = tree.add(id, Button::new("Keep").primary());
        let cancel = tree.add(id, Button::new("Cancel"));
        Self {
            id,
            amount,
            groups,
            back,
            more,
            versions,
            blend,
            keep,
            cancel,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Where the keyboard goes when it opens.
    pub fn first(&self) -> WidgetId {
        self.more
    }

    pub fn show(&self, tree: &mut Tree, mut shown: Shown, amount: f32, blend: f32) {
        shown.groups.truncate(GROUPS);
        if let Some(slider) = tree.get_mut::<Slider>(self.amount) {
            slider.set_value(f64::from(amount) * 100.0);
        }
        if let Some(slider) = tree.get_mut::<Slider>(self.blend) {
            slider.set_value(f64::from(blend) * 100.0);
            slider.set_disabled(shown.at == 0);
        }
        for (place, (name, locked)) in shown.groups.iter().enumerate() {
            button(tree, self.groups[place], name, *locked);
        }
        for (place, id) in self.versions.iter().enumerate() {
            let label = match place {
                0 => "Start".to_owned(),
                place => place.to_string(),
            };
            button(tree, *id, &label, place == shown.at);
        }
        if let Some(window) = tree.get_mut::<Window>(self.id) {
            window.shown = shown;
            window.shaped = None;
        }
    }

    #[cfg(test)]
    pub fn shown<'a>(&self, tree: &'a Tree) -> &'a Shown {
        &tree.get::<Window>(self.id).unwrap().shown
    }

    #[cfg(test)]
    pub fn buttons(&self) -> impl Iterator<Item = WidgetId> {
        let groups = self.groups.into_iter().chain(self.versions);
        let others = [self.back, self.more, self.keep, self.cancel];
        groups.chain(others).chain([self.amount, self.blend])
    }

    #[cfg(test)]
    pub fn group(&self, place: usize) -> WidgetId {
        self.groups[place]
    }

    #[cfg(test)]
    pub fn version(&self, place: usize) -> WidgetId {
        self.versions[place]
    }

    #[cfg(test)]
    pub fn keep_button(&self) -> WidgetId {
        self.keep
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id {
            return (*action == Action::Closed).then_some(Asked::Cancel);
        }
        if let Action::ValueChanged(value) = *action {
            let part = (value / 100.0) as f32;
            if id == self.amount {
                return Some(Asked::Amount(part));
            }
            return (id == self.blend).then_some(Asked::Blend(part));
        }
        if *action != Action::Pressed {
            return None;
        }
        if let Some(place) = self.groups.iter().position(|one| *one == id) {
            return Some(Asked::Lock(place));
        }
        if let Some(place) = self.versions.iter().position(|one| *one == id) {
            return Some(Asked::Hear(place));
        }
        let all = [
            (self.back, Asked::Back),
            (self.more, Asked::More),
            (self.keep, Asked::Keep),
            (self.cancel, Asked::Cancel),
        ];
        all.into_iter()
            .find(|(one, _)| *one == id)
            .map(|(_, asked)| asked)
    }
}

struct Window {
    shown: Shown,
    card: Rect,
    /// The title and the two lines of small words.
    shaped: Option<[TextLayout; 3]>,
    /// Where the line about the groups and the line about the set go.
    lines: [f32; 2],
}

impl Window {
    fn new() -> Self {
        Self {
            shown: Shown::default(),
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            shaped: None,
            lines: [0.0; 2],
        }
    }

    fn group_rows(&self) -> usize {
        self.shown.groups.len().div_ceil(COLUMNS)
    }
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let rows = self.group_rows() as f32;
        // The title, the amount, the note, the groups, the versions, the blend and the foot.
        let height = HEAD + LINE_HEIGHT * 5.0 + 18.0 + rows * GROUP_HEIGHT;
        let height = height.min(max.h);
        let [x, y] = [(max.w - width) / 2.0, ((max.h - height) / 2.0).max(0.0)];
        self.card = Rect::new(x, y, width, height);
        let [left, room] = [x + INSET, width - 2.0 * INSET];
        let set = format!("Set {}", self.shown.set.max(1));
        let below = if self.shown.note.is_empty() {
            &set
        } else {
            self.shown.note
        };
        self.shaped = Some([
            ctx.text.layout("Surprise me", look::STRONG_TEXT, None),
            ctx.text.layout(NOTE, look::SMALL_TEXT, Some(room)),
            ctx.text.layout(below, look::SMALL_TEXT, Some(room)),
        ]);
        let children = ctx.children().to_vec();
        let [amount, groups @ .., blend, keep, cancel] = &children[..] else {
            return max;
        };
        let (groups, rest) = groups.split_at(GROUPS);
        let (two, versions) = rest.split_at(2);
        let control = look::CONTROL_HEIGHT;
        let mut top = y + HEAD;
        ctx.layout_child(*amount, Size::new(room, control));
        ctx.place_child(*amount, left, top);
        top += LINE_HEIGHT;
        self.lines[0] = top - y;
        top += 18.0;
        let cell = (room - (COLUMNS as f32 - 1.0) * GAP) / COLUMNS as f32;
        for (place, child) in groups.iter().enumerate().take(self.shown.groups.len()) {
            let (row, column) = (place / COLUMNS, place % COLUMNS);
            ctx.layout_child(*child, Size::new(cell, GROUP_HEIGHT - GAP));
            let at = left + column as f32 * (cell + GAP);
            ctx.place_child(*child, at, top + row as f32 * GROUP_HEIGHT);
        }
        top += rows * GROUP_HEIGHT + 4.0;
        let [back, more] = [two[0], two[1]];
        ctx.layout_child(back, Size::new(70.0, control));
        ctx.place_child(back, left, top);
        ctx.layout_child(more, Size::new(110.0, control));
        ctx.place_child(more, left + 70.0 + GAP, top);
        self.lines[1] = top - y + 8.0;
        top += LINE_HEIGHT;
        let cells = versions.len() as f32 + 0.6;
        let cell = (room - (versions.len() as f32 - 1.0) * GAP) / cells;
        let mut at = left;
        for (place, child) in versions.iter().enumerate() {
            let wide = if place == 0 { 1.6 * cell } else { cell };
            if place == 0 || place <= self.shown.versions {
                ctx.layout_child(*child, Size::new(wide, control));
                ctx.place_child(*child, at, top);
            }
            at += wide + GAP;
        }
        top += LINE_HEIGHT;
        ctx.layout_child(*blend, Size::new(room, control));
        ctx.place_child(*blend, left, top);
        top += LINE_HEIGHT;
        let wide = Size::new(90.0, control);
        ctx.layout_child(*keep, wide);
        ctx.place_child(*keep, x + width - INSET - 90.0, top);
        ctx.layout_child(*cancel, wide);
        ctx.place_child(*cancel, x + width - INSET - 180.0 - GAP, top);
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
            // Nothing behind it is clicked.
            Event::PointerDown { .. }
            | Event::PointerUp { .. }
            | Event::PointerMove { .. }
            | Event::SecondaryDown { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let all = ctx.rect();
        scene.fill(all, 0.0, fq_gfx::Color([0.0, 0.0, 0.0, 0.45]));
        let card = Rect::new(
            all.x + self.card.x,
            all.y + self.card.y,
            self.card.w,
            self.card.h,
        );
        let radius = 8.0;
        let line = Rect::new(card.x - 1.0, card.y - 1.0, card.w + 2.0, card.h + 2.0);
        scene.fill(line, radius + 1.0, theme.field_edge());
        scene.fill(card, radius, theme.panel());
        let Some([title, note, below]) = &self.shaped else {
            return;
        };
        let mut words = |layout: &TextLayout, x: f32, y: f32, color| {
            let area = Rect::new(x, y, layout.width(), layout.height());
            draw_text(scene, layout, area, color);
        };
        let x = card.x + INSET;
        let top = card.y + (HEAD - title.height()) / 2.0;
        words(title, x, top, theme.text());
        words(note, x, card.y + self.lines[0], theme.faint_text());
        let beside = x + 70.0 + 110.0 + 3.0 * GAP;
        words(below, beside, card.y + self.lines[1], theme.faint_text());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Surprise me");
    }
}
