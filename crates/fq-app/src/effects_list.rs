//! The list of every effect in the song, which the Mixer shows on "All effects".
//!
//! Like the strips, it never changes the song. [`rows`] says what to list, and the widget turns
//! what people do into [`Asked`]s.

use std::collections::{BTreeSet, HashMap};

use fq_devices::{arpeggiator, effect_presets::effect_presets};
use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_model::{DeviceId, Effect, PadId, Song, Track, TrackId};
use fq_ui::{
    accesskit, look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
};

use crate::effect_row::{EFFECTS, known_effect, names};

/// How tall each heading and effect is.
pub const ROW: f32 = 28.0;
/// The part at the left of a row that switches the effect.
pub const DOT_WIDTH: f32 = 32.0;
/// Where an effect's name starts, and how far past it a click still opens it.
const NAME_START: f32 = DOT_WIDTH;
const NAME_END: f32 = 8.0;
const DOT: f32 = 10.0;
const BETWEEN: f32 = 12.0;
const BAR: f32 = 6.0;
/// Kept free for the scroll bar.
const STRIP: f32 = 12.0;
const SHORTEST_BAR: f32 = 24.0;
/// How far the pointer moves before an effect is picked up.
const PICK_UP: f32 = 4.0;
const NOT_AVAILABLE: &str = "Not available";
pub const NONE: &str = "No effects to show.";

/// One effect, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: DeviceId,
    pub track: TrackId,
    pub pad: Option<PadId>,
    /// Where it is among the effects of its track or pad.
    pub place: usize,
    pub name: String,
    /// Its ready-made setting, or in a list by kind, where it is.
    pub detail: String,
    pub on: bool,
    /// The effect on notes, which stays first, as on its card.
    pub fixed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    /// A track, a pad or a kind of effect.
    Heading(String),
    Effect(Entry),
}

/// The name of an effect's ready-made setting, as its card says it, if it has any.
fn setting(effect: &Effect) -> &'static str {
    let chosen = effect.sound().preset();
    let mut presets = effect_presets(effect.kind()).iter();
    let found = match chosen {
        // Nothing chosen is the first.
        None => presets.next(),
        Some(id) => presets.find(|preset| preset.id.0 == id.0),
    };
    found.map_or("", |preset| preset.name)
}

/// The effects of one track or pad.
fn entries<'a>(
    track: TrackId,
    pad: Option<PadId>,
    after_synth: bool,
    effects: impl Iterator<Item = (DeviceId, &'a Effect)>,
) -> Vec<(Entry, &'a str)> {
    let row: Vec<_> = effects.collect();
    let names = names(&row, after_synth);
    let entries = row.iter().zip(names).enumerate();
    entries
        .map(|(place, ((id, effect), name))| {
            let known = known_effect(effect.kind()).is_some();
            let entry = Entry {
                id: *id,
                track,
                pad,
                place,
                name: if known { name } else { NOT_AVAILABLE.into() },
                detail: setting(effect).into(),
                on: effect.is_on(),
                fixed: effect.kind() == arpeggiator::ID,
            };
            (entry, effect.kind())
        })
        .collect()
}

/// What to list: every effect whose name, setting, track or pad has these letters, under the
/// track or pad that has it, or with `by_kind`, under what kind of effect it is.
pub fn rows(song: &Song, letters: &str, by_kind: bool) -> Vec<Row> {
    let letters = letters.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&letters);
    // Each track or pad, with its name, and whether the name has the letters.
    let mut owners = Vec::new();
    for (id, track) in song.tracks() {
        let name = track.info().name.clone();
        let track_has = has(&name);
        let synth = track.kind() == Track::SYNTH;
        let own = entries(id, None, synth, track.effects());
        owners.push((name.clone(), track_has, true, own));
        for (pad_id, pad) in track.pads() {
            let own = entries(id, Some(pad_id), false, pad.effects());
            let pad_has = track_has || has(&pad.info().name);
            let name = format!("{name} · {}", pad.info().name);
            owners.push((name, pad_has, false, own));
        }
    }
    let matches =
        |owner_has: bool, entry: &Entry| owner_has || has(&entry.name) || has(&entry.detail);
    if !by_kind {
        let mut rows = Vec::new();
        for (name, owner_has, is_track, own) in owners {
            let shown: Vec<_> = own
                .into_iter()
                .filter(|(entry, _)| matches(owner_has, entry))
                .collect();
            // A pad without effects is left out, because a kit has many.
            if !shown.is_empty() || (is_track && owner_has) {
                rows.push(Row::Heading(name));
                rows.extend(shown.into_iter().map(|(entry, _)| Row::Effect(entry)));
            }
        }
        return rows;
    }
    let all: Vec<_> = owners
        .into_iter()
        .flat_map(|(name, owner_has, _, own)| {
            let own = own
                .into_iter()
                .filter(|(entry, _)| matches(owner_has, entry));
            let own: Vec<_> = own
                .map(|(mut entry, kind)| {
                    entry.detail.clone_from(&name);
                    (entry, kind)
                })
                .collect();
            own
        })
        .collect();
    let mut rows = Vec::new();
    // Those of "+ Effect" in its order, then any other that this version can play.
    let mut kinds: Vec<(String, Option<&str>)> = EFFECTS
        .iter()
        .map(|(name, kind)| ((*name).into(), Some(*kind)))
        .collect();
    for (_, kind) in &all {
        if !kinds.iter().any(|(_, listed)| *listed == Some(*kind))
            && let Some(device) = known_effect(kind)
        {
            kinds.push((device.descriptor().name.to_string(), Some(*kind)));
        }
    }
    kinds.push((NOT_AVAILABLE.into(), None));
    for (name, kind) in kinds {
        let of_kind: Vec<_> = all
            .iter()
            .filter(|(_, other)| match kind {
                Some(kind) => *other == kind,
                None => known_effect(other).is_none(),
            })
            .collect();
        if !of_kind.is_empty() {
            rows.push(Row::Heading(format!("{name} ({})", of_kind.len())));
            rows.extend(
                of_kind
                    .into_iter()
                    .map(|(entry, _)| Row::Effect(entry.clone())),
            );
        }
    }
    rows
}

/// What someone asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Switch(DeviceId),
    /// Show its card.
    Open(DeviceId),
    /// Put it at this place of its track or pad.
    Move(DeviceId, usize),
    Remove(Vec<DeviceId>),
    /// Back to the strips.
    Close,
}

#[derive(Clone, Copy)]
struct Press {
    id: DeviceId,
    from: [f32; 2],
    /// A release here opens its card.
    on_name: bool,
    dragging: bool,
    /// Where it would go.
    over: Option<DeviceId>,
}

#[derive(Default)]
pub struct EffectsList {
    rows: Vec<Row>,
    /// The list is by track, so that an effect can be dragged.
    by_track: bool,
    chosen: BTreeSet<DeviceId>,
    /// The one that keys act on.
    cursor: Option<DeviceId>,
    /// Where choosing several started.
    anchor: Option<DeviceId>,
    scroll: f32,
    height: f32,
    width: f32,
    press: Option<Press>,
    /// While the scroll bar is dragged, how far below its top it is held.
    held_bar: Option<f32>,
    asked: Option<Asked>,
    shaped: HashMap<(String, bool), TextLayout>,
}

impl EffectsList {
    pub fn set_rows(&mut self, rows: Vec<Row>, by_track: bool) {
        self.by_track = by_track;
        if rows == self.rows {
            return;
        }
        // What is at the top stays there, if it is still listed.
        let top = (self.scroll / ROW) as usize;
        let kept = (self.scroll > 0.0).then(|| self.rows.get(top)).flatten();
        let place = kept.and_then(|kept| {
            rows.iter().position(|row| match (row, kept) {
                (Row::Effect(a), Row::Effect(b)) => a.id == b.id,
                (a, b) => a == b,
            })
        });
        if let Some(place) = place {
            self.scroll += (place as f32 - top as f32) * ROW;
        }
        let cursor_was = self.cursor.and_then(|id| self.row_of(id));
        self.rows = rows;
        let there: BTreeSet<_> = self.entries().map(|entry| entry.id).collect();
        self.chosen.retain(|id| there.contains(id));
        self.anchor = self.anchor.filter(|id| there.contains(id));
        if self.cursor.is_some_and(|id| !there.contains(&id)) {
            // The one that took its place, so that Delete can be pressed again.
            let from = cursor_was.unwrap_or(0);
            let next = self.rows.iter().skip(from).find_map(effect_id);
            self.cursor = next.or_else(|| self.rows.iter().rev().find_map(effect_id));
            self.chosen.extend(self.cursor);
        }
        self.press = None;
        self.scroll_to(self.scroll);
    }

    #[cfg(test)]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    #[cfg(test)]
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    pub fn take_asked(&mut self) -> Option<Asked> {
        self.asked.take()
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.rows.iter().filter_map(|row| match row {
            Row::Effect(entry) => Some(entry),
            Row::Heading(_) => None,
        })
    }

    fn entry(&self, id: DeviceId) -> Option<&Entry> {
        self.entries().find(|entry| entry.id == id)
    }

    fn row_of(&self, id: DeviceId) -> Option<usize> {
        self.rows.iter().position(|row| effect_id(row) == Some(id))
    }

    fn row_at(&self, y: f32) -> Option<&Row> {
        if !(0.0..self.height).contains(&y) {
            return None;
        }
        self.rows.get(((y + self.scroll) / ROW) as usize)
    }

    /// Where the middle of a part of an effect's row is, from the left and top of the list.
    #[cfg(test)]
    pub fn point_of(&self, id: DeviceId, x: f32) -> Option<[f32; 2]> {
        let row = self.row_of(id)?;
        Some([x, row as f32 * ROW + ROW / 2.0 - self.scroll])
    }

    fn furthest(&self) -> f32 {
        (self.rows.len() as f32 * ROW - self.height).max(0.0)
    }

    fn scroll_to(&mut self, scroll: f32) -> bool {
        let scroll = scroll.clamp(0.0, self.furthest());
        let moved = scroll != self.scroll;
        self.scroll = scroll;
        moved
    }

    /// The top and length of the scroll bar, if not everything fits.
    fn bar(&self) -> Option<(f32, f32)> {
        let furthest = self.furthest();
        if furthest <= 0.0 || self.height <= 0.0 {
            return None;
        }
        let length = self.height * self.height / (self.rows.len() as f32 * ROW);
        let length = length.max(SHORTEST_BAR).min(self.height);
        Some(((self.height - length) * self.scroll / furthest, length))
    }

    fn drag_bar(&mut self, top: f32) {
        if let Some((_, length)) = self.bar()
            && self.height > length
        {
            self.scroll_to(top / (self.height - length) * self.furthest());
        }
    }

    /// Chooses this one, alone, or with Command or Shift, among others.
    fn choose(&mut self, id: DeviceId, modifiers: Modifiers) {
        if modifiers.shift {
            let from = self.anchor.or(self.cursor).unwrap_or(id);
            let ids: Vec<_> = self.entries().map(|entry| entry.id).collect();
            let place = |id| ids.iter().position(|other| *other == id).unwrap_or(0);
            let (a, b) = (place(from), place(id));
            self.chosen = ids[a.min(b)..=a.max(b)].iter().copied().collect();
            self.anchor = Some(from);
        } else if modifiers.command {
            if !self.chosen.remove(&id) {
                self.chosen.insert(id);
            }
            self.anchor = Some(id);
        } else {
            self.chosen = BTreeSet::from([id]);
            self.anchor = Some(id);
        }
        self.cursor = Some(id);
    }

    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked = Some(asked);
        ctx.emit(Action::Pressed);
    }

    fn reveal(&mut self, ctx: &mut EventCtx) {
        let Some(row) = self.cursor.and_then(|id| self.row_of(id)) else {
            return;
        };
        let mut top = row as f32 * ROW;
        // The heading above the first of a group comes with it.
        if row > 0 && matches!(self.rows[row - 1], Row::Heading(_)) {
            top -= ROW;
        }
        let bottom = (row as f32 + 1.0) * ROW;
        self.scroll_to(self.scroll.min(top).max(bottom - self.height));
        ctx.redraw();
    }

    /// The effect of the same track or pad that a drag is over.
    fn target(&self, dragged: DeviceId, y: f32) -> Option<DeviceId> {
        let from = self.entry(dragged)?;
        let Row::Effect(to) = self.row_at(y)? else {
            return None;
        };
        let same = (to.track, to.pad) == (from.track, from.pad);
        let movable = !from.fixed && !to.fixed;
        (same && movable && to.id != dragged).then_some(to.id)
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, ctx: &mut EventCtx) -> Handled {
        if key == Key::Escape {
            self.ask(Asked::Close, ctx);
            return Handled::Yes;
        }
        let ids: Vec<_> = self.entries().map(|entry| entry.id).collect();
        let Some(last) = ids.len().checked_sub(1) else {
            return Handled::No;
        };
        let at = self
            .cursor
            .and_then(|id| ids.iter().position(|other| *other == id));
        let page = ((self.height / ROW) as usize).max(1);
        let to = match (key, at) {
            (Key::Up | Key::Down, Some(_)) if modifiers.word => {
                let Some(entry) = self.cursor.and_then(|id| self.entry(id)) else {
                    return Handled::Yes;
                };
                let (id, place) = (entry.id, entry.place);
                let to = if key == Key::Up {
                    place.checked_sub(1)
                } else {
                    Some(place + 1)
                };
                if let Some(to) = to
                    && self.by_track
                {
                    self.ask(Asked::Move(id, to), ctx);
                }
                return Handled::Yes;
            }
            (Key::Home, _) => 0,
            (Key::End, _) => last,
            (Key::Down | Key::PageDown, None) => 0,
            (Key::Up | Key::PageUp, None) => last,
            (Key::Down, Some(i)) => (i + 1).min(last),
            (Key::PageDown, Some(i)) => (i + page).min(last),
            (Key::Up, Some(i)) => i.saturating_sub(1),
            (Key::PageUp, Some(i)) => i.saturating_sub(page),
            (Key::Enter, Some(i)) => {
                self.ask(Asked::Open(ids[i]), ctx);
                return Handled::Yes;
            }
            (Key::Space, Some(i)) => {
                self.ask(Asked::Switch(ids[i]), ctx);
                return Handled::Yes;
            }
            (Key::Delete | Key::Backspace, _) if !self.chosen.is_empty() => {
                let chosen = self.chosen.iter().copied().collect();
                self.ask(Asked::Remove(chosen), ctx);
                return Handled::Yes;
            }
            _ => return Handled::No,
        };
        let modifiers = Modifiers {
            command: false,
            ..modifiers
        };
        self.choose(ids[to], modifiers);
        self.reveal(ctx);
        Handled::Yes
    }

    fn shape(&mut self, ctx: &mut LayoutCtx) {
        let mut wanted = vec![(NONE.to_owned(), false)];
        for row in &self.rows {
            match row {
                Row::Heading(text) => wanted.push((text.clone(), true)),
                Row::Effect(entry) => {
                    wanted.push((entry.name.clone(), false));
                    wanted.push((entry.detail.clone(), false));
                }
            }
        }
        for (text, strong) in wanted {
            let style = if strong {
                look::STRONG_TEXT
            } else {
                look::TEXT
            };
            self.shaped
                .entry((text, strong))
                .or_insert_with_key(|(text, _)| ctx.text.layout(text, style, None));
        }
    }

    fn name_width(&self, name: &str) -> f32 {
        let shaped = self.shaped.get(&(name.to_owned(), false));
        shaped.map_or(0.0, TextLayout::width)
    }
}

fn effect_id(row: &Row) -> Option<DeviceId> {
    match row {
        Row::Effect(entry) => Some(entry.id),
        Row::Heading(_) => None,
    }
}

impl Widget for EffectsList {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        (self.width, self.height) = (max.w, max.h);
        self.shape(ctx);
        self.scroll_to(self.scroll);
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown {
                point: [x, y],
                modifiers,
                ..
            } => {
                ctx.request_focus();
                ctx.redraw();
                if x >= self.width - STRIP && self.bar().is_some() {
                    let (top, length) = self.bar().unwrap_or_default();
                    let held = if (top..top + length).contains(&y) {
                        y - top
                    } else {
                        length / 2.0
                    };
                    self.held_bar = Some(held);
                    self.drag_bar(y - held);
                    return Handled::Yes;
                }
                let Some(Row::Effect(entry)) = self.row_at(y) else {
                    return Handled::Yes;
                };
                let (id, width) = (entry.id, self.name_width(&entry.name));
                let picks = modifiers.command || modifiers.shift;
                if x < DOT_WIDTH && !picks {
                    self.ask(Asked::Switch(id), ctx);
                    return Handled::Yes;
                }
                // A press on one of those chosen keeps them all, for a drag or Delete.
                if picks || !self.chosen.contains(&id) {
                    self.choose(id, modifiers);
                }
                self.cursor = Some(id);
                let on_name = (NAME_START..NAME_START + width + NAME_END).contains(&x);
                self.press = (!picks).then_some(Press {
                    id,
                    from: [x, y],
                    on_name,
                    dragging: false,
                    over: None,
                });
            }
            Event::PointerMove { point: [x, y] } => {
                if let Some(held) = self.held_bar {
                    self.drag_bar(y - held);
                    ctx.redraw();
                    return Handled::Yes;
                }
                let Some(mut press) = self.press else {
                    return Handled::No;
                };
                let moved = (x - press.from[0]).hypot(y - press.from[1]);
                press.dragging |= self.by_track && moved > PICK_UP;
                if press.dragging {
                    // Past an end, the list scrolls to show more.
                    if y < ROW / 2.0 {
                        self.scroll_to(self.scroll - ROW / 2.0);
                    } else if y > self.height - ROW / 2.0 {
                        self.scroll_to(self.scroll + ROW / 2.0);
                    }
                    press.over = self.target(press.id, y);
                    ctx.redraw();
                }
                self.press = Some(press);
            }
            Event::PointerUp { point: [x, y] } => {
                if self.held_bar.take().is_some() {
                    ctx.redraw();
                    return Handled::Yes;
                }
                let Some(press) = self.press.take() else {
                    return Handled::No;
                };
                ctx.redraw();
                if press.dragging {
                    let over = self.target(press.id, y).and_then(|id| self.entry(id));
                    if let Some(place) = over.map(|entry| entry.place) {
                        self.ask(Asked::Move(press.id, place), ctx);
                    }
                } else {
                    self.chosen = BTreeSet::from([press.id]);
                    self.anchor = Some(press.id);
                    let still = self.row_at(y).and_then(effect_id) == Some(press.id);
                    if press.on_name && still && ctx.contains([x, y]) {
                        self.ask(Asked::Open(press.id), ctx);
                    }
                }
            }
            Event::PointerCancel => {
                (self.press, self.held_bar) = (None, None);
                ctx.redraw();
            }
            Event::Scroll { delta, .. } => {
                if !self.scroll_to(self.scroll + delta[1]) {
                    return Handled::No;
                }
                ctx.redraw();
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                return self.key(key, modifiers, ctx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let text = |scene: &mut Scene, key: (&str, bool), x: f32, y: f32, color| {
            if let Some(layout) = self.shaped.get(&(key.0.to_owned(), key.1)) {
                let origin = [x, y + (ROW - layout.height()) / 2.0];
                scene.push(Primitive::Text {
                    layout: layout.clone(),
                    origin,
                    color,
                });
            }
        };
        scene.push_clip(area);
        if self.rows.is_empty() {
            text(scene, (NONE, false), area.x, area.y, theme.faint_text());
        }
        let first = (self.scroll / ROW) as usize;
        let count = (self.height / ROW).ceil() as usize + 1;
        for (place, row) in self.rows.iter().enumerate().skip(first).take(count) {
            let y = area.y + place as f32 * ROW - self.scroll;
            let whole = Rect::new(area.x, y, (area.w - STRIP).max(0.0), ROW);
            let entry = match row {
                Row::Heading(heading) => {
                    text(scene, (heading, true), area.x, y, theme.text());
                    continue;
                }
                Row::Effect(entry) => entry,
            };
            if self.chosen.contains(&entry.id) {
                scene.fill(whole, look::NOTE_RADIUS, theme.chosen_row());
            }
            let dot = Rect::new(
                area.x + (DOT_WIDTH - DOT) / 2.0,
                y + (ROW - DOT) / 2.0,
                DOT,
                DOT,
            );
            if entry.on {
                scene.fill(dot, DOT / 2.0, theme.accent());
            } else {
                scene.push(Primitive::Quad {
                    rect: dot,
                    radius: DOT / 2.0,
                    fill: fq_gfx::Color::TRANSPARENT,
                    border: 1.5,
                    border_color: theme.faint_text(),
                });
            }
            let x = area.x + NAME_START;
            let color = if entry.on {
                theme.text()
            } else {
                theme.faint_text()
            };
            text(scene, (&entry.name, false), x, y, color);
            let x = x + self.name_width(&entry.name) + BETWEEN;
            text(scene, (&entry.detail, false), x, y, theme.faint_text());
            let over = self.press.and_then(|press| press.over);
            if over == Some(entry.id) {
                // Dragged down, it lands after this one.
                let dragged = self.press.and_then(|press| self.entry(press.id));
                let below = dragged.is_some_and(|dragged| dragged.place < entry.place);
                let top = if below { y + ROW - 2.0 } else { y };
                let line = Rect::new(area.x, top, whole.w, 2.0);
                scene.fill(line, 0.0, theme.accent());
            }
            if ctx.shows_ring() && self.cursor == Some(entry.id) {
                let inside = Rect::new(
                    whole.x + look::RING_REACH,
                    y + look::RING_REACH,
                    whole.w - 2.0 * look::RING_REACH,
                    ROW - 2.0 * look::RING_REACH,
                );
                look::ring(scene, theme, inside, look::NOTE_RADIUS);
            }
        }
        if let Some((top, length)) = self.bar() {
            let bar = Rect::new(area.x + area.w - BAR, area.y + top, BAR, length);
            scene.fill(bar, BAR / 2.0, theme.field_edge());
        }
        scene.pop_clip();
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.press.is_some_and(|press| press.dragging) {
            return PointerShape::Grabbing;
        }
        match self.row_at(at.point[1]) {
            Some(Row::Effect(entry)) => {
                let width = self.name_width(&entry.name);
                if at.point[0] < NAME_START + width + NAME_END {
                    PointerShape::Hand
                } else {
                    PointerShape::Usual
                }
            }
            _ => PointerShape::Usual,
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::List);
        node.set_label("All effects");
    }
}
