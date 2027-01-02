//! The window that lists the sounds in the song. Where each came from can be typed beside a
//! file of one's own.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_model::SoundNote;
use fq_ui::{
    access::Request,
    accesskit,
    button::Button,
    look,
    scroll::ScrollArea,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing,
        Services, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    song_area::draw_text,
    song_sounds::{From, Used},
};

const WIDTH: f32 = 600.0;
const TALLEST: f32 = 560.0;
const HEAD: f32 = 44.0;
const FOOT: f32 = 56.0;
const INSET: f32 = 16.0;
const GAP: f32 = 8.0;
const COPY_WIDTH: f32 = 130.0;
const CLOSE_WIDTH: f32 = 84.0;

/// What someone asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Show what plays the sound at this place in the list.
    Show(usize),
    /// What is typed beside the file is now this.
    Typed(String, SoundNote),
    Copy,
    Close,
}

struct Entry {
    row: WidgetId,
    text: WidgetId,
    /// The file, and the boxes of its source and licence.
    own: Option<(String, [WidgetId; 2])>,
}

pub struct SoundsWindow {
    id: WidgetId,
    scroll: WidgetId,
    copy: WidgetId,
    close: WidgetId,
    entries: Vec<Entry>,
}

impl SoundsWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let window = Window {
            empty: false,
            copied: false,
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            words: None,
        };
        let id = tree.add(parent, window);
        let scroll = tree.add(id, ScrollArea::new("Sounds in this song").gap(GAP));
        let copy = tree.add(id, Button::new("Copy as text").width(COPY_WIDTH));
        let close = tree.add(id, Button::new("Close").width(CLOSE_WIDTH));
        Self {
            id,
            scroll,
            copy,
            close,
            entries: Vec::new(),
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Where the keyboard goes when it opens.
    pub fn first(&self) -> WidgetId {
        self.entries.first().map_or(self.close, |entry| entry.text)
    }

    /// Shows these sounds, with what has been typed about them.
    pub fn show<'a>(
        &mut self,
        tree: &mut Tree,
        all: &[Used],
        note: impl Fn(&str) -> Option<&'a SoundNote>,
        services: &mut Services,
    ) {
        for entry in self.entries.drain(..) {
            tree.remove(entry.row, services);
        }
        for used in all {
            let own = match &used.from {
                From::Own { file } => Some(file.clone()),
                From::Pack(_) => None,
            };
            let row = tree.add(self.scroll, SoundRow);
            let words = [used.title(), used.users(), used.origin()];
            let text = tree.add(row, SoundText::new(words, used.missing));
            let own = own.map(|file| {
                let typed = note(&file).cloned().unwrap_or_default();
                let boxes = [("Source", typed.source), ("Licence", typed.licence)];
                let boxes = boxes.map(|(label, typed)| {
                    let field = tree.add(row, TextField::new(label, "Not known"));
                    tree.change::<TextField>(field, services, |field, ctx| {
                        field.set_text(&typed, ctx);
                    });
                    field
                });
                (file, boxes)
            });
            self.entries.push(Entry { row, text, own });
        }
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        (window.empty, window.copied) = (all.is_empty(), false);
    }

    /// Says that the text is on the clipboard.
    pub fn copied(&self, tree: &mut Tree) {
        if let Some(window) = tree.get_mut::<Window>(self.id) {
            window.copied = true;
        }
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id {
            return (*action == Action::Closed).then_some(Asked::Close);
        }
        let pressed = *action == Action::Pressed;
        if id == self.copy {
            return pressed.then_some(Asked::Copy);
        }
        if id == self.close {
            return pressed.then_some(Asked::Close);
        }
        for (place, entry) in self.entries.iter().enumerate() {
            if id == entry.text {
                return pressed.then_some(Asked::Show(place));
            }
            let Some((file, boxes)) = &entry.own else {
                continue;
            };
            if boxes.contains(&id) && *action == Action::TextChanged {
                let [source, licence] = boxes.map(|id| {
                    let field = tree.get::<TextField>(id);
                    let text = field.map_or("", TextField::text);
                    text.chars().take(SoundNote::MOST).collect()
                });
                let note = SoundNote { source, licence };
                return Some(Asked::Typed(file.clone(), note));
            }
        }
        None
    }

    /// The parts of the sound at this place: what is clicked to show it, and its boxes.
    #[cfg(test)]
    pub fn entry(&self, place: usize) -> (WidgetId, Option<[WidgetId; 2]>) {
        let entry = &self.entries[place];
        (entry.text, entry.own.as_ref().map(|(_, boxes)| *boxes))
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn buttons(&self) -> [WidgetId; 2] {
        [self.copy, self.close]
    }
}

struct Window {
    empty: bool,
    copied: bool,
    card: Rect,
    /// The title, and the line for a song without sounds, and the one after copying.
    words: Option<[TextLayout; 3]>,
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let height = TALLEST.min(max.h - 2.0 * GAP);
        let [x, y] = [(max.w - width) / 2.0, (max.h - height) / 2.0];
        self.card = Rect::new(x, y, width, height);
        if self.words.is_none() {
            self.words = Some(
                [
                    ("Sounds in this song", look::STRONG_TEXT),
                    ("This song uses no recordings.", look::TEXT),
                    ("Copied.", look::SMALL_TEXT),
                ]
                .map(|(text, style)| ctx.text.layout(text, style, None)),
            );
        }
        if let [scroll, copy, close] = ctx.children()[..] {
            let room = Size::new(width - 2.0 * INSET, height - HEAD - FOOT);
            ctx.layout_child(scroll, room);
            ctx.place_child(scroll, x + INSET, y + HEAD);
            let foot = y + height - look::CONTROL_HEIGHT - 12.0;
            ctx.layout_child(copy, Size::new(COPY_WIDTH, look::CONTROL_HEIGHT));
            ctx.place_child(copy, x + INSET, foot);
            ctx.layout_child(close, Size::new(CLOSE_WIDTH, look::CONTROL_HEIGHT));
            ctx.place_child(close, x + width - INSET - CLOSE_WIDTH, foot);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Closed),
            // Nothing behind it is clicked. A click beside the card closes it.
            Event::PointerDown { point, .. } => {
                if !self.card.contains(point) {
                    ctx.emit(Action::Closed);
                }
            }
            Event::PointerUp { .. }
            | Event::PointerMove { .. }
            | Event::SecondaryDown { .. }
            | Event::Scroll { .. } => {}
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
        let Some([title, empty, copied]) = &self.words else {
            return;
        };
        let at =
            |x: f32, y: f32, layout: &TextLayout| Rect::new(x, y, layout.width(), layout.height());
        let x = card.x + INSET;
        let top = card.y + (HEAD - title.height()) / 2.0;
        draw_text(scene, title, at(x, top, title), theme.text());
        if self.empty {
            let top = card.y + HEAD + GAP;
            draw_text(scene, empty, at(x, top, empty), theme.faint_text());
        }
        if self.copied {
            let left = x + COPY_WIDTH + GAP;
            let middle = card.y + card.h - 12.0 - look::CONTROL_HEIGHT / 2.0;
            let top = middle - copied.height() / 2.0;
            draw_text(scene, copied, at(left, top, copied), theme.faint_text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Sounds in this song");
    }
}

/// One sound: its words, and below them the boxes for a file of one's own.
struct SoundRow;

impl Widget for SoundRow {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let children = ctx.children().to_vec();
        let Some((text, boxes)) = children.split_first() else {
            return Size::new(max.w, 0.0);
        };
        let mut height = ctx.layout_child(*text, Size::new(max.w, f32::INFINITY)).h;
        ctx.place_child(*text, 0.0, 0.0);
        if let [source, licence] = boxes[..] {
            // Room for the rings around them.
            let edge = look::RING_REACH;
            let width = (max.w - 2.0 * edge - GAP) / 2.0;
            // As tall as each asks to be, with its name above it.
            let size = Size::new(width, f32::INFINITY);
            let mut tallest = 0.0_f32;
            for (field, left) in [(source, edge), (licence, edge + width + GAP)] {
                tallest = tallest.max(ctx.layout_child(field, size).h);
                ctx.place_child(field, left, height);
            }
            height += tallest + edge;
        }
        Size::new(max.w, height)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let rect = ctx.rect();
        let line = Rect::new(rect.x, rect.y + rect.h - 1.0, rect.w, 1.0);
        scene.fill(line, 0.0, ctx.theme().field_edge());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Sound");
    }
}

/// The words about one sound. A click shows what plays it.
struct SoundText {
    words: [String; 3],
    missing: bool,
    held: bool,
    shaped: Option<(f32, [TextLayout; 3])>,
}

impl SoundText {
    fn new(words: [String; 3], missing: bool) -> Self {
        Self {
            words,
            missing,
            held: false,
            shaped: None,
        }
    }
}

const PADDING: f32 = 6.0;

impl Widget for SoundText {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let room = (max.w - 2.0 * PADDING).max(1.0);
        if self.shaped.as_ref().is_none_or(|(width, _)| *width != room) {
            let styles = [look::STRONG_TEXT, look::SMALL_TEXT, look::SMALL_TEXT];
            let mut styles = styles.into_iter();
            // Long names and lists of tracks go on to more lines, so that nothing is cut off.
            let words = self.words.each_ref().map(|text| {
                let style = styles.next().expect("there is one for each");
                ctx.text.layout(text, style, Some(room))
            });
            self.shaped = Some((room, words));
        }
        let words = self.shaped.iter().flat_map(|(_, words)| words);
        let height: f32 = words.map(TextLayout::height).sum();
        Size::new(max.w, height + 2.0 * PADDING)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                self.held = true;
            }
            Event::PointerUp { point } if self.held => {
                self.held = false;
                if ctx.contains(point) {
                    ctx.emit(Action::Pressed);
                }
            }
            Event::PointerCancel => self.held = false,
            Event::KeyDown {
                key: Key::Enter | Key::Space,
                modifiers,
                repeat,
            } if !modifiers.command => {
                if !repeat {
                    ctx.emit(Action::Pressed);
                }
            }
            Event::Access(Request::Press) => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        if ctx.hovered() {
            scene.fill(rect, look::RADIUS, theme.control_hovered());
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, rect, look::RADIUS);
        }
        let Some((_, words)) = &self.shaped else {
            return;
        };
        let first = if self.missing {
            theme.recording()
        } else {
            theme.text()
        };
        let colors = [first, theme.faint_text(), theme.faint_text()];
        let mut y = rect.y + PADDING;
        for (layout, color) in words.iter().zip(colors) {
            let area = Rect::new(rect.x + PADDING, y, layout.width(), layout.height());
            draw_text(scene, layout, area, color);
            y += layout.height();
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.words.join(". "));
        node.add_action(accesskit::Action::Click);
        node.add_action(accesskit::Action::Focus);
    }
}
