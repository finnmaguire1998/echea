//! The way that a synth's sound takes, above its cards: what changes the notes, the waves, each
//! panel and effect, and the speakers. A press on a name brings its card into view.
//!
//! With two waves, a panel for only one is on the line of that wave, and the two lines meet
//! after the last of those. With more there is one line, which starts with a number for each
//! wave, and a panel that does not change all of them has theirs after its name.

use std::array;

use fq_devices::controls::MOST_WAVES;
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use crate::{
    card::Name,
    control::drop_in,
    effect_row::ON_NOTES,
    shell::MARGIN,
    song_area::draw_text,
    synth_panels::{State, WAVE_NAMES, Waves},
    wave_button::WaveButton,
};

pub const HEIGHT: f32 = 56.0;
/// It leaves when the panel is lower than this.
pub const LEAST_ROOM: f32 = 300.0;
/// Of each name.
const STOP: f32 = 26.0;
/// How far the names of the two waves are above and below the middle.
const APART: f32 = 12.0;
const WAVE: f32 = 22.0;
/// The lines from the waves to where they meet.
const MEET: f32 = 26.0;
const LINE: f32 = 14.0;
const THICK: f32 = 2.0;
const SPEAKERS: &str = "Speakers";
const MORE: &str = "…";
/// Before the numbers of more than two waves, how far apart those are, and what follows them.
const WAVES: &str = "Waves";
const BEFORE_TITLE: f32 = 8.0;
const BEFORE_NUMBERS: f32 = 6.0;
const BETWEEN_NUMBERS: f32 = 2.0;
const AFTER_NUMBERS: f32 = 4.0;
/// Between the speakers and the button.
const GAP: f32 = 16.0;

/// A panel or an effect on the map.
pub struct Stop {
    pub name: String,
    pub on: bool,
    /// The waves that go through it, or `None` for every wave.
    pub waves: Option<Waves>,
}

/// What a press on the map is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Either name while there are two waves.
    Waves,
    /// The number of a wave.
    Wave(usize),
    /// A panel or an effect, counted from the first.
    Stop(usize),
}

pub struct RouteMap {
    /// What changes the notes, before the waves.
    notes: WidgetId,
    /// Whether that is on, or `None` if the track has none.
    notes_on: Option<bool>,
    /// The names of the two waves, and then as many as have been needed.
    names: Vec<WidgetId>,
    /// How many of them are for the panels and effects of this track.
    count: usize,
    /// "+ Add panel".
    add: WidgetId,
    /// The place of the track's colour.
    color: u8,
    /// The number of each wave, for a sound with more than two.
    numbers: [WidgetId; MOST_WAVES],
    waves: [State; MOST_WAVES],
    /// The only wave of each stop, if it has one and there are two lines.
    only: Vec<Option<usize>>,
    /// The last layout placed these, from the map's own left.
    boxes: Vec<Rect>,
    /// The same for what changes the notes.
    notes_box: Option<Rect>,
    /// Where the lines of the waves begin, where they turn to each other, and where they meet.
    meets: [f32; 3],
    /// Where each line after that is.
    lines: Vec<[f32; 2]>,
    /// Before the numbers.
    title: Option<TextLayout>,
    title_at: f32,
    speakers: Option<TextLayout>,
    speakers_at: f32,
    more: Option<TextLayout>,
    /// Where "…" is, if some names have no room.
    more_at: Option<f32>,
}

impl RouteMap {
    /// Adds the map below `parent`. `button` makes the one that adds a panel, below
    /// the map. Returns the map and that button.
    pub fn add(
        tree: &mut Tree,
        parent: WidgetId,
        button: impl FnOnce(&mut Tree, WidgetId) -> WidgetId,
    ) -> (WidgetId, WidgetId) {
        let map = Self {
            notes: parent,
            notes_on: None,
            notes_box: None,
            names: Vec::new(),
            count: 0,
            add: parent,
            color: 0,
            numbers: [parent; MOST_WAVES],
            waves: [State::On, State::On, State::Hidden, State::Hidden],
            only: Vec::new(),
            boxes: Vec::new(),
            meets: [0.0; 3],
            lines: Vec::new(),
            title: None,
            title_at: 0.0,
            speakers: None,
            speakers_at: 0.0,
            more: None,
            more_at: None,
        };
        let id = tree.add(parent, map);
        let notes = tree.add(id, Name::new(ON_NOTES.0));
        let numbers = array::from_fn(|wave| tree.add(id, WaveButton::number(wave)));
        let waves = [0, 1].map(|wave| tree.add(id, Name::new(WAVE_NAMES[wave])));
        let add = button(tree, id);
        let map = tree.get_mut::<Self>(id).expect("the map was just added");
        (map.notes, map.names) = (notes, waves.into());
        (map.numbers, map.add) = (numbers, add);
        (id, add)
    }

    /// Shows these stops after the waves. `notes` is whether what changes the notes is on, if
    /// there is any. Returns whether anything changed.
    pub fn show(
        tree: &mut Tree,
        id: WidgetId,
        (color, notes): (u8, Option<bool>),
        waves: [State; MOST_WAVES],
        stops: &[Stop],
    ) -> bool {
        let Some(map) = tree.get_mut::<Self>(id) else {
            return false;
        };
        let (mut names, add, notes_name) = (map.names.clone(), map.add, map.notes);
        let numbers = map.numbers;
        let mut changed = std::mem::replace(&mut map.notes_on, notes) != notes;
        while names.len() < stops.len() + 2 {
            names.push(tree.add(id, Name::new("")));
            // The button stays last for Tab.
            tree.move_child(add, 1 + numbers.len() + names.len());
        }
        if let Some((name, on)) = tree.get_mut::<Name>(notes_name).zip(notes) {
            changed |= name.show(ON_NOTES.0, on);
        }
        let has_lines = has_two_lines(&waves);
        let only = |stop: &Stop| {
            let waves = stop.waves.filter(|_| has_lines)?;
            waves.iter().position(|has| *has)
        };
        let only: Vec<_> = stops.iter().map(only).collect();
        for (wave, (id, state)) in numbers.into_iter().zip(waves).enumerate() {
            let number = tree.get_mut::<WaveButton>(id);
            let number = number.expect("this widget is a number");
            changed |= number.show(color, true, state == State::Off);
            let name = names.get(wave).filter(|_| wave < 2);
            if let Some(name) = name.and_then(|id| tree.get_mut::<Name>(*id)) {
                changed |= name.show(WAVE_NAMES[wave], state != State::Off);
                changed |= set_wave(name, Some((color, wave)));
            }
        }
        for ((widget, stop), only) in names.iter().skip(2).zip(stops).zip(&only) {
            let widget = tree.get_mut::<Name>(*widget);
            let widget = widget.expect("this widget is a name");
            changed |= widget.show(&stop.name, stop.on);
            changed |= set_wave(widget, only.map(|wave| (color, wave)));
            let numbers = stop.waves.filter(|_| !has_lines);
            changed |= widget.show_after(numbers.map(|waves| (numbers_of(waves), color)));
        }
        let Some(map) = tree.get_mut::<Self>(id) else {
            return changed;
        };
        changed |=
            (map.count, map.color, map.waves, &map.only) != (stops.len(), color, waves, &only);
        (map.names, map.count, map.color) = (names, stops.len(), color);
        (map.waves, map.only) = (waves, only);
        changed
    }

    /// What this widget is, if it is a name or a number of the map.
    pub fn place_of(&self, id: WidgetId) -> Option<Place> {
        if let Some(wave) = self.numbers.iter().position(|number| *number == id) {
            return Some(Place::Wave(wave));
        }
        let mut names = self.names.iter().take(self.count + 2);
        let place = names.position(|name| *name == id)?;
        Some(place.checked_sub(2).map_or(Place::Waves, Place::Stop))
    }

    /// How long the lines are from what changes the notes to the waves.
    fn after_notes(&self) -> f32 {
        if has_two_lines(&self.waves) {
            MEET
        } else {
            LINE
        }
    }

    /// Puts the names of two waves below each other, or the numbers of more in a line. They
    /// start at `from`. Returns where they end.
    fn lay_waves(&mut self, ctx: &mut LayoutCtx, from: f32, middle: f32) -> f32 {
        let any = Size::new(f32::INFINITY, WAVE);
        if has_two_lines(&self.waves) {
            let waves = [self.names[0], self.names[1]];
            let widths = waves.map(|id| ctx.layout_child(id, any).w);
            let wave = widths[0].max(widths[1]);
            for (id, way) in waves.iter().zip([-1.0, 1.0]) {
                let y = middle + way * APART - WAVE / 2.0;
                drop_in(ctx, *id, Size::new(wave, WAVE), from, y);
            }
            return from + wave;
        }
        let shape = || ctx.text.layout(WAVES, look::STRONG_TEXT, None);
        let title = self.title.get_or_insert_with(shape).width();
        self.title_at = from + BEFORE_TITLE;
        let mut x = self.title_at + title + BEFORE_NUMBERS;
        for (id, state) in self.numbers.iter().zip(self.waves) {
            if state != State::Hidden {
                let width = ctx.layout_child(*id, any).w;
                ctx.place_child(*id, x, middle - WAVE / 2.0);
                x += width + BETWEEN_NUMBERS;
            }
        }
        x - BETWEEN_NUMBERS + AFTER_NUMBERS
    }

    /// The name of what changes the notes.
    pub fn notes(&self) -> WidgetId {
        self.notes
    }

    #[cfg(test)]
    pub fn shown(&self) -> Vec<WidgetId> {
        let stops = &self.names[2..self.boxes.len() + 2];
        let waves = self.numbers.iter().zip(self.waves);
        let waves = waves.filter(|(_, state)| *state != State::Hidden);
        let mut shown: Vec<_> = if has_two_lines(&self.waves) {
            self.names[..2].into()
        } else {
            waves.map(|(id, _)| *id).collect()
        };
        shown.extend(stops);
        shown
    }

    #[cfg(test)]
    pub fn leaves_some_out(&self) -> bool {
        self.more_at.is_some()
    }
}

/// Each of two waves has a line of its own until they meet.
fn has_two_lines(waves: &[State; MOST_WAVES]) -> bool {
    waves[2..].iter().all(|state| *state == State::Hidden)
}

fn numbers_of(waves: Waves) -> String {
    let places = (1..).zip(waves).filter(|(_, has)| *has);
    let numbers: Vec<_> = places.map(|(number, _)| number.to_string()).collect();
    numbers.join(" ")
}

/// Returns whether that is a change.
fn set_wave(name: &mut Name, wave: Option<(u8, usize)>) -> bool {
    std::mem::replace(&mut name.wave, wave) != wave
}

impl Widget for RouteMap {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let middle = max.h / 2.0;
        let button = Size::new(max.w, look::CONTROL_HEIGHT);
        let add = ctx.layout_child(self.add, button);
        ctx.place_child(self.add, max.w - MARGIN - add.w, middle - add.h / 2.0);

        let mut shape = |words: &str| ctx.text.layout(words, look::SMALL_TEXT, None);
        let speakers = self.speakers.get_or_insert_with(|| shape(SPEAKERS)).width();
        let more = self.more.get_or_insert_with(|| shape(MORE)).width();

        let notes_end = self.notes_on.map(|_| {
            let any = Size::new(f32::INFINITY, STOP);
            let size = Size::new(ctx.layout_child(self.notes, any).w, STOP);
            let y = middle - STOP / 2.0;
            drop_in(ctx, self.notes, size, MARGIN, y);
            self.notes_box = Some(Rect::new(MARGIN, y, size.w, STOP));
            MARGIN + size.w + self.after_notes()
        });
        if notes_end.is_none() {
            self.notes_box = None;
        }
        let mut x = self.lay_waves(ctx, notes_end.unwrap_or(MARGIN), middle);
        let start = x;
        // How much room the lines of two waves need to meet.
        let room_to_meet = if has_two_lines(&self.waves) {
            MEET
        } else {
            0.0
        };

        let stops = &self.names[2..][..self.count];
        let any = Size::new(f32::INFINITY, STOP);
        let widths: Vec<_> = stops
            .iter()
            .map(|id| ctx.layout_child(*id, any).w)
            .collect();
        let room = max.w - MARGIN - add.w - GAP - (LINE + GAP / 2.0 + speakers);
        let all: f32 = widths.iter().map(|width| LINE + width).sum();
        let is_full = x + room_to_meet + all > room;
        let room = if is_full { room - LINE - more } else { room };

        (self.boxes, self.lines, self.more_at) = (Vec::new(), Vec::new(), None);
        // How many come before the waves meet.
        let apart = self.only.iter().rposition(Option::is_some);
        let apart = apart.map_or(0, |last| last + 1);
        let mut meets = None;
        let meet = |x: &mut f32| {
            let turn = *x;
            *x += room_to_meet;
            [start, turn, *x]
        };
        for (place, (id, width)) in stops.iter().zip(widths).enumerate() {
            if place == apart {
                meets = Some(meet(&mut x));
            }
            let still_to_meet = if place < apart { room_to_meet } else { 0.0 };
            if x + LINE + width + still_to_meet > room {
                // One without room is not laid out, which hides it.
                break;
            }
            if place >= apart {
                self.lines.push([x, x + LINE]);
            }
            x += LINE;
            let (y, h) = match self.only[place] {
                Some(wave) => (middle + [-APART, APART][wave] - WAVE / 2.0, WAVE),
                // Across both lines.
                None if place < apart => (middle - APART - WAVE / 2.0, 2.0 * APART + WAVE),
                None => (middle - STOP / 2.0, STOP),
            };
            drop_in(ctx, *id, Size::new(width, h), x, y);
            self.boxes.push(Rect::new(x, y, width, h));
            x += width;
        }
        self.meets = meets.unwrap_or_else(|| meet(&mut x));
        if is_full {
            self.lines.push([x, x + LINE]);
            x += LINE;
            self.more_at = Some(x);
            x += more;
        }
        self.lines.push([x, x + LINE]);
        self.speakers_at = x + LINE + GAP / 2.0;
        max
    }

    fn event(&mut self, _: &mut EventCtx, _: &Event) -> Handled {
        Handled::No
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let middle = area.y + area.h / 2.0;
        let mut line = |from: [f32; 2], to: [f32; 2], color: Color| {
            scene.push(Primitive::Line {
                from: [area.x + from[0], middle + from[1]],
                to: [area.x + to[0], middle + to[1]],
                width: THICK,
                color,
            });
        };
        let strong = theme.track(self.color);
        if let Some(place) = self.notes_box {
            let from = place.x + place.w;
            if has_two_lines(&self.waves) {
                for way in [-APART, APART] {
                    let to = from + MEET - GAP / 4.0;
                    line([from, 0.0], [to, way], theme.faint_text());
                }
            } else {
                line([from, 0.0], [from + LINE, 0.0], theme.faint_text());
            }
        }
        let [start, turn, end] = self.meets;
        let bend = turn + MEET / 3.0;
        let lines = [-APART, APART].into_iter().zip(self.waves).enumerate();
        for (wave, (way, state)) in lines.filter(|_| has_two_lines(&self.waves)) {
            let color = if state == State::On {
                theme.wave(self.color, wave)
            } else {
                theme.field_edge()
            };
            line([start, way], [bend, way], color);
            line([bend, way], [end, 0.0], color);
        }
        for [from, to] in &self.lines {
            line([*from, 0.0], [*to, 0.0], strong);
        }
        for place in self.notes_box.iter().chain(&self.boxes) {
            scene.push(Primitive::Quad {
                rect: Rect::new(area.x + place.x, area.y + place.y, place.w, place.h),
                radius: look::RADIUS,
                fill: theme.card(),
                border: 1.0,
                border_color: theme.field_edge(),
            });
        }
        let words = |x: f32| Rect::new(area.x + x, area.y, area.w, area.h);
        if let Some(text) = self.title.as_ref().filter(|_| !has_two_lines(&self.waves)) {
            draw_text(scene, text, words(self.title_at), theme.text());
        }
        if let Some(text) = &self.speakers {
            draw_text(scene, text, words(self.speakers_at), theme.faint_text());
        }
        if let (Some(text), Some(x)) = (&self.more, self.more_at) {
            draw_text(scene, text, words(x), theme.faint_text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_label("The way the sound takes");
    }
}
