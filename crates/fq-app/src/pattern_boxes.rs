//! The boxes of an arpeggio's own pattern. Each says which note of the held chord its step
//! plays, with a bar below it for how loud, and the joins between them make a note last longer.
//!
//! It never changes itself. It sends [`Action::PointMoved`] with the number of a control and
//! its new value, and the program shows what came of it.

use std::cell::RefCell;

use fq_devices::arpeggiator::{
    HIGHEST_NOTE, PATTERN_LENGTH, PATTERN_STEPS, join_id, loudness_id, note_id,
};
use fq_engine::device::ParameterId;
use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    help::Help,
    look::{self, Theme},
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

use crate::song_area::draw_text;

/// The narrowest and the widest that a box is.
const NARROWEST: f32 = 20.0;
const WIDEST: f32 = 34.0;
/// Between two boxes, which is what a press joins them by.
const JOIN: f32 = 6.0;
/// The end of the row, which is dragged to give it fewer or more steps.
const HANDLE: f32 = 12.0;
/// The least width of the whole thing.
pub const LEAST_WIDTH: f32 =
    PATTERN_STEPS as f32 * NARROWEST + (PATTERN_STEPS - 1) as f32 * JOIN + HANDLE;
/// Between a box and its bar.
const BELOW_BOX: f32 = 4.0;
/// The share of the height that the bars have, and the least.
const BARS: f32 = 0.3;
const LEAST_BARS: f32 = 18.0;
/// The block in a box that says which note it is.
const BLOCK: f32 = 14.0;
/// How far a note is dragged for the next one.
const PER_NOTE: f32 = 8.0;
/// The range of a step's loudness, in percent.
const SOFTEST: f32 = 10.0;
const LOUDEST: f32 = 200.0;
/// How much a key press changes the loudness.
const LOUDER: f32 = 10.0;

/// One step of the pattern.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Step {
    /// From 1 for the lowest note of the chord. 0 is a rest.
    pub note: u8,
    /// In percent.
    pub loudness: f32,
    /// Its note lasts through the next step.
    pub joined: bool,
}

/// The pattern as the song has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pattern {
    pub steps: [Step; PATTERN_STEPS],
    /// From 1.
    pub length: usize,
}

impl Pattern {
    /// Whether the note before lasts through this step.
    fn carried(&self, step: usize) -> bool {
        step > 0 && step < self.length && self.steps[step - 1].joined
    }

    /// The step where the note that sounds in this one begins.
    fn start_of(&self, mut step: usize) -> usize {
        while self.carried(step) {
            step -= 1;
        }
        step
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    /// A box, from where it was pressed and what it said then.
    Note(usize, f32, u8),
    Loudness(usize),
    Length,
}

/// What is at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Note(usize),
    Loudness(usize),
    /// Between this box and the next.
    Join(usize),
    Length,
}

#[derive(Default)]
pub struct PatternBoxes {
    pattern: Pattern,
    /// The place of the track's colour.
    color: u8,
    /// Which step the keyboard changes.
    chosen: usize,
    drag: Option<Drag>,
    /// The numbers of the notes, once they are needed.
    numbers: RefCell<Vec<TextLayout>>,
}

/// Where things are in a widget of this size.
#[derive(Clone, Copy)]
struct Places {
    width: f32,
    boxes: f32,
    bars: f32,
}

impl Places {
    fn new(size: Size) -> Self {
        let room = size.w - HANDLE - (PATTERN_STEPS - 1) as f32 * JOIN;
        let width = (room / PATTERN_STEPS as f32).clamp(NARROWEST, WIDEST);
        let bars = (size.h * BARS).max(LEAST_BARS).min(size.h);
        let boxes = (size.h - bars - BELOW_BOX).max(0.0);
        Self { width, boxes, bars }
    }

    fn left(self, step: usize) -> f32 {
        step as f32 * (self.width + JOIN)
    }

    /// The box of a step.
    fn box_of(self, step: usize) -> Rect {
        Rect::new(self.left(step), 0.0, self.width, self.boxes)
    }

    fn bar_of(self, step: usize) -> Rect {
        let top = self.boxes + BELOW_BOX;
        Rect::new(self.left(step), top, self.width, self.bars)
    }

    fn handle(self, length: usize) -> Rect {
        let x = self.left(length) - JOIN;
        Rect::new(x, 0.0, HANDLE, self.boxes)
    }

    /// The block in a box that stands for this note. The lowest is at the bottom.
    fn block(self, step: usize, note: u8) -> Rect {
        let room = (self.boxes - BLOCK).max(0.0);
        let up = f32::from(note.saturating_sub(1)) / f32::from(HIGHEST_NOTE - 1);
        Rect::new(self.left(step), room * (1.0 - up), self.width, BLOCK)
    }

    fn part(self, [x, y]: [f32; 2], length: usize) -> Option<Part> {
        if self.handle(length).contains([x, y]) {
            return Some(Part::Length);
        }
        let step = (x / (self.width + JOIN)).floor();
        if step < 0.0 || step as usize >= length || y < 0.0 {
            return None;
        }
        let step = step as usize;
        if x - self.left(step) >= self.width {
            return (step + 1 < length && y < self.boxes).then_some(Part::Join(step));
        }
        Some(if y < self.boxes + BELOW_BOX / 2.0 {
            Part::Note(step)
        } else {
            Part::Loudness(step)
        })
    }
}

impl PatternBoxes {
    /// Returns whether that is a change.
    pub fn show(&mut self, pattern: Pattern, color: u8) -> bool {
        let changed = self.pattern != pattern || self.color != color;
        (self.pattern, self.color) = (pattern, color);
        self.chosen = self.chosen.min(pattern.length.saturating_sub(1));
        changed
    }

    #[cfg(test)]
    pub fn pattern(&self) -> Pattern {
        self.pattern
    }

    /// The middle of a box, a bar, a join or the end of the row, in a widget of this size.
    #[cfg(test)]
    pub fn middle(size: Size, part: &str, step: usize) -> [f32; 2] {
        let places = Places::new(size);
        let rect = match part {
            "note" => places.box_of(step),
            "loudness" => places.bar_of(step),
            "join" => {
                let x = places.left(step) + places.width;
                Rect::new(x, 0.0, JOIN, places.boxes)
            }
            _ => places.handle(step),
        };
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    fn send(ctx: &mut EventCtx, id: ParameterId, value: f32) {
        ctx.emit(Action::PointMoved(id.0 as usize, [value, 0.0]));
    }

    fn set_note(&self, ctx: &mut EventCtx, step: usize, note: u8) {
        if note != self.pattern.steps[step].note {
            Self::send(ctx, note_id(step), note.into());
        }
    }

    fn set_loudness(&self, ctx: &mut EventCtx, step: usize, loudness: f32) {
        let loudness = loudness.round().clamp(SOFTEST, LOUDEST);
        if loudness != self.pattern.steps[step].loudness {
            Self::send(ctx, loudness_id(step), loudness);
        }
    }

    fn set_length(&self, ctx: &mut EventCtx, length: usize) {
        let length = length.clamp(1, PATTERN_STEPS);
        if length != self.pattern.length {
            // The control counts its choices from 0.
            Self::send(ctx, PATTERN_LENGTH, (length - 1) as f32);
        }
    }

    fn toggle_join(&self, ctx: &mut EventCtx, step: usize) {
        if step + 1 < self.pattern.length {
            let joined = !self.pattern.steps[step].joined;
            Self::send(ctx, join_id(step), f32::from(joined));
        }
    }

    fn dragged(&self, ctx: &mut EventCtx, drag: Drag, [x, y]: [f32; 2]) {
        let places = Places::new(ctx.size());
        match drag {
            Drag::Note(step, from, was) => {
                let up = ((from - y) / PER_NOTE).round() as i32;
                let note = (i32::from(was) + up).clamp(0, HIGHEST_NOTE.into());
                self.set_note(ctx, step, note as u8);
            }
            Drag::Loudness(step) => {
                let bar = places.bar_of(step);
                let share = (bar.y + bar.h - y) / bar.h.max(1.0);
                self.set_loudness(ctx, step, share * LOUDEST);
            }
            Drag::Length => {
                let length = ((x + JOIN) / (places.width + JOIN)).round();
                self.set_length(ctx, length.max(1.0) as usize);
            }
        }
    }

    fn key(&mut self, ctx: &mut EventCtx, key: Key, shift: bool) -> Handled {
        let chosen = self.chosen;
        // A box that a note lasts through changes that note.
        let step = self.pattern.start_of(chosen);
        let Step { note, loudness, .. } = self.pattern.steps[step];
        let length = self.pattern.length;
        match key {
            Key::Left if shift => self.set_length(ctx, length - 1),
            Key::Right if shift => self.set_length(ctx, length + 1),
            Key::Left => self.chosen = chosen.saturating_sub(1),
            Key::Right => self.chosen = (chosen + 1).min(length.saturating_sub(1)),
            Key::Up if shift => self.set_loudness(ctx, step, loudness + LOUDER),
            Key::Down if shift => self.set_loudness(ctx, step, loudness - LOUDER),
            Key::Up => self.set_note(ctx, step, (note + 1).min(HIGHEST_NOTE)),
            Key::Down => self.set_note(ctx, step, note.saturating_sub(1)),
            Key::Delete | Key::Backspace => self.set_note(ctx, step, 0),
            // Space stays with play and stop.
            Key::Enter => self.toggle_join(ctx, chosen),
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint_step(&self, ctx: &mut PaintCtx, scene: &mut Scene, places: Places, step: usize) {
        let theme: Theme = ctx.theme();
        let area = ctx.rect();
        let at = |rect: Rect| Rect::new(area.x + rect.x, area.y + rect.y, rect.w, rect.h);
        let Step {
            loudness, joined, ..
        } = self.pattern.steps[step];
        let note = self.pattern.steps[self.pattern.start_of(step)].note;
        let carried = self.pattern.carried(step);
        scene.fill(at(places.box_of(step)), look::RADIUS, theme.control());
        if note > 0 {
            let block = at(places.block(step, note));
            let color = theme.track(self.color);
            let color = if carried {
                theme.resting(color, 0.5)
            } else {
                color
            };
            scene.fill(block, look::RADIUS, color);
            if joined && step + 1 < self.pattern.length {
                let across = Rect::new(block.x + block.w - 2.0, block.y, JOIN + 4.0, block.h);
                scene.fill(across, 0.0, color);
            }
            let numbers = self.numbers.borrow();
            if let Some(number) = numbers.get(usize::from(note) - 1).filter(|_| !carried) {
                let x = block.x + (block.w - number.width()) / 2.0;
                draw_text(scene, number, Rect { x, ..block }, theme.on_accent());
            }
        }
        // A note that lasts through keeps the loudness that it began with.
        if !carried {
            let bar = at(places.bar_of(step));
            let high = (bar.h * loudness / LOUDEST).clamp(2.0, bar.h);
            scene.fill(bar, 2.0, theme.control());
            let filled = Rect::new(bar.x, bar.y + bar.h - high, bar.w, high);
            scene.fill(filled, 2.0, theme.track(self.color));
        }
    }
}

impl Widget for PatternBoxes {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let numbers = self.numbers.get_mut();
        if numbers.is_empty() {
            let shape = |note: u8| ctx.text.layout(&note.to_string(), look::SMALL_TEXT, None);
            numbers.extend((1..=HIGHEST_NOTE).map(shape));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let places = Places::new(ctx.size());
        match *event {
            Event::PointerDown { point, .. } => {
                let Some(part) = places.part(point, self.pattern.length) else {
                    return Handled::No;
                };
                match part {
                    Part::Note(step) => {
                        self.chosen = step;
                        let step = self.pattern.start_of(step);
                        let note = self.pattern.steps[step].note;
                        self.drag = Some(Drag::Note(step, point[1], note));
                    }
                    Part::Loudness(step) => {
                        self.chosen = step;
                        let drag = Drag::Loudness(self.pattern.start_of(step));
                        self.drag = Some(drag);
                        self.dragged(ctx, drag, point);
                    }
                    Part::Join(step) => self.toggle_join(ctx, step),
                    Part::Length => self.drag = Some(Drag::Length),
                }
                ctx.redraw();
                Handled::Yes
            }
            Event::PointerMove { point } => match self.drag {
                Some(drag) => {
                    self.dragged(ctx, drag, point);
                    Handled::Yes
                }
                None => Handled::No,
            },
            Event::PointerUp { .. } | Event::PointerCancel if self.drag.is_some() => {
                self.drag = None;
                ctx.redraw();
                Handled::Yes
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                self.key(ctx, key, modifiers.shift)
            }
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let places = Places::new(Size::new(area.w, area.h));
        for step in 0..self.pattern.length {
            self.paint_step(ctx, scene, places, step);
        }
        let handle = places.handle(self.pattern.length);
        let line = Rect::new(
            area.x + handle.x + handle.w / 2.0 - 1.5,
            area.y + handle.y + handle.h * 0.25,
            3.0,
            handle.h * 0.5,
        );
        scene.fill(line, 1.5, theme.faint_text());
        if ctx.shows_ring() {
            let chosen = places.box_of(self.chosen);
            let chosen = Rect::new(area.x + chosen.x, area.y + chosen.y, chosen.w, chosen.h);
            look::ring(scene, theme, chosen, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let part = match self.drag {
            Some(Drag::Note(..) | Drag::Loudness(_)) => return PointerShape::UpDown,
            Some(Drag::Length) => return PointerShape::Sideways,
            None => Places::new(at.size).part(at.point, self.pattern.length),
        };
        match part {
            Some(Part::Note(_) | Part::Loudness(_)) => PointerShape::UpDown,
            Some(Part::Join(_)) => PointerShape::Hand,
            Some(Part::Length) => PointerShape::Sideways,
            None => PointerShape::Usual,
        }
    }

    fn help(&self) -> Option<Help> {
        Some(Help {
            name: "Your own pattern".into(),
            about: "Drag a box to choose the note, and its bar for how loud. Press between two \
                    boxes to join them. Keys: arrows, Delete for a rest, Enter to join, and \
                    Shift with arrows for loudness and length."
                .into(),
            ..Help::default()
        })
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label("Your own pattern");
    }
}
