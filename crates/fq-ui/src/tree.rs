//! Widgets, and the tree that arranges them and passes them input.
//!
//! The tree does not know about windows. A program turns its window's input
//! into an [`Event`], gives that to [`Tree::event`], and acts on the
//! [`Outcome`]. It calls [`Tree::layout`] and then [`Tree::paint`] to draw.

use std::{
    any::Any,
    cell::RefCell,
    collections::HashMap,
    time::{Duration, Instant},
};

use fq_gfx::{Rect, Scene, TextSystem};

use crate::{
    access::{AccessCtx, Request},
    help::{Help, HelpBox},
    look::Theme,
    motion::{Arrivals, Movements},
    turn::Turn,
    wheel::{ScrollKind, ScrollSource, Scrolling},
};

/// Identifies a widget within its tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WidgetId(pub u64);

/// A width and height in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

impl Size {
    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }

    /// An area of this size with its corner at zero.
    pub const fn area(self) -> Rect {
        Rect::new(0.0, 0.0, self.w, self.h)
    }
}

/// Whether a widget used an event. Unused events go to its parent.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handled {
    Yes,
    No,
}

/// Keys held during an event, named by what they do. Which keys those are
/// depends on the system, so the program decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    /// Runs shortcuts: Command on a Mac, Control elsewhere.
    pub command: bool,
    /// Moves by word: Option on a Mac, Control elsewhere. If the same key is
    /// also `command`, moving by word wins.
    pub word: bool,
    /// Control on a Mac, where it types nothing and is free for shortcuts.
    /// Never set elsewhere, because Control is already `command` there.
    pub control: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Tab,
    Enter,
    Space,
    Escape,
    Backspace,
    Delete,
    /// The function key that opens menus, with Shift.
    F10,
    /// A lower case letter, digit or symbol used in a shortcut.
    Character(char),
}

/// How the pointer looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointerShape {
    #[default]
    Usual,
    /// A pointing hand, over what a click presses.
    Hand,
    /// An open hand, over what can be picked up and moved.
    Grab,
    /// A closed hand, while something is held.
    Grabbing,
    /// A two-way arrow, sideways.
    Sideways,
    /// A two-way arrow, up and down.
    UpDown,
    /// A text cursor.
    Text,
    /// A crosshair, where a press draws.
    Cross,
}

/// Where the pointer is for [`Widget::pointer_shape`], measured from the widget's top left
/// corner. It can be outside the widget while the widget is dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointing {
    pub size: Size,
    pub point: [f32; 2],
    /// The widget's own popup, if it is open.
    pub popup: Option<Rect>,
}

/// Input for a widget. Points are measured from the widget's top left corner.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    PointerMove {
        point: [f32; 2],
    },
    /// The pointer left the window.
    PointerLeave,
    /// The main button went down. `clicks` is 2 for a double click.
    PointerDown {
        point: [f32; 2],
        clicks: u32,
        modifiers: Modifiers,
    },
    PointerUp {
        point: [f32; 2],
    },
    /// The other mouse button went down, or two fingers clicked. Not sent during a drag.
    SecondaryDown {
        point: [f32; 2],
        modifiers: Modifiers,
    },
    /// Modifier keys were pressed or let go. Sent only to a widget that is being dragged.
    ModifiersChanged(Modifiers),
    /// The button's release will never arrive, for example because another
    /// window took over. Whatever was being dragged stays where it is.
    PointerCancel,
    /// Positive distances reveal what is further right and down.
    Scroll {
        point: [f32; 2],
        delta: [f32; 2],
    },
    /// Zooms around a point. Multiply the scale across by the first number, and down by the
    /// second. 1 changes nothing.
    Zoom {
        point: [f32; 2],
        amount: [f32; 2],
    },
    KeyDown {
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
    },
    /// Finished text from the keyboard, an input method or the emoji picker.
    Text(String),
    /// Finished text that also replaces some text just before the caret, such
    /// as an accented letter chosen from a menu. Measured in UTF-16 units.
    ReplaceBefore {
        text: String,
        units: usize,
    },
    /// Unfinished text from an input method, which replaces what it sent
    /// before. Empty text cancels it. The cursor is a range of UTF-8 bytes.
    Composition {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    FocusGained,
    FocusLost,
    /// Something a screen reader asked for. See [`Tree::access_request`].
    Access(Request),
    /// Something inside this widget should be seen. A widget that scrolls moves
    /// just far enough. Measured from the widget's top left corner. Only the
    /// tree sends this.
    ShowArea {
        area: Rect,
    },
}

/// Something a widget did that the program may care about.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// A button was pressed.
    Pressed,
    /// A slider has a new value.
    ValueChanged(f64),
    /// A list has a new selected item.
    Selected(usize),
    /// A field's text changed. Compositions do not count until they finish.
    TextChanged,
    /// Enter was pressed in a field.
    Submitted,
    /// A menu item was chosen, counted from 0. Sent even if it already was.
    Chosen(usize),
    /// One of the [boxes](crate::menu::MenuButton::boxes) of a menu was clicked, counted
    /// from 0. The menu stays open.
    BoxClicked(usize),
    /// It asked to be closed, without choosing anything.
    Closed,
    /// A point of a picture was dragged here. See [`Graph`](crate::graph::Graph).
    PointMoved(usize, [f32; 2]),
    /// A point of a picture was double-clicked, to put it back.
    PointReset(usize),
    /// An arrow key on a point of a picture, as sideways and upright steps.
    PointStepped(usize, [i8; 2]),
    /// A point was asked for here, in a picture whose points can be added and taken away.
    PointAdded([f32; 2]),
    /// Another point was asked for beside this one.
    PointAddedBeside(usize),
    /// A point of a picture that has a chosen one was pressed, or got Enter.
    PointChosen(usize),
    /// The pointer scrolled this far down over a point of a picture.
    PointScrolled(usize, f32),
    /// It is being dragged, and the pointer is this far to the right of its left edge.
    Lifted(f32),
    /// It was let go after [`Lifted`](Self::Lifted), or put back where it was if `false`.
    Dropped(bool),
    /// Someone wants other keys for a row, counted from 0.
    ChangeKeys(usize),
}

/// Copying and pasting, supplied by the program.
pub trait Clipboard {
    /// The text on the clipboard, or `None` if it holds something else.
    fn read(&mut self) -> Result<Option<String>, String>;
    fn write(&mut self, text: &str) -> Result<(), String>;
}

/// What widgets may use while handling an event.
pub struct Services<'a> {
    pub text: &'a mut TextSystem,
    pub clipboard: &'a mut dyn Clipboard,
}

/// What the program should do after an event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub actions: Vec<(WidgetId, Action)>,
    /// A widget used the event, so it must not also run a global shortcut.
    pub used: bool,
    /// Scrolling turned this control, so its action is part of one turn.
    pub turned: Option<WidgetId>,
    /// Something looks different, so draw again.
    pub redraw: bool,
    /// A field finished its composition by itself, for example because of a
    /// click. The input method still holds it, and must be told to forget it.
    pub reset_input_method: bool,
    /// Copying or pasting failed, with a message for the user.
    pub error: Option<String>,
}

pub trait Widget: Any {
    /// Chooses a size no larger than `max`, and places any children.
    ///
    /// This runs before every frame, so keep measured text between calls.
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size;
    /// A widget that only holds others leaves this out, and its events go to its parent.
    fn event(&mut self, _: &mut EventCtx, _: &Event) -> Handled {
        Handled::No
    }
    /// Draws the widget. The tree then draws its children on top.
    fn paint(&self, _: &mut PaintCtx, _: &mut Scene) {}
    /// Draws what must be over the children, such as a scroll bar.
    fn paint_over(&self, _: &mut PaintCtx, _: &mut Scene) {}
    /// Draws this widget's popup, above every other widget and never cut off.
    /// `ctx.rect()` is the popup's area in the window.
    fn paint_popup(&self, _: &mut PaintCtx, _: &mut Scene) {}
    /// What can turn this control other than the pointer and the keys, if it is one that
    /// can be turned.
    fn turn(&mut self) -> Option<&mut dyn Turn> {
        None
    }
    /// Whether the box of help says that scrolling turns it, while scrolling does.
    fn mentions_scrolling(&self) -> bool {
        false
    }
    /// Whether Tab stays inside this widget while it shows, as in a window that covers
    /// everything else.
    fn holds_focus(&self) -> bool {
        false
    }
    /// Whether keys type into this widget, so that Space must reach it.
    fn takes_text(&self) -> bool {
        false
    }
    /// The pointer's shape over this widget, or while it is dragged.
    fn pointer_shape(&self, _at: Pointing) -> PointerShape {
        PointerShape::Usual
    }
    /// What to say while the pointer rests on this widget, if it does not show it itself.
    fn help(&self) -> Option<Help> {
        None
    }
    /// Describes the widget to screen readers. Required, so it cannot be
    /// forgotten. The tree knows the bounds and children, so leave those out.
    fn access(&self, node: &mut accesskit::Node);
    /// Describes any parts that screen readers can reach separately, such as
    /// the rows of a list. Runs after [`Widget::access`].
    fn access_parts(&self, _: &mut AccessCtx) {}
}

struct Node {
    /// Taken out while the widget is being called.
    widget: Option<Box<dyn Widget>>,
    parent: Option<WidgetId>,
    children: Vec<WidgetId>,
    /// Relative to the parent, until layout has finished.
    rect: Rect,
    /// The last layout reached the widget. If not, nor did it reach anything
    /// inside, and none of them accept the keyboard.
    shown: bool,
    focusable: bool,
    clips_children: bool,
    /// Nothing of it shows or can be pressed outside this. Measured like `rect`.
    cut: Option<Rect>,
}

/// Where Tab carries on from. The widget it names always exists.
#[derive(Clone, Copy)]
enum Place {
    /// At a widget that no longer has the keyboard.
    At(WidgetId),
    /// Just after a widget, where another one was removed.
    After(WidgetId),
}

impl Place {
    fn widget(self) -> WidgetId {
        match self {
            Self::At(id) | Self::After(id) => id,
        }
    }
}

/// What may move by itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    /// Everything is drawn in its final state.
    #[default]
    Off,
    /// Colours fade, but nothing changes its place or size bit by bit.
    FadesOnly,
    Full,
}

/// A retained tree of widgets.
pub struct Tree {
    nodes: HashMap<WidgetId, Node>,
    /// The number for the next widget. Only ever goes up, because screen
    /// readers and the program may hold on to the id of a removed widget.
    next_id: u64,
    focused: Option<WidgetId>,
    /// Set when a widget loses the keyboard without anyone choosing that.
    place: Option<Place>,
    hovered: Option<WidgetId>,
    /// Where the pointer is, unless it left the window.
    pointer: Option<[f32; 2]>,
    /// The widget with an open popup, which is always shown, and the area.
    popup: Option<(WidgetId, Rect)>,
    /// Receives pointer events until the button is released.
    captured: Option<WidgetId>,
    window_active: bool,
    /// What the other windows show, if there are any. The first always shows the root's area.
    others: Vec<Rect>,
    /// The left edge of what the window with the keyboard shows: 0 for the first.
    front: f32,
    /// Tab goes round inside this widget only.
    tab_within: Option<WidgetId>,
    /// Whether what has the keyboard shows a ring. It does once it is reached or used
    /// with a key, until the next press.
    ring: bool,
    /// Whether what was pressed last asked for the keyboard.
    asked: bool,
    /// The last press or key was a key, so the program's choices show a ring too.
    by_key: bool,
    theme: Theme,
    motion: Motion,
    /// The time that the next frame shows.
    now: Instant,
    /// Drawing changes these, although it changes no widget.
    movements: RefCell<Movements>,
    arrivals: Arrivals,
    help: HelpBox,
    scrolling: Scrolling,
    /// The time of the input, if it is not the real time.
    clock: Option<Instant>,
}

const ROOT: WidgetId = WidgetId(0);

/// Screen readers use the upper half of the number for parts of a widget.
const ID_LIMIT: u64 = 1 << 32;

impl Tree {
    pub fn new(root: impl Widget) -> Self {
        let mut tree = Self {
            nodes: HashMap::new(),
            next_id: ROOT.0,
            focused: None,
            place: None,
            hovered: None,
            pointer: None,
            popup: None,
            captured: None,
            window_active: true,
            others: Vec::new(),
            front: 0.0,
            tab_within: None,
            ring: true,
            asked: false,
            by_key: true,
            theme: Theme::default(),
            motion: Motion::default(),
            now: Instant::now(),
            movements: RefCell::default(),
            arrivals: Arrivals::default(),
            help: HelpBox::default(),
            scrolling: Scrolling::default(),
            clock: None,
        };
        tree.push(None, Box::new(root));
        tree
    }

    /// Adds a widget as the last child of `parent`.
    ///
    /// # Panics
    ///
    /// If the parent does not exist.
    pub fn add(&mut self, parent: WidgetId, widget: impl Widget) -> WidgetId {
        assert!(self.contains(parent), "the parent exists");
        let id = self.push(Some(parent), Box::new(widget));
        self.node_mut(parent).children.push(id);
        id
    }

    /// Removes a widget and everything inside it. Act on the outcome as after
    /// an event. Its actions can come from a widget that is now gone, such as
    /// a field that finished its composition.
    ///
    /// # Panics
    ///
    /// If the widget is the root, or does not exist.
    pub fn remove(&mut self, id: WidgetId, services: &mut Services) -> Outcome {
        let parent = self.node(id).parent.expect("the root cannot be removed");
        let mut outcome = Outcome {
            redraw: true,
            ..Outcome::default()
        };
        let mut removed = Vec::new();
        self.collect(id, &mut removed);
        // It cannot take the keyboard back when told that it lost it.
        self.hide(id);
        let gone = |id: &Option<WidgetId>| id.is_some_and(|id| removed.contains(&id));
        if gone(&self.captured) {
            self.cancel_pointer(services, &mut outcome);
        }
        let place = self.focused.or(self.place.map(Place::widget));
        if gone(&self.focused) {
            self.drop_focus(services, &mut outcome);
        }
        if gone(&place) {
            let mut order = Vec::new();
            self.collect(ROOT, &mut order);
            let before = order.into_iter().take_while(|other| *other != id);
            self.place = before.last().map(Place::After);
        }
        if gone(&self.hovered) {
            self.hovered = None;
        }
        self.node_mut(parent).children.retain(|child| *child != id);
        for id in &removed {
            self.nodes.remove(id);
        }
        outcome
    }

    /// Moves a widget among its parent's children. An index past the end means
    /// last. Lay out and draw again afterwards.
    ///
    /// # Panics
    ///
    /// If the widget is the root, or does not exist.
    pub fn move_child(&mut self, id: WidgetId, index: usize) {
        let parent = self.node(id).parent.expect("the root cannot be moved");
        let siblings = &mut self.node_mut(parent).children;
        siblings.retain(|child| *child != id);
        siblings.insert(index.min(siblings.len()), id);
    }

    /// Lists a widget and everything inside it, in the order they are drawn.
    fn collect(&self, id: WidgetId, order: &mut Vec<WidgetId>) {
        order.push(id);
        for child in self.children(id) {
            self.collect(*child, order);
        }
    }

    fn push(&mut self, parent: Option<WidgetId>, widget: Box<dyn Widget>) -> WidgetId {
        assert!(self.next_id < ID_LIMIT, "there are ids left");
        let id = WidgetId(self.next_id);
        self.next_id += 1;
        let node = Node {
            widget: Some(widget),
            parent,
            children: Vec::new(),
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            // Something must always be there to describe to screen readers.
            shown: parent.is_none(),
            focusable: false,
            clips_children: false,
            cut: None,
        };
        self.nodes.insert(id, node);
        id
    }

    fn node(&self, id: WidgetId) -> &Node {
        self.nodes.get(&id).expect("the widget exists")
    }

    fn node_mut(&mut self, id: WidgetId) -> &mut Node {
        self.nodes.get_mut(&id).expect("the widget exists")
    }

    pub fn root(&self) -> WidgetId {
        ROOT
    }

    /// Whether this widget exists. Ids are never used again after removal.
    pub fn contains(&self, id: WidgetId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// The widgets directly inside this one, in order.
    ///
    /// # Panics
    ///
    /// If the widget does not exist.
    pub fn children(&self, id: WidgetId) -> &[WidgetId] {
        &self.node(id).children
    }

    /// The area a widget covers in the window, as of the last layout that
    /// reached it.
    ///
    /// # Panics
    ///
    /// If the widget does not exist.
    pub fn rect(&self, id: WidgetId) -> Rect {
        self.node(id).rect
    }

    /// What can be seen of a widget. Empty if its parents hide it, or moved it out of sight.
    /// It can still be behind a menu.
    pub fn seen(&self, id: WidgetId) -> Rect {
        let (mut id, mut seen) = (id, self.rect(id));
        while let Some(parent) = self.nodes.get(&id).and_then(|node| node.parent) {
            if !self.is_shown(id) {
                return Rect::new(0.0, 0.0, 0.0, 0.0);
            }
            if self.node(parent).clips_children {
                seen = seen.intersect(self.rect(parent));
            }
            id = parent;
        }
        seen
    }

    /// # Panics
    ///
    /// If the widget does not exist.
    pub fn widget(&self, id: WidgetId) -> &dyn Widget {
        self.node(id).widget.as_deref().expect("widget is not busy")
    }

    /// A widget by its type, or `None` if it was removed or has another type.
    pub fn get<W: Widget>(&self, id: WidgetId) -> Option<&W> {
        let widget = self.nodes.get(&id)?.widget.as_deref()?;
        (widget as &dyn Any).downcast_ref()
    }

    /// Changes a widget from outside. Draw again afterwards. Returns `None` if
    /// the widget was removed or has another type.
    pub fn get_mut<W: Widget>(&mut self, id: WidgetId) -> Option<&mut W> {
        let widget = self.nodes.get_mut(&id)?.widget.as_deref_mut()?;
        (widget as &mut dyn Any).downcast_mut()
    }

    /// This widget as something that can be turned, if it is one.
    pub fn turn(&mut self, id: WidgetId) -> Option<&mut dyn Turn> {
        self.nodes.get_mut(&id)?.widget.as_mut()?.turn()
    }

    /// Changes a widget from outside when that may affect more than the widget,
    /// such as an input method. Act on the outcome as after an event.
    ///
    /// # Panics
    ///
    /// If the widget does not exist or has another type.
    pub fn change<W: Widget>(
        &mut self,
        id: WidgetId,
        services: &mut Services,
        change: impl FnOnce(&mut W, &mut EventCtx),
    ) -> Outcome {
        let mut outcome = Outcome::default();
        self.call(id, services, &mut outcome, |widget, ctx| {
            let widget = (widget as &mut dyn Any).downcast_mut();
            change(widget.expect("the widget has this type"), ctx);
        });
        outcome.redraw = true;
        outcome
    }

    /// The widget with the keyboard, as long as it still accepts it.
    pub fn focused(&self) -> Option<WidgetId> {
        self.focused.filter(|id| self.node(*id).focusable)
    }

    /// Whether the widget with the keyboard shows a focus ring. See
    /// [`PaintCtx::shows_ring`].
    pub fn shows_ring(&self) -> bool {
        self.ring && self.focused().is_some()
    }

    /// Hides the focus ring until a key brings it back, as a press does.
    pub fn hide_ring(&mut self) {
        (self.ring, self.by_key) = (false, false);
    }

    /// Whether what has the keyboard is somewhere to type, where Space is a letter.
    pub fn takes_text(&self) -> bool {
        self.focused().is_some_and(|id| {
            let widget = self.node(id).widget.as_deref();
            widget.is_some_and(Widget::takes_text)
        })
    }

    /// Whether the window has the keyboard. Without it, no widget looks focused.
    pub fn set_window_active(&mut self, active: bool) {
        self.window_active = active;
    }

    /// Lets other windows show areas beside the root's. Each must be far enough along, both
    /// from it and from one another, that nothing in one reaches another. Lay out again
    /// afterwards.
    pub fn set_other_areas(&mut self, areas: Vec<Rect>) {
        self.others = areas;
        self.set_front_window(self.front);
    }

    /// Which window Tab moves around in, by the left edge of its area. 0 is the first.
    pub fn set_front_window(&mut self, left: f32) {
        let is_open = self.others.iter().any(|area| area.x == left);
        self.front = if is_open { left } else { 0.0 };
    }

    /// Keeps Tab inside a widget, as for a window that covers everything else, or lets it go
    /// everywhere again.
    pub fn set_tab_within(&mut self, id: Option<WidgetId>) {
        self.tab_within = id;
    }

    /// The left edge of the area of the window where this area is, or would be after
    /// scrolling. 0 for the first.
    fn window_of(&self, area: Rect) -> f32 {
        // Nothing is further from its own window than from another.
        let from = |left: f32| (area.x - left).abs();
        let others = self.others.iter().map(|other| other.x);
        others.fold(
            0.0,
            |best, left| if from(left) < from(best) { left } else { best },
        )
    }

    /// The left edge of the area of the window that shows this widget.
    pub fn window_of_widget(&self, id: WidgetId) -> f32 {
        self.window_of(self.rect(id))
    }

    /// Finds a place for a popup in the window that shows its owner. `first` is the size of
    /// the first one.
    fn place_beside(&self, owner: Rect, size: Size, first: Size) -> Rect {
        let left = self.window_of(owner);
        let Some(other) = self.others.iter().find(|other| other.x == left) else {
            return place_popup(owner, size, first);
        };
        let Rect { x, y, w, h } = *other;
        let owner = Rect::new(owner.x - x, owner.y - y, owner.w, owner.h);
        let area = place_popup(owner, size, Size::new(w, h));
        Rect::new(area.x + x, area.y + y, area.w, area.h)
    }

    /// Changes every colour. Everything must be drawn again afterwards.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// Whatever is moving is in its final state in the next frame if this changes.
    pub fn set_motion(&mut self, motion: Motion) {
        if std::mem::replace(&mut self.motion, motion) != motion {
            self.movements.get_mut().clear();
            self.arrivals.clear();
        }
    }

    /// What may move.
    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// Draws a widget and everything inside it `from` away from its place, on the way
    /// there. It is used at its place all along. Only with [`Full`](Motion::Full) motion.
    /// A distance of nothing ends a glide.
    pub fn glide_from(&mut self, id: WidgetId, from: [f32; 2]) {
        if self.motion == Motion::Full {
            self.arrivals.glide(id, from, self.now);
        }
    }

    /// Lets a widget and everything inside it appear bit by bit.
    pub fn fade_in(&mut self, id: WidgetId) {
        if self.motion != Motion::Off {
            self.arrivals.fade(id, self.now);
        }
    }

    /// How solid a widget is drawn at the time of the next frame, from 0 to 1, not
    /// counting what holds it.
    pub fn drawn_opacity(&self, id: WidgetId) -> f32 {
        self.arrivals.opacity(id, self.now)
    }

    /// Draws a widget solid at once, as when it now shows something else.
    pub fn end_fade(&mut self, id: WidgetId) {
        self.arrivals.end_fade(id);
    }

    /// How far from its place a widget is drawn at the time of the next frame, not
    /// counting what holds it.
    pub fn drawn_offset(&self, id: WidgetId) -> [f32; 2] {
        self.arrivals.offset(id, self.now)
    }

    /// The time that the next frame shows.
    pub fn set_time(&mut self, now: Instant) {
        self.now = now;
    }

    /// Whether anything is still moving at this time, so that another frame is needed.
    /// This goes by the clock, so it also ends if no more frames are drawn.
    pub fn is_moving(&self, now: Instant) -> bool {
        self.movements.borrow().is_moving(now) || self.arrivals.is_moving(now)
    }

    /// Arranges every widget within a window of this size. Hides those that
    /// their parents leave out.
    pub fn layout(&mut self, size: Size, text: &mut TextSystem) {
        self.arrivals.end_arrived(self.now);
        let root = self.layout_widget(ROOT, size, text);
        self.node_mut(ROOT).rect = root.area();
        self.resolve(ROOT);
        if let Some((owner, Rect { w, h, .. })) = self.popup {
            let area = self.place_beside(self.rect(owner), Size::new(w, h), size);
            self.popup = Some((owner, area));
        }
        // Whatever is under a still pointer may have changed.
        self.hovered = self.pointer.and_then(|point| self.hit_test(point));
        self.layout_help(size, text);
    }

    fn layout_widget(&mut self, id: WidgetId, max: Size, text: &mut TextSystem) -> Size {
        // It may have been measured before, and shown other children then.
        self.hide(id);
        let node = self.node_mut(id);
        node.shown = true;
        (node.clips_children, node.cut) = (false, None);
        let mut widget = node.widget.take().expect("widget is not busy");
        let mut ctx = LayoutCtx {
            tree: self,
            id,
            text,
        };
        let size = widget.layout(&mut ctx, max);
        self.node_mut(id).widget = Some(widget);
        size
    }

    /// Hides a widget and everything inside it, until it is laid out again.
    fn hide(&mut self, id: WidgetId) {
        let node = self.node_mut(id);
        if !node.shown {
            return;
        }
        (node.shown, node.focusable) = (false, false);
        self.popup = self.popup.filter(|(owner, _)| *owner != id);
        for i in 0..self.node(id).children.len() {
            self.hide(self.node(id).children[i]);
        }
    }

    /// Whether the last layout reached this widget, so that it shows. False if it was
    /// removed.
    pub fn is_shown(&self, id: WidgetId) -> bool {
        self.nodes.get(&id).is_some_and(|node| node.shown)
    }

    pub(crate) fn clips_children(&self, id: WidgetId) -> bool {
        self.node(id).clips_children
    }

    pub(crate) fn shown_children(
        &self,
        id: WidgetId,
    ) -> impl DoubleEndedIterator<Item = WidgetId> + '_ {
        let children = self.children(id).iter().copied();
        children.filter(|child| self.is_shown(*child))
    }

    /// Turns positions relative to parents into positions in the window.
    fn resolve(&mut self, id: WidgetId) {
        let Rect { x, y, .. } = self.node(id).rect;
        for i in 0..self.node(id).children.len() {
            let child = self.node(id).children[i];
            if !self.is_shown(child) {
                continue;
            }
            let rect = &mut self.node_mut(child).rect;
            rect.x += x;
            rect.y += y;
            if let Some(cut) = &mut self.node_mut(child).cut {
                cut.x += x;
                cut.y += y;
            }
            self.resolve(child);
        }
    }

    /// Draws every widget that is not hidden. Returns where the caret is, if text can be typed.
    ///
    /// While there is a caret, let the input method work and place its window
    /// beside this area.
    pub fn paint(&self, scene: &mut Scene) -> Option<Rect> {
        let mut caret = None;
        self.paint_widget(ROOT, [0.0; 2], scene, &mut caret);
        if let Some((owner, area)) = self.popup {
            let mut ctx = self.paint_ctx(owner, area, &mut caret);
            self.widget(owner).paint_popup(&mut ctx, scene);
        }
        self.paint_help(scene);
        self.movements.borrow_mut().end_frame();
        caret
    }

    fn paint_ctx<'a>(
        &'a self,
        id: WidgetId,
        rect: Rect,
        caret: &'a mut Option<Rect>,
    ) -> PaintCtx<'a> {
        PaintCtx {
            id,
            rect,
            focused: self.window_active && self.focused() == Some(id),
            ring: self.ring,
            hovered: self.hovered == Some(id),
            under: self.hovered,
            keyboard: self.focused().filter(|_| self.window_active),
            theme: self.theme,
            motion: self.motion,
            now: self.now,
            movements: &self.movements,
            arrivals: &self.arrivals,
            caret,
        }
    }

    /// `carried` is how far what holds the widget is drawn from its place.
    fn paint_widget(
        &self,
        id: WidgetId,
        carried: [f32; 2],
        scene: &mut Scene,
        caret: &mut Option<Rect>,
    ) {
        let [x, y] = self.arrivals.offset(id, self.now);
        let offset = [carried[0] + x, carried[1] + y];
        let mut rect = self.rect(id);
        (rect.x, rect.y) = (rect.x + offset[0], rect.y + offset[1]);
        let opacity = self.arrivals.opacity(id, self.now);
        if opacity < 1.0 {
            scene.push_opacity(opacity);
        }
        let cut = self.node(id).cut;
        if let Some(cut) = cut {
            scene.push_clip(cut);
        }
        let mut ctx = self.paint_ctx(id, rect, caret);
        self.widget(id).paint(&mut ctx, scene);
        let clips = self.clips_children(id);
        if clips {
            scene.push_clip(rect);
        }
        for child in self.shown_children(id) {
            self.paint_widget(child, offset, scene, caret);
        }
        if clips {
            scene.pop_clip();
        }
        let mut ctx = self.paint_ctx(id, rect, caret);
        self.widget(id).paint_over(&mut ctx, scene);
        if cut.is_some() {
            scene.pop_clip();
        }
        if opacity < 1.0 {
            scene.pop_opacity();
        }
    }

    /// The pointer's shape: that of the widget being dragged, or else of the one under the
    /// pointer.
    pub fn pointer_shape(&self) -> PointerShape {
        let dragged = self.captured.filter(|id| self.is_shown(*id));
        dragged.or(self.hovered).map_or(PointerShape::Usual, |id| {
            let rect = self.rect(id);
            let from_corner = |x, y| [x - rect.x, y - rect.y];
            // It can leave the window during a drag.
            let [x, y] = self.pointer.unwrap_or([rect.x - 1.0, rect.y - 1.0]);
            let popup = self.popup.filter(|(owner, _)| *owner == id);
            self.widget(id).pointer_shape(Pointing {
                size: Size {
                    w: rect.w,
                    h: rect.h,
                },
                point: from_corner(x, y),
                popup: popup.map(|(_, area)| {
                    let [x, y] = from_corner(area.x, area.y);
                    Rect { x, y, ..area }
                }),
            })
        })
    }

    /// The help of the widget under the pointer. Nothing while a popup is open, or while
    /// something is dragged.
    fn help(&self) -> Option<Help> {
        if self.popup.is_some() || self.is_dragging() {
            return None;
        }
        let widget = self.widget(self.hovered?);
        let mut help = widget.help()?;
        if self.scrolling.on && widget.mentions_scrolling() {
            let about = format!("{} Scroll to turn it.", help.about);
            help.about = about.trim_start().to_owned().into();
        }
        Some(help)
    }

    /// Whether scrolling over a dial, a slider or a number turns it. It does not unless
    /// this says so.
    pub fn set_scroll_turns(&mut self, on: bool) {
        self.scrolling.on = on;
    }

    /// Where the scrolling that comes next is from.
    pub fn set_scroll_source(&mut self, source: ScrollSource) {
        self.scrolling.source = source;
    }

    /// The time of the input that comes next, in place of the real time.
    pub fn set_clock(&mut self, now: Instant) {
        self.clock = Some(now);
    }

    fn clock(&self) -> Instant {
        self.clock.unwrap_or_else(Instant::now)
    }

    /// Turns what is scrolled over, if this scrolling is for that. Returns whether it was,
    /// so that nothing else must scroll.
    fn scroll_turns(
        &mut self,
        target: Option<WidgetId>,
        delta: [f32; 2],
        outcome: &mut Outcome,
    ) -> bool {
        // Fingers that touch without moving yet say nothing.
        if delta == [0.0; 2] {
            return false;
        }
        let now = self.clock();
        if self.scrolling.begins(now) {
            let free = self.popup.is_none() && !self.is_dragging();
            let claimed = target
                .filter(|id| free && self.scrolling.claims(*id, delta, now))
                .and_then(|id| {
                    let control = self.turn(id).filter(|control| control.can_turn())?;
                    Some((id, control.place()))
                });
            self.scrolling.start(claimed, now);
        }
        let Some((id, place)) = self.scrolling.turning(now) else {
            return false;
        };
        let up = self.scrolling.upward(delta);
        let source = self.scrolling.source;
        outcome.used = true;
        // It may have gone, such as when a key changes what shows.
        if !self.is_shown(id) {
            return true;
        }
        let Some(control) = self.turn(id) else {
            return true;
        };
        let (action, wanted) = match source.kind {
            ScrollKind::Wheel if up != 0.0 => {
                let action = control.notch(up > 0.0, source.fine);
                (action, control.place())
            }
            ScrollKind::Fingers => {
                // Carries on from where it was asked to be, so that small moves add up,
                // unless something else has moved it.
                let wanted = place.asked(control.turns_from()) + source.part(up);
                let wanted = wanted.clamp(0.0, 1.0);
                (control.turn_to(wanted), wanted)
            }
            // A glide never turns anything.
            _ => return true,
        };
        let left = control.place();
        self.scrolling.left(wanted, left);
        if let Some(action) = action {
            outcome.actions.push((id, action));
            outcome.turned = Some(id);
            outcome.redraw = true;
        }
        true
    }

    /// Says something short beside a widget for 3 seconds, or until the next key or click.
    pub fn say(&mut self, id: WidgetId, text: impl Into<String>, now: Instant) {
        self.help.say(id, text.into(), now);
    }

    /// Shows or removes a box of help whose time has come. Returns whether to draw again.
    pub fn update_help(&mut self, now: Instant) -> bool {
        self.help.update(now)
    }

    /// How long until [`update_help`](Self::update_help) has something to do.
    pub fn help_due(&self, now: Instant) -> Option<Duration> {
        self.help.due(now)
    }

    /// Where the box of help is, if there is one.
    pub fn help_area(&self) -> Option<Rect> {
        self.help.area()
    }

    /// Everything that the box of help says as of the last layout, if there is one.
    pub fn help_text(&self) -> Option<String> {
        self.help.text()
    }

    /// Finds out whether the pointer is over something else that has help. Returns whether
    /// to draw again.
    fn follow_help(&mut self) -> bool {
        let has_help = self.help().is_some();
        self.help.follow(self.hovered, has_help, Instant::now())
    }

    fn layout_help(&mut self, window: Size, text: &mut TextSystem) {
        self.follow_help();
        if self.help.said_of().is_some_and(|id| !self.is_shown(id)) {
            self.help.forget_result();
        }
        let about = self.help.said_of().or(self.help.open_for());
        // Read each time, because what a button does can change.
        let help = self.help.open_for().and_then(|_| self.help());
        let owner = about.map(|id| self.rect(id));
        let mut box_of_help = std::mem::take(&mut self.help);
        box_of_help.layout(help, text, |size| {
            let owner = owner.expect("there is only something to say about a widget");
            self.place_beside(owner, size, window)
        });
        self.help = box_of_help;
    }

    fn paint_help(&self, scene: &mut Scene) {
        if !self.help.is_active() {
            return;
        }
        let (target, time) = self.help.opacity();
        let mut opacity = target;
        if self.motion != Motion::Off {
            // No widget has this number.
            let id = (WidgetId(u64::MAX), 0);
            let mut movements = self.movements.borrow_mut();
            opacity = movements.ask(id, target, time, self.now);
        }
        self.help.paint(self.theme, opacity, scene);
    }

    /// The widget with an open popup, and the popup's area in the window.
    pub fn popup(&self) -> Option<(WidgetId, Rect)> {
        self.popup
    }

    /// Whether a widget is following the pointer until its button is released.
    pub fn is_dragging(&self) -> bool {
        self.captured.is_some_and(|id| self.is_shown(id))
    }

    /// The topmost widget at a point in the window. While a popup is open, its
    /// owner takes every point.
    pub fn hit_test(&self, point: [f32; 2]) -> Option<WidgetId> {
        match self.popup {
            Some((owner, _)) => Some(owner),
            None if self.others.iter().any(|area| area.contains(point)) => {
                // The root's own area does not reach this far.
                self.hit_test_children(ROOT, point)
            }
            None => self.hit_test_within(ROOT, point),
        }
    }

    fn hit_test_within(&self, id: WidgetId, point: [f32; 2]) -> Option<WidgetId> {
        let cut = self.node(id).cut;
        if !self.rect(id).contains(point) || cut.is_some_and(|cut| !cut.contains(point)) {
            return None;
        }
        self.hit_test_children(id, point)
    }

    /// The topmost of a widget's children at a point, or else the widget itself.
    fn hit_test_children(&self, id: WidgetId, point: [f32; 2]) -> Option<WidgetId> {
        let mut children = self.shown_children(id).rev();
        children
            .find_map(|child| self.hit_test_within(child, point))
            .or(Some(id))
    }

    /// Passes on input. Points are measured from the window's top left corner.
    pub fn event(&mut self, event: &Event, services: &mut Services) -> Outcome {
        let mut outcome = Outcome::default();
        if let (Some(id), None) = (self.focused, self.focused()) {
            // Tells a widget that was hidden or stopped accepting the keyboard.
            self.drop_focus(services, &mut outcome);
            self.place = Some(Place::At(id));
        }
        if !self.is_dragging() {
            // Tells a widget that was hidden during a drag.
            self.cancel_pointer(services, &mut outcome);
        }
        match event {
            Event::PointerDown { .. } | Event::SecondaryDown { .. } | Event::KeyDown { .. } => {
                self.scrolling.interrupt();
                outcome.redraw |= self.help.close(self.hovered) | self.help.forget_result();
            }
            Event::Scroll { .. } | Event::Zoom { .. } => {
                outcome.redraw |= self.help.close(self.hovered);
            }
            _ => {}
        }
        match *event {
            Event::PointerMove { point } => {
                self.pointer = Some(point);
                let hit = self.hit_test(point);
                outcome.redraw |= self.hovered != hit;
                self.hovered = hit;
                let now = self.clock();
                self.scrolling.pointed(hit, point, now);
                self.send(self.captured.or(hit), event, services, &mut outcome);
            }
            Event::PointerLeave => {
                outcome.redraw |= self.hovered.is_some();
                (self.hovered, self.pointer) = (None, None);
                self.tell_popup(None, event, services, &mut outcome);
            }
            Event::PointerDown { point, .. } => {
                // A drag still in progress has missed its release.
                self.cancel_pointer(services, &mut outcome);
                let hit = self.hit_test(point);
                self.by_key = false;
                // An open menu takes every press, so it is never a press elsewhere.
                let menu = self.popup.is_some();
                let ring = self.ring;
                self.ring = ring && menu;
                self.asked = false;
                self.captured = self.send(hit, event, services, &mut outcome);
                if let (false, false, Some(id)) = (menu, self.asked, self.focused) {
                    // Nothing asked for the keyboard. Tab carries on from here.
                    self.drop_focus(services, &mut outcome);
                    self.place = Some(Place::At(id));
                }
                outcome.redraw |= self.ring != ring;
            }
            Event::PointerUp { point } => {
                let target = self.captured.take().or_else(|| self.hit_test(point));
                self.send(target, event, services, &mut outcome);
            }
            Event::PointerCancel => {
                let told = self.captured;
                self.cancel_pointer(services, &mut outcome);
                self.tell_popup(told, event, services, &mut outcome);
            }
            Event::Scroll { point, delta } => {
                // During a drag, only what is dragged knows if it may move.
                let target = self.captured.or_else(|| self.hit_test(point));
                if !self.scroll_turns(target, delta, &mut outcome) {
                    self.send(target, event, services, &mut outcome);
                }
            }
            Event::Zoom { point, .. } => {
                let target = self.captured.or_else(|| self.hit_test(point));
                self.send(target, event, services, &mut outcome);
            }
            Event::KeyDown { key, modifiers, .. } => {
                // A held letter repeats, even while a button is being clicked.
                self.by_key |= !self.is_dragging();
                let focused = self.focused;
                let used = self.send(focused, event, services, &mut outcome);
                let moves = used.is_none() && key == Key::Tab && !modifiers.command;
                if moves {
                    self.move_focus(modifiers.shift, services, &mut outcome);
                }
                if moves || used.is_some() && used == focused && !modifiers.command {
                    self.show_ring(&mut outcome);
                }
            }
            Event::Text(_)
            | Event::ReplaceBefore { .. }
            | Event::Composition { .. }
            | Event::FocusGained
            | Event::FocusLost
            | Event::Access(_) => {
                self.send(self.focused, event, services, &mut outcome);
            }
            Event::SecondaryDown { point, .. } => {
                if !self.is_dragging() {
                    self.send(self.hit_test(point), event, services, &mut outcome);
                }
            }
            Event::ModifiersChanged(_) => {
                if let Some(id) = self.captured {
                    let _ = self.send_to(id, event, services, &mut outcome);
                }
            }
            // Not input. See `show_area`.
            Event::ShowArea { .. } => {}
        }
        outcome.redraw |= self.follow_help();
        outcome
    }

    /// Tells the owner of an open popup, unless it was already `told`.
    fn tell_popup(
        &mut self,
        told: Option<WidgetId>,
        event: &Event,
        services: &mut Services,
        outcome: &mut Outcome,
    ) {
        if let Some((owner, _)) = self.popup
            && told != Some(owner)
        {
            let _ = self.send_to(owner, event, services, outcome);
        }
    }

    /// Only the widget that used the press is told.
    fn cancel_pointer(&mut self, services: &mut Services, outcome: &mut Outcome) {
        if let Some(id) = self.captured.take() {
            let _ = self.send_to(id, &Event::PointerCancel, services, outcome);
        }
    }

    /// Gives the keyboard to a widget and brings it into view, even if it
    /// already had the keyboard. Does nothing if the widget was removed, or did
    /// not accept the keyboard in the last layout.
    pub fn focus(&mut self, id: WidgetId, services: &mut Services) -> Outcome {
        let mut outcome = Outcome::default();
        self.set_focus(id, services, &mut outcome);
        if self.focused == Some(id) {
            self.show_focused(services, &mut outcome);
        }
        outcome
    }

    /// The same, but nothing scrolls. For a window that comes to the front, where the click
    /// that brought it there must still land on what was clicked.
    pub fn focus_in_place(&mut self, id: WidgetId, services: &mut Services) -> Outcome {
        let mut outcome = Outcome::default();
        self.set_focus(id, services, &mut outcome);
        outcome
    }

    /// Takes the keyboard away from every widget. The next Tab starts again
    /// from the first one.
    pub fn clear_focus(&mut self, services: &mut Services) -> Outcome {
        let mut outcome = Outcome::default();
        self.drop_focus(services, &mut outcome);
        self.place = None;
        outcome
    }

    fn drop_focus(&mut self, services: &mut Services, outcome: &mut Outcome) {
        if let Some(old) = self.focused.take() {
            let _ = self.send_to(old, &Event::FocusLost, services, outcome);
            outcome.redraw = true;
        }
    }

    fn set_focus(&mut self, id: WidgetId, services: &mut Services, outcome: &mut Outcome) {
        let accepts = self.nodes.get(&id).is_some_and(|node| node.focusable);
        if self.focused == Some(id) || !accepts {
            return;
        }
        self.drop_focus(services, outcome);
        self.focused = Some(id);
        self.ring = self.by_key;
        self.place = None;
        let _ = self.send_to(id, &Event::FocusGained, services, outcome);
        outcome.redraw = true;
    }

    fn show_ring(&mut self, outcome: &mut Outcome) {
        outcome.redraw |= !std::mem::replace(&mut self.ring, true);
    }

    fn move_focus(&mut self, back: bool, services: &mut Services, outcome: &mut Outcome) {
        let mut order = Vec::new();
        // Another window is not covered by it.
        let within = self.tab_within.filter(|_| self.front == 0.0);
        self.collect(within.unwrap_or(ROOT), &mut order);
        // Everything is counted, because the place may be a hidden widget.
        let index = |id| order.iter().position(|other| *other == id).unwrap_or(0);
        let (before, after) = match self.focused.map(Place::At).or(self.place) {
            Some(Place::At(id)) => (index(id), index(id) + 1),
            Some(Place::After(id)) => (index(id) + 1, index(id) + 1),
            None => (0, 0),
        };
        let holder = order.iter().copied().find(|id| {
            let node = self.node(*id);
            let holds = node.widget.as_ref().is_some_and(|w| w.holds_focus());
            node.shown && holds && self.window_of_widget(*id) == self.front
        });
        let inside = |id: WidgetId| {
            holder.is_none_or(|holder| {
                std::iter::successors(Some(id), |id| self.node(*id).parent).any(|id| id == holder)
            })
        };
        let accepts = |id: &&WidgetId| {
            self.node(**id).focusable && self.window_of_widget(**id) == self.front && inside(**id)
        };
        let next = if back {
            let (earlier, later) = order.split_at(before);
            earlier.iter().rev().chain(later.iter().rev()).find(accepts)
        } else {
            let (earlier, later) = order.split_at(after);
            later.iter().chain(earlier).find(accepts)
        };
        if let Some(next) = next {
            self.set_focus(*next, services, outcome);
            self.show_focused(services, outcome);
            outcome.used = true;
        }
    }

    /// Not part of `set_focus`, because a click must not move what it presses.
    fn show_focused(&mut self, services: &mut Services, outcome: &mut Outcome) {
        if let Some(id) = self.focused() {
            self.show_area(id, self.rect(id), services, outcome);
        }
    }

    /// Asks whatever contains a widget to scroll until an area of the window
    /// can be seen. The first to do so asks in turn for whatever contains it.
    fn show_area(
        &mut self,
        id: WidgetId,
        area: Rect,
        services: &mut Services,
        outcome: &mut Outcome,
    ) {
        // The position of a hidden widget means nothing.
        if !self.is_shown(id) {
            return;
        }
        let mut next = self.node(id).parent;
        while let Some(id) = next {
            let event = Event::ShowArea { area };
            if self.send_to(id, &event, services, outcome) == Handled::Yes {
                return;
            }
            next = self.node(id).parent;
        }
    }

    /// Offers an event to a widget and then its parents. Returns who used it.
    fn send(
        &mut self,
        target: Option<WidgetId>,
        event: &Event,
        services: &mut Services,
        outcome: &mut Outcome,
    ) -> Option<WidgetId> {
        let mut next = target;
        while let Some(id) = next {
            if self.send_to(id, event, services, outcome) == Handled::Yes {
                outcome.used = true;
                return Some(id);
            }
            next = self.node(id).parent;
        }
        None
    }

    pub(crate) fn send_to(
        &mut self,
        id: WidgetId,
        event: &Event,
        services: &mut Services,
        outcome: &mut Outcome,
    ) -> Handled {
        let rect = self.rect(id);
        let mut event = event.clone();
        if let Event::PointerMove { point }
        | Event::PointerDown { point, .. }
        | Event::PointerUp { point }
        | Event::SecondaryDown { point, .. }
        | Event::Scroll { point, .. }
        | Event::Zoom { point, .. } = &mut event
        {
            *point = [point[0] - rect.x, point[1] - rect.y];
        }
        if let Event::ShowArea { area } = &mut event {
            (area.x, area.y) = (area.x - rect.x, area.y - rect.y);
        }
        self.call(id, services, outcome, |widget, ctx| {
            widget.event(ctx, &event)
        })
    }

    fn call<T>(
        &mut self,
        id: WidgetId,
        services: &mut Services,
        outcome: &mut Outcome,
        run: impl FnOnce(&mut dyn Widget, &mut EventCtx) -> T,
    ) -> T {
        let rect = self.rect(id);
        let popup = self.popup.filter(|(owner, _)| *owner == id);
        let mut ctx = EventCtx {
            id,
            size: Size::new(rect.w, rect.h),
            popup: popup.map(|(_, area)| Rect {
                x: area.x - rect.x,
                y: area.y - rect.y,
                ..area
            }),
            text: services.text,
            clipboard: services.clipboard,
            outcome,
            wants_focus: false,
            shown_area: None,
            flash: None,
        };
        let widget = self.node_mut(id).widget.as_deref_mut();
        let result = run(widget.expect("widget is not busy"), &mut ctx);
        let (wants_focus, shown_area, flash) = (ctx.wants_focus, ctx.shown_area, ctx.flash);
        if let Some(part) = flash {
            let now = self.now;
            self.movements.get_mut().start_from((id, part), 1.0, now);
        }
        if wants_focus {
            self.set_focus(id, services, outcome);
            self.asked = true;
        }
        if let Some(area) = shown_area {
            let (x, y) = (area.x + rect.x, area.y + rect.y);
            self.show_area(id, Rect { x, y, ..area }, services, outcome);
        }
        result
    }
}

/// Lets a widget measure text and arrange its children.
pub struct LayoutCtx<'a> {
    tree: &'a mut Tree,
    id: WidgetId,
    pub text: &'a mut TextSystem,
}

impl LayoutCtx<'_> {
    /// Lets the keyboard reach this widget. Call it in every layout.
    pub fn accept_focus(&mut self) {
        self.tree.node_mut(self.id).focusable = true;
    }

    /// Hides whatever children draw outside this widget. Call it in every layout.
    pub fn clip_children(&mut self) {
        self.tree.node_mut(self.id).clips_children = true;
    }

    /// Opens an area above every other widget, beside this one. The tree chooses
    /// the place, and makes it smaller if there is too little room. Call it in
    /// every layout while the popup is open.
    ///
    /// Only one popup can be open. If several widgets ask, the last one gets it.
    pub fn open_popup(&mut self, size: Size) {
        // The tree finds a place for it once the layout has finished.
        self.tree.popup = Some((self.id, size.area()));
    }

    pub fn children(&self) -> Vec<WidgetId> {
        self.tree.children(self.id).to_vec()
    }

    /// Lays out a child, which must then be placed. A child left out of a
    /// layout is hidden, with everything inside it, until a later layout
    /// includes it.
    ///
    /// # Panics
    ///
    /// If the child does not exist.
    pub fn layout_child(&mut self, child: WidgetId, max: Size) -> Size {
        debug_assert_eq!(self.tree.node(child).parent, Some(self.id));
        let size = self.tree.layout_widget(child, max, self.text);
        self.tree.node_mut(child).rect = size.area();
        size
    }

    /// Shows only what of a child is inside this area, measured from this widget's top
    /// left corner, and lets only that be pressed. Call it in every layout that wants it.
    pub fn cut_child(&mut self, child: WidgetId, area: Rect) {
        self.tree.node_mut(child).cut = Some(area);
    }

    /// Positions a child, measured from this widget's top left corner.
    ///
    /// # Panics
    ///
    /// If the child does not exist.
    pub fn place_child(&mut self, child: WidgetId, x: f32, y: f32) {
        let rect = &mut self.tree.node_mut(child).rect;
        (rect.x, rect.y) = (x, y);
    }
}

/// Lets a widget respond to an event.
pub struct EventCtx<'a> {
    id: WidgetId,
    size: Size,
    popup: Option<Rect>,
    pub text: &'a mut TextSystem,
    pub clipboard: &'a mut dyn Clipboard,
    outcome: &'a mut Outcome,
    wants_focus: bool,
    shown_area: Option<Rect>,
    flash: Option<u8>,
}

impl EventCtx<'_> {
    /// The widget's size, as of the last layout.
    pub fn size(&self) -> Size {
        self.size
    }

    /// This widget's popup as of the last layout, measured from the widget's own
    /// top left corner, as the points in events are.
    pub fn popup(&self) -> Option<Rect> {
        self.popup
    }

    /// Whether a point from an event is inside the widget.
    pub fn contains(&self, point: [f32; 2]) -> bool {
        self.size.area().contains(point)
    }

    pub fn redraw(&mut self) {
        self.outcome.redraw = true;
    }

    /// Has [`PaintCtx::ease`] carry on from 1 for `part`. A quick click can start and end
    /// between two frames, and must show all the same.
    pub fn flash(&mut self, part: u8) {
        self.flash = Some(part);
        self.redraw();
    }

    /// Takes the keyboard once this event has been handled.
    pub fn request_focus(&mut self) {
        self.wants_focus = true;
    }

    /// Asks whatever contains this widget to scroll until this area can be seen,
    /// once this event has been handled. Measured from the widget's top left corner.
    pub fn show_area(&mut self, area: Rect) {
        self.shown_area = Some(area);
    }

    /// Tells the program what happened, and draws again.
    pub fn emit(&mut self, action: Action) {
        self.outcome.actions.push((self.id, action));
        self.redraw();
    }

    /// Makes the input method forget a composition the widget has finished.
    pub fn reset_input_method(&mut self) {
        self.outcome.reset_input_method = true;
    }

    pub fn report_error(&mut self, error: String) {
        self.outcome.error = Some(error);
    }
}

/// Tells a widget where and how to draw itself.
pub struct PaintCtx<'a> {
    id: WidgetId,
    rect: Rect,
    focused: bool,
    ring: bool,
    hovered: bool,
    under: Option<WidgetId>,
    keyboard: Option<WidgetId>,
    theme: Theme,
    motion: Motion,
    now: Instant,
    movements: &'a RefCell<Movements>,
    arrivals: &'a Arrivals,
    caret: &'a mut Option<Rect>,
}

impl PaintCtx<'_> {
    /// The widget's area in the window.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// Whether the widget has the keyboard, and so does its window.
    pub fn focused(&self) -> bool {
        self.focused
    }

    /// Whether to draw a focus ring. A widget can have the keyboard without one, after a
    /// click. Somewhere to type goes by [`focused`](Self::focused) instead.
    pub fn shows_ring(&self) -> bool {
        self.focused && self.ring
    }

    pub fn hovered(&self) -> bool {
        self.hovered
    }

    /// Whether the pointer is over that widget, which can be another one.
    pub fn is_hovered(&self, id: WidgetId) -> bool {
        self.under == Some(id)
    }

    /// Whether that widget shows a focus ring. It can be another one.
    pub fn shows_ring_on(&self, id: WidgetId) -> bool {
        self.ring && self.keyboard == Some(id)
    }

    /// How far from its place that widget is drawn, for what this one draws beside it.
    pub fn offset_of(&self, id: WidgetId) -> [f32; 2] {
        self.arrivals.offset(id, self.now)
    }

    /// Where every colour comes from. Ask each time, because it can change.
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// Moves a colour or an opacity towards `target`, and returns what to draw now. `part`
    /// tells apart the values of one widget.
    ///
    /// The first time that a widget asks, it gets its target at once. Later, a new target
    /// starts from the value drawn last. Ask in every frame, even if nothing shows it,
    /// because a value that a frame leaves out is forgotten.
    pub fn ease(&self, part: u8, target: f32, time: Duration) -> f32 {
        if self.motion == Motion::Off {
            return target;
        }
        let mut movements = self.movements.borrow_mut();
        movements.ask((self.id, part), target, time, self.now)
    }

    /// The time that this frame shows, for a widget that keeps a movement of its own.
    pub fn now(&self) -> Instant {
        self.now
    }

    /// What may move by itself.
    pub fn motion(&self) -> Motion {
        self.motion
    }

    /// The same for a place or a size. Goes there at once unless motion is
    /// [`Full`](Motion::Full).
    pub fn slide(&self, part: u8, target: f32, time: Duration) -> f32 {
        if self.motion == Motion::Full {
            self.ease(part, target, time)
        } else {
            target
        }
    }

    /// The same for only a part of the widget, given by its area in the window. Another
    /// widget that this one holds can then draw itself there.
    pub fn within(&mut self, rect: Rect) -> PaintCtx<'_> {
        PaintCtx {
            id: self.id,
            rect,
            focused: self.focused,
            ring: self.ring,
            hovered: self.hovered,
            under: self.under,
            keyboard: self.keyboard,
            caret: self.caret,
            theme: self.theme,
            motion: self.motion,
            now: self.now,
            movements: self.movements,
            arrivals: self.arrivals,
        }
    }

    /// Allows typing, with the input method's window beside this area.
    pub fn set_caret_area(&mut self, area: Rect) {
        *self.caret = Some(area);
    }
}

/// Space between a popup and its owner.
const POPUP_GAP: f32 = 4.0;
/// Space between a popup and the edges of the window, if there is room.
const POPUP_MARGIN: f32 = 8.0;

/// Finds a place for a popup below its owner, or above if there is more room.
/// It becomes smaller rather than cover its owner or leave the window.
fn place_popup(owner: Rect, size: Size, window: Size) -> Rect {
    let margin = |length: f32| POPUP_MARGIN.min(length / 2.0);
    let (left, right) = (margin(window.w), window.w - margin(window.w));
    let (top, bottom) = (margin(window.h), window.h - margin(window.h));
    let w = size.w.clamp(0.0, right - left);
    let x = owner.x.min(right - w).max(left);

    // The owner itself can be partly or wholly outside the window.
    let below = (owner.y + owner.h + POPUP_GAP).clamp(top, bottom);
    let above = (owner.y - POPUP_GAP).clamp(top, bottom);
    let (room_below, room_above) = (bottom - below, above - top);
    let h = size.h.max(0.0);
    if h <= room_below || room_below >= room_above {
        Rect::new(x, below, w, h.min(room_below))
    } else {
        let h = h.min(room_above);
        Rect::new(x, above - h, w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        button::Button,
        menu::{MenuButton, MenuItem},
        motion,
        scroll::ScrollArea,
        slider::Slider,
        testing::{COMMAND, Fixture, NONE, Panel, SHIFT},
        text_field::TextField,
    };

    fn three_buttons() -> (Fixture, [WidgetId; 3]) {
        let mut f = Fixture::new();
        let ids = ["One", "Two", "Three"].map(|label| f.add(Button::new(label)));
        (f, ids)
    }

    /// Where the fills of this colour are drawn.
    fn fills(f: &Fixture, colour: fq_gfx::Color) -> Vec<Rect> {
        let items = f.painted().into_iter();
        let fills = items.filter_map(|item| match item {
            fq_gfx::Primitive::Quad { rect, fill, .. } if fill == colour => Some(rect),
            _ => None,
        });
        fills.collect()
    }

    /// A button in a window that moves, and what colour it is filled with.
    fn gliding(motion: Motion) -> (Fixture, WidgetId, Instant, fq_gfx::Color) {
        let mut f = Fixture::new();
        let id = f.add(Button::new("One"));
        let start = Instant::now();
        f.tree.set_motion(motion);
        f.tree.set_time(start);
        (f, id, start, Theme::default().control())
    }

    #[test]
    fn a_widget_can_be_drawn_on_the_way_to_its_place() {
        let (mut f, id, start, colour) = gliding(Motion::Full);
        let place = f.tree.rect(id);
        f.tree.glide_from(id, [0.0, 100.0]);
        assert_eq!(fills(&f, colour)[0].y, place.y + 100.0);
        // It is used where it ends up.
        assert_eq!(f.tree.rect(id), place);
        assert!(f.tree.is_moving(start));
        f.tree.set_time(start + motion::REFLOW / 2);
        assert_eq!(fills(&f, colour)[0].y, place.y + 12.5);
        f.tree.set_time(start + motion::REFLOW);
        assert_eq!(fills(&f, colour)[0].y, place.y);
        assert!(!f.tree.is_moving(start + motion::REFLOW));
    }

    #[test]
    fn only_full_motion_slides_but_a_fade_stays() {
        for motion in [Motion::Off, Motion::FadesOnly] {
            let (mut f, id, start, colour) = gliding(motion);
            let place = f.tree.rect(id);
            f.tree.glide_from(id, [0.0, 100.0]);
            assert_eq!(fills(&f, colour), [place]);
            assert!(!f.tree.is_moving(start));
            f.tree.fade_in(id);
            assert_eq!(f.tree.is_moving(start), motion == Motion::FadesOnly);
        }
    }

    #[test]
    fn a_new_widget_fades_in() {
        let (mut f, id, start, colour) = gliding(Motion::Full);
        f.tree.fade_in(id);
        assert!(fills(&f, colour).is_empty(), "still clear");
        f.tree.set_time(start + motion::REFLOW / 2);
        assert_eq!(fills(&f, colour.with_opacity(0.875)).len(), 1);
        f.tree.set_time(start + motion::REFLOW);
        assert_eq!(fills(&f, colour).len(), 1);
        assert!(!f.tree.is_moving(start + motion::REFLOW));
    }

    #[test]
    fn a_fade_can_be_ended_early() {
        let (mut f, id, start, colour) = gliding(Motion::Full);
        f.tree.fade_in(id);
        f.tree.end_fade(id);
        assert_eq!(fills(&f, colour).len(), 1);
        assert!(!f.tree.is_moving(start));
    }

    #[test]
    fn a_change_of_motion_ends_a_glide() {
        let (mut f, id, start, colour) = gliding(Motion::Full);
        f.tree.glide_from(id, [40.0, 0.0]);
        f.tree.set_motion(Motion::Off);
        assert_eq!(fills(&f, colour), [f.tree.rect(id)]);
        assert!(!f.tree.is_moving(start));
    }

    #[test]
    fn a_new_theme_shows_in_the_next_frame() {
        let mut f = Fixture::new();
        let id = f.add(MenuButton::new("Add", vec![MenuItem::new("One")]));
        f.focus(id);
        f.key(Key::Enter, NONE);
        assert_eq!(f.tree.theme(), Theme::default());
        // Without a layout in between.
        for theme in Theme::ALL {
            f.tree.set_theme(theme);
            assert_eq!(f.tree.theme(), theme);
            let mut scene = Scene::default();
            f.tree.paint(&mut scene);
            let fills = scene.items().filter_map(|(item, _)| match item {
                fq_gfx::Primitive::Quad { fill, .. } => Some(*fill),
                _ => None,
            });
            let fills: Vec<_> = fills.collect();
            // The button, and the menu above it.
            assert!(fills.contains(&theme.control_pressed()), "{theme:?}");
            assert!(fills.contains(&theme.control()), "{theme:?}");
        }
    }

    #[test]
    fn tab_visits_every_control_and_wraps_round() {
        let (mut f, [one, two, three]) = three_buttons();
        for id in [one, two, three, one] {
            assert!(f.key(Key::Tab, NONE).redraw);
            assert_eq!(f.tree.focused(), Some(id));
        }
        for id in [three, two] {
            f.key(Key::Tab, SHIFT);
            assert_eq!(f.tree.focused(), Some(id));
        }
        f.key(Key::Tab, COMMAND);
        assert_eq!(f.tree.focused(), Some(two));
    }

    #[test]
    fn zooming_reaches_the_widget_under_the_pointer() {
        let mut f = Fixture::new();
        f.add(ScrollArea::new("Above"));
        let id = f.add(Panel {
            height: Some(100.0),
            ..Panel::default()
        });
        let rect = f.tree.rect(id);
        assert!(rect.x > 0.0 && rect.y > 0.0);
        let amount = [2.0, 0.5];
        let _ = f.send(Event::Zoom {
            point: [rect.x + 7.0, rect.y + 9.0],
            amount,
        });
        let point = [7.0, 9.0];
        assert!(f.panel(id).took(&Event::Zoom { point, amount }));
    }

    #[test]
    fn the_other_button_reaches_the_widget_under_it_except_in_a_drag() {
        let mut f = Fixture::new();
        let ids = [(); 2].map(|()| {
            f.add(Panel {
                height: Some(50.0),
                ..Panel::default()
            })
        });
        let [one, two] = ids;
        let rect = f.tree.rect(two);
        let press = |x, y| Event::SecondaryDown {
            point: [x, y],
            modifiers: SHIFT,
        };
        let on_two = press(rect.x + 7.0, rect.y + 9.0);
        let _ = f.send(on_two.clone());
        assert!(f.panel(two).took(&press(7.0, 9.0)));
        assert!(!f.panel(one).took(&press(7.0, 9.0)));
        assert!(!f.tree.is_dragging());
        let start = f.at(one, 0.5, 0.5);
        f.down(start, 1, NONE);
        assert_eq!(f.send(on_two), Outcome::default());
        assert!(!f.panel(two).took(&press(7.0, 9.0)));
    }

    #[test]
    fn modifier_keys_are_only_news_to_a_dragged_widget() {
        let mut f = Fixture::new();
        let id = f.add(Panel {
            height: Some(50.0),
            ..Panel::default()
        });
        f.focus(id);
        let event = Event::ModifiersChanged(COMMAND);
        let _ = f.send(event.clone());
        assert!(!f.panel(id).took(&event));
        let start = f.at(id, 0.5, 0.5);
        f.down(start, 1, NONE);
        let _ = f.send(event.clone());
        assert!(f.panel(id).took(&event));
        f.up(start);
        let _ = f.send(event.clone());
        assert!(!f.panel(id).took(&event));
    }

    #[test]
    fn shift_tab_starts_from_the_end() {
        let (mut f, [_, _, three]) = three_buttons();
        f.key(Key::Tab, SHIFT);
        assert_eq!(f.tree.focused(), Some(three));
    }

    #[test]
    fn clicks_move_the_focus() {
        let (mut f, [_, two, _]) = three_buttons();
        f.down(f.at(two, 0.5, 0.5), 1, NONE);
        assert_eq!(f.tree.focused(), Some(two));
    }

    #[test]
    fn only_widgets_that_accept_the_keyboard_can_have_it() {
        let (mut f, [one, ..]) = three_buttons();
        f.focus(one);
        assert_eq!(f.focus(f.tree.root()), Outcome::default());
        assert_eq!(f.tree.focused(), Some(one));
    }

    #[test]
    fn the_keyboard_can_be_taken_away() {
        let (mut f, [one, ..]) = three_buttons();
        f.focus(one);
        assert!(f.clear_focus().redraw);
        assert_eq!(f.tree.focused(), None);
        assert!(!f.key(Key::Enter, NONE).used);
        assert_eq!(f.clear_focus(), Outcome::default());
    }

    /// Below every widget in a [`Fixture`].
    const EMPTY: [f32; 2] = [150.0, 590.0];

    #[test]
    fn a_click_shows_no_ring() {
        let (mut f, [one, two, _]) = three_buttons();
        for id in [one, two] {
            let point = f.at(id, 0.5, 0.5);
            f.down(point, 1, NONE);
            f.up(point);
            assert_eq!((f.rings(), f.tree.focused()), (vec![], Some(id)));
        }
        f.key(Key::Enter, NONE);
        assert_eq!(f.rings(), [two], "a key that it uses brings the ring");
        assert!(f.down(EMPTY, 1, NONE).redraw);
        assert_eq!(f.rings(), []);
        assert_eq!(f.tree.focused(), None);
        assert!(!f.up(EMPTY).redraw);
        // A disabled control is no different from empty space.
        let off = f.add(Button::new("Off").disabled());
        f.down(f.at(two, 0.5, 0.5), 1, NONE);
        f.down(f.at(off, 0.5, 0.5), 1, NONE);
        assert_eq!((f.rings(), f.tree.focused()), (vec![], None));
    }

    #[test]
    fn tab_carries_on_after_a_click_elsewhere() {
        let (mut f, [one, two, three]) = three_buttons();
        for (from, modifiers, to) in [(one, NONE, two), (two, NONE, three), (two, SHIFT, one)] {
            f.down(f.at(from, 0.5, 0.5), 1, NONE);
            // The second click changes nothing.
            f.down(EMPTY, 1, NONE);
            f.down(EMPTY, 1, NONE);
            f.key(Key::Tab, modifiers);
            assert_eq!((f.rings(), f.tree.focused()), (vec![to], Some(to)));
        }
    }

    #[test]
    fn a_control_loses_the_keyboard_once() {
        let (mut f, id) = Fixture::with(Panel::default());
        let lost = |f: &mut Fixture| {
            let events = &f.panel(id).events;
            events.iter().filter(|e| **e == Event::FocusLost).count()
        };
        for _ in 0..2 {
            f.down(EMPTY, 1, NONE);
            f.up(EMPTY);
            assert_eq!(lost(&mut f), 1);
        }
    }

    #[test]
    fn the_program_only_shows_the_ring_after_a_key() {
        let (mut f, [one, two, three]) = three_buttons();
        f.focus(one);
        assert_eq!(f.rings(), [one], "nothing was clicked yet");
        f.down(EMPTY, 1, NONE);
        f.focus(two);
        assert_eq!((f.rings(), f.tree.focused()), (vec![], Some(two)));
        let point = f.at(one, 0.5, 0.5);
        f.down(point, 1, NONE);
        f.up(point);
        f.focus(three);
        assert_eq!((f.rings(), f.tree.focused()), (vec![], Some(three)));
        f.key(Key::Enter, NONE);
        f.focus(two);
        assert_eq!(f.rings(), [two]);
    }

    #[test]
    fn a_key_held_during_a_click_does_not_bring_the_ring() {
        let (mut f, [one, two, _]) = three_buttons();
        let point = f.at(one, 0.5, 0.5);
        f.down(point, 1, NONE);
        // Such as a letter that plays a note, which repeats.
        f.key(Key::Character('a'), NONE);
        f.up(point);
        f.focus(two);
        assert_eq!((f.rings(), f.tree.focused()), (vec![], Some(two)));
        // Afterwards keys count again.
        f.key(Key::Character('a'), NONE);
        f.focus(one);
        assert_eq!(f.rings(), [one]);
    }

    #[test]
    fn only_keys_that_are_used_bring_the_ring_back() {
        let mut f = Fixture::new();
        let id = f.add(Slider::new("Volume", "", 0.0..=1.0, 0.1, 0.5));
        f.down(EMPTY, 1, NONE);
        f.focus(id);
        for (key, modifiers) in [
            (Key::Space, NONE),
            (Key::Character('a'), NONE),
            (Key::Right, COMMAND),
        ] {
            f.key(key, modifiers);
            assert_eq!(f.rings(), [], "{key:?}");
        }
        let outcome = f.key(Key::Right, NONE);
        assert!(
            outcome.redraw && !outcome.actions.is_empty(),
            "it acts at once"
        );
        assert_eq!(f.rings(), [id]);
    }

    #[test]
    fn tab_brings_the_ring_back() {
        let (mut f, [one, two, three]) = three_buttons();
        f.down(EMPTY, 1, NONE);
        f.focus(one);
        assert!(f.key(Key::Tab, NONE).redraw);
        assert_eq!(f.rings(), [two]);
        // Even if there is nowhere else to go.
        for id in [two, three] {
            f.remove(id);
        }
        f.down(EMPTY, 1, NONE);
        f.focus(one);
        assert_eq!(f.rings(), []);
        assert!(f.key(Key::Tab, NONE).redraw);
        assert_eq!(f.rings(), [one]);
    }

    #[test]
    fn a_click_hides_the_ring_of_what_already_has_the_keyboard() {
        let (mut f, [one, ..]) = three_buttons();
        f.focus(one);
        assert_eq!(f.rings(), [one]);
        assert!(f.down(f.at(one, 0.5, 0.5), 1, NONE).redraw);
        assert_eq!((f.rings(), f.tree.focused()), (vec![], Some(one)));
    }

    #[test]
    fn closing_a_menu_with_a_click_leaves_the_ring_as_it_was() {
        let mut f = Fixture::new();
        let items = ["Cut", "Copy"].map(MenuItem::new).to_vec();
        let id = f.add(MenuButton::new("Edit", items));
        for by_key in [false, true] {
            if by_key {
                f.key(Key::Enter, NONE);
            } else {
                let point = f.at(id, 0.5, 0.5);
                f.down(point, 1, NONE);
                f.up(point);
            }
            assert!(f.tree.popup().is_some());
            f.down(EMPTY, 1, NONE);
            f.up(EMPTY);
            assert!(f.tree.popup().is_none());
            assert_eq!(f.rings(), if by_key { vec![id] } else { vec![] });
            assert_eq!(f.tree.focused(), Some(id));
        }
        f.down(EMPTY, 1, NONE);
        assert_eq!((f.rings(), f.tree.focused()), (vec![], None));
    }

    #[test]
    fn somewhere_to_type_always_shows_its_ring() {
        let mut f = Fixture::new();
        let id = f.add(TextField::new("Name", ""));
        f.down(EMPTY, 1, NONE);
        f.focus(id);
        assert_eq!(f.rings(), [id]);
        assert!(f.caret().is_some());
    }

    /// Accepts the keyboard only while enabled.
    struct Switchable {
        enabled: bool,
        lost_focus: bool,
    }

    impl Widget for Switchable {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            if self.enabled {
                ctx.accept_focus();
            }
            Size::new(max.w, 10.0)
        }

        fn event(&mut self, _: &mut EventCtx, event: &Event) -> Handled {
            self.lost_focus |= *event == Event::FocusLost;
            Handled::Yes
        }

        fn paint(&self, ctx: &mut PaintCtx, _: &mut Scene) {
            if ctx.focused() {
                ctx.set_caret_area(ctx.rect());
            }
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    #[test]
    fn a_widget_that_stops_accepting_the_keyboard_loses_it() {
        let (mut f, id) = Fixture::with(Switchable {
            enabled: true,
            lost_focus: false,
        });
        assert!(f.caret().is_some());
        f.tree.get_mut::<Switchable>(id).unwrap().enabled = false;
        f.layout();
        assert_eq!(f.tree.focused(), None);
        assert_eq!(f.caret(), None);
        assert!(!f.key(Key::Enter, NONE).used);
        assert!(f.tree.get::<Switchable>(id).unwrap().lost_focus);
    }

    #[test]
    fn a_cancelled_press_does_nothing_when_released() {
        let (mut f, [one, ..]) = three_buttons();
        let point = f.at(one, 0.5, 0.5);
        f.down(point, 1, NONE);
        assert!(f.send(Event::PointerCancel).redraw);
        assert_eq!(f.up(point).actions, []);
    }

    #[test]
    fn a_new_press_ends_one_that_was_never_released() {
        let (mut f, [one, two, _]) = three_buttons();
        f.down(f.at(one, 0.5, 0.5), 1, NONE);
        let point = f.at(two, 0.5, 0.5);
        f.down(point, 1, NONE);
        assert_eq!(f.up(point).actions, [(two, Action::Pressed)]);
        assert_eq!(f.up(f.at(one, 0.5, 0.5)).actions, []);
    }

    #[test]
    fn hits_the_topmost_widget() {
        let (f, [one, two, _]) = three_buttons();
        assert_eq!(f.tree.hit_test(f.at(one, 0.5, 0.5)), Some(one));
        assert_eq!(f.tree.hit_test(f.at(two, 0.5, 0.5)), Some(two));
        assert_eq!(f.tree.hit_test([299.0, 599.0]), Some(f.tree.root()));
        assert_eq!(f.tree.hit_test([301.0, 5.0]), None);
    }

    #[test]
    fn moving_within_a_widget_does_not_redraw() {
        let (mut f, [one, ..]) = three_buttons();
        let mut moved = |x| {
            let point = f.at(one, x, 0.5);
            f.send(Event::PointerMove { point }).redraw
        };
        assert!(moved(0.4));
        assert!(!moved(0.6));
        assert!(f.send(Event::PointerLeave).redraw);
    }

    #[test]
    fn actions_name_the_widget_they_came_from() {
        let (mut f, [_, two, _]) = three_buttons();
        f.focus(two);
        let outcome = f.key(Key::Enter, NONE);
        assert_eq!(outcome.actions, [(two, Action::Pressed)]);
        assert!(outcome.used);
    }

    #[test]
    fn widgets_can_be_reached_by_type() {
        let (mut f, [one, ..]) = three_buttons();
        assert!(f.tree.get::<Button>(one).is_some());
        assert!(f.tree.get_mut::<Button>(one).is_some());
        assert!(f.tree.get::<crate::column::Column>(one).is_none());
    }

    #[test]
    fn a_removed_id_never_comes_back() {
        let mut f = Fixture::new();
        let kept = f.add(Panel::default());
        let mut last = kept;
        for _ in 0..1000 {
            let id = f.tree.add(kept, Panel::default());
            assert!(id > last, "{id:?} was used before");
            assert!(f.tree.contains(id));
            assert!(f.remove(id).redraw);
            assert!(!f.tree.contains(id));
            last = id;
        }
        assert!(f.tree.contains(kept));
        assert_eq!(f.tree.nodes.len(), 2, "only what remains is stored");
        assert_eq!(f.tree.children(kept), []);
    }

    #[test]
    fn removing_a_parent_removes_everything_inside() {
        let (mut f, [one, two, three]) = three_buttons();
        let parent = f.add(Panel::default());
        let child = f.add_to(parent, Panel::default());
        let grandchild = f.add_to(child, Button::new("Inside"));
        let _ = f.remove(parent);
        for id in [parent, child, grandchild] {
            assert!(!f.tree.contains(id));
            assert!(f.tree.get::<Panel>(id).is_none());
            assert!(f.tree.get_mut::<Button>(id).is_none());
            assert_eq!(f.focus(id), Outcome::default());
        }
        assert_eq!(f.tree.children(f.tree.root()), [one, two, three]);
        assert_eq!(f.tree.nodes.len(), 4);
    }

    #[test]
    fn removing_a_field_or_its_parent_finishes_the_composition() {
        for whole_parent in [false, true] {
            let mut f = Fixture::new();
            let parent = f.add(Panel::default());
            let field = f.add_to(parent, TextField::new("Name", ""));
            f.focus(field);
            f.send(Event::Composition {
                text: "に".into(),
                cursor: None,
            });
            let outcome = f.remove(if whole_parent { parent } else { field });
            assert!(outcome.reset_input_method && outcome.redraw);
            assert_eq!(f.tree.focused(), None);
            assert_eq!(f.caret(), None);
        }
    }

    /// Remembers what it was told, somewhere that outlives it.
    struct Witness(std::rc::Rc<std::cell::RefCell<Vec<Event>>>);

    impl Widget for Witness {
        fn layout(&mut self, ctx: &mut LayoutCtx, _: Size) -> Size {
            ctx.accept_focus();
            Panel::SIZE
        }

        fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
            self.0.borrow_mut().push(event.clone());
            // Even a widget that clings to the keyboard must let go of it.
            ctx.request_focus();
            Handled::Yes
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    #[test]
    fn only_the_widget_in_use_is_told_of_its_removal() {
        let mut f = Fixture::new();
        let parent = f.add(Panel::default());
        let [told, other] = [(); 2].map(|()| std::rc::Rc::default());
        let id = f.add_to(parent, Witness(std::rc::Rc::clone(&told)));
        f.add_to(parent, Witness(std::rc::Rc::clone(&other)));
        f.down(f.at(id, 0.5, 0.5), 1, NONE);
        assert_eq!(f.tree.focused(), Some(id));
        told.borrow_mut().clear();
        let _ = f.remove(parent);
        assert_eq!(*told.borrow(), [Event::PointerCancel, Event::FocusLost]);
        assert_eq!(*other.borrow(), []);
        assert_eq!(f.tree.focused(), None);
        assert!(!f.tree.is_dragging());
    }

    #[test]
    fn removing_a_dragged_widget_cancels_the_drag() {
        let mut f = Fixture::new();
        let slider = f.add(Slider::new("Volume", "", 0.0..=1.0, 0.1, 0.0));
        f.down(f.at(slider, 0.5, 0.5), 1, NONE);
        assert!(f.tree.is_dragging());
        let _ = f.remove(slider);
        assert!(!f.tree.is_dragging());
        let moved = f.send(Event::PointerMove { point: [9.0, 9.0] });
        assert_eq!(moved.actions, []);
    }

    #[test]
    #[should_panic(expected = "the root cannot be removed")]
    fn the_root_cannot_be_removed() {
        let mut f = Fixture::new();
        let _ = f.remove(f.tree.root());
    }

    #[test]
    fn moving_a_child_changes_the_drawing_and_tab_order() {
        let mut f = Fixture::new();
        let parent = f.add(Panel {
            disabled: true,
            ..Panel::default()
        });
        let [a, b, c] = [(); 3].map(|()| f.add_to(parent, Panel::default()));
        for (id, index, order) in [
            (c, 0, [c, a, b]),
            (c, 1, [a, c, b]),
            (a, 99, [c, b, a]),
            (b, 1, [c, b, a]),
        ] {
            f.tree.move_child(id, index);
            f.layout();
            assert_eq!(f.tree.children(parent), order);
            let drawn = f.drawn().into_iter().map(|(rect, _)| rect);
            let expected = [parent].into_iter().chain(order);
            assert!(drawn.eq(expected.map(|id| f.tree.rect(id))));
            f.clear_focus();
            for id in order {
                f.key(Key::Tab, NONE);
                assert_eq!(f.tree.focused(), Some(id));
            }
        }
    }

    #[test]
    #[should_panic(expected = "the root cannot be moved")]
    fn the_root_cannot_be_moved() {
        let mut f = Fixture::new();
        f.tree.move_child(f.tree.root(), 0);
    }

    /// A panel that can hide its child, which has a child of its own.
    fn nested_panels() -> (Fixture, [WidgetId; 3]) {
        let mut f = Fixture::new();
        let outer = f.add(Panel::default());
        let child = f.add_to(outer, Panel::default());
        let grandchild = f.add_to(child, Panel::default());
        (f, [outer, child, grandchild])
    }

    /// Hides whichever children are listed, and shows the rest.
    fn hide(f: &mut Fixture, parent: WidgetId, children: &[WidgetId]) {
        f.panel(parent).hidden = children.to_vec();
        f.layout();
    }

    #[test]
    fn a_hidden_widget_is_neither_drawn_nor_clicked() {
        let (mut f, [outer, child, grandchild]) = nested_panels();
        let points = [child, grandchild].map(|id| f.at(id, 0.1, 0.5));
        let before = (f.drawn(), points.map(|point| f.tree.hit_test(point)));
        assert_eq!(before.0.len(), 3);
        assert_eq!(before.1, [Some(child), Some(grandchild)]);

        hide(&mut f, outer, &[child]);
        assert_eq!(f.drawn().len(), 1);
        for point in points {
            let hit = f.tree.hit_test(point);
            assert!(![Some(child), Some(grandchild)].contains(&hit));
        }

        hide(&mut f, outer, &[]);
        let after = (f.drawn(), points.map(|point| f.tree.hit_test(point)));
        assert_eq!(after, before);
    }

    #[test]
    fn a_widget_is_hidden_until_its_first_layout() {
        let (mut f, [outer, ..]) = nested_panels();
        let new = f.tree.add(outer, Panel::default());
        assert_eq!(f.drawn().len(), 3);
        assert_eq!(f.focus(new), Outcome::default());
        f.layout();
        assert_eq!(f.drawn().len(), 4);
    }

    #[test]
    fn a_hidden_widget_loses_the_keyboard_and_can_have_it_again() {
        let (mut f, [outer, child, grandchild]) = nested_panels();
        for id in [child, grandchild] {
            f.focus(id);
            hide(&mut f, outer, &[child]);
            assert_eq!(f.tree.focused(), None);
            assert_eq!(f.caret(), None);
            assert!(!f.panel(id).took(&Event::FocusLost), "not until an event");
            assert!(!f.key(Key::Enter, NONE).used);
            assert!(f.panel(id).took(&Event::FocusLost));
            assert_eq!(f.focus(id), Outcome::default());

            hide(&mut f, outer, &[]);
            assert_eq!(f.tree.focused(), None);
            assert!(f.focus(id).redraw);
            assert_eq!(f.tree.focused(), Some(id));
        }
    }

    #[test]
    fn hiding_a_widget_ends_its_drag() {
        let (mut f, [outer, child, grandchild]) = nested_panels();
        for id in [child, grandchild] {
            f.down(f.at(id, 0.1, 0.5), 1, NONE);
            assert!(f.tree.is_dragging());
            hide(&mut f, outer, &[child]);
            assert!(!f.tree.is_dragging());
            let moved = Event::PointerMove { point: [1.0, 1.0] };
            f.panel(id).events.clear();
            f.send(moved);
            let told = std::mem::take(&mut f.panel(id).events);
            assert!(told.contains(&Event::PointerCancel));
            assert!(!told.iter().any(|e| matches!(e, Event::PointerMove { .. })));
            hide(&mut f, outer, &[]);
            assert!(!f.tree.is_dragging());
        }
    }

    #[test]
    fn a_widget_is_seen_where_its_parents_show_it() {
        let (mut f, [outer, child, grandchild]) = nested_panels();
        let all = f.tree.rect(grandchild);
        assert!(!all.is_empty());
        assert_eq!(f.tree.seen(grandchild), all);
        hide(&mut f, outer, &[child]);
        assert!(f.tree.seen(grandchild).is_empty());
        hide(&mut f, outer, &[]);
        assert_eq!(f.tree.seen(grandchild), all);
        f.tree.node_mut(child).clips_children = true;
        f.tree.node_mut(child).rect.w = all.x - f.tree.rect(child).x + 1.0;
        assert_eq!(f.tree.seen(grandchild), Rect { w: 1.0, ..all });
    }

    #[test]
    fn a_hidden_widget_stays_where_it_was() {
        let (mut f, [outer, child, grandchild]) = nested_panels();
        let before = [child, grandchild].map(|id| f.tree.rect(id));
        hide(&mut f, outer, &[child]);
        f.layout();
        assert_eq!([child, grandchild].map(|id| f.tree.rect(id)), before);
    }

    /// Measures its child twice, and only shows the grandchild the first time.
    struct Remeasure;

    impl Widget for Remeasure {
        fn layout(&mut self, ctx: &mut LayoutCtx, _: Size) -> Size {
            for child in ctx.children() {
                ctx.layout_child(child, Size::new(100.0, 10.0));
                ctx.layout_child(child, Size::new(10.0, 10.0));
            }
            Size::new(100.0, 10.0)
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    /// Leaves out its children when there is little room.
    struct Folding;

    impl Widget for Folding {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            if max.w > 50.0 {
                ctx.accept_focus();
                for child in ctx.children() {
                    ctx.layout_child(child, max);
                }
            }
            max
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    #[test]
    fn only_the_last_time_a_widget_is_measured_counts() {
        let mut f = Fixture::new();
        let top = f.add(Remeasure);
        let folding = f.add_to(top, Folding);
        let inside = f.add_to(folding, Panel::default());
        assert_eq!(f.drawn(), []);
        for id in [folding, inside] {
            assert_eq!(f.focus(id), Outcome::default());
        }
    }

    /// Panels inside one that does not accept the keyboard.
    fn row<const N: usize>() -> (Fixture, WidgetId, [WidgetId; N]) {
        let mut f = Fixture::new();
        let parent = f.add(Panel {
            disabled: true,
            ..Panel::default()
        });
        let ids = [(); N].map(|()| f.add_to(parent, Panel::default()));
        (f, parent, ids)
    }

    /// Ways for a widget to lose the keyboard without another one gaining it.
    #[derive(Clone, Copy, Debug)]
    enum Loss {
        Removed,
        Hidden,
        Disabled,
        /// Hidden, and removed before the next event.
        Both,
    }

    fn lose(f: &mut Fixture, parent: WidgetId, id: WidgetId, loss: Loss) {
        match loss {
            Loss::Removed => {
                let _ = f.remove(id);
            }
            Loss::Hidden => hide(f, parent, &[id]),
            Loss::Disabled => {
                f.panel(id).disabled = true;
                f.layout();
            }
            Loss::Both => {
                hide(f, parent, &[id]);
                let _ = f.remove(id);
            }
        }
        assert_eq!(f.tree.focused(), None);
    }

    #[test]
    fn tab_carries_on_from_a_control_that_is_gone() {
        for loss in [Loss::Removed, Loss::Hidden, Loss::Disabled, Loss::Both] {
            for (i, back, next) in [
                (0, false, 1),
                (1, false, 2),
                (2, false, 0),
                (0, true, 2),
                (1, true, 0),
                (2, true, 1),
            ] {
                let (mut f, parent, ids) = row::<3>();
                f.focus(ids[i]);
                lose(&mut f, parent, ids[i], loss);
                // Other events in between make no difference.
                f.key(Key::Enter, NONE);
                assert!(f.key(Key::Tab, if back { SHIFT } else { NONE }).used);
                let from = format!("{loss:?} {i}, back: {back}");
                assert_eq!(f.tree.focused(), Some(ids[next]), "{from}");
            }
        }
    }

    #[test]
    fn tab_carries_on_after_neighbours_are_removed() {
        for loss in [Loss::Removed, Loss::Hidden, Loss::Disabled] {
            for (order, next, before) in [([1, 0], 2, 3), ([1, 2], 3, 0), ([2, 1], 3, 0)] {
                for back in [false, true] {
                    let (mut f, parent, ids) = row::<4>();
                    f.focus(ids[order[0]]);
                    lose(&mut f, parent, ids[order[0]], loss);
                    f.key(Key::Enter, NONE);
                    for i in order {
                        if f.tree.contains(ids[i]) {
                            let _ = f.remove(ids[i]);
                        }
                    }
                    f.key(Key::Tab, if back { SHIFT } else { NONE });
                    let expected = ids[if back { before } else { next }];
                    assert_eq!(f.tree.focused(), Some(expected), "{loss:?} {order:?}");
                }
            }
        }
    }

    #[test]
    fn tab_carries_on_from_a_parent_that_was_removed() {
        for back in [false, true] {
            let (mut f, _, ids) = row::<3>();
            let inside = f.add_to(ids[0], Panel::default());
            let focused = f.add_to(ids[1], Panel::default());
            f.focus(focused);
            let _ = f.remove(ids[1]);
            f.key(Key::Tab, if back { SHIFT } else { NONE });
            // The last thing before the parent was inside its neighbour.
            let expected = if back { inside } else { ids[2] };
            assert_eq!(f.tree.focused(), Some(expected));
        }
    }

    #[test]
    fn choosing_a_control_or_none_forgets_the_place() {
        let (mut f, parent, ids) = row::<4>();
        f.focus(ids[1]);
        lose(&mut f, parent, ids[1], Loss::Removed);
        f.clear_focus();
        f.key(Key::Tab, NONE);
        assert_eq!(f.tree.focused(), Some(ids[0]));

        f.focus(ids[2]);
        lose(&mut f, parent, ids[2], Loss::Removed);
        f.down(f.at(ids[3], 0.1, 0.5), 1, NONE);
        f.key(Key::Tab, NONE);
        assert_eq!(f.tree.focused(), Some(ids[0]));
        f.clear_focus();
        f.key(Key::Tab, NONE);
        assert_eq!(f.tree.focused(), Some(ids[0]));
    }

    #[test]
    fn children_are_clipped_but_not_their_parent() {
        let (mut f, [outer, child, grandchild]) = nested_panels();
        let sibling = f.add(Panel::default());
        let ids = [outer, child, grandchild, sibling];
        f.panel(outer).width = Some(50.0);
        f.layout();
        let rects = ids.map(|id| f.tree.rect(id));
        let clips = |f: &Fixture| {
            let drawn = f.drawn();
            assert!(drawn.iter().map(|(rect, _)| *rect).eq(rects));
            drawn.into_iter().map(|(_, clip)| clip).collect::<Vec<_>>()
        };
        // Reads better than the size of a clip that hides nothing.
        let everything = clips(&f)[0];
        assert_eq!(clips(&f), [everything; 4]);

        f.panel(outer).clips = true;
        f.layout();
        let [outer_rect, child_rect, ..] = rects;
        assert_eq!(clips(&f), [everything, outer_rect, outer_rect, everything]);

        f.panel(child).clips = true;
        f.layout();
        let both = outer_rect.intersect(child_rect);
        assert!(both != outer_rect && both != child_rect);
        assert_eq!(clips(&f), [everything, outer_rect, both, everything]);

        for id in [outer, child] {
            f.panel(id).clips = false;
        }
        f.layout();
        assert_eq!(clips(&f), [everything; 4]);
    }

    #[test]
    fn a_field_out_of_view_still_accepts_typing() {
        let mut f = Fixture::new();
        let outer = f.add(Panel {
            clips: true,
            width: Some(10.0),
            ..Panel::default()
        });
        let field = f.add_to(outer, TextField::new("Name", ""));
        f.focus(field);
        let area = f.tree.rect(field);
        for (_, clip) in &f.drawn()[1..] {
            assert!(clip.intersect(area).is_empty(), "none of it can be seen");
        }
        assert!(f.caret().is_some());
        f.send(Event::Text("Kick".into()));
        assert_eq!(f.tree.get::<TextField>(field).unwrap().text(), "Kick");
    }

    /// Opens a popup of this size, and remembers every event.
    #[derive(Default)]
    struct Opener {
        popup: Option<Size>,
        events: Vec<Event>,
        /// What [`EventCtx::popup`] said during the last event.
        seen: Option<Rect>,
    }

    impl Opener {
        const SIZE: Size = Size::new(40.0, 20.0);

        fn open() -> Self {
            Self {
                popup: Some(Size::new(100.0, 50.0)),
                ..Self::default()
            }
        }
    }

    impl Widget for Opener {
        fn layout(&mut self, ctx: &mut LayoutCtx, _: Size) -> Size {
            ctx.accept_focus();
            if let Some(size) = self.popup {
                ctx.open_popup(size);
            }
            Self::SIZE
        }

        fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
            self.events.push(event.clone());
            self.seen = ctx.popup();
            Handled::Yes
        }

        fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
            scene.fill(ctx.rect(), 0.0, fq_gfx::Color::TRANSPARENT);
        }

        fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
            scene.fill(ctx.rect(), 0.0, fq_gfx::Color::TRANSPARENT);
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    /// Puts its only child at one point.
    struct Spot([f32; 2]);

    impl Widget for Spot {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            for child in ctx.children() {
                ctx.layout_child(child, max);
                ctx.place_child(child, self.0[0], self.0[1]);
            }
            max
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    /// Where a popup of this size goes, for a button at a point in a window.
    fn placed(window: Size, at: [f32; 2], popup: Size) -> (Rect, Rect) {
        let mut f = Fixture::new();
        f.size = window;
        f.tree = Tree::new(Spot(at));
        let id = f.add(Opener {
            popup: Some(popup),
            ..Opener::default()
        });
        let (owner, area) = f.tree.popup().expect("the popup is open");
        assert_eq!(owner, id);
        (f.tree.rect(id), area)
    }

    #[test]
    fn a_popup_is_drawn_last_and_never_cut_off() {
        let mut f = Fixture::new();
        let outer = f.add(Panel {
            clips: true,
            width: Some(50.0),
            ..Panel::default()
        });
        let owner = f.add_to(outer, Opener::open());
        let below = f.add(Panel {
            width: Some(100.0),
            ..Panel::default()
        });
        let drawn = f.drawn();
        let (id, area) = f.tree.popup().expect("the popup is open");
        assert_eq!(id, owner);
        assert_eq!((area.w, area.h), (100.0, 50.0));
        assert!(!area.intersect(f.tree.rect(below)).is_empty());
        // The first thing drawn is the outer panel, which nothing clips.
        assert_eq!(drawn.last(), Some(&(area, drawn[0].1)));
        assert_eq!(drawn.len(), 4);
    }

    #[test]
    fn an_open_popup_takes_every_point() {
        let mut f = Fixture::new();
        let owner = f.add(Opener::open());
        let other = f.add(Panel::default());
        let points = [f.at(other, 0.5, 0.5), [299.0, 599.0], [-5.0, 900.0]];
        for point in points {
            assert_eq!(f.tree.hit_test(point), Some(owner));
        }
        f.tree.get_mut::<Opener>(owner).unwrap().popup = None;
        f.layout();
        let hits = points.map(|point| f.tree.hit_test(point));
        assert_eq!(hits, [Some(other), Some(f.tree.root()), None]);
    }

    #[test]
    fn a_popup_goes_when_its_owner_does() {
        for (removed, whole_parent) in [(false, false), (false, true), (true, false), (true, true)]
        {
            let mut f = Fixture::new();
            let top = f.add(Panel::default());
            let parent = f.add_to(top, Panel::default());
            let owner = f.add_to(parent, Opener::open());
            assert_eq!(f.tree.popup().map(|(id, _)| id), Some(owner));
            let gone = if whole_parent { parent } else { owner };
            if removed {
                let mut services = Services {
                    text: &mut f.text,
                    clipboard: &mut f.clipboard,
                };
                let _ = f.tree.remove(gone, &mut services);
            } else {
                hide(&mut f, if whole_parent { top } else { parent }, &[gone]);
            }
            // Even before the next layout.
            assert_eq!(f.tree.popup(), None);
            assert_ne!(f.tree.hit_test([299.0, 599.0]), Some(owner));
            f.drawn();
        }
    }

    #[test]
    fn a_popup_is_measured_from_its_owner_in_events() {
        let (mut f, id) = Fixture::with(Opener::open());
        f.send(Event::PointerMove { point: [1.0, 1.0] });
        let opener = f.tree.get::<Opener>(id).unwrap();
        assert_eq!(opener.seen, Some(Rect::new(0.0, 24.0, 100.0, 50.0)));
        let moved = Event::PointerMove {
            point: [-23.0, -23.0],
        };
        assert_eq!(opener.events.last(), Some(&moved));
    }

    #[test]
    fn popups_go_below_or_wherever_there_is_more_room() {
        let window = Size::new(640.0, 420.0);
        let small = Size::new(100.0, 50.0);
        let tall = Size::new(100.0, 1000.0);
        for (at, popup, expected) in [
            // Below, in line with the left edge.
            ([50.0, 50.0], small, Rect::new(50.0, 74.0, 100.0, 50.0)),
            // Above, because there is no room below.
            ([50.0, 380.0], small, Rect::new(50.0, 326.0, 100.0, 50.0)),
            // Moved left.
            ([600.0, 50.0], small, Rect::new(532.0, 74.0, 100.0, 50.0)),
            // Made shorter, on the side with more room.
            ([50.0, 50.0], tall, Rect::new(50.0, 74.0, 100.0, 338.0)),
            ([50.0, 300.0], tall, Rect::new(50.0, 8.0, 100.0, 288.0)),
        ] {
            assert_eq!(placed(window, at, popup).1, expected, "{at:?}");
        }
    }

    #[test]
    fn popups_stay_in_the_window_and_off_their_owner() {
        for (w, h) in [(640.0, 420.0), (100.0, 60.0), (0.0, 0.0)] {
            let (right, bottom) = (w - Opener::SIZE.w, h - Opener::SIZE.h);
            for at in [
                [0.0, 0.0],
                [right, 0.0],
                [0.0, bottom],
                [right, bottom],
                [right / 2.0, bottom / 2.0],
                // Out of sight, so only the window's edges matter.
                [-500.0, -500.0],
                [900.0, 900.0],
            ] {
                for popup in [(120.0, 86.0), (320.0, 1048.0), (2000.0, 10.0)] {
                    let popup = Size::new(popup.0, popup.1);
                    let (owner, area) = placed(Size::new(w, h), at, popup);
                    let context = format!("{area:?} for {owner:?} in {w} x {h}");
                    assert!(area.w >= 0.0 && area.h >= 0.0, "{context}");
                    assert!(area.x >= 0.0 && area.x + area.w <= w, "{context}");
                    assert!(area.y >= 0.0 && area.y + area.h <= h, "{context}");
                    assert!(area.intersect(owner).is_empty(), "{context}");
                    if w > 16.0 && h > 16.0 {
                        assert!(area.x >= 8.0 && area.x + area.w <= w - 8.0, "{context}");
                        assert!(area.y >= 8.0 && area.y + area.h <= h - 8.0, "{context}");
                    }
                }
            }
        }
    }

    /// Puts each of its children at a point of its own.
    struct Apart(Vec<[f32; 2]>);

    impl Widget for Apart {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            for (child, at) in ctx.children().into_iter().zip(&self.0) {
                ctx.layout_child(child, max);
                ctx.place_child(child, at[0], at[1]);
            }
            max
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    /// Where a second window's area starts in these tests.
    const ALONG: f32 = 16_384.0;
    const SECOND: Rect = Rect::new(ALONG, 0.0, 200.0, 100.0);

    /// A window of 300 x 200 with a second one of 200 x 100, and a widget at each point.
    fn two_windows<const N: usize>(
        places: [[f32; 2]; N],
        mut widget: impl FnMut() -> Opener,
    ) -> (Fixture, [WidgetId; N]) {
        let mut f = Fixture::new();
        f.size = Size::new(300.0, 200.0);
        f.tree = Tree::new(Apart(places.to_vec()));
        f.tree.set_other_areas(vec![SECOND]);
        let ids = places.map(|_| f.add(widget()));
        (f, ids)
    }

    #[test]
    fn a_press_in_a_second_window_reaches_what_is_there() {
        let (mut f, [_, other]) =
            two_windows([[10.0, 10.0], [ALONG + 20.0, 30.0]], Opener::default);
        let point = [ALONG + 25.0, 35.0];
        f.down(point, 1, NONE);
        let opener = f.tree.get::<Opener>(other).unwrap();
        let down = Event::PointerDown {
            // From its own corner, as in the first window.
            point: [5.0, 5.0],
            clicks: 1,
            modifiers: NONE,
        };
        assert_eq!(opener.events.last(), Some(&down));
        // An empty part of it is the root's, and what is in neither window is nobody's.
        let root = f.tree.root();
        assert_eq!(f.tree.hit_test([ALONG + 1.0, 1.0]), Some(root));
        for nowhere in [[400.0, 35.0], [ALONG - 1.0, 35.0], [ALONG + 201.0, 35.0]] {
            assert_eq!(f.tree.hit_test(nowhere), None);
        }
        f.tree.set_other_areas(Vec::new());
        assert_eq!(f.tree.hit_test(point), None);
    }

    #[test]
    fn a_menu_and_help_stay_inside_their_own_window() {
        // Near the right edge and the bottom of the second window.
        let at = [ALONG + 150.0, 70.0];
        let (f, [_, _]) = {
            let mut first = true;
            two_windows([[10.0, 10.0], at], || {
                if std::mem::take(&mut first) {
                    Opener::default()
                } else {
                    Opener::open()
                }
            })
        };
        let (_, area) = f.tree.popup().expect("the popup is open");
        // Moved left and above, by the edges of a window of 200 x 100.
        assert_eq!(area, Rect::new(ALONG + 92.0, 16.0, 100.0, 50.0));

        let (mut f, [first, other]) = two_windows([[250.0, 170.0], at], Opener::default);
        for (id, window) in [(first, Rect::new(0.0, 0.0, 300.0, 200.0)), (other, SECOND)] {
            f.tree.say(id, "Done.", Instant::now());
            f.layout();
            let area = f.tree.help_area().expect("it says something");
            assert_eq!(area.intersect(window), area, "{area:?}");
            assert!(area.intersect(f.tree.rect(id)).is_empty());
        }
    }

    #[test]
    fn tab_stays_in_the_window_in_front() {
        let places = [
            [10.0, 10.0],
            [ALONG + 10.0, 10.0],
            [60.0, 10.0],
            [ALONG + 60.0, 10.0],
        ];
        let mut f = Fixture::new();
        f.tree = Tree::new(Apart(places.to_vec()));
        f.tree.set_other_areas(vec![SECOND]);
        let [a, b, c, d] = places.map(|_| f.add(Button::new("A")));
        let order = |f: &mut Fixture, modifiers| {
            let mut next = || {
                f.key(Key::Tab, modifiers);
                f.tree.focused().unwrap()
            };
            [next(), next(), next()]
        };
        assert_eq!(order(&mut f, NONE), [a, c, a]);
        f.tree.set_front_window(ALONG);
        assert_eq!(order(&mut f, NONE), [b, d, b]);
        assert_eq!(order(&mut f, SHIFT), [d, b, d]);
        // Once it has closed, everything is in the first window.
        f.tree.set_other_areas(Vec::new());
        assert_eq!(order(&mut f, SHIFT), [c, b, a]);
    }

    #[test]
    fn a_popup_follows_its_owner_and_the_window() {
        let mut f = Fixture::new();
        f.size = Size::new(640.0, 420.0);
        f.tree = Tree::new(Spot([50.0, 50.0]));
        f.add(Opener::open());
        f.tree.get_mut::<Spot>(ROOT).unwrap().0 = [80.0, 90.0];
        f.layout();
        let area = f.tree.popup().unwrap().1;
        assert_eq!((area.x, area.y), (80.0, 114.0));
        f.size = Size::new(150.0, 130.0);
        f.layout();
        let area = f.tree.popup().unwrap().1;
        assert_eq!(area, Rect::new(42.0, 36.0, 100.0, 50.0));
    }

    #[test]
    fn the_highlight_is_right_when_something_opens_under_a_still_pointer() {
        let mut f = Fixture::new();
        let owner = f.add(Opener::default());
        let other = f.add(Panel::default());
        let point = f.at(other, 0.5, 0.5);
        f.send(Event::PointerMove { point });
        assert_eq!(f.tree.hovered, Some(other));
        for (popup, hovered) in [(Opener::open().popup, owner), (None, other)] {
            f.tree.get_mut::<Opener>(owner).unwrap().popup = popup;
            f.layout();
            assert_eq!(f.tree.hovered, Some(hovered));
        }
        // Something other than a popup can move too.
        let _ = f.remove(owner);
        assert_eq!(f.tree.hovered, Some(ROOT));
        f.send(Event::PointerLeave);
        f.layout();
        assert_eq!(f.tree.hovered, None);
    }

    #[test]
    fn the_owner_of_a_popup_is_told_once_of_a_cancelled_pointer() {
        for (pressed, open, times) in [(false, true, 1), (true, true, 1), (false, false, 0)] {
            let (mut f, id) = Fixture::with(Opener::open());
            if pressed {
                f.down(f.at(id, 0.5, 0.5), 1, NONE);
            }
            if !open {
                f.tree.get_mut::<Opener>(id).unwrap().popup = None;
                f.layout();
            }
            f.send(Event::PointerCancel);
            let events = &f.tree.get::<Opener>(id).unwrap().events;
            let told = events.iter().filter(|e| **e == Event::PointerCancel);
            assert_eq!(told.count(), times, "pressed: {pressed}, open: {open}");
        }
    }

    #[test]
    fn the_owner_of_a_popup_is_told_that_the_pointer_left() {
        let (mut f, id) = Fixture::with(Opener::open());
        f.send(Event::PointerLeave);
        let events = &f.tree.get::<Opener>(id).unwrap().events;
        assert_eq!(events.last(), Some(&Event::PointerLeave));
    }

    /// Asks for one area to be shown, whenever a key is pressed.
    struct Asks(Rect);

    impl Widget for Asks {
        fn layout(&mut self, ctx: &mut LayoutCtx, _: Size) -> Size {
            ctx.accept_focus();
            Panel::SIZE
        }

        fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
            if !matches!(event, Event::KeyDown { .. }) {
                return Handled::No;
            }
            ctx.show_area(self.0);
            Handled::Yes
        }

        fn access(&self, _: &mut accesskit::Node) {}
    }

    #[test]
    fn each_parent_is_asked_to_show_an_area_until_one_does() {
        let mut f = Fixture::new();
        let far = f.add(Panel::default());
        let witness = std::rc::Rc::default();
        f.add_to(far, Witness(std::rc::Rc::clone(&witness)));
        let near = f.add_to(far, Panel::default());
        let id = f.add_to(near, Asks(Rect::new(1.0, 2.0, 3.0, 4.0)));
        f.focus(id);
        for panel in [far, near] {
            f.panel(panel).events.clear();
        }
        let outcome = f.key(Key::Enter, NONE);
        assert!(outcome.used && !outcome.redraw);
        // The panels start 20 points before their children, and Witness is 20 wide.
        for (panel, x) in [(near, 21.0), (far, 61.0)] {
            let area = Rect::new(x, 2.0, 3.0, 4.0);
            assert_eq!(f.panel(panel).events, [Event::ShowArea { area }]);
        }
        assert_eq!(*witness.borrow(), [], "only parents are asked");
    }

    #[test]
    fn nothing_is_shown_for_a_hidden_widget_or_a_click() {
        let mut f = Fixture::new();
        let parent = f.add(Panel::default());
        let id = f.add_to(parent, Asks(Rect::new(0.0, 0.0, 1.0, 1.0)));
        let asked = |f: &mut Fixture| {
            let events = std::mem::take(&mut f.panel(parent).events);
            events.iter().any(|e| matches!(e, Event::ShowArea { .. }))
        };
        let ask = |_: &mut Asks, ctx: &mut EventCtx| ctx.show_area(Rect::new(0.0, 0.0, 1.0, 1.0));
        f.change(id, ask);
        assert!(asked(&mut f));
        hide(&mut f, parent, &[id]);
        f.change(id, ask);
        assert!(!asked(&mut f));

        let child = f.add_to(parent, Panel::default());
        f.down(f.at(child, 0.5, 0.5), 1, NONE);
        assert_eq!(f.tree.focused(), Some(child));
        assert!(!asked(&mut f));
        f.focus(child);
        assert!(asked(&mut f), "the program asked, so it is shown");
    }

    #[test]
    fn a_program_cannot_send_a_request_to_show_an_area() {
        let (mut f, id) = Fixture::with(Panel::default());
        f.panel(id).events.clear();
        let area = Rect::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(f.send(Event::ShowArea { area }), Outcome::default());
        assert_eq!(f.panel(id).events, []);
    }

    /// A repeatable choice below `limit`, from a xorshift generator.
    fn pick(seed: &mut u64, limit: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % limit as u64) as usize
    }

    #[test]
    fn random_changes_never_break_the_tree() {
        let mut f = Fixture::new();
        let top = f.add(Panel::default());
        let mut access = crate::access::Access::default();
        // Includes removed widgets, whose ids may still be in use elsewhere.
        let mut ids = vec![top];
        let mut seed = 56;
        let (mut most, mut focused, mut dragged, mut hovered) = (0, 0, 0, 0);
        let (mut place_moved, mut popups, mut scrolled) = (0, 0, 0);
        for step in 0..10_000 {
            let mut pick = |limit| pick(&mut seed, limit);
            // Mostly widgets that exist, or little would happen.
            let mut exist = Vec::new();
            f.tree.collect(ROOT, &mut exist);
            let from = if pick(8) == 0 { &ids } else { &exist[1..] };
            let any = from[pick(from.len())];
            // Whatever has the keyboard, or just lost it, matters most.
            let marked = f.tree.place.map(Place::widget);
            let id = f.tree.focused.or(marked).filter(|_| pick(2) == 0);
            let id = id.unwrap_or(any);
            let exists = f.tree.contains(id);
            let is_panel = f.tree.get::<Panel>(id).is_some();
            let is_parent = is_panel || f.tree.get::<ScrollArea>(id).is_some();
            let point = [pick(300) as f32, 24.0 + pick(12) as f32];
            let modifiers = [NONE, SHIFT][pick(2)];
            let mut services = Services {
                text: &mut f.text,
                clipboard: &mut f.clipboard,
            };
            match pick(19) {
                0..=2 if is_parent && f.tree.nodes.len() < 30 => {
                    ids.push(match pick(7) {
                        0 => f.tree.add(id, TextField::new("Name", "")),
                        1 => f
                            .tree
                            .add(id, Slider::new("Volume", "", 0.0..=1.0, 0.1, 0.0)),
                        2 => {
                            let items = (0..pick(40)).map(|_| MenuItem::new("Item"));
                            f.tree.add(id, MenuButton::new("Menu", items.collect()))
                        }
                        3 | 4 => f.tree.add(id, ScrollArea::new("More")),
                        _ => f.tree.add(id, Panel::default()),
                    });
                }
                3 if exists && id != top && pick(2) == 0 => {
                    let _ = f.tree.remove(id, &mut services);
                }
                4 if exists => f.tree.move_child(id, pick(5)),
                5 if is_panel => {
                    let children = f.tree.children(id).to_vec();
                    let hidden = children.into_iter().filter(|_| pick(3) == 0);
                    let hidden = hidden.collect();
                    let panel = f.panel(id);
                    panel.hidden = hidden;
                    panel.disabled = pick(2) == 0;
                    panel.clips = pick(2) == 0;
                    panel.events.clear();
                }
                6..=8 => {
                    // Too low for everything, or little would scroll.
                    f.size.h = 40.0 + pick(80) as f32;
                    f.layout();
                }
                9 => {
                    let _ = f.tree.focus(id, &mut services);
                }
                choice => {
                    let event = match choice {
                        10 => Event::PointerMove { point },
                        11 | 12 => Event::PointerDown {
                            point,
                            clicks: 1,
                            modifiers,
                        },
                        13 => Event::PointerUp { point },
                        16..=18 => Event::Scroll {
                            point,
                            delta: [0.0, pick(100) as f32 - 40.0],
                        },
                        14 => Event::Composition {
                            text: "に".into(),
                            cursor: None,
                        },
                        _ => Event::KeyDown {
                            key: [Key::Tab, Key::Escape, Key::Enter][pick(3)],
                            modifiers,
                            repeat: false,
                        },
                    };
                    let _ = f.tree.event(&event, &mut services);
                }
            }
            let tree = &f.tree;
            // The widget that marked the place has been removed since.
            place_moved += usize::from(marked.is_some_and(|id| !tree.contains(id)));
            let place = tree.place.map(Place::widget);
            for id in [tree.focused, tree.hovered, tree.captured, place] {
                assert!(id.is_none_or(|id| tree.contains(id)), "step {step}");
            }
            assert!(tree.focused().is_none_or(|id| tree.is_shown(id)));
            assert!(tree.popup.is_none_or(|(id, _)| tree.is_shown(id)));
            popups += usize::from(tree.popup.is_some());
            for id in &ids {
                if let Some(area) = tree.get::<ScrollArea>(*id) {
                    let scroll = area.scroll();
                    let within = (0.0..=area.furthest()).contains(&scroll);
                    assert!(within, "{scroll} at step {step}");
                    scrolled += usize::from(scroll > 0.0);
                }
            }
            assert!(tree.focused.is_none() || tree.place.is_none());
            let mut reached = Vec::new();
            tree.collect(ROOT, &mut reached);
            assert_eq!(reached.len(), tree.nodes.len(), "step {step}");
            // Both follow every widget that is shown.
            f.drawn();
            access.update(tree, 2.0);
            most = most.max(tree.nodes.len());
            focused += usize::from(tree.focused().is_some());
            dragged += usize::from(tree.is_dragging());
            hovered += usize::from(tree.hovered.is_some_and(|id| id != ROOT));
        }
        // Otherwise this proves little.
        assert!(place_moved > 10, "{place_moved}");
        assert!(popups > 100, "{popups}");
        assert!(scrolled > 1000, "{scrolled}");
        assert!(most >= 20, "at most {most} widgets");
        for count in [focused, dragged, hovered] {
            assert!(count > 1000, "{focused} {dragged} {hovered}");
        }
    }

    /// Draws a square that fades in and moves right while it is `on`.
    #[derive(Default)]
    struct Mover {
        on: bool,
    }

    impl Widget for Mover {
        fn layout(&mut self, _: &mut LayoutCtx, _: Size) -> Size {
            Size::new(10.0, 10.0)
        }

        fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
            let target = if self.on { 1.0 } else { 0.0 };
            let x = ctx.slide(0, target, motion::SLIDE);
            let opacity = ctx.ease(1, target, motion::hover(true));
            let color = fq_gfx::Color([opacity; 4]);
            scene.fill(Rect::new(x, 0.0, 1.0, 1.0), 0.0, color);
        }

        fn access(&self, node: &mut accesskit::Node) {
            node.set_role(accesskit::Role::GenericContainer);
        }
    }

    /// The place and opacity of every [`Mover`] at this time.
    fn movers(f: &mut Fixture, now: Instant) -> Vec<[f32; 2]> {
        f.tree.set_time(now);
        let items = f.painted().into_iter().filter_map(|item| match item {
            fq_gfx::Primitive::Quad { rect, fill, .. } if rect.w == 1.0 => {
                Some([rect.x, fill.0[3]])
            }
            _ => None,
        });
        items.collect()
    }

    fn turn_on(f: &mut Fixture, id: WidgetId) {
        f.tree.get_mut::<Mover>(id).unwrap().on = true;
    }

    #[test]
    fn nothing_moves_unless_the_program_allows_it() {
        let (start, halfway) = (Instant::now(), Duration::from_millis(60));
        for motion in [Motion::Off, Motion::FadesOnly, Motion::Full] {
            let (mut f, id) = Fixture::with(Mover::default());
            f.tree.set_motion(motion);
            assert_eq!(movers(&mut f, start), [[0.0; 2]]);
            turn_on(&mut f, id);
            let [[x, opacity]] = movers(&mut f, start)[..] else {
                panic!("there is one");
            };
            assert_eq!(x == 1.0, motion != Motion::Full);
            assert_eq!(opacity == 1.0, motion == Motion::Off);
            assert_eq!(f.tree.is_moving(start), motion != Motion::Off);
            let [[x, opacity]] = movers(&mut f, start + halfway)[..] else {
                panic!("there is one");
            };
            assert_eq!(x > 0.0 && x < 1.0, motion == Motion::Full);
            assert_eq!(opacity > 0.0 && opacity < 1.0, motion != Motion::Off);
            // Turning it off shows everything where it should be.
            f.tree.set_motion(Motion::Off);
            assert!(!f.tree.is_moving(start + halfway));
            assert_eq!(movers(&mut f, start + halfway), [[1.0; 2]]);
        }
    }

    #[test]
    fn movement_ends_with_or_without_more_frames() {
        let start = Instant::now();
        for frames in [0, 30] {
            let (mut f, id) = Fixture::with(Mover::default());
            f.tree.set_motion(Motion::Full);
            movers(&mut f, start);
            assert!(!f.tree.is_moving(start));
            turn_on(&mut f, id);
            movers(&mut f, start);
            for frame in 0..frames {
                let now = start + Duration::from_millis(8 * frame);
                assert_eq!(f.tree.is_moving(now), now < start + motion::SLIDE);
                movers(&mut f, now);
            }
            let nearly = start + motion::SLIDE - Duration::from_millis(1);
            assert!(f.tree.is_moving(nearly));
            assert!(!f.tree.is_moving(start + motion::SLIDE));
            assert_eq!(movers(&mut f, start + motion::SLIDE), [[1.0; 2]]);
        }
    }

    #[test]
    fn a_widget_that_is_removed_or_hidden_leaves_nothing_behind() {
        let start = Instant::now();
        let halfway = start + Duration::from_millis(60);
        for removed in [true, false] {
            let (mut f, panel) = Fixture::with(Panel::default());
            let id = f.add_to(panel, Mover::default());
            f.tree.set_motion(Motion::Full);
            movers(&mut f, start);
            turn_on(&mut f, id);
            movers(&mut f, start);
            assert_eq!(f.tree.movements.borrow().count(), 2);
            if removed {
                f.remove(id);
            } else {
                f.panel(panel).hidden.push(id);
                f.layout();
            }
            assert_eq!(movers(&mut f, halfway), [] as [[f32; 2]; 0]);
            assert_eq!(f.tree.movements.borrow().count(), 0);
            assert!(!f.tree.is_moving(halfway));
            if !removed {
                // It has just appeared, so it does not carry on where it stopped.
                f.panel(panel).hidden.clear();
                f.layout();
                assert_eq!(movers(&mut f, halfway), [[1.0; 2]]);
            }
        }
    }
}
