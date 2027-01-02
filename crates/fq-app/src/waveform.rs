//! The picture of a sound in the Sound tab, with the edges of the part that plays.
//!
//! It never changes the song. It keeps what someone asked for until the studio takes it,
//! because the places of edges are exact samples, which no [`Action`] can carry.

use std::{cell::Cell, rc::Rc};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_model::{DeviceId, Zone};
use fq_ui::{
    accesskit,
    graph::WORDS,
    look,
    timeline::Axis,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

use crate::loader::Prepared;

/// It is at least this wide, if the panel is.
pub const WIDTH: f32 = 480.0;
/// Free at each side, so that an edge there is easy to hold.
const ROOM: f32 = 12.0;
/// Free above and below, for the ring around a handle.
const ABOVE: f32 = 5.0;
/// How far from its line an edge can be held.
const REACH: f32 = 10.0;
const LINE: f32 = 2.0;
/// The part of a handle that points into the part that plays.
const HANDLE: [f32; 2] = [10.0, 5.0];
/// How wide one sample is at most.
const CLOSEST: f64 = 8.0;
/// Small enough for the longest sound to fit.
const FURTHEST: f64 = 1e-9;
/// In samples. Far more than the places in the longest sound are wrong by.
const ROUNDING: f64 = 1e-3;
/// How much finer a drag is with Shift.
const FINE: f64 = 10.0;

/// A side of the part that plays, or of its loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    LoopStart,
    LoopEnd,
    End,
}

impl Edge {
    /// From left to right.
    pub const ALL: [Self; 4] = [Self::Start, Self::LoopStart, Self::LoopEnd, Self::End];

    fn name(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::LoopStart => "Loop start",
            Self::LoopEnd => "Loop end",
            Self::End => "End",
        }
    }

    fn is_loop(self) -> bool {
        matches!(self, Self::LoopStart | Self::LoopEnd)
    }

    /// What plays is at its right.
    fn is_first(self) -> bool {
        matches!(self, Self::Start | Self::LoopStart)
    }

    /// Where it is in this zone. The sampler keeps a loop inside the part that plays.
    pub fn of(self, zone: &Zone) -> u64 {
        let inside = |place: u64| place.min(zone.end).max(zone.start);
        match self {
            Self::Start => zone.start,
            Self::LoopStart => inside(zone.loop_start),
            Self::LoopEnd => inside(zone.loop_end),
            Self::End => zone.end,
        }
    }
}

/// The zone after this edge moved here, or as near as it can.
pub fn with_edge(zone: &Zone, edge: Edge, to: u64) -> Zone {
    let frames = zone.sound.frames;
    let least = Zone::SHORTEST.min(frames);
    let mut new = zone.clone();
    match edge {
        Edge::Start => new.start = to.min(zone.end.saturating_sub(least)),
        Edge::End => new.end = to.min(frames).max(zone.start.saturating_add(least)),
        Edge::LoopStart => new.loop_start = to.min(Edge::LoopEnd.of(zone).saturating_sub(least)),
        Edge::LoopEnd => new.loop_end = to.max(Edge::LoopStart.of(zone).saturating_add(least)),
    }
    // The part pushes its loop along.
    let (start, end) = (new.start, new.end);
    new.loop_end = new.loop_end.min(end).max(start.saturating_add(least));
    new.loop_start = new.loop_start.min(new.loop_end - least).max(start);
    new
}

/// The same, but a zone whose edge cannot move there stays exactly as it is.
fn moved(zone: &Zone, edge: Edge, to: u64) -> Zone {
    let new = with_edge(zone, edge, to);
    let is_same = to == edge.of(zone) || edge.of(&new) == edge.of(zone);
    if is_same { zone.clone() } else { new }
}

/// Such as "0.032 s" or "1 min 3.250 s".
fn time(place: u64, sample_rate: u32) -> String {
    let rate = u128::from(sample_rate.max(1));
    let thousandths = (u128::from(place) * 1_000 + rate / 2) / rate;
    let (minutes, rest) = (thousandths / 60_000, thousandths % 60_000);
    let seconds = format!("{}.{:03} s", rest / 1_000, rest % 1_000);
    if minutes == 0 {
        seconds
    } else {
        format!("{minutes} min {seconds}")
    }
}

/// What someone wants from the picture.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Change(Zone),
    /// An edge was let go, so the sound can be heard.
    Hear,
}

/// How far an arrow key moves an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// On the screen.
    Points(i8),
    Samples(i8),
}

/// The edge that has the keyboard.
type Focus = Rc<Cell<Option<Edge>>>;

/// What an edge is to the keyboard. It has no size, so the pointer never finds it, and the
/// picture draws its ring.
struct EdgeKeys {
    edge: Edge,
    focus: Focus,
    asked: Option<Step>,
}

impl Widget for EdgeKeys {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::FocusGained => self.focus.set(Some(self.edge)),
            Event::FocusLost => self.focus.set(None),
            Event::KeyDown { key, modifiers, .. } => {
                let way = match key {
                    Key::Left => -1,
                    Key::Right => 1,
                    _ => return Handled::No,
                };
                self.asked = Some(match modifiers {
                    // Where Option is the same key as Command, this wins.
                    _ if modifiers.word => Step::Samples(way),
                    _ if modifiers.command => return Handled::No,
                    _ if modifiers.shift => Step::Points(10 * way),
                    _ => Step::Points(way),
                });
                ctx.emit(Action::Pressed);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label(self.edge.name());
    }
}

struct Drag {
    edge: Edge,
    /// Where the pointer was when it began.
    from: [f32; 2],
    /// The zone at that time. What the edge pushed along comes back with it.
    zone: Zone,
    fine: bool,
    /// The pointer has left the place where it was pressed.
    moved: bool,
    /// A double click has put the edge where it goes, so a shaky hand does not move it.
    settled: bool,
}

/// What the picture is of.
struct Open {
    device: DeviceId,
    zone: Zone,
    sound: Prepared,
    /// The loop is heard, so its edges show.
    loops: bool,
    /// Counts samples.
    axis: Axis,
}

impl Open {
    fn edges(&self) -> impl Iterator<Item = Edge> {
        let loops = self.loops;
        Edge::ALL
            .into_iter()
            .filter(move |edge| loops || !edge.is_loop())
    }

    /// Where an edge is, from the left of the sound's room.
    fn x(&self, edge: Edge) -> f32 {
        self.axis.place(edge.of(&self.zone) as f64) as f32
    }

    /// Whether an edge that is here, in a picture this wide, can be seen.
    fn is_seen(x: f32, width: f32) -> bool {
        (-0.5..=width + 0.5).contains(&x)
    }

    /// Scrolls until an edge can be seen.
    fn show(&mut self, edge: Edge) -> bool {
        let place = edge.of(&self.zone) as f64;
        self.axis.show(place..place)
    }
}

/// Words, and how they look once they have been laid out.
#[derive(Default)]
struct Words {
    text: String,
    shaped: Option<TextLayout>,
}

/// Shows a sound, and which part of it plays.
pub struct Waveform {
    /// The place of the colour of its track or pad.
    color: u8,
    /// `None` while there is nothing to show, such as while the sound is being read.
    open: Option<Open>,
    drag: Option<Drag>,
    asked: Option<Asked>,
    focus: Focus,
    /// In the order of [`Edge::ALL`].
    keys: [WidgetId; 4],
    words: [Words; 4],
}

impl Waveform {
    /// Returns the picture, and what the keyboard moves in it: a widget for each of
    /// [`Edge::ALL`].
    pub fn add(tree: &mut Tree, parent: WidgetId) -> (WidgetId, [WidgetId; 4]) {
        let focus = Focus::default();
        let id = tree.add(
            parent,
            Self {
                color: 0,
                open: None,
                drag: None,
                asked: None,
                focus: Rc::clone(&focus),
                keys: [parent; 4],
                words: Default::default(),
            },
        );
        let keys = Edge::ALL.map(|edge| {
            let focus = Rc::clone(&focus);
            tree.add(
                id,
                EdgeKeys {
                    edge,
                    focus,
                    asked: None,
                },
            )
        });
        let picture = tree.get_mut::<Self>(id);
        picture.expect("this widget is the picture").keys = keys;
        (id, keys)
    }

    /// Shows this part of a sound, in the place of whatever it showed. The zoom stays for as
    /// long as it is the same sound of the same device. Returns whether anything changed.
    pub fn show(
        &mut self,
        part: Option<(DeviceId, &Zone)>,
        sound: Option<Prepared>,
        loops: bool,
        color: u8,
    ) -> bool {
        let (Some((device, zone)), Some(sound)) = (part, sound) else {
            self.drag = None;
            return self.open.take().is_some();
        };
        let mut changed = std::mem::replace(&mut self.color, color) != color;
        match &mut self.open {
            Some(open)
                if open.device == device
                    && open.zone.sound == zone.sound
                    && open.sound.data.is_same(&sound.data) =>
            {
                changed |= open.loops != loops || open.zone != *zone;
                open.loops = loops;
                if open.zone != *zone {
                    open.zone = zone.clone();
                }
            }
            open => {
                *open = Some(Open {
                    device,
                    zone: zone.clone(),
                    sound,
                    loops,
                    axis: Axis::new(zone.sound.frames as f64, FURTHEST..=CLOSEST),
                });
                self.drag = None;
                changed = true;
            }
        }
        changed
    }

    /// What someone asked for, once.
    pub fn take_asked(&mut self) -> Option<Asked> {
        self.asked.take()
    }

    fn step(&mut self, edge: Edge, step: Step) -> Option<Asked> {
        let open = self.open.as_mut()?;
        let by = match step {
            Step::Samples(by) => i64::from(by),
            Step::Points(by) => {
                let samples = (f64::from(by.unsigned_abs()) / open.axis.scale()).round();
                (samples as i64).max(1) * i64::from(by.signum())
            }
        };
        let to = edge.of(&open.zone).saturating_add_signed(by);
        let zone = moved(&open.zone, edge, to);
        let place = edge.of(&zone) as f64;
        open.axis.show(place..place);
        (zone != open.zone).then_some(Asked::Change(zone))
    }

    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked = Some(asked);
        ctx.emit(Action::Pressed);
    }

    /// Asks for this zone, unless it is the one that there is.
    fn ask_for(&mut self, zone: Zone, ctx: &mut EventCtx) {
        if self.open.as_ref().is_some_and(|open| open.zone != zone) {
            self.ask(Asked::Change(zone), ctx);
        }
    }

    /// The edge that someone can hold here. Edges in the same place are told apart by how
    /// high up the pointer is, and which side of them it is on.
    fn edge_at(&self, size: Size, [x, y]: [f32; 2]) -> Option<Edge> {
        let (open, inside) = (self.open.as_ref()?, inside(size.area()));
        let picture = picture(size.area());
        if !picture.contains([x, y]) || inside.w <= 0.0 {
            return None;
        }
        let is_low = y >= loop_top(inside);
        let near = open.edges().filter_map(|edge| {
            let place = open.x(edge);
            let far = x - inside.x - place;
            let can_hold = is_low || !edge.is_loop();
            let other_group = edge.is_loop() != is_low;
            let other_side = edge.is_first() == (far > 0.0);
            let order = (far.abs(), other_group, other_side);
            let can_hold = can_hold && Open::is_seen(place, inside.w);
            (can_hold && far.abs() <= REACH).then_some((order, edge))
        });
        let nearest = near.min_by(|((far, a, b), _), ((other_far, c, d), _)| {
            far.total_cmp(other_far).then((a, b).cmp(&(c, d)))
        });
        nearest.map(|(_, edge)| edge)
    }

    /// Follows the pointer with the edge that is held.
    fn drag_to(&mut self, point: [f32; 2], ctx: &mut EventCtx) {
        let (Some(open), Some(drag)) = (&self.open, &mut self.drag) else {
            return;
        };
        // A press that has not moved yet changes nothing.
        drag.moved |= point != drag.from;
        if !drag.moved || drag.settled {
            return;
        }
        let finer = if drag.fine { FINE } else { 1.0 };
        let by = f64::from(point[0] - drag.from[0]) / open.axis.scale() / finer;
        let at = drag.edge.of(&drag.zone) as f64;
        // It stops at the sides of the picture. Those are rounded a little, so the last sample
        // may seem to be just past them.
        let seen = open.axis.visible();
        let (first, last) = (
            (seen.start - ROUNDING).ceil(),
            (seen.end + ROUNDING).floor(),
        );
        let to = (at + by).round().min(last).max(first);
        let zone = moved(&drag.zone, drag.edge, to as u64);
        self.ask_for(zone, ctx);
    }

    /// The edge whose place the words say, instead of where the part starts and ends.
    fn active(&self, ctx: &PaintCtx) -> Option<usize> {
        let held = self.drag.as_ref().map(|drag| drag.edge);
        let held = held.and_then(|edge| Edge::ALL.iter().position(|other| *other == edge));
        held.or_else(|| self.keyed(ctx))
    }

    fn keyed(&self, ctx: &PaintCtx) -> Option<usize> {
        self.keys.iter().position(|key| ctx.shows_ring_on(*key))
    }
}

/// The part without words.
fn picture(area: Rect) -> Rect {
    Rect::new(area.x, area.y, area.w, (area.h - WORDS).max(0.0))
}

/// Where the sound is drawn.
fn inside(area: Rect) -> Rect {
    let picture = picture(area);
    Rect::new(
        picture.x + ROOM,
        picture.y + ABOVE,
        (picture.w - 2.0 * ROOM).max(0.0),
        (picture.h - 2.0 * ABOVE).max(0.0),
    )
}

/// The edges of the loop are only this high.
fn loop_top(inside: Rect) -> f32 {
    inside.y + inside.h / 2.0
}

/// The handle of an edge that is this far from the left of `inside`.
fn handle(inside: Rect, edge: Edge, x: f32) -> Rect {
    let [w, h] = HANDLE;
    let left = inside.x + x - LINE / 2.0;
    let left = if edge.is_first() {
        left
    } else {
        left + LINE - w
    };
    let top = if edge.is_loop() {
        inside.y + inside.h - h
    } else {
        inside.y
    };
    Rect::new(left, top, w, h)
}

/// Draws what can be seen of a sound, and nothing else. `colors` are for what plays and for
/// the rest.
fn draw(scene: &mut Scene, open: &Open, inside: Rect, colors: [Color; 2]) {
    let Some(whole) = open.sound.data.levels().first() else {
        return;
    };
    let (left, right) = (&whole.left[..], whole.right.as_deref());
    let (axis, zone) = (&open.axis, &open.zone);
    let middle = inside.y + inside.h / 2.0;
    let y = |sample: f32| middle - sample.clamp(-1.0, 1.0) * inside.h / 2.0;
    let color = |place: usize| {
        let plays = (zone.start..zone.end).contains(&(place as u64));
        colors[usize::from(!plays)]
    };
    let seen = axis.visible();
    if axis.scale() < 1.0 {
        for column in 0..inside.w.ceil() as usize {
            let x = column as f32;
            let (from, to) = (axis.at(x) as usize, axis.at(x + 1.0) as usize);
            if from as f64 >= seen.end {
                break;
            }
            // One more, so that it meets the next column.
            let (low, high) = open
                .sound
                .peaks
                .range(left, right, from, to.max(from + 1) + 1);
            let (top, bottom) = (y(high), y(low));
            // Half a point wider, so that no gap shows between two of them.
            let width = 1.5_f32.min(inside.w - x);
            let height = (bottom - top).max(1.0);
            let bar = Rect::new(inside.x + x, (top + bottom - height) / 2.0, width, height);
            scene.fill(bar, 0.0, color(from));
        }
        return;
    }
    let first = (seen.start as usize).saturating_sub(1);
    let last = (seen.end as usize + 2).min(left.len());
    let x = |place: f64| inside.x + axis.place(place) as f32;
    for side in std::iter::once(left).chain(right) {
        // Each sample is in the middle of its room. The first and last fill theirs.
        let mut from = None;
        for place in first..last {
            let here = [x(place as f64 + 0.5), y(side[place])];
            let before = from.replace(here);
            let start = before.or((place == 0).then(|| [x(0.0), here[1]]));
            let end = (place + 1 == side.len()).then(|| [x(place as f64 + 1.0), here[1]]);
            for (from, to) in [(start, Some(here)), (Some(here), end)] {
                if let (Some(from), Some(to)) = (from, to) {
                    scene.push(Primitive::Line {
                        from,
                        to,
                        width: 1.5,
                        color: color(place),
                    });
                }
            }
        }
    }
}

impl Widget for Waveform {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let inside = inside(max.area());
        let Some(open) = &mut self.open else {
            return max;
        };
        open.axis.set_view(inside.w);
        for edge in open.edges() {
            let place = edge as usize;
            let at = time(edge.of(&open.zone), open.zone.sound.sample_rate);
            let text = format!("{} {at}", edge.name());
            let words = &mut self.words[place];
            if words.shaped.is_none() || words.text != text {
                words.shaped = Some(ctx.text.layout(&text, look::SMALL_TEXT, None));
                words.text = text;
            }
            // One that is not laid out is hidden from the keyboard. Those out of sight stay
            // at the side, or the cards would scroll to them.
            let x = open.x(edge).clamp(0.0, inside.w);
            let handle = handle(inside, edge, x);
            ctx.layout_child(self.keys[place], Size::new(0.0, 0.0));
            ctx.place_child(self.keys[place], inside.x + x, handle.y + handle.h / 2.0);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let Some(open) = &mut self.open else {
            return Handled::No;
        };
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                let size = ctx.size();
                let Some(edge) = self.edge_at(size, point) else {
                    return Handled::No;
                };
                let Some(zone) = self.open.as_ref().map(|open| open.zone.clone()) else {
                    return Handled::No;
                };
                let zone = if clicks == 2 {
                    let to = match edge {
                        Edge::Start => 0,
                        Edge::LoopStart => zone.start,
                        Edge::LoopEnd => zone.end,
                        Edge::End => zone.sound.frames,
                    };
                    let zone = moved(&zone, edge, to);
                    self.ask_for(zone.clone(), ctx);
                    zone
                } else {
                    zone
                };
                self.drag = Some(Drag {
                    edge,
                    from: point,
                    zone,
                    fine: modifiers.shift,
                    moved: false,
                    settled: clicks == 2,
                });
                ctx.redraw();
            }
            Event::PointerMove { point } if self.drag.is_some() => self.drag_to(point, ctx),
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
                self.ask(Asked::Hear, ctx);
                ctx.redraw();
            }
            Event::PointerCancel if self.drag.is_some() => {
                self.drag = None;
                ctx.redraw();
            }
            // Otherwise the sound would move under the pointer.
            Event::Scroll { .. } | Event::Zoom { .. } if self.drag.is_some() => {}
            Event::Scroll { delta: [x, y], .. } => {
                let is_zoomed = open.axis.bar().is_some();
                if x.abs() <= y.abs() || !is_zoomed {
                    return Handled::No;
                }
                if open.axis.scroll_by(x) {
                    ctx.redraw();
                }
            }
            Event::Zoom { point, amount } => {
                let inside = inside(ctx.size().area());
                let around = (point[0] - inside.x).clamp(0.0, inside.w);
                if open.axis.zoom(amount[0], around) {
                    ctx.redraw();
                }
            }
            Event::ShowArea { .. } => {
                // An edge that gets the keyboard may be out of sight.
                if self.focus.get().is_some_and(|edge| open.show(edge)) {
                    ctx.redraw();
                }
                // The picture itself may be too.
                return Handled::No;
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, area) = (ctx.theme(), ctx.rect());
        let (picture, inside) = (picture(area), inside(area));
        if inside.w <= 0.0 || inside.h <= 0.0 {
            return;
        }
        scene.fill(picture, look::RADIUS, theme.window());
        let Some(open) = &self.open else { return };
        scene.push_clip(Rect::new(inside.x, picture.y, inside.w, picture.h));
        let colors = [theme.wave(self.color, 0), theme.field_edge()];
        draw(scene, open, inside, colors);
        scene.pop_clip();

        let keyed = self.keyed(ctx);
        for edge in open.edges() {
            let x = open.x(edge);
            if !Open::is_seen(x, inside.w) {
                continue;
            }
            let top = if edge.is_loop() {
                loop_top(inside)
            } else {
                inside.y
            };
            let height = inside.y + inside.h - top;
            let line = Rect::new(inside.x + x - LINE / 2.0, top, LINE, height);
            scene.fill(line, 0.0, theme.text());
            let handle = handle(inside, edge, x);
            scene.fill(handle, LINE / 2.0, theme.text());
            if keyed == Some(edge as usize) {
                look::ring(scene, theme, handle, LINE / 2.0);
            }
        }

        let mut write = |place: usize, at_right: bool, color| {
            let Some(text) = &self.words[place].shaped else {
                return;
            };
            let spare = if at_right { area.w - text.width() } else { 0.0 };
            let below = picture.y + picture.h;
            scene.push(Primitive::Text {
                layout: text.clone(),
                origin: [area.x + spare, below + (WORDS - text.height()) / 2.0 + 1.0],
                color,
            });
        };
        match self.active(ctx) {
            Some(place) => write(place, false, theme.text()),
            None => {
                write(Edge::Start as usize, false, theme.faint_text());
                write(Edge::End as usize, true, theme.faint_text());
            }
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.drag.is_some() || self.edge_at(at.size, at.point).is_some() {
            PointerShape::Sideways
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Image);
        node.set_label("The part of the sound that plays");
    }
}

/// What an arrow key on an edge asks for. `None` if the edge cannot move.
pub fn take_step(tree: &mut Tree, picture: WidgetId, key: WidgetId) -> Option<Asked> {
    let keys = tree.get_mut::<EdgeKeys>(key)?;
    let (edge, step) = (keys.edge, keys.asked.take()?);
    tree.get_mut::<Waveform>(picture)?.step(edge, step)
}

#[cfg(test)]
impl Waveform {
    /// Where an edge can be held, in a picture that covers this. `None` if it does not show.
    pub fn hold(&self, area: Rect, edge: Edge) -> Option<[f32; 2]> {
        let open = self.open.as_ref()?;
        let (inside, x) = (inside(area), open.x(edge));
        let shows = open.edges().any(|other| other == edge) && (0.0..=inside.w).contains(&x);
        let handle = handle(inside, edge, x);
        shows.then_some([handle.x + handle.w / 2.0, handle.y + handle.h / 2.0])
    }

    /// The samples in sight, and how wide one is.
    pub fn view(&self) -> (std::ops::Range<f64>, f64) {
        let axis = &self.open.as_ref().unwrap().axis;
        (axis.visible(), axis.scale())
    }

    pub fn is_empty(&self) -> bool {
        self.open.is_none()
    }
}

#[cfg(test)]
mod tests {
    use fq_model::{Command, Song, SoundFile};

    use super::*;

    fn whole(frames: u64) -> Zone {
        Zone::whole(SoundFile {
            file: "0123456789abcdef.wav".into(),
            name: "a.wav".into(),
            sample_rate: 48_000,
            frames,
        })
    }

    #[test]
    fn moving_the_end_pushes_the_loop_along() {
        let zone = Zone {
            loop_start: 200,
            loop_end: 900,
            ..whole(1_000)
        };
        let moved = with_edge(&zone, Edge::End, 500);
        assert_eq!(
            (moved.end, moved.loop_start, moved.loop_end),
            (500, 200, 500)
        );
        let moved = with_edge(&zone, Edge::End, 100);
        assert_eq!(
            (moved.end, moved.loop_start, moved.loop_end),
            (100, 36, 100)
        );
    }

    #[test]
    fn moving_the_start_pushes_the_loop_along() {
        let zone = Zone {
            loop_start: 200,
            loop_end: 400,
            ..whole(1_000)
        };
        let places = |to| {
            let moved = with_edge(&zone, Edge::Start, to);
            (moved.start, moved.loop_start, moved.loop_end)
        };
        assert_eq!(places(300), (300, 300, 400));
        assert_eq!(places(380), (380, 380, 444));
        assert_eq!(places(5_000), (936, 936, 1_000));
    }

    #[test]
    fn edges_stop_64_samples_apart() {
        let zone = whole(1_000);
        assert_eq!(with_edge(&zone, Edge::Start, 990).start, 936);
        assert_eq!(with_edge(&zone, Edge::End, 3).end, 64);
        assert_eq!(with_edge(&zone, Edge::End, u64::MAX).end, 1_000);
        assert_eq!(with_edge(&zone, Edge::LoopStart, 990).loop_start, 936);
        assert_eq!(with_edge(&zone, Edge::LoopEnd, 3).loop_end, 64);
    }

    #[test]
    fn the_edges_of_a_tiny_sound_cannot_move() {
        for frames in [1, 63, 64] {
            let zone = whole(frames);
            for edge in Edge::ALL {
                for to in [0, 1, 30, frames, 100] {
                    assert_eq!(moved(&zone, edge, to), zone, "{frames} {edge:?} {to}");
                }
            }
        }
    }

    #[test]
    fn a_loop_outside_the_part_shows_as_it_sounds_and_stays() {
        let zone = Zone {
            start: 300,
            end: 600,
            loop_start: 100,
            loop_end: 900,
            ..whole(1_000)
        };
        assert_eq!(Edge::ALL.map(|edge| edge.of(&zone)), [300, 300, 600, 600]);
        for edge in Edge::ALL {
            assert_eq!(moved(&zone, edge, edge.of(&zone)), zone);
        }
        let new = moved(&zone, Edge::LoopStart, 400);
        assert_eq!((new.loop_start, new.loop_end), (400, 600));
    }

    /// Small numbers that repeat in every run.
    struct Random(u64);

    impl Random {
        fn below(&mut self, end: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
            self.0 = self.0.wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % end
        }
    }

    #[test]
    fn the_song_accepts_every_move() {
        let mut random = Random(5);
        for frames in [1, 40, 64, 65, 130, 1_000, 14_400_000] {
            let mut song = Song::default();
            let device = song.tracks().next().unwrap().1.instrument().0;
            let mut zone = whole(frames);
            for _ in 0..10_000 {
                let edge = Edge::ALL[random.below(4) as usize];
                let to = random.below(frames + frames / 4 + 2);
                zone = with_edge(&zone, edge, to);
                let set = Command::SetZone(device, Some(Box::new(zone.clone())));
                song.apply(set).unwrap();
                let Zone {
                    start,
                    end,
                    loop_start,
                    loop_end,
                    ..
                } = zone;
                let shortest = Zone::SHORTEST.min(frames);
                assert!(start <= loop_start && loop_end <= end && end <= frames);
                assert!(loop_end - loop_start >= shortest, "{zone:?}");
            }
        }
    }

    #[test]
    fn times_are_in_seconds_and_then_minutes() {
        assert_eq!(time(0, 48_000), "0.000 s");
        assert_eq!(time(1_536, 48_000), "0.032 s");
        assert_eq!(time(2_879_999, 48_000), "1 min 0.000 s");
        assert_eq!(time(2_879_900, 48_000), "59.998 s");
        assert_eq!(time(3_036_000, 48_000), "1 min 3.250 s");
        assert_eq!(time(44_100 * 600, 44_100), "10 min 0.000 s");
    }
}
