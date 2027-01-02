//! The window where notes are written: about the whole song, or about one track or clip.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_model::Jot;
use fq_ui::{
    accesskit,
    button::Button,
    look,
    text_area::TextArea,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId,
    },
};

use crate::song_area::draw_text;

const WIDTH: f32 = 520.0;
/// The tallest that the window of a whole song is, and of one note.
const SONG_HEIGHT: f32 = 440.0;
const NOTE_HEIGHT: f32 = 240.0;
const HEAD: f32 = 36.0;
const LABEL: f32 = 18.0;
const FOOT: f32 = 48.0;
const INSET: f32 = 16.0;
const GAP: f32 = 8.0;
const LINE: f32 = 28.0;
const BUTTON_WIDTH: f32 = 96.0;
/// What marks a thing as done.
pub const DONE: &str = "✓ ";

/// What the window of a whole song has, in order.
const SONG: [(Jot, &str, &str); 4] = [
    (Jot::Title, "Title", "What the song is called"),
    (Jot::Artist, "Artist", "Who made it"),
    (Jot::Notes, "Notes", "Anything to remember about this song"),
    (Jot::Tasks, "To do", "One thing on each line"),
];

#[derive(Clone, Copy)]
pub struct JotWindow {
    id: WidgetId,
    /// One for each of [`SONG`].
    song: [WidgetId; 4],
    /// For a track or a clip.
    one: WidgetId,
    tick: WidgetId,
    close: WidgetId,
}

/// What someone did in it.
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    /// Typed in the box of this.
    Typed(Jot),
    Tick,
    Close,
}

impl JotWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let window = Window {
            about: None,
            title: String::new(),
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            labels: Vec::new(),
            shaped: None,
        };
        let id = tree.add(parent, window);
        let area = |label: &str, hint: &str, jot: Jot| {
            TextArea::new(label, hint, jot.most()).without_undo()
        };
        let song = SONG.map(|(jot, label, hint)| tree.add(id, area(label, hint, jot)));
        let one = area(
            "Note",
            "A note shows when the pointer rests on the name",
            Jot::Track(fq_model::TrackId::new(0)),
        );
        let one = tree.add(id, one);
        let tick = tree.add(id, Button::new("Tick line"));
        let close = tree.add(id, Button::new("Close"));
        Self {
            id,
            song,
            one,
            tick,
            close,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// The box of this, if the window shows it.
    pub fn area(&self, tree: &Tree, of: Jot) -> Option<WidgetId> {
        match tree.get::<Window>(self.id)?.about {
            Some(about) => (about == of).then_some(self.one),
            None => SONG
                .iter()
                .position(|(jot, ..)| *jot == of)
                .map(|i| self.song[i]),
        }
    }

    /// Everything that the window has a box for.
    pub fn shown(&self, tree: &Tree) -> Vec<Jot> {
        let about = tree.get::<Window>(self.id).and_then(|window| window.about);
        about.map_or_else(|| SONG.map(|(jot, ..)| jot).to_vec(), |about| vec![about])
    }

    /// Makes it about one track or clip, or about the whole song with `None`. Returns where
    /// the keyboard goes.
    pub fn open(&self, tree: &mut Tree, about: Option<Jot>, title: String) -> WidgetId {
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        window.about = about;
        window.title = title;
        window.shaped = None;
        if about.is_some() {
            self.one
        } else {
            self.song[2]
        }
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id || id == self.close {
            let close = *action == Action::Closed || *action == Action::Pressed;
            return close.then_some(Asked::Close);
        }
        if id == self.tick {
            return (*action == Action::Pressed).then_some(Asked::Tick);
        }
        if *action != Action::TextChanged {
            return None;
        }
        if id == self.one {
            return tree.get::<Window>(self.id)?.about.map(Asked::Typed);
        }
        let place = self.song.iter().position(|area| *area == id)?;
        Some(Asked::Typed(SONG[place].0))
    }

    #[cfg(test)]
    pub fn buttons(&self) -> [WidgetId; 2] {
        [self.tick, self.close]
    }
}

struct Window {
    /// The track or clip that it is about. `None` for the whole song.
    about: Option<Jot>,
    title: String,
    card: Rect,
    /// Where each name goes, from the top left of the window.
    labels: Vec<[f32; 2]>,
    shaped: Option<(f32, TextLayout, Vec<TextLayout>)>,
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let tallest = if self.about.is_some() {
            NOTE_HEIGHT
        } else {
            SONG_HEIGHT
        };
        let height = tallest.min(max.h - GAP);
        let [x, y] = [(max.w - width) / 2.0, (max.h - height) / 2.0];
        self.card = Rect::new(x, y, width, height);
        if self.shaped.as_ref().is_none_or(|(old, ..)| *old != width) {
            let title = crate::track_list::shorten(
                &self.title,
                look::STRONG_TEXT,
                width - 2.0 * INSET,
                ctx.text,
            )
            .1;
            let names: Vec<&str> = match self.about {
                Some(_) => Vec::new(),
                None => SONG.map(|(_, name, _)| name).to_vec(),
            };
            let names = names
                .iter()
                .map(|name| ctx.text.layout(name, look::SMALL_TEXT, None))
                .collect();
            self.shaped = Some((width, title, names));
        }
        self.labels.clear();
        let [song @ .., one, tick, close] = <[WidgetId; 7]>::try_from(ctx.children().to_vec())
            .expect("the window has seven widgets");
        let (left, room) = (x + INSET, width - 2.0 * INSET);
        let place = |ctx: &mut LayoutCtx, id, at: [f32; 2], size: Size| {
            ctx.layout_child(id, size);
            ctx.place_child(id, at[0], at[1]);
        };
        let foot = y + height - look::CONTROL_HEIGHT - 10.0;
        let button = Size::new(BUTTON_WIDTH, look::CONTROL_HEIGHT);
        let top = y + HEAD;
        if self.about.is_some() {
            let size = Size::new(room, (height - HEAD - FOOT).max(LINE));
            place(ctx, one, [left, top], size);
        } else {
            let half = (room - GAP) / 2.0;
            for (i, across) in [left, left + half + GAP].into_iter().enumerate() {
                self.labels.push([across, top]);
                place(ctx, song[i], [across, top + LABEL], Size::new(half, LINE));
            }
            let top = top + LABEL + LINE + GAP / 2.0;
            let each = ((y + height - FOOT - top) / 2.0 - LABEL - GAP / 2.0).max(LINE);
            for (i, id) in song[2..].iter().enumerate() {
                let top = top + i as f32 * (LABEL + each + GAP / 2.0);
                self.labels.push([left, top]);
                place(ctx, *id, [left, top + LABEL], Size::new(room, each));
            }
            place(ctx, tick, [left, foot], button);
        }
        let right = x + width - INSET - BUTTON_WIDTH;
        place(ctx, close, [right, foot], button);
        // The boxes that the other kind of window has are out of sight.
        max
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
            Event::Scroll { .. } => {}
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
        let Some((_, title, names)) = &self.shaped else {
            return;
        };
        let top = card.y + (HEAD - title.height()) / 2.0;
        let area = Rect::new(card.x + INSET, top, title.width(), title.height());
        draw_text(scene, title, area, theme.text());
        for (name, [x, y]) in names.iter().zip(&self.labels) {
            let area = Rect::new(all.x + x, all.y + y, name.width(), name.height());
            draw_text(scene, name, area, theme.faint_text());
        }
    }

    fn holds_focus(&self) -> bool {
        true
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label(self.title.as_str());
    }
}
