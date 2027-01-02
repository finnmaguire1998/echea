//! A picture of a sound, with points to drag.

use std::{cell::RefCell, time::Duration};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextSystem};

use crate::{
    help::Help,
    look::{self, Theme},
    motion,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

/// How far from its middle a point can be grabbed.
const REACH: f32 = 14.0;
const POINT: f32 = 12.0;
const POINT_EDGE: f32 = 2.0;
const LINE: f32 = 2.0;
/// The length of a dash, and of the space after it.
const DASH: f32 = 4.0;
/// Between a mark and its word.
const MARK_GAP: f32 = 4.0;
/// Room for the words below the picture.
pub const WORDS: f32 = 20.0;
/// How much finer a drag is with Shift.
const FINE: f32 = 10.0;
/// How strong the colour below a line is.
const FILL: f32 = 0.26;
/// How far from another a point is added with the keyboard, as a part of the width.
const BESIDE: f32 = 0.1;
/// Two points that are this close to being as near as each other are in the same place.
const SAME: f32 = 1.0;
/// How much of the colour of its picture goes when it is as dim as it gets.
const DIMMEST: f32 = 0.75;
/// How thick a mark for a note is.
const NOTE: f32 = 5.0;
/// The same for the sound behind the line, before and after what the device does to it.
const BEFORE: f32 = 0.13;
const AFTER: f32 = 0.34;
/// Of the thin line, and of the edge of the sound, against what is behind them.
const NOW: f32 = 0.7;
const EDGE: f32 = 0.55;
/// Lower than this, a sound is not drawn.
const LOWEST: f32 = 0.002;
/// Tells the travel apart from other things that move.
const PART_TRAVEL: u8 = 0;

/// What a picture shows. Places go from 0 to 1, from the bottom left.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Drawing {
    #[default]
    Empty,
    /// A line from left to right, filled below.
    Line(Vec<[f32; 2]>),
    /// The same, with another line that is dashed and not filled.
    Two(Vec<[f32; 2]>, Vec<[f32; 2]>),
    /// A line that goes above and below a level height, filled between the two.
    Around(Vec<[f32; 2]>, f32),
    /// The same, without a line at that height.
    Level(Vec<[f32; 2]>, f32),
    /// Heights at even steps, the same above and below the middle.
    Wave(Vec<f32>),
    /// Each has its middle and its height.
    Bars(Vec<[f32; 2]>),
    /// Flat marks, as notes are drawn. Each has where it starts, its middle from bottom to top,
    /// and its length.
    Notes(Vec<[f32; 3]>),
    /// Lines from left to right, from the lowest to the highest. Each is filled down to the one
    /// below it, and has how strong its colour is, from 0 to 1.
    Layers(Vec<(Vec<[f32; 2]>, f32)>),
}

/// The picture part of the way from one to another, or the new one if they do not match.
fn between(from: &Drawing, to: &Drawing, part: f32) -> Drawing {
    fn mix<const N: usize>(from: &[[f32; N]], to: &[[f32; N]], part: f32) -> Vec<[f32; N]> {
        if from.len() != to.len() {
            return to.to_vec();
        }
        let pairs = from.iter().zip(to);
        pairs
            .map(|(a, b)| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part))
            .collect()
    }
    let level = |a: f32, b: f32| a + (b - a) * part;
    match (from, to) {
        (Drawing::Line(a), Drawing::Line(b)) => Drawing::Line(mix(a, b, part)),
        (Drawing::Two(a, c), Drawing::Two(b, d)) => Drawing::Two(mix(a, b, part), mix(c, d, part)),
        (Drawing::Around(a, c), Drawing::Around(b, d)) => {
            Drawing::Around(mix(a, b, part), level(*c, *d))
        }
        (Drawing::Wave(a), Drawing::Wave(b)) if a.len() == b.len() => {
            Drawing::Wave(a.iter().zip(b).map(|(a, b)| level(*a, *b)).collect())
        }
        (Drawing::Bars(a), Drawing::Bars(b)) => Drawing::Bars(mix(a, b, part)),
        (Drawing::Notes(a), Drawing::Notes(b)) => Drawing::Notes(mix(a, b, part)),
        // A curve has a sample more for each of its points, so the two may not match one to
        // one. The old one is read where the new one has its samples.
        (Drawing::Level(a, c), Drawing::Level(b, d)) => {
            let line = b.iter().map(|&[x, y]| {
                let from = height_at(a, x).unwrap_or(y);
                [x, from + (y - from) * part]
            });
            Drawing::Level(line.collect(), level(*c, *d))
        }
        _ => to.clone(),
    }
}

/// How high a line from left to right is at this place.
fn height_at(line: &[[f32; 2]], x: f32) -> Option<f32> {
    let after = line.partition_point(|point| point[0] < x);
    let right = line.get(after).or(line.last())?;
    let left = line.get(after.wrapping_sub(1)).unwrap_or(right);
    let across = right[0] - left[0];
    let part = if across > 0.0 {
        ((x - left[0]) / across).clamp(0.0, 1.0)
    } else {
        1.0
    };
    Some(left[1] + (right[1] - left[1]) * part)
}

/// A point to drag.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Point {
    pub at: [f32; 2],
    /// Its value, for people to read while they hold it.
    pub words: String,
}

/// What moves on a picture while there is sound. Places are as in [`Drawing`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// The sound before and after what the device does to it: heights at even steps from left
    /// to right, as many in both.
    pub before: Vec<f32>,
    pub after: Vec<f32>,
    /// How far the colour below the line has made way for them, from 0 to 1.
    pub shown: f32,
    /// A thin line: the picture's own line as it is at this moment.
    pub now: Vec<[f32; 2]>,
    /// A small mark that travels along the picture.
    pub mark: Option<[f32; 2]>,
    /// How much of the thin line and the mark shows, from 0 to 1.
    pub strength: f32,
}

struct Drag {
    point: usize,
    /// Where the pointer and the point were when the drag began.
    from: [f32; 2],
    at: [f32; 2],
    fine: bool,
    /// The pointer has left the place where it was pressed.
    moved: bool,
}

/// What a point of a picture is to the keyboard. It has no size, so the pointer never finds
/// it, and its ring is drawn where the point is.
struct PointKeys {
    point: usize,
    label: String,
    /// The picture is of [`many`](Graph::many) points.
    many: bool,
}

impl Widget for PointKeys {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let Event::KeyDown { key, modifiers, .. } = *event else {
            return Handled::No;
        };
        let way = match key {
            _ if modifiers.command => return Handled::No,
            Key::Left => [-1, 0],
            Key::Right => [1, 0],
            Key::Up => [0, 1],
            Key::Down => [0, -1],
            // Only getting here chooses nothing, because Tab also passes points on its way to
            // the controls of the chosen one.
            _ if self.many => {
                ctx.emit(match key {
                    Key::Enter => Action::PointChosen(self.point),
                    Key::Character('+' | '=') => Action::PointAddedBeside(self.point),
                    Key::Delete | Key::Backspace => Action::PointReset(self.point),
                    _ => return Handled::No,
                });
                return Handled::Yes;
            }
            _ => return Handled::No,
        };
        ctx.emit(Action::PointStepped(self.point, way));
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if ctx.shows_ring() {
            let at = ctx.rect();
            let across = POINT + 3.0;
            let around = Rect::new(at.x - across / 2.0, at.y - across / 2.0, across, across);
            look::ring(scene, ctx.theme(), around, across / 2.0);
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label(self.label.as_str());
    }
}

/// What a picture has if its points can be added and taken away.
#[derive(Default)]
struct Many {
    /// Marks from the bottom to the top, as those of `marks` are from left to right.
    heights: &'static [(f32, &'static str)],
    shaped: Vec<TextLayout>,
    /// The height of a new point that is added beside another.
    level: f32,
    /// Which of the points are not there. They keep their number.
    missing: Vec<bool>,
    /// The points that are wider or narrower when the pointer scrolls over them.
    wide: Vec<usize>,
    chosen: Option<usize>,
}

/// Shows a sound, and sends [`Action::PointMoved`] while one of its points is dragged and
/// [`Action::PointReset`] after a double click. A press beside the points does nothing.
///
/// It never changes itself. The program shows what came of a drag. The keyboard reaches each
/// point through [`add_keys`](Self::add_keys), and sends [`Action::PointStepped`].
///
/// The points of [`many`](Self::many) can also be added and taken away, and one is chosen.
pub struct Graph {
    label: String,
    /// The usual name for what it shows. Can be empty, and then it has no box.
    also: &'static str,
    /// The place of a track, which gives the colour.
    track: u8,
    drawing: Drawing,
    points: Vec<Point>,
    live: Live,
    /// Below the picture, at the left and the right.
    ends: [String; 2],
    shaped: [Option<TextLayout>; 2],
    /// The words of each point.
    shaped_points: Vec<Option<TextLayout>>,
    over: Option<usize>,
    drag: Option<Drag>,
    /// Where marks of a scale are, and their words. A picture that has them has no words below
    /// it. If it has only one point, it can be dragged from anywhere.
    marks: Option<&'static [(f32, &'static str)]>,
    /// The scale goes from the bottom to the top, and not from left to right.
    upright: bool,
    /// It shows something that is not heard now.
    faint: bool,
    /// How far the picture is dimmed, from 0 to 1. Its points never are.
    dim: f32,
    /// Which of a synth's waves it has the colour of. 0 is the track's own.
    wave: usize,
    shaped_marks: Vec<TextLayout>,
    keys: Vec<WidgetId>,
    /// Counts the pictures that it has travelled to, so that each travel starts afresh.
    travel: u16,
    /// What it travels from, and how long it takes.
    from: Option<(Drawing, Vec<[f32; 2]>, Duration)>,
    /// What was drawn last.
    drawn: RefCell<(Drawing, Vec<[f32; 2]>)>,
    many: Option<Many>,
}

impl Graph {
    pub fn new(label: impl Into<String>, ends: [&str; 2]) -> Self {
        Self {
            label: label.into(),
            also: "",
            track: 0,
            drawing: Drawing::Empty,
            points: Vec::new(),
            live: Live::default(),
            ends: ends.map(Into::into),
            shaped: [None, None],
            shaped_points: Vec::new(),
            over: None,
            drag: None,
            marks: None,
            upright: false,
            faint: false,
            dim: 0.0,
            wave: 0,
            shaped_marks: Vec::new(),
            keys: Vec::new(),
            travel: 0,
            from: None,
            drawn: RefCell::default(),
            many: None,
        }
    }

    /// Says what others usually call it, in a box while the pointer rests on it.
    pub fn also(mut self, text: &'static str) -> Self {
        self.also = text;
        self
    }

    /// The picture is the control of its first point: a drag anywhere on it moves that point
    /// by as far as the pointer goes, and a double click puts it back. `marks` is its scale,
    /// which takes the place of the words below.
    pub fn anywhere(mut self, marks: &'static [(f32, &'static str)]) -> Self {
        self.marks = Some(marks);
        self
    }

    /// Has a scale from the bottom to the top, which takes the place of the words below. With
    /// one point, it can be dragged from anywhere, as with [`anywhere`](Self::anywhere).
    pub fn upright(mut self, marks: &'static [(f32, &'static str)]) -> Self {
        (self.marks, self.upright) = (Some(marks), true);
        self
    }

    /// Has points that can be added and taken away. `marks` is its scale from left to right, and
    /// `heights` from the bottom to the top. `level` is the height at which a point does
    /// nothing. Show it with [`show_many`](Self::show_many).
    ///
    /// A press on a point and Enter send [`Action::PointChosen`]. A double click on an empty
    /// place sends [`Action::PointAdded`], and + sends [`Action::PointAddedBeside`]. A double
    /// click on a point and ⌫ send [`Action::PointReset`], which takes it away here. Scrolling
    /// over some points sends [`Action::PointScrolled`].
    pub fn many(
        mut self,
        marks: &'static [(f32, &'static str)],
        heights: &'static [(f32, &'static str)],
        level: f32,
    ) -> Self {
        self.marks = Some(marks);
        self.many = Some(Many {
            heights,
            level,
            ..Many::default()
        });
        self
    }

    /// Makes it look faint, because it does nothing at the moment. Returns whether that is a
    /// change.
    pub fn set_faint(&mut self, faint: bool) -> bool {
        std::mem::replace(&mut self.faint, faint) != faint
    }

    /// Dims the picture and leaves its points as they are, because what it shows is turned
    /// down at the moment. `dim` goes from 0 to 1. Returns whether that is a change.
    pub fn set_dim(&mut self, dim: f32) -> bool {
        std::mem::replace(&mut self.dim, dim) != dim
    }

    /// Gives it the colour of one of a synth's waves, where 0 has the track's own. Returns
    /// whether that is a change.
    pub fn set_wave(&mut self, wave: usize) -> bool {
        std::mem::replace(&mut self.wave, wave) != wave
    }

    /// Lets the keyboard reach up to `most` points of the picture `id`, one after the other.
    /// Returns a widget for each, which sends [`Action::PointStepped`].
    pub fn add_keys(tree: &mut Tree, id: WidgetId, most: usize) -> Vec<WidgetId> {
        let graph = tree.get::<Self>(id);
        let many = graph.is_some_and(|graph| graph.many.is_some());
        let label = graph.map(|graph| graph.label.clone());
        let label = label.unwrap_or_default();
        let keys = (0..most).map(|point| {
            let label = label.clone();
            tree.add(id, PointKeys { point, label, many })
        });
        keys.collect()
    }

    /// Returns whether anything changed.
    pub fn show(&mut self, track: u8, drawing: Drawing, points: Vec<Point>) -> bool {
        let same = (self.track, &self.drawing, &self.points) == (track, &drawing, &points);
        if !same {
            (self.track, self.drawing, self.points) = (track, drawing, points);
            self.shaped_points = vec![None; self.points.len()];
            self.over = self.over.filter(|over| *over < self.points.len());
            self.from = None;
        }
        !same
    }

    /// Shows what moves on it now. Returns whether anything changed.
    pub fn show_live(&mut self, live: Live) -> bool {
        let changed = self.live != live;
        self.live = live;
        changed
    }

    pub fn live(&self) -> &Live {
        &self.live
    }

    /// The same, but the picture bends to the new one from what is drawn, if things may
    /// move. It takes `time`, and a part with no match is there at once.
    pub fn travel_to(
        &mut self,
        track: u8,
        drawing: Drawing,
        points: Vec<Point>,
        time: Duration,
    ) -> bool {
        let drawn = self.drawn.borrow().clone();
        let changed = self.show(track, drawing, points);
        if changed {
            self.travel = self.travel.wrapping_add(1);
            self.from = Some((drawn.0, drawn.1, time));
        }
        changed
    }

    /// Shows a picture of [`many`](Self::many) points. `None` is one that is not there, and the
    /// others keep their number. Scrolling changes those in `wide`. Returns whether anything
    /// changed.
    pub fn show_many(
        &mut self,
        track: u8,
        drawing: Drawing,
        points: Vec<Option<Point>>,
        chosen: Option<usize>,
        wide: Vec<usize>,
    ) -> bool {
        let missing: Vec<_> = points.iter().map(Option::is_none).collect();
        let points = points.into_iter().map(Option::unwrap_or_default).collect();
        let mut changed = self.show(track, drawing, points);
        if let Some(many) = &mut self.many {
            changed |= (&many.missing, many.chosen) != (&missing, chosen);
            (many.missing, many.chosen, many.wide) = (missing, chosen, wide);
        }
        self.over = self.over.filter(|over| self.is_there(*over));
        if self.drag.as_ref().is_some_and(|d| !self.is_there(d.point)) {
            self.drag = None;
        }
        changed
    }

    /// The same, but the picture bends to the new one as in [`travel_to`](Self::travel_to).
    /// A point that was not there is at its place at once.
    pub fn travel_many(
        &mut self,
        track: u8,
        drawing: Drawing,
        points: Vec<Option<Point>>,
        chosen: Option<usize>,
        wide: Vec<usize>,
        time: Duration,
    ) -> bool {
        let (from, mut places) = self.drawn.borrow().clone();
        let was: Vec<_> = (0..points.len()).map(|i| self.is_there(i)).collect();
        let old = (self.drawing.clone(), self.points.clone());
        let changed = self.show_many(track, drawing, points, chosen, wide);
        if (&old.0, &old.1) != (&self.drawing, &self.points) {
            for (i, place) in places.iter_mut().enumerate() {
                if let Some(point) = self.points.get(i).filter(|_| was.get(i) != Some(&true)) {
                    *place = point.at;
                }
            }
            self.travel = self.travel.wrapping_add(1);
            self.from = Some((from, places, time));
        }
        changed
    }

    /// Whether the picture has this point now.
    pub fn is_there(&self, point: usize) -> bool {
        let missing = self.many.as_ref().and_then(|many| many.missing.get(point));
        point < self.points.len() && missing != Some(&true)
    }

    /// The point that is chosen, in a picture of [`many`](Self::many).
    pub fn chosen(&self) -> Option<usize> {
        self.many.as_ref()?.chosen
    }

    /// An empty place to the right of this point, or to the left if there is no room. `None`
    /// if the picture cannot have more points.
    pub fn beside(&self, point: usize) -> Option<[f32; 2]> {
        let many = self.many.as_ref()?;
        let from = self.points.get(point)?.at[0];
        let is_free = |x: &f32| {
            let mut others = (0..self.points.len()).filter(|i| self.is_there(*i));
            (0.0..=1.0).contains(x)
                && others.all(|i| (self.points[i].at[0] - x).abs() > BESIDE / 2.0)
        };
        let steps = |way: f32| (1..=10_u8).map(move |i| from + way * BESIDE * f32::from(i));
        let free = steps(1.0).chain(steps(-1.0)).find(is_free);
        Some([free.unwrap_or(from), many.level])
    }

    pub fn drawing(&self) -> &Drawing {
        &self.drawing
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// What to draw now, and where its points are.
    fn on_the_way(&self, ctx: &PaintCtx) -> (Drawing, Vec<[f32; 2]>) {
        // Asked for in every frame, so that a travel has somewhere to start.
        let travel = f32::from(self.travel);
        let time = self.from.as_ref().map_or(motion::AT_ONCE, |from| from.2);
        let part = (ctx.slide(PART_TRAVEL, travel, time) - (travel - 1.0)).clamp(0.0, 1.0);
        let places: Vec<_> = self.points.iter().map(|point| point.at).collect();
        let shown = match &self.from {
            Some((from, was, _)) if part < 1.0 => {
                let pairs = was.iter().zip(&places);
                let mixed: Vec<_> = pairs
                    .map(|(a, b)| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part))
                    .collect();
                let places = if was.len() == places.len() {
                    mixed
                } else {
                    places
                };
                (between(from, &self.drawing, part), places)
            }
            _ => (self.drawing.clone(), places),
        };
        self.drawn.borrow_mut().clone_from(&shown);
        shown
    }

    /// The part of its area that has no words.
    fn picture(&self, area: Rect) -> Rect {
        let words = if self.marks.is_some() { 0.0 } else { WORDS };
        Rect::new(area.x, area.y, area.w, (area.h - words).max(0.0))
    }

    /// Where a place in the picture is on the screen.
    pub fn on_screen(&self, area: Rect, [x, y]: [f32; 2]) -> [f32; 2] {
        let picture = inner(self.picture(area));
        [picture.x + x * picture.w, picture.y + (1.0 - y) * picture.h]
    }

    fn nearest(&self, size: Size, [x, y]: [f32; 2]) -> Option<usize> {
        let area = size.area();
        let far = |i: usize| {
            let [px, py] = self.on_screen(area, self.points[i].at);
            (px - x).hypot(py - y)
        };
        if let Some(many) = &self.many {
            let there = (0..self.points.len()).filter(|i| self.is_there(*i));
            let near = there.filter(|i| far(*i) <= REACH);
            let near = near.min_by(|a, b| far(*a).total_cmp(&far(*b)))?;
            // So that a point can always be pulled off another.
            let chosen = many.chosen.filter(|i| self.is_there(*i));
            return chosen
                .filter(|i| far(*i) <= far(near) + SAME)
                .or(Some(near));
        }
        let points = self.points.iter().map(|p| self.on_screen(area, p.at));
        let near = nearest(points, [x, y], REACH);
        let inside = area.contains([x, y]);
        near.or_else(|| (self.marks.is_some() && inside && self.points.len() == 1).then_some(0))
    }

    /// Where a place on the screen is in the picture, if it is on it.
    fn in_picture(&self, size: Size, [x, y]: [f32; 2]) -> Option<[f32; 2]> {
        let picture = self.picture(size.area());
        let room = inner(picture);
        let fits = picture.contains([x, y]) && room.w > 0.0 && room.h > 0.0;
        fits.then(|| {
            [
                ((x - room.x) / room.w).clamp(0.0, 1.0),
                (1.0 - (y - room.y) / room.h).clamp(0.0, 1.0),
            ]
        })
    }

    /// Draws one mark of a scale, and its word where that has room.
    fn set_over(&mut self, over: Option<usize>, ctx: &mut EventCtx) {
        if self.over != over {
            self.over = over;
            ctx.redraw();
        }
    }

    /// How far from left to right a place on the widget is, from 0 to 1.
    pub fn along(&self, size: Size, x: f32) -> f32 {
        let room = inner(self.picture(size.area()));
        ((x - room.x) / room.w.max(1.0)).clamp(0.0, 1.0)
    }

    /// The point whose words show.
    fn active(&self) -> Option<usize> {
        self.drag.as_ref().map(|drag| drag.point).or(self.over)
    }
}

impl Graph {
    /// The lines of the scale.
    fn draw_scale(&self, scene: &mut Scene, theme: Theme, picture: Rect) {
        let room = inner(picture);
        let along = self.marks.unwrap_or_default().iter();
        let along = along.map(|(at, _)| (*at, self.upright));
        let heights = self.many.iter().flat_map(|many| many.heights);
        for (at, upright) in along.chain(heights.map(|(at, _)| (*at, true))) {
            let line = if upright {
                let y = room.y + (1.0 - at) * room.h;
                Rect::new(picture.x, y, picture.w, 1.0)
            } else {
                Rect::new(room.x + at * room.w, picture.y, 1.0, picture.h)
            };
            scene.fill(line, 0.0, theme.bar_line());
        }
    }

    fn draw_words_of_scale(&self, scene: &mut Scene, theme: Theme, picture: Rect) {
        let room = inner(picture);
        let marks = self.marks.unwrap_or_default();
        let lines = if self.upright { marks.len() } else { 1 };
        let along = marks.iter().zip(&self.shaped_marks);
        let along = along.map(|((at, _), word)| (*at, word, self.upright, lines));
        let heights = self.many.iter().flat_map(|many| {
            let words = many.heights.iter().zip(&many.shaped);
            words.map(|((at, _), word)| (*at, word, true, 2))
        });
        for (at, word, upright, lines) in along.chain(heights) {
            let origin = if upright {
                let y = room.y + (1.0 - at) * room.h;
                [picture.x + MARK_GAP, y - word.height()]
            } else {
                [room.x + at * room.w + MARK_GAP, picture.y + MARK_GAP]
            };
            // Only where the word has room.
            let fits = origin[0] + word.width() <= picture.x + picture.w
                && origin[1] >= picture.y
                && picture.h >= 2.0 * lines as f32 * word.height();
            if fits {
                scene.push(Primitive::Text {
                    layout: word.clone(),
                    origin,
                    color: theme.faint_text(),
                });
            }
        }
    }
}

impl Live {
    /// Draws both shapes of the sound: the one before, the one after on top of it, and the edge
    /// of that one. Every colour is solid, because parts that overlap would show otherwise.
    fn draw_sound(&self, scene: &mut Scene, area: Rect, [before, after, edge]: [Color; 3]) {
        let last = self.after.len().saturating_sub(1).max(1) as f32;
        let bottom = area.y + area.h;
        let heights = self.before.iter().zip(&self.after);
        let places = heights.enumerate().map(|(i, (before, after))| {
            let x = i as f32 / last;
            [before, after].map(|height| on(area, [x, *height]))
        });
        let places: Vec<_> = places.collect();
        let least = LOWEST * area.h;
        let is_there = |from: [f32; 2], to: [f32; 2]| bottom - from[1].min(to[1]) > least;
        // All of one before any of the next, which would otherwise cover a part of it.
        for ends in places.windows(2) {
            let ([from, hides], [to, hides_too]) = (ends[0], ends[1]);
            let is_hidden = from[1] >= hides[1] && to[1] >= hides_too[1];
            if is_there(from, to) && !is_hidden {
                fill_below(scene, from, to, bottom, before);
            }
        }
        for ends in places.windows(2) {
            let (from, to) = (ends[0][1], ends[1][1]);
            if is_there(from, to) {
                fill_below(scene, from, to, bottom, after);
            }
        }
        for ends in places.windows(2) {
            let (from, to) = (ends[0][1], ends[1][1]);
            if is_there(from, to) {
                scene.push(Primitive::Line {
                    from,
                    to,
                    width: 1.0,
                    color: edge,
                });
            }
        }
    }
}

/// Where a place from 0 to 1 is in this area. It counts from the bottom left.
fn on(area: Rect, [x, y]: [f32; 2]) -> [f32; 2] {
    [area.x + x * area.w, area.y + (1.0 - y) * area.h]
}

/// Which of these points is closest to a place, if any is within reach.
pub fn nearest(
    points: impl Iterator<Item = [f32; 2]>,
    [x, y]: [f32; 2],
    reach: f32,
) -> Option<usize> {
    let far = points.map(|[px, py]| (px - x).hypot(py - y));
    let near = far.enumerate().filter(|(_, far)| *far <= reach);
    near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// Room for a whole point at each edge.
fn inner(picture: Rect) -> Rect {
    let edge = POINT / 2.0;
    Rect::new(
        picture.x + edge,
        picture.y + edge,
        (picture.w - 2.0 * edge).max(0.0),
        (picture.h - edge).max(0.0),
    )
}

impl Widget for Graph {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let shape = |text: &mut TextSystem, words: &str| text.layout(words, look::SMALL_TEXT, None);
        for (shaped, words) in self.shaped.iter_mut().zip(&self.ends) {
            shaped.get_or_insert_with(|| shape(ctx.text, words));
        }
        for (shaped, point) in self.shaped_points.iter_mut().zip(&self.points) {
            shaped.get_or_insert_with(|| shape(ctx.text, &point.words));
        }
        let marks = self.marks.unwrap_or_default();
        if self.shaped_marks.len() != marks.len() {
            let shaped = marks.iter().map(|(_, word)| shape(ctx.text, word));
            self.shaped_marks = shaped.collect();
        }
        if let Some(many) = &mut self.many
            && many.shaped.len() != many.heights.len()
        {
            let shaped = many.heights.iter().map(|(_, word)| shape(ctx.text, word));
            many.shaped = shaped.collect();
        }
        // A point that the picture does not have is not laid out, which hides its keys.
        let area = Rect::new(0.0, 0.0, max.w, max.h);
        self.keys = ctx.children();
        for (i, (key, point)) in self.keys.iter().zip(&self.points).enumerate() {
            if !self.is_there(i) {
                continue;
            }
            let [x, y] = self.on_screen(area, point.at);
            ctx.layout_child(*key, Size::new(0.0, 0.0));
            ctx.place_child(*key, x, y);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                let Some(place) = self.nearest(ctx.size(), point) else {
                    let at = self.in_picture(ctx.size(), point);
                    let Some(at) = at.filter(|_| clicks == 2 && self.many.is_some()) else {
                        return Handled::No;
                    };
                    ctx.emit(Action::PointAdded(at));
                    return Handled::Yes;
                };
                if clicks == 2 {
                    self.drag = None;
                    ctx.emit(Action::PointReset(place));
                } else {
                    self.drag = Some(Drag {
                        point: place,
                        from: point,
                        at: self.points[place].at,
                        fine: modifiers.shift,
                        moved: false,
                    });
                    if self.many.is_some() {
                        ctx.emit(Action::PointChosen(place));
                    }
                }
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                let Some(drag) = &mut self.drag else {
                    let over = self.nearest(ctx.size(), point);
                    self.set_over(over, ctx);
                    return Handled::No;
                };
                // A press that has not moved yet changes nothing.
                drag.moved |= point != drag.from;
                if !drag.moved {
                    return Handled::Yes;
                }
                let Some(drag) = &self.drag else {
                    return Handled::Yes;
                };
                let size = ctx.size();
                let room = inner(self.picture(size.area()));
                if room.w > 0.0 && room.h > 0.0 {
                    let finer = if drag.fine { FINE } else { 1.0 };
                    let x = drag.at[0] + (point[0] - drag.from[0]) / room.w / finer;
                    let y = drag.at[1] - (point[1] - drag.from[1]) / room.h / finer;
                    let to = [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)];
                    ctx.emit(Action::PointMoved(drag.point, to));
                }
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.drag.is_some() => {
                self.drag = None;
                ctx.redraw();
            }
            // Otherwise the panel would move under the pointer.
            Event::Scroll { .. } if self.drag.is_some() => {}
            Event::Scroll { point, delta } if delta[1].abs() > delta[0].abs() => {
                let over = self.nearest(ctx.size(), point);
                let wide = |i: &usize| self.many.as_ref().is_some_and(|m| m.wide.contains(i));
                let Some(over) = over.filter(wide) else {
                    return Handled::No;
                };
                ctx.emit(Action::PointScrolled(over, delta[1]));
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let picture = self.picture(area);
        if picture.w <= 0.0 || picture.h <= 0.0 {
            return;
        }
        let color = if self.faint {
            theme.field_edge()
        } else {
            theme.wave(self.track, self.wave)
        };
        let back = if self.marks.is_some() {
            theme.window()
        } else {
            theme.card()
        };
        let room = inner(picture);
        let drawn = color.mix(back, DIMMEST * self.dim);
        let fill = back.mix(drawn, FILL * (1.0 - self.live.shown));
        if self.marks.is_some() {
            scene.fill(picture, look::RADIUS, back);
            self.draw_scale(scene, theme, picture);
        }
        let (drawing, places) = self.on_the_way(ctx);
        if let (true, Drawing::Line(line) | Drawing::Two(line, _)) =
            (self.live.shown > 0.0, &drawing)
        {
            let line: Vec<_> = line.iter().map(|place| on(room, *place)).collect();
            for ends in line.windows(2) {
                fill_below(scene, ends[0], ends[1], room.y + room.h, fill);
            }
            let before = back.blend(theme.text(), BEFORE);
            let after = back.blend(color, AFTER);
            let edge = back.blend(color, EDGE);
            self.live.draw_sound(scene, room, [before, after, edge]);
            // The sound must not hide them.
            self.draw_words_of_scale(scene, theme, picture);
            join(scene, &line, drawn);
            if let Drawing::Two(_, dashed) = &drawing {
                let dashed: Vec<_> = dashed.iter().map(|place| on(room, *place)).collect();
                dash(scene, &dashed, drawn);
            }
        } else {
            self.draw_words_of_scale(scene, theme, picture);
            draw(scene, &drawing, room, drawn, fill);
        }
        if self.live.strength > 0.0 {
            let color = color.with_opacity(NOW * self.live.strength);
            let places = self.live.now.iter().map(|place| on(room, *place));
            let places: Vec<_> = places.collect();
            for ends in places.windows(2) {
                scene.push(Primitive::Line {
                    from: ends[0],
                    to: ends[1],
                    width: 1.0,
                    color,
                });
            }
        }
        let bottom = picture.y + picture.h;
        if !matches!(self.drawing, Drawing::Wave(_)) {
            let base = Rect::new(picture.x, bottom - 1.0, picture.w, 1.0);
            scene.fill(base, 0.0, theme.field_edge());
        }
        let keyed = self.keys.iter().position(|key| ctx.shows_ring_on(*key));
        let active = self
            .active()
            .filter(|_| self.drag.is_some() || ctx.hovered())
            .or(keyed);
        let chosen = self.chosen();
        // The chosen one is over the others.
        let order = (0..self.points.len()).filter(|i| chosen != Some(*i));
        for i in order.chain(chosen) {
            let Some(point) = self.points.get(i).filter(|_| self.is_there(i)) else {
                continue;
            };
            let at = places.get(i).copied().unwrap_or(point.at);
            let [x, y] = self.on_screen(area, at);
            let across = if active == Some(i) {
                POINT + 3.0
            } else {
                POINT
            };
            // One that is chosen has to stand out from its line.
            let (edge, is_filled) = match self.many {
                Some(_) if !self.faint => (theme.text(), chosen == Some(i)),
                Some(_) => (color, chosen == Some(i)),
                None => (color, active == Some(i)),
            };
            scene.push(Primitive::Quad {
                rect: Rect::new(x - across / 2.0, y - across / 2.0, across, across),
                radius: across / 2.0,
                fill: if is_filled { edge } else { back },
                border: POINT_EDGE,
                border_color: edge,
            });
        }
        let mut write = |text: &TextLayout, right: bool, color| {
            let spare = if right { area.w - text.width() } else { 0.0 };
            scene.push(Primitive::Text {
                layout: text.clone(),
                origin: [area.x + spare, bottom + (WORDS - text.height()) / 2.0 + 1.0],
                color,
            });
        };
        if self.marks.is_some() {
            return;
        }
        let [left, right] = &self.shaped;
        // The value takes the place of both ends, which could be too long beside it.
        match active.and_then(|i| self.shaped_points.get(i)?.as_ref()) {
            Some(words) => write(words, false, theme.text()),
            None => {
                left.iter()
                    .for_each(|text| write(text, false, theme.faint_text()));
                right
                    .iter()
                    .for_each(|text| write(text, true, theme.faint_text()));
            }
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.drag.is_some() {
            PointerShape::Grabbing
        } else if self.nearest(at.size, at.point).is_some() {
            PointerShape::Grab
        } else {
            PointerShape::Usual
        }
    }

    fn help(&self) -> Option<Help> {
        (!self.also.is_empty()).then(|| Help {
            name: self.label.clone(),
            also: self.also.into(),
            ..Help::default()
        })
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Image);
        node.set_label(self.label.as_str());
    }
}

/// Draws a sound in this area. The fill is solid, or the steps that it is made of would show.
pub fn draw(scene: &mut Scene, drawing: &Drawing, area: Rect, line: Color, fill: Color) {
    let bottom = area.y + area.h;
    let at = |[x, y]: [f32; 2]| [area.x + x * area.w, bottom - y * area.h];
    match drawing {
        Drawing::Empty => {}
        Drawing::Line(points) => {
            let points: Vec<_> = points.iter().map(|point| at(*point)).collect();
            for ends in points.windows(2) {
                fill_below(scene, ends[0], ends[1], bottom, fill);
            }
            join(scene, &points, line);
        }
        Drawing::Two(points, dashed) => {
            let below = Drawing::Line(points.clone());
            draw(scene, &below, area, line, fill);
            let dashed: Vec<_> = dashed.iter().map(|point| at(*point)).collect();
            dash(scene, &dashed, line);
        }
        Drawing::Around(points, level) => {
            let base = bottom - level * area.h;
            let drawing = Drawing::Level(points.clone(), *level);
            draw(scene, &drawing, area, line, fill);
            dash(scene, &[[area.x, base], [area.x + area.w, base]], line);
        }
        Drawing::Level(points, level) => {
            let base = bottom - level * area.h;
            let points: Vec<_> = points.iter().map(|point| at(*point)).collect();
            for ends in points.windows(2) {
                let [from, to] = [ends[0], ends[1]];
                if from[1].max(to[1]) <= base {
                    fill_below(scene, from, to, base, fill);
                } else if from[1].min(to[1]) >= base {
                    fill_above(scene, from, to, base, fill);
                } else {
                    let part = (base - from[1]) / (to[1] - from[1]);
                    let middle = [from[0] + (to[0] - from[0]) * part, base];
                    for (from, to) in [(from, middle), (middle, to)] {
                        if from[1].min(to[1]) < base {
                            fill_below(scene, from, to, base, fill);
                        } else {
                            fill_above(scene, from, to, base, fill);
                        }
                    }
                }
            }
            join(scene, &points, line);
        }
        Drawing::Wave(heights) => {
            let middle = area.y + area.h / 2.0;
            let last = heights.len().saturating_sub(1).max(1) as f32;
            let edge = |side: f32| {
                let points = heights.iter().enumerate().map(|(i, height)| {
                    [
                        area.x + area.w * i as f32 / last,
                        middle - side * height * area.h / 2.0,
                    ]
                });
                points.collect::<Vec<_>>()
            };
            let (top, low) = (edge(1.0), edge(-1.0));
            for (top, low) in top.windows(2).zip(low.windows(2)) {
                fill_below(scene, top[0], top[1], middle, fill);
                fill_above(scene, low[0], low[1], middle, fill);
            }
            join(scene, &top, line);
            join(scene, &low, line);
        }
        Drawing::Bars(bars) => {
            let gap = bars.windows(2).map(|two| two[1][0] - two[0][0]);
            let width = (gap.fold(1.0, f32::min) * area.w * 0.6).clamp(2.0, 26.0);
            for (i, [x, height]) in bars.iter().enumerate() {
                let tall = height * area.h;
                let bar = Rect::new(
                    area.x + x * area.w - width / 2.0,
                    bottom - tall,
                    width,
                    tall,
                );
                let color = if i == 0 {
                    line
                } else {
                    fill.mix(line, 0.25 + 0.6 * height.clamp(0.0, 1.0))
                };
                scene.fill(bar, 3.0_f32.min(width / 2.0).min(tall / 2.0), color);
            }
        }
        Drawing::Layers(layers) => {
            // The highest first, and each covers the lower part of the one before.
            for (points, strength) in layers.iter().rev() {
                let points: Vec<_> = points.iter().map(|point| at(*point)).collect();
                for ends in points.windows(2) {
                    let color = fill.mix(line, *strength);
                    fill_below(scene, ends[0], ends[1], bottom, color);
                }
            }
            if let Some((points, _)) = layers.last() {
                let points: Vec<_> = points.iter().map(|point| at(*point)).collect();
                join(scene, &points, line);
            }
        }
        Drawing::Notes(notes) => {
            let tall = NOTE.min(area.h);
            for [start, middle, length] in notes {
                let y = bottom - middle * (area.h - tall) - tall;
                let long = (length * area.w).max(1.0);
                let note = Rect::new(area.x + start * area.w, y, long, tall);
                scene.fill(note, 2.0_f32.min(long / 2.0), line);
            }
        }
    }
}

/// Draws a thin dashed line along these places.
fn dash(scene: &mut Scene, points: &[[f32; 2]], color: Color) {
    let mut along = 0.0;
    for ends in points.windows(2) {
        let [from, to] = [ends[0], ends[1]];
        let length = (to[0] - from[0]).hypot(to[1] - from[1]);
        let at = |far: f32| [0, 1].map(|i| from[i] + (to[i] - from[i]) * far / length);
        let mut done = 0.0;
        while done < length {
            let place = along % (2.0 * DASH);
            let (drawn, left) = if place < DASH {
                (true, DASH - place)
            } else {
                (false, 2.0 * DASH - place)
            };
            // At least a little, so that it always gets to the end.
            let next = (done + left.max(0.01)).min(length);
            if drawn {
                scene.push(Primitive::Line {
                    from: at(done),
                    to: at(next),
                    width: 1.0,
                    color,
                });
            }
            along += next - done;
            done = next;
        }
    }
}

fn fill_below(scene: &mut Scene, from: [f32; 2], to: [f32; 2], base: f32, color: Color) {
    let low = from[1].max(to[1]);
    let width = to[0] - from[0];
    // Half a point more, so that no gap shows between two of them.
    scene.fill(
        Rect::new(from[0], low, width + 0.5, (base - low).max(0.0)),
        0.0,
        color,
    );
    if (from[1] - to[1]).abs() > 0.1 {
        let corner = if from[1] < to[1] { from[0] } else { to[0] };
        let corners = [from, to, [corner, low]];
        scene.push(Primitive::Triangle {
            corners,
            rounding: 0.0,
            color,
        });
    }
}

fn fill_above(scene: &mut Scene, from: [f32; 2], to: [f32; 2], base: f32, color: Color) {
    let high = from[1].min(to[1]);
    let width = to[0] - from[0];
    scene.fill(
        Rect::new(from[0], base, width + 0.5, (high - base).max(0.0)),
        0.0,
        color,
    );
    if (from[1] - to[1]).abs() > 0.1 {
        let corner = if from[1] > to[1] { from[0] } else { to[0] };
        let corners = [from, to, [corner, high]];
        scene.push(Primitive::Triangle {
            corners,
            rounding: 0.0,
            color,
        });
    }
}

fn join(scene: &mut Scene, points: &[[f32; 2]], color: Color) {
    for ends in points.windows(2) {
        scene.push(Primitive::Line {
            from: ends[0],
            to: ends[1],
            width: LINE,
            color,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::tree::Motion;
    use crate::{
        testing::{Fixture, NONE, SHIFT, actions, assert_finite},
        tree::WidgetId,
    };

    fn point(at: [f32; 2]) -> Point {
        let words = "2.5 kHz".into();
        Point { at, words }
    }

    /// Points 0 and 2 of a picture whose points can be added, with the last one chosen.
    fn many() -> (Fixture, WidgetId, Vec<WidgetId>) {
        let graph = Graph::new("Equaliser", ["", ""]).many(&[(0.5, "1k")], &[(0.8, "+12")], 0.5);
        let mut f = Fixture::new();
        f.tree = crate::tree::Tree::new(graph);
        let id = f.tree.root();
        let keys = Graph::add_keys(&mut f.tree, id, 3);
        show_many(&mut f, id, [Some([0.25, 0.5]), None, Some([0.75, 0.9])], 2);
        (f, id, keys)
    }

    fn show_many(f: &mut Fixture, id: WidgetId, points: [Option<[f32; 2]>; 3], chosen: usize) {
        let points = points.map(|at| at.map(point));
        let graph = f.tree.get_mut::<Graph>(id).unwrap();
        let line = Drawing::Level(vec![[0.0, 0.2], [1.0, 0.9]], 0.5);
        graph.show_many(4, line, points.into(), Some(chosen), vec![0]);
        f.layout();
    }

    #[test]
    fn a_double_click_adds_a_point_or_takes_one_away() {
        let (mut f, id, _) = many();
        let empty = place(&f, id, [0.5, 0.25]);
        let outcome = f.down(empty, 1, NONE);
        assert!(!outcome.used && actions(outcome).is_empty());
        match actions(f.down(empty, 2, NONE))[..] {
            [Action::PointAdded(at)] => assert!(near(at, [0.5, 0.25]), "{at:?}"),
            ref other => panic!("{other:?}"),
        }
        let there = place(&f, id, [0.75, 0.9]);
        assert_eq!(actions(f.down(there, 2, NONE)), [Action::PointReset(2)]);
        // A point that is missing cannot be pressed, wherever it is.
        let corner = place(&f, id, [0.0, 0.0]);
        assert!(actions(f.down(corner, 1, NONE)).is_empty());
    }

    #[test]
    fn a_press_chooses_a_point_and_a_drag_moves_it() {
        let (mut f, id, _) = many();
        let from = place(&f, id, [0.25, 0.5]);
        assert_eq!(actions(f.down(from, 1, NONE)), [Action::PointChosen(0)]);
        let (moving, at) = moved(&actions(f.move_to(place(&f, id, [0.5, 0.75]))));
        assert!(moving == 0 && near(at, [0.5, 0.75]), "{at:?}");
        // An undo can take it away while it is held.
        show_many(&mut f, id, [None, None, Some([0.75, 0.9])], 2);
        assert!(actions(f.move_to(place(&f, id, [0.4, 0.75]))).is_empty());
    }

    #[test]
    fn a_press_on_two_points_in_one_place_takes_the_chosen_one() {
        for chosen in [0, 2] {
            let (mut f, id, _) = many();
            show_many(
                &mut f,
                id,
                [Some([0.5, 0.5]), None, Some([0.5, 0.5])],
                chosen,
            );
            let at = place(&f, id, [0.5, 0.5]);
            let pressed = actions(f.down([at[0] + 3.0, at[1]], 1, NONE));
            assert_eq!(pressed, [Action::PointChosen(chosen)]);
        }
        // Otherwise the nearest.
        let (mut f, id, _) = many();
        show_many(&mut f, id, [Some([0.5, 0.5]), None, Some([0.5, 0.55])], 2);
        let at = place(&f, id, [0.5, 0.5]);
        assert_eq!(actions(f.down(at, 1, NONE)), [Action::PointChosen(0)]);
    }

    #[test]
    fn scrolling_over_a_point_that_has_a_width_changes_it() {
        let (mut f, id, _) = many();
        let [first, last, empty] =
            [[0.25, 0.5], [0.75, 0.9], [0.5, 0.25]].map(|at| place(&f, id, at));
        let outcome = f.wheel(first, [0.0, -8.0]);
        assert!(outcome.used);
        assert_eq!(actions(outcome), [Action::PointScrolled(0, -8.0)]);
        for (at, delta) in [
            (last, [0.0, -8.0]),
            (empty, [0.0, -8.0]),
            (first, [8.0, 1.0]),
        ] {
            let outcome = f.wheel(at, delta);
            assert!(!outcome.used && actions(outcome).is_empty());
        }
    }

    #[test]
    fn the_keyboard_chooses_moves_adds_and_takes_away() {
        let (mut f, id, keys) = many();
        // Passing a point chooses nothing, and the missing one is left out.
        for place in [0, 2] {
            assert_eq!(actions(f.key(Key::Tab, NONE)), []);
            assert_eq!(f.tree.focused(), Some(keys[place]));
        }
        assert_eq!(actions(f.key(Key::Enter, NONE)), [Action::PointChosen(2)]);
        let stepped = [Action::PointStepped(2, [0, 1])];
        assert_eq!(actions(f.key(Key::Up, NONE)), stepped);
        for key in [Key::Backspace, Key::Delete] {
            assert_eq!(actions(f.key(key, NONE)), [Action::PointReset(2)]);
        }
        for (x, to) in [(0.75, 0.85), (0.95, 0.85), (0.25, 0.35)] {
            show_many(&mut f, id, [None, None, Some([x, 0.9])], 2);
            let added = actions(f.key(Key::Character('+'), NONE));
            assert_eq!(added, [Action::PointAddedBeside(2)]);
            let graph = f.tree.get::<Graph>(id).unwrap();
            assert!(near(graph.beside(2).unwrap(), [to, 0.5]));
        }
        // Not where another is.
        show_many(&mut f, id, [Some([0.35, 0.5]), None, Some([0.25, 0.9])], 2);
        let graph = f.tree.get::<Graph>(id).unwrap();
        assert!(near(graph.beside(2).unwrap(), [0.45, 0.5]));
    }

    #[test]
    fn a_picture_with_one_point_has_no_keys_to_add_or_take_away() {
        let (mut f, id) = anywhere();
        Graph::add_keys(&mut f.tree, id, 1);
        f.layout();
        assert_eq!(actions(f.key(Key::Tab, NONE)), []);
        for key in [Key::Backspace, Key::Character('+')] {
            let outcome = f.key(key, NONE);
            assert!(!outcome.used && actions(outcome).is_empty());
        }
    }

    /// Two points, on a picture that has the whole width of the window.
    fn graph() -> (Fixture, WidgetId) {
        let mut graph = Graph::new("Tone", ["Dark", "Bright"]);
        let line = vec![[0.0, 0.5], [0.5, 0.8], [1.0, 0.0]];
        let points = vec![point([0.25, 0.5]), point([0.75, 0.5])];
        assert!(graph.show(4, Drawing::Line(line.clone()), points.clone()));
        assert!(!graph.show(4, Drawing::Line(line), points));
        let mut f = Fixture::new();
        f.tree = crate::tree::Tree::new(graph);
        f.layout();
        let id = f.tree.root();
        (f, id)
    }

    #[test]
    fn the_sound_is_behind_the_line_and_leaves_nothing_when_it_has_gone() {
        let (mut f, id) = graph();
        let drawn = |f: &Fixture| {
            let mut scene = Scene::default();
            f.tree.paint(&mut scene);
            let items = scene.items().map(|(item, _)| item.clone());
            items.collect::<Vec<_>>()
        };
        let still = drawn(&f);
        let live = Live {
            before: vec![0.5; 5],
            after: vec![0.5, 0.5, 0.25, 0.0, 0.0],
            shown: 1.0,
            now: vec![[0.0, 0.5], [1.0, 0.5]],
            mark: Some([0.5, 0.5]),
            strength: 1.0,
        };
        let graph = f.tree.get_mut::<Graph>(id).unwrap();
        assert!(graph.show_live(live.clone()));
        assert!(!graph.show_live(live));
        let moving = drawn(&f);
        let theme = Theme::default();
        let (color, back) = (theme.wave(4, 0), theme.card());
        let places = |wanted: Color| -> Vec<usize> {
            let all = moving.iter().enumerate();
            let all = all.filter(|(_, item)| match item {
                Primitive::Quad { fill, .. } => *fill == wanted,
                Primitive::Line { color, .. } => *color == wanted,
                _ => false,
            });
            all.map(|(place, _)| place).collect()
        };
        let before = places(back.blend(theme.text(), BEFORE));
        let after = places(back.blend(color, AFTER));
        let line = places(color);
        // The first part is the same in both, so the grey one is not drawn there.
        assert_eq!((before.len(), after.len()), (3, 3));
        assert!(before.last() < after.first() && after.last() < line.first());

        let graph = f.tree.get_mut::<Graph>(id).unwrap();
        assert!(graph.show_live(Live::default()));
        assert_eq!(format!("{:?}", drawn(&f)), format!("{still:?}"));
    }

    fn place(f: &Fixture, id: WidgetId, at: [f32; 2]) -> [f32; 2] {
        let graph = f.tree.get::<Graph>(id).unwrap();
        graph.on_screen(f.tree.rect(id), at)
    }

    fn moved(actions: &[Action]) -> (usize, [f32; 2]) {
        match actions {
            [Action::PointMoved(point, at)] => (*point, *at),
            other => panic!("one point should move, not {other:?}"),
        }
    }

    fn near([a, b]: [f32; 2], [c, d]: [f32; 2]) -> bool {
        (a - c).abs() < 0.001 && (b - d).abs() < 0.001
    }

    /// What is drawn at this time.
    fn drawn_at(f: &mut Fixture, id: WidgetId, at: Instant) -> (Drawing, Vec<[f32; 2]>) {
        f.tree.set_time(at);
        f.painted();
        f.tree.get::<Graph>(id).unwrap().drawn.borrow().clone()
    }

    #[test]
    fn a_picture_bends_to_the_new_one() {
        let (mut f, id) = graph();
        let start = Instant::now();
        f.tree.set_motion(Motion::Full);
        let line = |height| Drawing::Line(vec![[0.0, height], [1.0, height]]);
        f.tree
            .get_mut::<Graph>(id)
            .unwrap()
            .show(0, line(0.0), vec![point([0.0, 0.0])]);
        drawn_at(&mut f, id, start);
        f.tree.get_mut::<Graph>(id).unwrap().travel_to(
            0,
            line(1.0),
            vec![point([0.0, 1.0])],
            motion::TRAVEL,
        );
        assert_eq!(drawn_at(&mut f, id, start), (line(0.0), vec![[0.0, 0.0]]));
        let halfway = drawn_at(&mut f, id, start + motion::TRAVEL / 2);
        assert_eq!(halfway, (line(0.875), vec![[0.0, 0.875]]));
        let end = drawn_at(&mut f, id, start + motion::TRAVEL);
        assert_eq!(end, (line(1.0), vec![[0.0, 1.0]]));
        // Without a match it is there at once, and so is a picture that is only shown.
        f.tree.get_mut::<Graph>(id).unwrap().travel_to(
            0,
            Drawing::Bars(vec![[0.5, 0.5]]),
            Vec::new(),
            motion::TRAVEL,
        );
        let bars = drawn_at(&mut f, id, start + motion::TRAVEL);
        assert_eq!(bars.0, Drawing::Bars(vec![[0.5, 0.5]]));
        f.tree
            .get_mut::<Graph>(id)
            .unwrap()
            .show(0, line(0.5), Vec::new());
        assert_eq!(drawn_at(&mut f, id, start + motion::TRAVEL).0, line(0.5));
    }

    #[test]
    fn a_point_follows_the_pointer_and_never_jumps_to_it() {
        let (mut f, id) = graph();
        let [x, y] = place(&f, id, [0.75, 0.5]);
        // Beside its middle, but close enough.
        assert_eq!(actions(f.down([x + 5.0, y + 5.0], 1, NONE)), []);
        let [to_x, to_y] = place(&f, id, [0.5, 0.75]);
        let outcome = f.move_to([to_x + 5.0, to_y + 5.0]);
        let (point, at) = moved(&actions(outcome));
        assert_eq!(point, 1);
        assert!(near(at, [0.5, 0.75]), "{at:?}");
        // Outside, it stops at the edges.
        let (_, at) = moved(&actions(f.move_to([-500.0, 5_000.0])));
        assert_eq!(at, [0.0, 0.0]);
        assert_eq!(actions(f.up([0.0, 0.0])), []);
        assert_eq!(actions(f.move_to([50.0, 50.0])), []);
    }

    #[test]
    fn shift_makes_a_drag_ten_times_finer() {
        let (mut f, id) = graph();
        f.down(place(&f, id, [0.25, 0.5]), 1, SHIFT);
        let outcome = f.move_to(place(&f, id, [0.75, 1.0]));
        let (_, at) = moved(&actions(outcome));
        assert!(near(at, [0.3, 0.55]), "{at:?}");
    }

    #[test]
    fn a_double_click_puts_a_point_back() {
        let (mut f, id) = graph();
        let at = place(&f, id, [0.25, 0.5]);
        assert_eq!(actions(f.down(at, 2, NONE)), [Action::PointReset(0)]);
        assert_eq!(actions(f.move_to([10.0, 10.0])), [], "that is no drag");
    }

    #[test]
    fn a_press_beside_the_points_does_nothing() {
        let (mut f, id) = graph();
        let at = place(&f, id, [0.5, 0.8]);
        for clicks in [1, 2] {
            let outcome = f.down(at, clicks, NONE);
            assert!(!outcome.used && actions(outcome).is_empty());
        }
    }

    /// One point on a picture that can be dragged from anywhere.
    fn anywhere() -> (Fixture, WidgetId) {
        let mut graph = Graph::new("Filter", ["Low", "High"]).anywhere(&[(0.5, "1k")]);
        graph.show(
            4,
            Drawing::Line(vec![[0.0, 0.5], [1.0, 0.0]]),
            vec![point([0.5, 0.5])],
        );
        let mut f = Fixture::new();
        f.tree = crate::tree::Tree::new(graph);
        f.layout();
        let id = f.tree.root();
        (f, id)
    }

    #[test]
    fn a_drag_from_anywhere_moves_the_point_by_as_far() {
        let (mut f, id) = anywhere();
        let from = place(&f, id, [0.1, 0.9]);
        assert_eq!(actions(f.down(from, 1, NONE)), []);
        assert_eq!(actions(f.move_to(from)), [], "it has not moved yet");
        let [x, y] = place(&f, id, [0.2, 0.7]);
        let (_, at) = moved(&actions(f.move_to([x, y])));
        assert!(near(at, [0.6, 0.3]), "{at:?}");
        let (_, at) = moved(&actions(f.move_to(from)));
        assert_eq!(at, [0.5, 0.5], "back where it began");
    }

    #[test]
    fn a_double_click_anywhere_puts_the_point_back() {
        let (mut f, id) = anywhere();
        let at = place(&f, id, [0.05, 0.05]);
        assert_eq!(actions(f.down(at, 2, NONE)), [Action::PointReset(0)]);
    }

    #[test]
    fn tab_reaches_each_point_and_the_arrows_step_it() {
        let (mut f, id) = graph();
        let keys = Graph::add_keys(&mut f.tree, id, 3);
        f.layout();
        for (i, key) in keys.iter().take(2).enumerate() {
            f.key(Key::Tab, NONE);
            assert_eq!(f.tree.focused(), Some(*key));
            for (arrow, way) in [
                (Key::Left, [-1, 0]),
                (Key::Right, [1, 0]),
                (Key::Up, [0, 1]),
                (Key::Down, [0, -1]),
            ] {
                let stepped = [Action::PointStepped(i, way)];
                assert_eq!(actions(f.key(arrow, NONE)), stepped);
            }
        }
        // There are only two points.
        f.key(Key::Tab, NONE);
        assert_eq!(f.tree.focused(), Some(keys[0]));
    }

    #[test]
    fn everything_can_be_drawn_at_any_size() {
        let drawings = [
            Drawing::Empty,
            Drawing::Line(vec![]),
            Drawing::Line(vec![[0.0, 1.0], [0.0, 0.0], [1.0, 0.0]]),
            Drawing::Wave(vec![]),
            Drawing::Wave(vec![0.4]),
            Drawing::Wave(vec![1.0, 0.0, 0.5]),
            Drawing::Bars(vec![]),
            Drawing::Bars(vec![[0.0, 1.0], [0.5, 0.0]]),
            Drawing::Notes(vec![]),
            Drawing::Notes(vec![[0.0, 0.0, 0.5], [0.5, 1.0, 0.0]]),
            Drawing::Layers(vec![]),
            Drawing::Layers(vec![
                (vec![], 0.0),
                (vec![[0.0, 0.5], [1.0, 0.0]], 0.5),
                (vec![[0.0, 1.0], [1.0, 0.2]], 1.0),
            ]),
        ];
        for drawing in drawings {
            let (mut f, id) = graph();
            f.change(id, |graph: &mut Graph, _| {
                graph.show(0, drawing.clone(), vec![point([1.0, 1.0])]);
            });
            for (w, h) in [(0.0, 0.0), (1.0, 1.0), (30.0, 12.0), (300.0, 200.0)] {
                f.size = Size::new(w, h);
                f.layout();
                let mut scene = Scene::default();
                f.tree.paint(&mut scene);
                assert_finite(&scene);
            }
        }
    }

    /// A picture with this drawing and one point for each place, in the whole window.
    fn shown(graph: Graph, drawing: Drawing, points: &[[f32; 2]]) -> Fixture {
        let mut graph = graph;
        graph.show(4, drawing, points.iter().map(|at| point(*at)).collect());
        let mut f = Fixture::new();
        f.tree = crate::tree::Tree::new(graph);
        f.layout();
        f
    }

    fn scene(f: &Fixture) -> Scene {
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        scene
    }

    #[test]
    fn an_upright_scale_goes_from_the_bottom_to_the_top() {
        const MARKS: &[(f32, &str)] = &[(0.25, "100"), (0.75, "1k")];
        let f = shown(
            Graph::new("Sweep", ["", ""]).upright(MARKS),
            Drawing::Empty,
            &[],
        );
        let scene = scene(&f);
        let words: Vec<_> = scene
            .items()
            .filter_map(|(item, _)| match item {
                Primitive::Text { origin, .. } => Some(*origin),
                _ => None,
            })
            .collect();
        let [low, high] = words[..] else {
            panic!("each mark has a word, not {words:?}");
        };
        assert_eq!(low[0], high[0]);
        assert!(low[1] > high[1]);
    }

    #[test]
    fn only_a_picture_with_one_point_is_dragged_from_anywhere() {
        for (points, is_dragged) in [
            (&[[0.5, 0.5]][..], true),
            (&[[0.2, 0.5], [0.8, 0.5]], false),
        ] {
            let graph = Graph::new("Sweep", ["", ""]).upright(&[]);
            let mut f = shown(graph, Drawing::Empty, points);
            let id = f.tree.root();
            let [x, y] = place(&f, id, [0.5, 0.9]);
            f.down([x, y], 1, NONE);
            let moved = actions(f.move_to([x + 20.0, y]));
            assert_eq!(!moved.is_empty(), is_dragged);
        }
    }

    #[test]
    fn a_line_around_a_level_is_filled_on_both_sides() {
        let line = vec![[0.0, 1.0], [1.0, 0.0]];
        let f = shown(
            Graph::new("Wave", ["", ""]).anywhere(&[]),
            Drawing::Around(line, 0.5),
            &[],
        );
        let id = f.tree.root();
        let [_, level] = place(&f, id, [0.0, 0.5]);
        assert_finite(&scene(&f));
        let mut ends = [f32::INFINITY, f32::NEG_INFINITY];
        for (item, _) in scene(&f).items() {
            if let Primitive::Triangle { corners, .. } = item {
                for [_, y] in corners {
                    ends = [ends[0].min(*y), ends[1].max(*y)];
                }
            }
        }
        assert!(
            ends[0] < level - 10.0 && ends[1] > level + 10.0,
            "{ends:?} {level}"
        );
    }

    #[test]
    fn a_dashed_line_has_gaps_and_reaches_its_end() {
        let mut scene = Scene::default();
        let color = look::Theme::default().text();
        dash(
            &mut scene,
            &[[0.0, 0.0], [21.0, 0.0], [21.0, 0.0], [21.0, 10.0]],
            color,
        );
        let lines = scene.items().map(|(item, _)| match item {
            Primitive::Line { from, to, .. } => (*from, *to),
            other => panic!("only lines, not {other:?}"),
        });
        let lines: Vec<_> = lines.collect();
        let drawn: f32 = lines
            .iter()
            .map(|(from, to)| (to[0] - from[0]).hypot(to[1] - from[1]))
            .sum();
        assert!((drawn - 31.0 / 2.0).abs() <= DASH, "{drawn}");
        assert!(lines.iter().any(|(_, to)| to[1] > 5.0));
    }

    #[test]
    fn a_faint_picture_loses_the_colour_of_its_track() {
        let line = Drawing::Line(vec![[0.0, 0.5], [1.0, 0.5]]);
        let mut f = shown(Graph::new("Wave", ["", ""]).anywhere(&[]), line, &[]);
        let strong = f.tree.theme().track(4);
        let has = |f: &Fixture| {
            scene(f).items().any(|(item, _)| match item {
                Primitive::Line { color, .. } => *color == strong,
                _ => false,
            })
        };
        assert!(has(&f));
        let id = f.tree.root();
        assert!(f.tree.get_mut::<Graph>(id).unwrap().set_faint(true));
        assert!(!f.tree.get_mut::<Graph>(id).unwrap().set_faint(true));
        assert!(!has(&f));
    }
}
