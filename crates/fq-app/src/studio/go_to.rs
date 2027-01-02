//! Where the song is, in the top bar. A click turns it into a box for where to go.

use std::borrow::Cow;

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_ui::{
    accesskit,
    help::Help,
    look,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Services, Size, Widget, WidgetId,
    },
};

use super::*;
use crate::go_to;

/// How far the box behind the words reaches past them.
const AROUND: f32 = 4.0;
/// Moving less than this is still a click.
const DRAG_START: f32 = 3.0;
/// How far to drag up for each bar, or each beat with Shift, in points.
const POINTS_A_STEP: f32 = 8.0;
/// The least time between two jumps of a song that plays.
const BETWEEN_JUMPS: Duration = Duration::from_millis(100);

/// Holds the position, or the field while a place is being typed. Sends
/// [`Action::Pressed`] to open the field, or on Escape to close it. A drag sends
/// [`Action::Lifted`] with how far up it has gone, then [`Action::Dropped`], and Up and
/// Down send [`Action::ValueChanged`].
pub struct Position {
    text: String,
    shaped: Option<TextLayout>,
    /// What its help says.
    about: String,
    typing: bool,
    /// Where the button went down, and whether it has moved far enough to be a drag.
    press: Option<(f32, bool)>,
}

impl Position {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            shaped: None,
            about: String::new(),
            typing: false,
            press: None,
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns whether the text is different.
    pub fn set(&mut self, text: &str) -> bool {
        let changed = self.text != text;
        if changed {
            self.text = text.into();
            self.shaped = None;
        }
        changed
    }

    /// Says how long the song is, in its help. Returns whether that is a change.
    pub fn set_length(&mut self, length: &str) -> bool {
        let about = format!(
            "Click, then type a bar such as 17 or 17.3.2, or a time such as 1:05, or drag up \
             and down. Shift moves by beats. The song lasts {length}."
        );
        let changed = self.about != about;
        self.about = about;
        changed
    }
}

impl Widget for Position {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let size = Size::new(max.w, look::CONTROL_HEIGHT.min(max.h));
        self.shaped
            .get_or_insert_with(|| ctx.text.layout(&self.text, look::POSITION_TEXT, None));
        if !self.typing {
            ctx.accept_focus();
        } else if let [field] = ctx.children()[..] {
            let field_size = ctx.layout_child(field, size);
            ctx.place_child(field, 0.0, (size.h - field_size.h) / 2.0);
        }
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.typing {
            // What the field does not use.
            let escape = matches!(
                event,
                Event::KeyDown {
                    key: Key::Escape,
                    ..
                }
            );
            if escape {
                ctx.emit(Action::Pressed);
                return Handled::Yes;
            }
            return Handled::No;
        }
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.press = Some((point[1], false));
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                let Some((from, dragged)) = &mut self.press else {
                    return Handled::No;
                };
                let up = *from - point[1];
                *dragged |= up.abs() >= DRAG_START;
                if *dragged {
                    ctx.emit(Action::Lifted(up));
                }
            }
            Event::PointerUp { point } => {
                match self.press.take() {
                    Some((_, true)) => ctx.emit(Action::Dropped(true)),
                    Some(_) if ctx.contains(point) => ctx.emit(Action::Pressed),
                    _ => {}
                }
                ctx.redraw();
            }
            Event::PointerCancel => {
                self.press = None;
                ctx.redraw();
            }
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.press.is_some_and(|(_, dragged)| dragged) => {
                self.press = None;
                ctx.emit(Action::Dropped(false));
                ctx.redraw();
            }
            Event::KeyDown {
                key: key @ (Key::Up | Key::Down),
                modifiers,
                ..
            } if !modifiers.command && !modifiers.word && !modifiers.control => {
                let by = if key == Key::Up { 1.0 } else { -1.0 };
                ctx.emit(Action::ValueChanged(by));
            }
            Event::KeyDown {
                key: Key::Enter | Key::Space,
                modifiers,
                repeat,
            } if !modifiers.command => {
                if !repeat {
                    ctx.emit(Action::Pressed);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if self.typing {
            return;
        }
        let theme = ctx.theme();
        let rect = ctx.rect();
        let around = Rect::new(rect.x - AROUND, rect.y, rect.w + 2.0 * AROUND, rect.h);
        if ctx.hovered() || self.press.is_some() {
            scene.fill(around, look::RADIUS, theme.control_hovered());
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, around, look::RADIUS);
        }
        if let Some(layout) = &self.shaped {
            scene.push_clip(rect);
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [rect.x, rect.y + (rect.h - layout.height()) / 2.0],
                color: theme.text(),
            });
            scene.pop_clip();
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.typing {
            PointerShape::Text
        } else {
            PointerShape::UpDown
        }
    }

    fn help(&self) -> Option<Help> {
        (!self.typing).then(|| Help {
            name: "Go to a bar".into(),
            about: Cow::Owned(self.about.clone()),
            ..Help::default()
        })
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label("Go to a bar");
        node.set_value(self.text.as_str());
    }
}

/// The position is being dragged, or stepped with the arrows.
pub struct Scrub {
    /// Where the song was, and where the cursor was, before it began.
    from: i64,
    cursor: i64,
    /// Where it is to be now.
    to: i64,
    /// The drag counts from this height and place, which change when Shift does.
    anchor: (f32, i64),
    points: f32,
    by_beats: bool,
    /// Where the song was last sent, and when.
    sent: i64,
    sent_at: Option<Instant>,
    /// The button is still down.
    lifted: bool,
}

impl Scrub {
    fn new(at: i64, cursor: i64, by_beats: bool) -> Self {
        Self {
            from: at,
            cursor,
            to: at,
            anchor: (0.0, at),
            points: 0.0,
            by_beats,
            sent: at,
            sent_at: None,
            lifted: false,
        }
    }
}

impl Scrub {
    fn is_recent(&self) -> bool {
        self.sent_at.is_some_and(|at| at.elapsed() < BETWEEN_JUMPS)
    }
}

/// This many bars or beats after a place, and inside the song.
fn stepped(from: i64, steps: i64, by_beats: bool) -> i64 {
    let step = if by_beats {
        TICKS_PER_QUARTER
    } else {
        bar_start(1)
    };
    let to = from.saturating_add(steps.saturating_mul(step));
    to.clamp(0, Song::LONGEST - TICKS_PER_SIXTEENTH)
}

/// A place is being typed.
pub struct Going {
    /// What the field held when it opened.
    shown: String,
}

impl<O: Output> Studio<O> {
    /// Puts a field in the position's place, with the position in it, all chosen.
    pub(super) fn start_going(&mut self, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        self.finish_typing_length(true);
        let shown = position_text(Some(self.shown_place()));
        self.position().typing = true;
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let field = self.ids.position_field;
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(&shown, ctx);
                let all = Event::KeyDown {
                    key: Key::Character('a'),
                    modifiers: Modifiers {
                        command: true,
                        ..Modifiers::default()
                    },
                    repeat: false,
                };
                let _ = field.event(ctx, &all);
            });
        self.tracks.to_focus = Some(field);
        self.going = Some(Going { shown });
    }

    /// Where the song is, or where it would start.
    pub(super) fn shown_place(&self) -> i64 {
        let cursor = self.tracks.list.timeline().cursor();
        self.sound.position().unwrap_or(cursor)
    }

    pub(super) fn position(&mut self) -> &mut Position {
        let position = self.tree.get_mut(self.ids.position);
        position.expect("this widget is the position")
    }

    /// Puts the position back, and goes to what was typed if `go`.
    fn finish_going(&mut self, go: bool) {
        let Some(going) = self.going.take() else {
            return;
        };
        self.position().typing = false;
        if !go {
            return;
        }
        let field = self.tree.get::<TextField>(self.ids.position_field);
        let typed = field.expect("this widget is a field").text().trim();
        // Return alone must not take a playing song back to where the box opened.
        if typed.is_empty() || typed == going.shown {
            return;
        }
        match go_to::read(typed, self.song().tempo()) {
            Ok(at) => {
                let carries_on =
                    self.is_playing() && self.sound.count_left().is_none() && !self.plays_from(at);
                self.move_cursor(at);
                // With a bar after it, so that the cursor is not at the very edge.
                self.tracks.list.timeline().reveal(at..at + bar_start(1));
                if carries_on {
                    self.note_message =
                        Some("Nothing plays there, so the song carries on where it is.".into());
                }
            }
            Err(why) => self.note_message = Some(why.into()),
        }
    }

    /// Moves through the song as the position is dragged this far up.
    fn scrub_to(&mut self, points: f32) {
        let by_beats = self.shift_held;
        if self.scrub.as_ref().is_none_or(|scrub| !scrub.lifted) {
            self.start_scrub(by_beats);
        }
        let Some(scrub) = &mut self.scrub else {
            return;
        };
        if scrub.by_beats != by_beats {
            scrub.by_beats = by_beats;
            scrub.anchor = (scrub.points, scrub.to);
        }
        scrub.points = points;
        let (from_points, from) = scrub.anchor;
        let steps = ((points - from_points) / POINTS_A_STEP) as i64;
        scrub.to = stepped(from, steps, by_beats);
        self.send_scrub();
    }

    /// Starts a drag, which counts from any jump that is still waiting.
    fn start_scrub(&mut self, by_beats: bool) {
        let cursor = self.tracks.list.timeline().cursor();
        let last = self.scrub.take();
        let waits = last.as_ref().filter(|last| last.to != last.sent);
        let at = waits.map_or_else(|| self.shown_place(), |last| last.to);
        let mut scrub = Scrub::new(at, cursor, by_beats);
        scrub.sent = waits.map_or(at, |last| last.sent);
        scrub.sent_at = last.and_then(|last| last.sent_at);
        scrub.lifted = true;
        self.scrub = Some(scrub);
    }

    /// Moves a bar, or a beat with Shift, for an arrow.
    fn nudge_position(&mut self, by: i64) {
        let by_beats = self.shift_held;
        let (at, cursor) = (self.shown_place(), self.tracks.list.timeline().cursor());
        let scrub = self
            .scrub
            .get_or_insert_with(|| Scrub::new(at, cursor, by_beats));
        scrub.to = stepped(scrub.to, by, by_beats);
        self.send_scrub();
    }

    /// Sends the song where the position was moved, unless it was sent elsewhere too short
    /// a while ago. A stopped song only has its cursor moved.
    fn send_scrub(&mut self) {
        let playing = self.is_playing();
        let Some(scrub) = &mut self.scrub else {
            return;
        };
        if scrub.to != scrub.sent && (!playing || !scrub.is_recent()) {
            scrub.sent = scrub.to;
            scrub.sent_at = Some(Instant::now());
            let to = scrub.to;
            self.move_cursor(to);
            self.tracks.list.timeline().reveal(to..to + bar_start(1));
        }
    }

    /// Sends what had to wait, and forgets a move by the arrows once it has gone. Returns
    /// whether the song moved.
    pub(super) fn follow_scrub(&mut self) -> bool {
        let before = self.scrub.as_ref().map(|scrub| scrub.sent);
        self.send_scrub();
        let after = self.scrub.as_ref().map(|scrub| scrub.sent);
        self.scrub
            .take_if(|scrub| !scrub.lifted && scrub.to == scrub.sent && !scrub.is_recent());
        before != after
    }

    /// Whether a jump is waiting for its time.
    pub(super) fn scrub_waits(&self) -> bool {
        self.scrub
            .as_ref()
            .is_some_and(|scrub| scrub.to != scrub.sent)
    }

    /// Ends a drag of the position. Without `keep`, it goes back to where it was. With
    /// it, a jump that has to wait still does.
    fn end_scrub(&mut self, keep: bool) {
        if keep {
            if let Some(scrub) = &mut self.scrub {
                scrub.lifted = false;
            }
            self.follow_scrub();
        } else if let Some(scrub) = self.scrub.take() {
            if self.is_playing() && scrub.sent != scrub.from {
                self.move_cursor(scrub.from);
            }
            self.tracks.list.timeline().set_cursor(scrub.cursor);
        }
    }

    /// Acts on what the position asks for, and on Return or Escape in its field. Returns
    /// whether this was one of them.
    pub(super) fn answer_going(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        let go = match action {
            Action::Lifted(points) if id == self.ids.position => {
                self.scrub_to(*points);
                return true;
            }
            Action::Dropped(keep) if id == self.ids.position => {
                self.end_scrub(*keep);
                return true;
            }
            Action::ValueChanged(by) if id == self.ids.position => {
                self.nudge_position(*by as i64);
                return true;
            }
            Action::Pressed if id == self.ids.position && self.going.is_none() => {
                self.start_going(text);
                return true;
            }
            Action::Pressed if id == self.ids.position => false,
            Action::Submitted if id == self.ids.position_field => true,
            _ => return false,
        };
        self.finish_going(go);
        // So that Space plays from there.
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.clear_focus(&mut services);
        true
    }

    /// Closes the field, and changes nothing, once the keyboard has left it.
    pub(super) fn follow_going(&mut self) {
        // Until the next layout, the field may still be waiting for it.
        let waits = self.tracks.to_focus == Some(self.ids.position_field);
        if !waits && self.tree.focused() != Some(self.ids.position_field) {
            self.finish_going(false);
        }
    }
}
