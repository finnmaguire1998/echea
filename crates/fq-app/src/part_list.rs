//! "Your parts" in the Instruments panel: a row for each part that is kept.
//!
//! It never changes the song or the disk. It shows what the studio tells it to, and keeps
//! what was asked of it until [`PartList::take_asked`].

use fq_gfx::{Color, Rect, Scene, TextLayout};
use fq_time::TICKS_PER_QUARTER;
use fq_ui::{
    accesskit, look,
    menu::MenuItem,
    scroll::STRIP,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
};

use crate::{
    instruments::{BUTTON, INSET, Pull, ROW_INSET},
    parts_folder::Saved,
    song_area::draw_text,
    track_list::shorten,
};

/// The height of the words above the rows.
pub const HEADING: f32 = 24.0;
/// The height of a part's row.
pub const ROW: f32 = 40.0;
/// The picture of its notes.
const PICTURE: [f32; 2] = [36.0, 26.0];
const GAP: f32 = 8.0;
/// The space to the right of ⋯.
const RIGHT: f32 = 8.0;

/// What someone asked of a row, counted from 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    /// ▸ or ‖, or the right arrow.
    Play(usize),
    /// Enter.
    Add(usize),
    /// ⋯, the other button, or Shift and Enter.
    Menu(usize),
    /// It is being dragged, and is at this point of the window.
    Dragged(usize, [f32; 2]),
    /// The drag ended. `false` if it was given up.
    Dropped(bool),
}

/// What of a row is pressed or under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    Play,
    More,
}

/// What a row's menu does, in the order of its items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Play,
    Add,
    Notes,
    Rename,
    Remove,
}

pub const CHOICES: [Choice; 5] = [
    Choice::Play,
    Choice::Add,
    Choice::Notes,
    Choice::Rename,
    Choice::Remove,
];

/// The menu of a part. `notes_to` is the chosen track, if it can take only the notes.
pub fn menu_items(plays: bool, usable: bool, notes_to: Option<&str>) -> Vec<MenuItem> {
    let items = CHOICES.map(|choice| {
        let item = match choice {
            Choice::Play if plays => MenuItem::new("Stop"),
            Choice::Play => MenuItem::new("Play"),
            Choice::Add => MenuItem::new("Add as a new track"),
            Choice::Notes => match notes_to {
                Some(track) => MenuItem::new(format!("Add only the notes to {track}")),
                None => MenuItem::new("Add only the notes").disabled(),
            },
            Choice::Rename => return MenuItem::new("Rename…").line_above(),
            Choice::Remove => return MenuItem::new("Move to the Bin"),
        };
        if usable { item } else { item.disabled() }
    });
    items.to_vec()
}

/// Such as "2 bars · 120 BPM".
pub fn about(saved: &Saved) -> String {
    match &saved.look {
        Ok(look) => {
            let bar = 4 * TICKS_PER_QUARTER;
            let bars = look.length as f64 / bar as f64;
            let plural = if bars == 1.0 { "" } else { "s" };
            let bars = (bars * 100.0).round() / 100.0;
            let bpm = (look.bpm * 100.0).round() / 100.0;
            format!("{bars} bar{plural} · {bpm} BPM")
        }
        Err(why) => (*why).to_owned(),
    }
}

/// Its children are the menu of a row.
///
/// It sends [`Action::Pressed`] when something was asked.
#[derive(Default)]
pub struct PartList {
    parts: Vec<Saved>,
    /// The part that is heard.
    playing: Option<usize>,
    /// The row that the keyboard is at.
    cursor: usize,
    pointer: Option<[f32; 2]>,
    press: Option<(usize, Part, Pull)>,
    /// Where the menu of a row was asked for.
    menu_at: [f32; 2],
    asked: Vec<Asked>,
    shaped: Option<(f32, Vec<[TextLayout; 2]>, TextLayout)>,
}

impl PartList {
    pub fn parts(&self) -> &[Saved] {
        &self.parts
    }

    /// How tall it is with all of its rows.
    pub fn height(count: usize) -> f32 {
        HEADING + count as f32 * ROW
    }

    pub fn show(&mut self, parts: &[Saved]) {
        if self.parts != parts {
            self.parts = parts.to_vec();
            self.cursor = self.cursor.min(parts.len().saturating_sub(1));
            self.press = None;
            self.shaped = None;
        }
    }

    /// Returns whether that changed.
    pub fn show_playing(&mut self, playing: Option<usize>) -> bool {
        std::mem::replace(&mut self.playing, playing) != playing
    }

    /// The keyboard goes to this row next.
    pub fn go_to(&mut self, place: usize) {
        self.cursor = place.min(self.parts.len().saturating_sub(1));
    }

    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.asked)
    }

    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked.push(asked);
        ctx.emit(Action::Pressed);
    }

    fn usable(&self, place: usize) -> bool {
        self.parts.get(place).is_some_and(|part| part.look.is_ok())
    }

    /// The width of a row, in a list this wide.
    fn full(width: f32) -> f32 {
        width + look::RING_REACH + STRIP
    }

    /// The row at a point, and what of it is there. `x` is from the left of the panel.
    fn at(&self, [x, y]: [f32; 2], width: f32) -> Option<(usize, Part)> {
        let place = (y >= HEADING).then_some(((y - HEADING) / ROW) as usize)?;
        if place >= self.parts.len() {
            return None;
        }
        let more = width - RIGHT - BUTTON;
        let part = if x >= more && x < more + BUTTON {
            Part::More
        } else if x >= more - BUTTON && x < more && self.usable(place) {
            Part::Play
        } else {
            Part::Name
        };
        Some((place, part))
    }

    fn top(place: usize) -> f32 {
        HEADING + place as f32 * ROW
    }

    /// Asks for the menu of a row, below its ⋯.
    fn open_menu(&mut self, place: usize, at: Option<[f32; 2]>, ctx: &mut EventCtx) {
        self.cursor = place;
        let below = || {
            let x = Self::full(ctx.size().w) - RIGHT - BUTTON - look::RING_REACH;
            [x, Self::top(place + 1)]
        };
        self.menu_at = at.unwrap_or_else(below);
        self.ask(Asked::Menu(place), ctx);
    }

    fn key(&mut self, key: Key, shift: bool, ctx: &mut EventCtx) -> Handled {
        let Some(last) = self.parts.len().checked_sub(1) else {
            return Handled::No;
        };
        match key {
            Key::Up if !shift => self.cursor = self.cursor.saturating_sub(1),
            Key::Down if !shift => self.cursor = (self.cursor + 1).min(last),
            Key::Right if !shift => self.ask(Asked::Play(self.cursor), ctx),
            Key::Enter if shift => self.open_menu(self.cursor, None, ctx),
            Key::Enter => self.ask(Asked::Add(self.cursor), ctx),
            _ => return Handled::No,
        }
        let top = Self::top(self.cursor);
        ctx.show_area(Rect::new(0.0, top, ctx.size().w, ROW));
        ctx.redraw();
        Handled::Yes
    }

    fn give_up(&mut self, ctx: &mut EventCtx) {
        if self.press.take().is_some_and(|(_, _, pull)| pull.dragging) {
            self.ask(Asked::Dropped(false), ctx);
        }
        ctx.redraw();
    }
}

impl Widget for PartList {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = Self::full(max.w);
        let stale = self.shaped.as_ref().is_none_or(|shaped| shaped.0 != width);
        if stale {
            let room = width - INSET - PICTURE[0] - 2.0 * GAP - 2.0 * BUTTON - RIGHT;
            let rows = self.parts.iter().map(|part| {
                let name = shorten(&part.name, look::TEXT, room, ctx.text).1;
                let about = shorten(&about(part), look::SMALL_TEXT, room, ctx.text).1;
                [name, about]
            });
            let rows = rows.collect();
            let heading = ctx.text.layout("Your parts", look::SMALL_TEXT, None);
            self.shaped = Some((width, rows, heading));
        }
        if let [menu] = ctx.children()[..] {
            ctx.layout_child(menu, Size::new(0.0, 0.0));
            ctx.place_child(menu, self.menu_at[0], self.menu_at[1]);
        }
        Size::new(max.w, Self::height(self.parts.len()))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let width = Self::full(ctx.size().w);
        let inside = |[x, y]: [f32; 2]| [x + look::RING_REACH, y];
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                let at = self.at(inside(point), width);
                self.press = at.map(|(place, part)| (place, part, Pull::new(point)));
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                if self.pointer.replace(point) != Some(point) {
                    ctx.redraw();
                }
                let usable = self.press.is_some_and(|(place, _, _)| self.usable(place));
                if let Some((place, part, pull)) = &mut self.press
                    && pull.moved(point, usable && *part == Part::Name)
                {
                    let place = *place;
                    self.ask(Asked::Dragged(place, point), ctx);
                }
            }
            Event::PointerUp { point } => {
                let Some((place, part, pull)) = self.press.take() else {
                    return Handled::No;
                };
                ctx.redraw();
                if pull.dragging {
                    self.asked.push(Asked::Dragged(place, point));
                    self.ask(Asked::Dropped(true), ctx);
                } else if self.at(inside(point), width) == Some((place, part)) {
                    self.cursor = place;
                    match part {
                        Part::More => self.open_menu(place, None, ctx),
                        Part::Play => self.ask(Asked::Play(place), ctx),
                        Part::Name => {}
                    }
                }
            }
            Event::SecondaryDown { point, .. } => {
                let Some((place, _)) = self.at(inside(point), width) else {
                    return Handled::No;
                };
                self.open_menu(place, Some(point), ctx);
            }
            Event::PointerCancel => self.give_up(ctx),
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.press.is_some() => self.give_up(ctx),
            Event::KeyDown { key, modifiers, .. } => {
                let shift = modifiers.shift;
                let plain = Modifiers {
                    shift: false,
                    ..modifiers
                };
                if plain != Modifiers::default() {
                    return Handled::No;
                }
                return self.key(key, shift, ctx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let width = Self::full(rect.w);
        let left = rect.x - look::RING_REACH;
        let Some((_, rows, heading)) = &self.shaped else {
            return;
        };
        let text =
            |x: f32, y: f32, layout: &TextLayout| Rect::new(x, y, layout.width(), layout.height());
        let y = rect.y + (HEADING - heading.height()) / 2.0;
        draw_text(
            scene,
            heading,
            text(left + INSET, y, heading),
            theme.faint_text(),
        );
        let hovered = self.pointer.filter(|_| ctx.hovered());
        let hovered = hovered.and_then(|[x, y]| self.at([x + look::RING_REACH, y], width));
        for (place, [name, about]) in rows.iter().enumerate() {
            let top = rect.y + Self::top(place);
            if hovered.is_some_and(|(under, _)| under == place) {
                let row = Rect::new(left + ROW_INSET, top, width - 2.0 * ROW_INSET, ROW);
                scene.fill(row, look::RADIUS, theme.chosen_row());
            }
            let [wide, high] = PICTURE;
            let picture = Rect::new(left + INSET, top + (ROW - high) / 2.0, wide, high);
            scene.fill(picture, look::NOTE_RADIUS, theme.control());
            if let Ok(look) = &self.parts[place].look {
                for &[start, length, above] in &look.notes {
                    let x = picture.x + 1.0 + start * (wide - 2.0);
                    let note = (length * (wide - 2.0)).min(picture.x + wide - x).max(1.0);
                    let y = picture.y + 2.0 + (1.0 - above) * (high - 6.0);
                    scene.fill(Rect::new(x, y, note, 2.0), 0.0, theme.text());
                }
            }
            let x = picture.x + wide + GAP;
            let lines = name.height() + about.height();
            let y = top + (ROW - lines) / 2.0;
            draw_text(scene, name, text(x, y, name), theme.text());
            let under = text(x, y + name.height(), about);
            draw_text(scene, about, under, theme.faint_text());
            let more = left + width - RIGHT - BUTTON;
            let color = |part| {
                if hovered == Some((place, part)) {
                    theme.text()
                } else {
                    theme.faint_text()
                }
            };
            let middle = top + ROW / 2.0;
            if self.usable(place) {
                let centre = [more - BUTTON / 2.0, middle];
                mark(
                    scene,
                    centre,
                    self.playing == Some(place),
                    color(Part::Play),
                );
            }
            dots(scene, [more + BUTTON / 2.0, middle], color(Part::More));
        }
        if ctx.shows_ring() && !self.parts.is_empty() {
            let reach = look::RING_REACH;
            let row = Rect::new(
                left + reach,
                rect.y + Self::top(self.cursor) + reach,
                width - 2.0 * reach,
                ROW - 2.0 * reach,
            );
            look::ring(scene, theme, row, look::NOTE_RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let [x, y] = at.point;
        let under = self.at([x + look::RING_REACH, y], Self::full(at.size.w));
        if under.is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Your parts");
    }
}

/// ▸, or ‖ while it plays.
fn mark(scene: &mut Scene, [x, y]: [f32; 2], playing: bool, color: Color) {
    if playing {
        for across in [-4.0, 1.5] {
            scene.fill(Rect::new(x + across, y - 5.0, 2.5, 10.0), 0.0, color);
        }
        return;
    }
    // A triangle of upright lines.
    for step in 0..8 {
        let half = 5.0 - step as f32 * 0.65;
        let bar = Rect::new(x - 3.5 + step as f32, y - half, 1.0, 2.0 * half);
        scene.fill(bar, 0.0, color);
    }
}

/// ⋯.
fn dots(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    for across in [-5.0, 0.0, 5.0] {
        let dot = Rect::new(x + across - 1.25, y - 1.25, 2.5, 2.5);
        scene.fill(dot, 1.25, color);
    }
}

#[cfg(test)]
impl PartList {
    /// Where a part of a row is, from the top left of the list.
    pub fn point_of(place: usize, part: Part, width: f32) -> [f32; 2] {
        let x = match part {
            Part::Name => INSET,
            Part::Play => Self::full(width) - RIGHT - BUTTON * 1.5,
            Part::More => Self::full(width) - RIGHT - BUTTON / 2.0,
        };
        [x - look::RING_REACH, Self::top(place) + ROW / 2.0]
    }
}
