//! The lines below the tracks, one above the other, and every way to edit their points by
//! mouse and by keyboard.
//!
//! It never changes the song. It shows what the studio tells it to, and collects what people
//! ask for as [`Asked`]. The places across are those of the timeline above.

use std::{ops::Range, rc::Rc};

use fq_compiler::automation::{Scale, place, playable};
use fq_engine::automation::Line as Playable;
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_model::{
    MIDI_MAX, Song,
    automation::{Line, Point, Target},
};
use fq_ui::{
    accesskit, look,
    tree::{
        Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape, Pointing,
        Size, Widget,
    },
};

use super::edits;
use crate::{
    shell::MARGIN,
    song_area::draw_text,
    timeline::Shared,
    track_list::{DIVIDE, LEFT, LINE, shorten},
};

/// The height of each.
pub const LANE: f32 = 72.0;
/// Above and below the furthest that a line goes.
const INSET: f32 = 9.0;
const POINT: f32 = 7.0;
/// The handle that bends, in the middle between two points.
const HANDLE: f32 = 5.0;
/// How far from a point, a handle or an edge a press can be.
const REACH: f32 = 7.0;
/// How far the pointer moves before it drags.
const SLACK: f32 = 4.0;
/// How far up the pointer goes for the strongest bend.
const BEND_WAY: f32 = 60.0;
/// How many parts a bent line is drawn in, and how wide each is at least.
const PART: f32 = 4.0;
/// Points are drawn if they are this far apart, on average.
const POINT_ROOM: f32 = 6.0;
/// The buttons beside a line.
const BUTTON: f32 = 20.0;
const PIN_LEFT: f32 = LEFT - 34.0;
const RESUME_WIDTH: f32 = 64.0;
const RESUME_LEFT: f32 = PIN_LEFT - 4.0 - RESUME_WIDTH;
/// How far a key moves a value, as a share of the control's way.
const STEP: f64 = 0.05;
const FINE_STEP: f64 = 0.005;
const BEND_STEP: f32 = 0.1;

/// How people read the values of a control.
pub type Read = Rc<dyn Fn(f32) -> String>;

/// One line, or a control that could have one.
#[derive(Clone)]
pub struct Shown {
    pub target: Target,
    /// Of the control, and of what it belongs to.
    pub name: String,
    pub owner: String,
    pub scale: Scale,
    pub points: Vec<Point>,
    /// The value without a line.
    pub rest: f32,
    /// What someone set by hand, so that the line waits.
    pub hand: Option<f32>,
    /// The track's place in the palette.
    pub color: u8,
    pub pinned: bool,
    pub read: Read,
}

impl Shown {
    fn is_same(&self, other: &Self) -> bool {
        // Two functions cannot be compared, but each control has its own.
        let Self {
            target,
            name,
            owner,
            scale,
            points,
            rest,
            hand,
            color,
            pinned,
            read: _,
        } = self;
        (target, name, owner, scale, points)
            == (
                &other.target,
                &other.name,
                &other.owner,
                &other.scale,
                &other.points,
            )
            && (rest, hand, color, pinned)
                == (&other.rest, &other.hand, &other.color, &other.pinned)
    }
}

/// What someone asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    /// The line has these points now.
    Edit(Target, Vec<Point>),
    /// Keep this line in view, or stop that.
    Pin(Target),
    Resume(Target),
    /// Put the cursor of the timeline here.
    Cursor(i64),
}

/// What is being dragged. The song has not changed yet.
struct Drag {
    what: What,
    lane: usize,
    /// Where the button went down.
    from: [f32; 2],
    /// Where the pointer is.
    at: [f32; 2],
    /// The pointer has gone far enough to either side, and up or down.
    moved: [bool; 2],
    /// Command is held, so nothing keeps to the grid.
    free: bool,
    /// The points when it began, and if the button were released now.
    old: Vec<Point>,
    now: Vec<Point>,
}

enum What {
    /// The points of a range, held at this one.
    Points {
        range: Range<i64>,
        held: i64,
    },
    /// The bend after this point, and whether the line goes up from there.
    Bend {
        tick: i64,
        bend: f32,
        rises: bool,
    },
    /// One end of a range.
    Stretch {
        range: Range<i64>,
        start: bool,
    },
    Select {
        tick: i64,
    },
}

/// What a press would hold.
enum Under {
    Point(Point),
    Bend(Point, bool),
    Edge(Range<i64>, bool),
    Nothing,
}

/// The words beside a line, as they are now.
#[derive(Default)]
struct Words {
    name: Option<(String, TextLayout)>,
    owner: Option<(String, TextLayout)>,
    value: Option<(String, TextLayout)>,
}

pub struct Lanes {
    timeline: Shared,
    lanes: Vec<Shown>,
    /// Each line as the engine plays it. `None` without points.
    lines: Vec<Option<Playable>>,
    words: Vec<Words>,
    resume: Option<TextLayout>,
    /// The line that keys act on.
    chosen: Option<Target>,
    /// The chosen stretch of time, from its first tick to after its last. One point alone is
    /// one tick long.
    range: Option<Range<i64>>,
    drag: Option<Drag>,
    asked: Vec<Asked>,
}

impl Lanes {
    pub fn new(timeline: Shared) -> Self {
        Self {
            timeline,
            lanes: Vec::new(),
            lines: Vec::new(),
            words: Vec::new(),
            resume: None,
            chosen: None,
            range: None,
            drag: None,
            asked: Vec::new(),
        }
    }

    /// Shows these from now on. Returns whether that is a change.
    pub fn show(&mut self, lanes: Vec<Shown>) -> bool {
        let same = lanes.len() == self.lanes.len()
            && lanes.iter().zip(&self.lanes).all(|(a, b)| a.is_same(b));
        if same {
            return false;
        }
        let stale = self.drag.as_ref().is_some_and(|drag| {
            let held = self.lanes.get(drag.lane);
            let now = held.and_then(|held| lanes.iter().find(|lane| lane.target == held.target));
            now.is_none_or(|now| now.points != drag.old)
        });
        if stale {
            self.drag = None;
        } else if let Some(drag) = &mut self.drag {
            // It may be at another place in the list.
            let held = self.lanes[drag.lane].target;
            let lane = lanes.iter().position(|lane| lane.target == held);
            drag.lane = lane.unwrap_or(0);
        }
        self.words = lanes.iter().map(|_| Words::default()).collect();
        let lines = lanes.iter().map(|lane| played(&lane.points, lane.scale));
        self.lines = lines.collect();
        self.lanes = lanes;
        if self.place_of_chosen().is_none() {
            self.chosen = self.lanes.first().map(|lane| lane.target);
            self.range = None;
        }
        true
    }

    #[cfg(test)]
    pub fn lanes(&self) -> &[Shown] {
        &self.lanes
    }

    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.asked)
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn place_of_chosen(&self) -> Option<usize> {
        let chosen = self.chosen?;
        self.lanes.iter().position(|lane| lane.target == chosen)
    }

    /// The line that keys and menus act on.
    pub fn chosen(&self) -> Option<&Shown> {
        self.lanes.get(self.place_of_chosen()?)
    }

    /// Makes this the line that keys act on, with nothing chosen in it.
    pub fn choose(&mut self, target: Target) {
        if self.chosen != Some(target) {
            self.chosen = Some(target);
            self.range = None;
        }
    }

    pub fn range(&self) -> Option<Range<i64>> {
        self.range.clone()
    }

    pub fn set_range(&mut self, range: Option<Range<i64>>) {
        self.range = range;
    }

    /// The points as they are drawn, which can be the result of a drag.
    fn points(&self, lane: usize) -> &[Point] {
        match &self.drag {
            Some(drag) if drag.lane == lane => &drag.now,
            _ => &self.lanes[lane].points,
        }
    }

    /// What the value beside a line is: that of the chosen point, or that at the playhead or
    /// the cursor.
    fn value(&self, lane: usize) -> f32 {
        let shown = &self.lanes[lane];
        let points = self.points(lane);
        if self.chosen == Some(shown.target)
            && let Some(range) = &self.range
            && let [point, ..] = &points[edits::inside(points, range)]
        {
            return point.value;
        }
        let here = place(self.timeline.borrow().here());
        let line = self.lines[lane].as_ref().map(|line| line.at(here));
        shown.hand.or(line).unwrap_or(shown.rest)
    }

    fn shape(&mut self, text: &mut TextSystem) {
        let room = RESUME_LEFT - 2.0 * MARGIN;
        for lane in 0..self.lanes.len() {
            let shown = &self.lanes[lane];
            let (name, owner) = (shown.name.clone(), shown.owner.clone());
            let value = (shown.read)(self.value(lane));
            let value = match shown.hand {
                Some(_) => format!("{value}, set by hand"),
                None => value,
            };
            let words = &mut self.words[lane];
            let wide = PIN_LEFT - 2.0 * MARGIN;
            for (slot, new, style, room) in [
                (&mut words.name, name, look::STRONG_TEXT, room),
                (&mut words.owner, owner, look::SMALL_TEXT, wide),
                (&mut words.value, value, look::SMALL_TEXT, wide),
            ] {
                if slot.as_ref().is_none_or(|(old, _)| *old != new) {
                    let layout = shorten(&new, style, room, text).1;
                    *slot = Some((new, layout));
                }
            }
        }
        if self.resume.is_none() {
            self.resume = Some(text.layout("Resume", look::SMALL_TEXT, None));
        }
    }

    /// The part of the widget where a line goes, measured from its top left corner.
    fn area(lane: usize, width: f32) -> Rect {
        let across = (width - LEFT - MARGIN).max(0.0);
        Rect::new(LEFT, lane as f32 * LANE, across, LANE)
    }

    fn lane_at(&self, y: f32) -> Option<usize> {
        let lane = (y / LANE).floor();
        (lane >= 0.0 && (lane as usize) < self.lanes.len()).then_some(lane as usize)
    }

    /// Where a point is, from the left of the timeline and the top of its lane.
    fn spot(&self, lane: usize, point: &Point) -> [f32; 2] {
        let x = self.timeline.borrow().place(point.tick);
        [x, height(self.lanes[lane].scale.along(point.value))]
    }

    /// What is at this place, from the left of the timeline and the top of its lane.
    fn under(&self, lane: usize, [x, y]: [f32; 2]) -> Under {
        let shown = &self.lanes[lane];
        let points = self.points(lane);
        let near = |[a, b]: [f32; 2]| {
            let away = (a - x).abs().max((b - y).abs());
            (away <= REACH).then_some(away)
        };
        let found = points.iter().filter_map(|point| {
            let away = near(self.spot(lane, point))?;
            Some((away, *point))
        });
        if let Some((_, point)) = found.min_by(|(a, _), (b, _)| a.total_cmp(b)) {
            return Under::Point(point);
        }
        let Some(tick) = self.tick(x) else {
            return Under::Nothing;
        };
        if let Some((from, rises)) = segment(points, shown.scale, tick)
            && let Some(spot) = self.handle(lane, &from)
            && near(spot).is_some()
        {
            return Under::Bend(from, rises);
        }
        if let Some(range) = self.stretchable(lane) {
            let timeline = self.timeline.borrow();
            for (tick, start) in [(range.start, true), (range.end, false)] {
                if (timeline.place(tick) - x).abs() <= REACH {
                    return Under::Edge(range, start);
                }
            }
        }
        Under::Nothing
    }

    /// The chosen range of this lane, if it has enough in it to stretch.
    fn stretchable(&self, lane: usize) -> Option<Range<i64>> {
        let range = self.range.clone()?;
        let is_chosen = self.chosen == Some(self.lanes[lane].target);
        let points = self.points(lane);
        (is_chosen && edits::inside(points, &range).len() > 1).then_some(range)
    }

    /// Where the handle is that bends the line after this point.
    fn handle(&self, lane: usize, from: &Point) -> Option<[f32; 2]> {
        let shown = &self.lanes[lane];
        let points = self.points(lane);
        let next = points.get(points.partition_point(|point| point.tick <= from.tick))?;
        let middle = from.tick + (next.tick - from.tick) / 2;
        let timeline = self.timeline.borrow();
        let [a, b] = [from.tick, next.tick].map(|tick| timeline.place(tick));
        // Without room, it would be in the way of the points.
        (b - a >= 4.0 * POINT).then(|| {
            let value = edits::value_at(points, shown.scale, shown.rest, middle);
            [timeline.place(middle), height(shown.scale.along(value))]
        })
    }

    /// The tick at this far into the timeline, if the song can have anything there.
    fn tick(&self, x: f32) -> Option<i64> {
        let tick = self.timeline.borrow().tick_at(x).round() as i64;
        (0..=Song::LONGEST).contains(&tick).then_some(tick)
    }

    fn snapped(&self, x: f32, free: bool) -> i64 {
        let timeline = self.timeline.borrow();
        let tick = (timeline.tick_at(x).round() as i64).clamp(0, Song::LONGEST);
        let tick = if free {
            tick
        } else {
            timeline.grid().nearest(tick)
        };
        tick.clamp(0, Song::LONGEST)
    }

    fn press(&mut self, lane: usize, point: [f32; 2], clicks: u32, modifiers: Modifiers) {
        let shown = &self.lanes[lane];
        let (target, scale) = (shown.target, shown.scale);
        let old = shown.points.clone();
        self.choose(target);
        let under = self.under(lane, point);
        let mut now = old.clone();
        let what = match under {
            Under::Point(held) if clicks == 2 => {
                let gone = held.tick..held.tick + 1;
                self.range = None;
                let left = edits::removed(&old, &gone);
                self.asked.push(Asked::Edit(target, left));
                return;
            }
            Under::Point(held) => {
                let one = held.tick..held.tick + 1;
                let range = match self.range.take() {
                    Some(range) if modifiers.shift => {
                        range.start.min(one.start)..range.end.max(one.end)
                    }
                    Some(range) if range.contains(&held.tick) => range,
                    _ => one,
                };
                self.range = Some(range.clone());
                What::Points {
                    range,
                    held: held.tick,
                }
            }
            Under::Bend(from, rises) => What::Bend {
                tick: from.tick,
                bend: from.bend,
                rises,
            },
            _ if clicks == 2 => {
                let tick = self.snapped(point[0], modifiers.command);
                let value = scale.limit(scale.value(along(point[1])));
                now = edits::added(&old, tick, value);
                self.range = Some(tick..tick + 1);
                What::Points {
                    range: tick..tick + 1,
                    held: tick,
                }
            }
            _ if modifiers.word => {
                let found = self.tick(point[0]);
                let Some((from, rises)) = found.and_then(|at| segment(&old, scale, at)) else {
                    return;
                };
                What::Bend {
                    tick: from.tick,
                    bend: from.bend,
                    rises,
                }
            }
            Under::Edge(range, start) => What::Stretch { range, start },
            Under::Nothing => {
                self.range = None;
                What::Select {
                    tick: self.snapped(point[0], modifiers.command),
                }
            }
        };
        self.drag = Some(Drag {
            what,
            lane,
            from: point,
            at: point,
            moved: [false; 2],
            free: modifiers.command,
            old,
            now,
        });
    }

    fn drag_to(&mut self, point: [f32; 2]) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        drag.at = point;
        let free = drag.free;
        for (moved, (from, to)) in drag.moved.iter_mut().zip(drag.from.iter().zip(point)) {
            *moved |= (to - from).abs() >= SLACK;
        }
        let scale = self.lanes[drag.lane].scale;
        let up = |to: f32, from: f32| along(to) - along(from);
        match &drag.what {
            What::Points { range, held } => {
                // A point that was just added is not in the old line.
                let mut start = drag.old.clone();
                if !start.iter().any(|point| point.tick == *held) {
                    let value = scale.limit(scale.value(along(drag.from[1])));
                    start = edits::added(&start, *held, value);
                }
                let by = match drag.moved[0] {
                    true => {
                        let x = self.timeline.borrow().place(*held) + point[0] - drag.from[0];
                        self.snapped(x, free) - held
                    }
                    false => 0,
                };
                let up = match drag.moved[1] {
                    true => up(point[1], drag.from[1]),
                    false => 0.0,
                };
                drag.now = edits::moved(&start, range, scale, by, up);
                // The points stop at the ends of the song, and so does the range.
                let held = &start[edits::inside(&start, range)];
                if let (Some(a), Some(b)) = (held.first(), held.last()) {
                    let by = by.clamp(-a.tick, Song::LONGEST - b.tick);
                    self.range = Some(range.start + by..range.end + by);
                }
            }
            What::Bend { tick, bend, rises } => {
                let up = (drag.from[1] - point[1]) / BEND_WAY;
                let bend = if *rises { bend - up } else { bend + up };
                if drag.moved[1] {
                    drag.now = edits::bent(&drag.old, *tick, bend);
                }
            }
            What::Stretch { range, start } if drag.moved[0] => {
                let at = self.snapped(point[0], free);
                let to = match start {
                    true => at.min(range.end - 1)..range.end,
                    false => range.start..at.max(range.start + 1),
                };
                drag.now = edits::stretched(&drag.old, range, &to);
                self.range = Some(to);
            }
            What::Select { tick } if drag.moved[0] => {
                let at = self.snapped(point[0], free);
                let (from, to) = (at.min(*tick), at.max(*tick));
                self.range = (from < to).then_some(from..to);
            }
            _ => {}
        }
        self.drag = Some(drag);
    }

    fn release(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if let What::Select { tick } = drag.what
            && !drag.moved[0]
        {
            self.asked.push(Asked::Cursor(tick));
        }
        if drag.now != drag.old {
            let target = self.lanes[drag.lane].target;
            self.asked.push(Asked::Edit(target, drag.now));
        }
    }

    /// Goes to the point before or after the chosen ones, or to the one nearest the cursor.
    fn next_point(&self, lane: usize, later: bool, from: Option<i64>) -> Option<Point> {
        let points = self.points(lane);
        let from = from.unwrap_or_else(|| {
            let here = self.timeline.borrow().here();
            // So that one right at the cursor comes first.
            if later { here - 1 } else { here + 1 }
        });
        if later {
            points.iter().find(|point| point.tick > from).copied()
        } else {
            points.iter().rfind(|point| point.tick < from).copied()
        }
    }

    fn step_lane(&mut self, down: bool, ctx: &mut EventCtx) {
        let Some(lane) = self.place_of_chosen() else {
            return;
        };
        let last = self.lanes.len() - 1;
        let to = lane
            .saturating_add_signed(if down { 1 } else { -1 })
            .min(last);
        self.choose(self.lanes[to].target);
        ctx.show_area(Rect::new(0.0, to as f32 * LANE, 1.0, LANE));
    }

    /// Handles a key. Returns whether it means anything here.
    fn key(&mut self, key: Key, modifiers: Modifiers, ctx: &mut EventCtx) -> bool {
        let Some(lane) = self.place_of_chosen() else {
            return false;
        };
        let (target, scale, rest) = {
            let shown = &self.lanes[lane];
            (shown.target, shown.scale, shown.rest)
        };
        let points = self.lanes[lane].points.clone();
        let Modifiers {
            shift,
            command,
            word,
            control,
        } = modifiers;
        if (command && !word) || control {
            return false;
        }
        let held = self.range.clone();
        let held = held.filter(|range| !edits::inside(&points, range).is_empty());
        let grid = self.timeline.borrow().grid();
        let sideways = matches!(key, Key::Left | Key::Right);
        let forwards = matches!(key, Key::Right | Key::Up);
        let new = match (key, held) {
            (Key::PageUp | Key::PageDown, _) => {
                self.step_lane(key == Key::PageDown, ctx);
                return true;
            }
            (Key::Left | Key::Right, Some(range)) if word && shift => {
                // The start stays, and the end goes by one step.
                let length = range.end - range.start;
                let to = if forwards {
                    length + grid.ticks()
                } else {
                    length - grid.ticks()
                };
                let to = range.start..range.start + to.max(1);
                if edits::inside(&points, &range).len() < 2 || to.end > Song::LONGEST {
                    return true;
                }
                self.range = Some(to.clone());
                edits::stretched(&points, &range, &to)
            }
            (Key::Left | Key::Right, Some(range)) if word => {
                let first = points[edits::inside(&points, &range).start].tick;
                let to = if forwards {
                    grid.before(first) + grid.ticks()
                } else {
                    grid.before((first - 1).max(0))
                };
                let last = points[edits::inside(&points, &range).end - 1].tick;
                let by = (to - first).min(Song::LONGEST - last);
                self.range = Some(range.start + by..range.end + by);
                edits::moved(&points, &range, scale, by, 0.0)
            }
            (Key::Left | Key::Right, held) => {
                let from = held.as_ref().map(|range| match forwards {
                    true => range.end - 1,
                    false => range.start,
                });
                if let Some(point) = self.next_point(lane, forwards, from) {
                    let one = point.tick..point.tick + 1;
                    self.range = Some(match held {
                        Some(range) if shift => range.start.min(one.start)..range.end.max(one.end),
                        _ => one,
                    });
                    self.timeline
                        .borrow_mut()
                        .reveal(point.tick..point.tick + 1);
                }
                return true;
            }
            (Key::Home | Key::End, _) => {
                let point = match key {
                    Key::Home => points.first(),
                    _ => points.last(),
                };
                if let Some(point) = point {
                    self.range = Some(point.tick..point.tick + 1);
                    self.timeline
                        .borrow_mut()
                        .reveal(point.tick..point.tick + 1);
                }
                return true;
            }
            (Key::Up | Key::Down, Some(range)) if word => {
                let mut new = points.clone();
                for at in edits::inside(&points, &range) {
                    let Some(next) = points.get(at + 1) else {
                        continue;
                    };
                    let point = points[at];
                    let rises = scale.along(next.value) >= scale.along(point.value);
                    let by = if rises == forwards {
                        -BEND_STEP
                    } else {
                        BEND_STEP
                    };
                    new = edits::bent(&new, point.tick, point.bend + by);
                }
                new
            }
            (Key::Up | Key::Down, Some(range)) => {
                let step = match scale {
                    Scale::Places(last) => 1.0 / f64::from(last.max(1)),
                    _ if shift => FINE_STEP,
                    _ => STEP,
                };
                let up = if forwards { step } else { -step };
                edits::moved(&points, &range, scale, 0, up)
            }
            (Key::Up | Key::Down, None) => {
                self.step_lane(key == Key::Down, ctx);
                return true;
            }
            (Key::Enter, _) => {
                let here = self.timeline.borrow().here().clamp(0, Song::LONGEST);
                self.range = Some(here..here + 1);
                if points.iter().any(|point| point.tick == here) {
                    return true;
                }
                let value = edits::value_at(&points, scale, rest, here);
                edits::added(&points, here, value)
            }
            (Key::Delete | Key::Backspace, held) => {
                // Always used here, so that it never removes clips that are out of mind.
                let Some(range) = held else {
                    return true;
                };
                self.range = None;
                edits::removed(&points, &range)
            }
            (Key::Escape, _) => return self.range.take().is_some(),
            _ => return false,
        };
        debug_assert!(!sideways || word);
        if new != points {
            self.asked.push(Asked::Edit(target, new));
        }
        true
    }

    /// Where the buttons beside a line are, from the top left of the widget.
    fn buttons(lane: usize) -> [Rect; 2] {
        let y = lane as f32 * LANE + INSET - 2.0;
        [
            Rect::new(PIN_LEFT, y, BUTTON, BUTTON),
            Rect::new(RESUME_LEFT, y, RESUME_WIDTH, BUTTON),
        ]
    }

    /// Which button is here, if any.
    fn button_at(&self, lane: usize, point: [f32; 2]) -> Option<Asked> {
        let shown = &self.lanes[lane];
        let [pin, resume] = Self::buttons(lane);
        if pin.contains(point) {
            Some(Asked::Pin(shown.target))
        } else if resume.contains(point) && shown.hand.is_some() {
            Some(Asked::Resume(shown.target))
        } else {
            None
        }
    }

    fn paint_lane(&self, lane: usize, whole: Rect, ctx: &PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let shown = &self.lanes[lane];
        let is_chosen = self.chosen == Some(shown.target);
        let top = whole.y + lane as f32 * LANE;
        let row = Rect::new(whole.x, top, whole.w - MARGIN, LANE);
        if is_chosen {
            let beside = Rect { w: DIVIDE, ..row };
            scene.fill(beside, 0.0, theme.chosen_row());
        }
        self.paint_beside(lane, whole, theme, scene);
        let area = Self::area(lane, whole.w);
        let area = Rect::new(whole.x + area.x, whole.y + area.y, area.w, area.h);
        {
            let timeline = self.timeline.borrow();
            let leaving = timeline.playhead_strength(ctx);
            timeline.paint_empty(area, theme, leaving, scene);
        }
        scene.push_clip(area);
        let x = |tick: i64| area.x + self.timeline.borrow().place(tick);
        let range = self.range.clone().filter(|_| is_chosen);
        if let Some(range) = range.as_ref().filter(|range| range.end - range.start > 1) {
            let (from, to) = (x(range.start), x(range.end));
            let part = Rect::new(from, area.y, (to - from).max(1.0), area.h);
            scene.fill(part, 0.0, theme.selection().with_opacity(0.4));
        }
        let waits = shown.hand.is_some();
        let strength = if waits { 0.35 } else { 1.0 };
        let color = theme.track_note(shown.color, MIDI_MAX);
        self.paint_line(lane, area, color.with_opacity(strength), scene);
        if let Some(hand) = shown.hand {
            let y = area.y + height(shown.scale.along(hand));
            dashes(scene, [area.x, y], area.w, theme.text());
        }
        self.paint_points(lane, area, range, color.with_opacity(strength), ctx, scene);
        scene.pop_clip();
        let under = Rect::new(row.x, row.y + LANE - LINE, row.w, LINE);
        scene.fill(under, 0.0, theme.beat_line());
    }

    fn paint_beside(&self, lane: usize, whole: Rect, theme: look::Theme, scene: &mut Scene) {
        let words = &self.words[lane];
        let top = whole.y + lane as f32 * LANE + INSET;
        let left = whole.x + MARGIN;
        let edge = Rect::new(whole.x, top - INSET, 2.0, LANE - LINE);
        scene.fill(edge, 0.0, theme.track(self.lanes[lane].color));
        let lines = [
            (&words.name, theme.text()),
            (&words.owner, theme.faint_text()),
            (&words.value, theme.faint_text()),
        ];
        for (line, (layout, color)) in lines.into_iter().enumerate() {
            if let Some((_, layout)) = layout {
                let area = Rect::new(left, top + 18.0 * line as f32, 0.0, 18.0);
                draw_text(scene, layout, area, color);
            }
        }
        let shown = &self.lanes[lane];
        let [pin, resume] = Self::buttons(lane)
            .map(|Rect { x, y, w, h }| Rect::new(whole.x + x, whole.y + y, w, h));
        let button = if shown.pinned {
            theme.control_on()
        } else {
            theme.control()
        };
        scene.fill(pin, look::RADIUS, button);
        // A plus that pins it, or a minus that stops that.
        let middle = [pin.x + pin.w / 2.0, pin.y + pin.h / 2.0];
        let bar = Rect::new(middle[0] - 4.0, middle[1] - 0.75, 8.0, 1.5);
        scene.fill(bar, 0.0, theme.text());
        if !shown.pinned {
            let bar = Rect::new(middle[0] - 0.75, middle[1] - 4.0, 1.5, 8.0);
            scene.fill(bar, 0.0, theme.text());
        }
        if shown.hand.is_some()
            && let Some(layout) = &self.resume
        {
            scene.fill(resume, look::RADIUS, theme.accent());
            let inside = (resume.w - layout.width()) / 2.0;
            let words = Rect {
                x: resume.x + inside,
                ..resume
            };
            draw_text(scene, layout, words, theme.on_accent());
        }
    }

    fn paint_line(&self, lane: usize, area: Rect, color: Color, scene: &mut Scene) {
        let shown = &self.lanes[lane];
        let points = self.points(lane);
        let dragged = match &self.drag {
            Some(drag) if drag.lane == lane => played(points, shown.scale),
            _ => None,
        };
        let Some(line) = dragged.as_ref().or(self.lines[lane].as_ref()) else {
            let y = area.y + height(shown.scale.along(shown.rest));
            dashes(scene, [area.x, y], area.w, color.with_opacity(0.5));
            return;
        };
        for [from, to] in strokes(points, line, shown.scale, area.w, &self.timeline.borrow()) {
            let at = |[x, y]: [f32; 2]| [area.x + x, area.y + y];
            scene.push(Primitive::Line {
                from: at(from),
                to: at(to),
                width: 1.5,
                color,
            });
        }
    }

    fn paint_points(
        &self,
        lane: usize,
        area: Rect,
        range: Option<Range<i64>>,
        color: Color,
        ctx: &PaintCtx,
        scene: &mut Scene,
    ) {
        let theme = ctx.theme();
        let points = self.points(lane);
        let seen = self.seen(area.w);
        let inside = edits::inside(points, &seen);
        if inside.len() as f32 * POINT_ROOM > area.w {
            return;
        }
        for point in &points[inside] {
            let [x, y] = self.spot(lane, point);
            let chosen = range
                .as_ref()
                .is_some_and(|range| range.contains(&point.tick));
            if let Some([x, y]) = self
                .handle(lane, point)
                .filter(|_| segment(points, self.lanes[lane].scale, point.tick).is_some())
            {
                let handle = square([area.x + x, area.y + y], HANDLE);
                scene.push(Primitive::Quad {
                    rect: handle,
                    radius: HANDLE / 2.0,
                    fill: theme.panel(),
                    border: 1.0,
                    border_color: color,
                });
            }
            let rect = square([area.x + x, area.y + y], POINT);
            let radius = if point.hold { 1.0 } else { POINT / 2.0 };
            let fill = if chosen { theme.chosen_note() } else { color };
            scene.fill(rect, radius, fill);
            if chosen && ctx.shows_ring() {
                look::ring(scene, theme, rect, radius);
            }
        }
    }

    /// The ticks that show in a timeline this wide, and a little more.
    fn seen(&self, width: f32) -> Range<i64> {
        let timeline = self.timeline.borrow();
        let at = |x: f32| timeline.tick_at(x) as i64;
        at(-POINT)..at(width + POINT).saturating_add(1)
    }
}

fn played(points: &[Point], scale: Scale) -> Option<Playable> {
    playable(&Line::new(points.iter().copied())?, scale)
}

fn square([x, y]: [f32; 2], size: f32) -> Rect {
    Rect::new(x - size / 2.0, y - size / 2.0, size, size)
}

/// How far down a lane a place on the control's way is.
fn height(along: f64) -> f32 {
    INSET + (1.0 - along as f32) * (LANE - 2.0 * INSET)
}

/// How far up the control's way this far down a lane is.
fn along(y: f32) -> f64 {
    f64::from(1.0 - (y - INSET) / (LANE - 2.0 * INSET))
}

/// The point before this tick, if the line slopes from there, and whether it goes up.
fn segment(points: &[Point], scale: Scale, tick: i64) -> Option<(Point, bool)> {
    let next = points.partition_point(|point| point.tick <= tick);
    let (from, to) = (points.get(next.checked_sub(1)?)?, points.get(next)?);
    let slopes = scale.slopes() && !from.hold && from.value != to.value;
    slopes.then_some((*from, to.value > from.value))
}

fn dashes(scene: &mut Scene, [x, y]: [f32; 2], width: f32, color: Color) {
    let mut at = 0.0;
    while at < width {
        let dash = Rect::new(x + at, y - 0.5, 4.0_f32.min(width - at), 1.0);
        scene.fill(dash, 0.0, color);
        at += 8.0;
    }
}

/// The straight strokes that a line is drawn with, in a timeline this wide. There are never
/// many more than the points across.
fn strokes(
    points: &[Point],
    line: &Playable,
    scale: Scale,
    width: f32,
    timeline: &crate::timeline::Timeline,
) -> Vec<[[f32; 2]; 2]> {
    let up = |tick: f64| height(scale.along(line.at(tick / place_of_one())));
    let mut strokes = Vec::new();
    let mut add = |from: [f32; 2], to: [f32; 2]| strokes.push([from, to]);
    let seen = timeline.tick_at(0.0)..timeline.tick_at(width);
    let first = points.partition_point(|point| (point.tick as f64) <= seen.start);
    let last = points.partition_point(|point| (point.tick as f64) < seen.end);
    let inside = &points[first..last.max(first)];
    if inside.len() as f32 > width {
        // More than one in each point across, so only what shows is worked out.
        let mut old = [0.0, up(seen.start)];
        for x in 1..=width.max(1.0) as usize {
            let new = [x as f32, up(timeline.tick_at(x as f32))];
            add(old, new);
            old = new;
        }
        return strokes;
    }
    let mut from = (0.0_f32, seen.start);
    let ends = inside.iter().map(|point| Some(*point)).chain([None]);
    for end in ends {
        let to = end.map_or((width, seen.end), |point| {
            (timeline.place(point.tick), point.tick as f64)
        });
        let before = points.partition_point(|point| (point.tick as f64) <= from.1);
        let bends = before.checked_sub(1).and_then(|at| points.get(at));
        let bends = bends.is_some_and(|point| point.bend != 0.0 && !point.hold);
        let parts = match bends {
            true => ((to.0 - from.0) / PART).ceil().max(1.0),
            false => 1.0,
        };
        // The value right before the end, where it may jump.
        let until = to.1 - (to.1 - from.1).min(1.0) * 1e-3;
        let mut old = [from.0, up(from.1)];
        for part in 1..=parts as usize {
            let share = part as f32 / parts;
            let tick = from.1 + (until - from.1) * f64::from(share);
            let new = [from.0 + (to.0 - from.0) * share, up(tick)];
            add(old, new);
            old = new;
        }
        if end.is_some() {
            let new = [to.0, up(to.1)];
            if (new[1] - old[1]).abs() > 0.1 {
                add(old, new);
            }
        }
        from = to;
    }
    strokes
}

/// How many ticks the engine counts as 1.
fn place_of_one() -> f64 {
    1.0 / place(1)
}

impl Widget for Lanes {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        self.shape(ctx.text);
        Size::new(max.w, self.lanes.len() as f32 * LANE)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                let Some(lane) = self.lane_at(point[1]) else {
                    return Handled::No;
                };
                ctx.request_focus();
                if let Some(asked) = self.button_at(lane, point) {
                    self.asked.push(asked);
                } else if point[0] >= LEFT {
                    let inside = [point[0] - LEFT, point[1] - lane as f32 * LANE];
                    self.press(lane, inside, clicks, modifiers);
                } else {
                    self.choose(self.lanes[lane].target);
                }
            }
            Event::PointerMove { point } => {
                let Some(drag) = &self.drag else {
                    return Handled::No;
                };
                let inside = [point[0] - LEFT, point[1] - drag.lane as f32 * LANE];
                self.drag_to(inside);
            }
            Event::ModifiersChanged(modifiers) => {
                let Some(drag) = &mut self.drag else {
                    return Handled::No;
                };
                drag.free = modifiers.command;
                let at = drag.at;
                self.drag_to(at);
            }
            Event::PointerUp { .. } if self.drag.is_some() => self.release(),
            Event::PointerCancel if self.drag.is_some() => self.drag = None,
            Event::KeyDown { key, modifiers, .. } => {
                if self.drag.is_some() || !self.key(key, modifiers, ctx) {
                    return Handled::No;
                }
            }
            Event::Scroll { .. } | Event::Zoom { .. } => {
                let mut timeline = self.timeline.borrow_mut();
                return timeline.use_empty(event, LEFT, ctx);
            }
            Event::FocusGained | Event::FocusLost => {}
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let area = ctx.rect();
        for lane in 0..self.lanes.len() {
            self.paint_lane(lane, area, ctx, scene);
        }
        if ctx.shows_ring()
            && let Some(lane) = self.place_of_chosen()
        {
            let reach = look::RING_REACH;
            let top = area.y + lane as f32 * LANE;
            let ring = Rect::new(
                area.x + reach,
                top + reach,
                DIVIDE - 2.0 * reach,
                LANE - 2.0 * reach,
            );
            look::ring(scene, ctx.theme(), ring, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let point = at.point;
        if let Some(drag) = &self.drag {
            return match drag.what {
                What::Points { .. } => PointerShape::Grabbing,
                What::Bend { .. } => PointerShape::UpDown,
                What::Stretch { .. } | What::Select { .. } => PointerShape::Sideways,
            };
        }
        let Some(lane) = self.lane_at(point[1]) else {
            return PointerShape::Usual;
        };
        if point[0] < LEFT {
            return match self.button_at(lane, point) {
                Some(_) => PointerShape::Hand,
                None => PointerShape::Usual,
            };
        }
        match self.under(lane, [point[0] - LEFT, point[1] - lane as f32 * LANE]) {
            Under::Point(_) => PointerShape::Grab,
            Under::Bend(..) => PointerShape::UpDown,
            Under::Edge(..) => PointerShape::Sideways,
            Under::Nothing => PointerShape::Usual,
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Automation");
    }
}
