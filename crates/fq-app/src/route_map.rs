//! The way that a synth's sound takes, above its cards: the two waves, each panel and effect,
//! and the speakers. A panel for only one wave is on the line of that wave, and the two lines
//! meet after the last of those. What changes the notes is before the waves. A press on a name brings its card into view.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use crate::{
    card::Name, control::drop_in, effect_row::ON_NOTES, shell::MARGIN, song_area::draw_text,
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
/// Between the speakers and the button.
const GAP: f32 = 16.0;

/// A panel or an effect on the map.
pub struct Stop {
    pub name: String,
    pub on: bool,
    /// The place of the only wave that goes through it, or `None` for both.
    pub wave: Option<usize>,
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
    /// Whether each wave and each stop is on.
    on: Vec<bool>,
    /// The only wave of each stop, if it has one.
    only: Vec<Option<usize>>,
    /// The last layout placed these, from the map's own left.
    boxes: Vec<Rect>,
    /// The same for what changes the notes.
    notes_box: Option<Rect>,
    /// Where the lines of the waves begin, where they turn to each other, and where they meet.
    meets: [f32; 3],
    /// Where each line after that is.
    lines: Vec<[f32; 2]>,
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
            on: Vec::new(),
            only: Vec::new(),
            boxes: Vec::new(),
            meets: [0.0; 3],
            lines: Vec::new(),
            speakers: None,
            speakers_at: 0.0,
            more: None,
            more_at: None,
        };
        let id = tree.add(parent, map);
        let notes = tree.add(id, Name::new(ON_NOTES.0));
        let waves = ["Wave 1", "Wave 2"].map(|name| tree.add(id, Name::new(name)));
        let add = button(tree, id);
        let map = tree.get_mut::<Self>(id).expect("the map was just added");
        (map.notes, map.names, map.add) = (notes, waves.into(), add);
        (id, add)
    }

    /// Shows these stops after the waves. `notes` is whether what changes the notes is on, if
    /// there is any. Returns whether anything changed.
    pub fn show(
        tree: &mut Tree,
        id: WidgetId,
        (color, notes): (u8, Option<bool>),
        wave_2: bool,
        stops: &[Stop],
    ) -> bool {
        let Some(map) = tree.get_mut::<Self>(id) else {
            return false;
        };
        let (mut names, add, notes_name) = (map.names.clone(), map.add, map.notes);
        let mut changed = std::mem::replace(&mut map.notes_on, notes) != notes;
        while names.len() < stops.len() + 2 {
            names.push(tree.add(id, Name::new("")));
            // The button stays last for Tab.
            tree.move_child(add, names.len() + 1);
        }
        if let Some((name, on)) = tree.get_mut::<Name>(notes_name).zip(notes) {
            changed |= name.show(ON_NOTES.0, on);
        }
        let all = [("Wave 1", true, Some(0)), ("Wave 2", wave_2, Some(1))];
        let after = stops.iter();
        let after = after.map(|stop| (stop.name.as_str(), stop.on, stop.wave));
        for (widget, (name, on, wave)) in names.iter().zip(all.into_iter().chain(after)) {
            let widget = tree.get_mut::<Name>(*widget);
            let widget = widget.expect("this widget is a name");
            changed |= widget.show(name, on);
            let wave = wave.map(|wave| (color, wave));
            changed |= std::mem::replace(&mut widget.wave, wave) != wave;
        }
        let on = [true, wave_2]
            .into_iter()
            .chain(stops.iter().map(|stop| stop.on));
        let on: Vec<_> = on.collect();
        let only: Vec<_> = stops.iter().map(|stop| stop.wave).collect();
        let Some(map) = tree.get_mut::<Self>(id) else {
            return changed;
        };
        changed |= (map.count, map.color, &map.on, &map.only) != (stops.len(), color, &on, &only);
        (map.names, map.count, map.color, map.on) = (names, stops.len(), color, on);
        map.only = only;
        changed
    }

    /// Which name this widget is: 0 and 1 are the waves, and the stops come after them.
    pub fn place_of(&self, id: WidgetId) -> Option<usize> {
        let mut names = self.names.iter().take(self.count + 2);
        names.position(|name| *name == id)
    }

    /// The name of what changes the notes.
    pub fn notes(&self) -> WidgetId {
        self.notes
    }

    #[cfg(test)]
    pub fn shown(&self) -> &[WidgetId] {
        &self.names[..self.boxes.len() + 2]
    }

    #[cfg(test)]
    pub fn leaves_some_out(&self) -> bool {
        self.more_at.is_some()
    }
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

        let (waves, stops) = self.names.split_at(2);
        let any = |h| Size::new(f32::INFINITY, h);
        let widths = [waves[0], waves[1]].map(|id| ctx.layout_child(id, any(WAVE)).w);
        let wave = widths[0].max(widths[1]);
        let mut x = MARGIN;
        self.notes_box = self.notes_on.map(|_| {
            let size = Size::new(ctx.layout_child(self.notes, any(STOP)).w, STOP);
            let y = middle - STOP / 2.0;
            drop_in(ctx, self.notes, size, x, y);
            x += size.w + MEET;
            Rect::new(x - size.w - MEET, y, size.w, STOP)
        });
        for (id, way) in waves.iter().zip([-1.0, 1.0]) {
            let y = middle + way * APART - WAVE / 2.0;
            drop_in(ctx, *id, Size::new(wave, WAVE), x, y);
        }
        x += wave;
        let start = x;

        let stops = &stops[..self.count];
        let widths: Vec<_> = stops
            .iter()
            .map(|id| ctx.layout_child(*id, any(STOP)).w)
            .collect();
        let room = max.w - MARGIN - add.w - GAP - (LINE + GAP / 2.0 + speakers);
        let all: f32 = widths.iter().map(|width| LINE + width).sum();
        let is_full = x + MEET + all > room;
        let room = if is_full { room - LINE - more } else { room };

        (self.boxes, self.lines, self.more_at) = (Vec::new(), Vec::new(), None);
        // How many come before the waves meet.
        let apart = self.only.iter().rposition(Option::is_some);
        let apart = apart.map_or(0, |last| last + 1);
        let mut meets = None;
        let meet = |x: &mut f32| {
            let turn = *x;
            *x += MEET;
            [start, turn, *x]
        };
        for (place, (id, width)) in stops.iter().zip(widths).enumerate() {
            if place == apart {
                meets = Some(meet(&mut x));
            }
            let still_to_meet = if place < apart { MEET } else { 0.0 };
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
            for way in [-APART, APART] {
                let to = from + MEET - GAP / 4.0;
                line([from, 0.0], [to, way], theme.faint_text());
            }
        }
        let [start, turn, end] = self.meets;
        let bend = turn + MEET / 3.0;
        for (wave, (way, on)) in [-APART, APART].into_iter().zip(&self.on).enumerate() {
            let color = if *on {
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
