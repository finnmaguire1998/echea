//! The sixteen pads of a drum rack, and what stands around them on the Sound tab.
//!
//! These widgets only say what someone asked for. The studio does it.

use fq_devices::{drum_kit::PLACES, one_drum::DRUMS};
use fq_gfx::{Rect, Scene, TextLayout};
use fq_model::KitDials;
use fq_ui::{
    accesskit,
    button::Button,
    dial::{Dial, DialRange},
    look,
    menu::{MenuButton, MenuItem},
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    control::shown,
    label::Label,
    rack::BANK,
    song_area::draw_text,
    tool::{Face, Tool},
    track_list::shorten,
};

/// Pads in a line, and lines of them.
pub const ACROSS: usize = 4;
const SIDE: f32 = 6.0;
const GAP: f32 = 4.0;
/// The line above the pads, and the one below.
const TOP: f32 = 28.0;
const BOTTOM: f32 = 22.0;
/// The line of dials for the whole kit, below the top one.
const KIT: f32 = 42.0;
/// How far a press moves before it drags the pad.
const DRAG: f32 = 6.0;
/// The arrow buttons below the pads.
const ARROW: f32 = 24.0;
const ALL: &str = "All drums";
const WHOLE_KIT: &str = "Whole kit";
/// The dials of the whole kit: how wide each is.
const KIT_DIAL: f32 = 44.0;

/// What the menu of an empty pad has after the drums.
const SOUND_FILE: &str = "Sound file…";
const PASTE: &str = "Paste";

/// What can go on an empty pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// The one at this place in [`DRUMS`].
    Drum(usize),
    SoundFile,
    /// The pad that was copied.
    Paste,
}

/// The rows of the menu of an empty pad. The names of the two groups choose nothing.
fn fills() -> impl Iterator<Item = (MenuItem, Option<Fill>)> {
    let drums = |from: usize, to: usize| {
        (from..to).map(|i| (MenuItem::new(DRUMS[i].name), Some(Fill::Drum(i))))
    };
    let group = |name: &str| MenuItem::new(name).disabled();
    let (kit, all) = (PLACES.len(), DRUMS.len());
    std::iter::once((group("Main drums"), None))
        .chain(drums(0, kit))
        .chain([(group("Cymbals and percussion").line_above(), None)])
        .chain(drums(kit, all))
        .chain([(
            MenuItem::new(SOUND_FILE).line_above(),
            Some(Fill::SoundFile),
        )])
}

/// What this row of the menu of an empty pad puts there.
pub fn fill_at(row: usize) -> Option<Fill> {
    // "Paste" follows the others, when there is something to paste.
    if row == fills().count() {
        return Some(Fill::Paste);
    }
    fills().nth(row)?.1
}

/// The keys that play the pads, from the bottom left, to the right and up.
pub const LETTERS: [&str; BANK as usize] = [
    "Z", "X", "C", "V", "A", "S", "D", "F", "Q", "W", "E", "R", "1", "2", "3", "4",
];

/// What the menu of a pad with a sound has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Rename,
    /// Choose a sound file for it.
    Replace,
    /// Keep a copy of it, to paste somewhere.
    Copy,
    /// Give it the sound of the copy.
    Paste,
    Color,
    Mute,
    Solo,
    /// Give it, and its notes, a new track.
    MoveOut,
    /// The same, but it stays here too, muted.
    CopyOut,
    Remove,
    /// For a piece of a sliced loop: carry on past its own end, or stop there.
    PlayOn,
}

impl Choice {
    pub const ALL: [Self; 11] = [
        Self::Rename,
        Self::Replace,
        Self::Copy,
        Self::Paste,
        Self::Color,
        Self::Mute,
        Self::Solo,
        Self::MoveOut,
        Self::CopyOut,
        Self::Remove,
        Self::PlayOn,
    ];
}

/// A way a pad moves from the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

impl Way {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    /// How many pads to the right and up that is.
    pub fn steps(self) -> (isize, isize) {
        match self {
            Self::Left => (-1, 0),
            Self::Right => (1, 0),
            Self::Up => (0, 1),
            Self::Down => (0, -1),
        }
    }
}

/// The place this far to the right and up from another, if there is a pad there.
pub fn place_beside(place: usize, (right, up): (isize, isize)) -> Option<usize> {
    let column = (place % ACROSS).checked_add_signed(right)?;
    let line = (place / ACROSS).checked_add_signed(up)?;
    (column < ACROSS && line < ACROSS).then_some(line * ACROSS + column)
}

/// What someone asked of a pad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    /// It was pressed, so it plays and its controls show. With `true`, Shift or Command
    /// was held, so it joins the pads that are chosen, or leaves them.
    Press(bool),
    /// Plays it.
    Play,
    /// It is being dragged, to this point measured from its own top left corner. With
    /// `true`, Option was held as it was pressed, so a copy of it goes there.
    Drag([f32; 2], bool),
    /// It was let go there, or put back if it is `None`.
    Drop(Option<[f32; 2]>, bool),
    /// The keyboard goes to the pad this way.
    Step(Way),
    /// The pad goes that way, and swaps with one that is there.
    Move(Way),
}

/// What a pad shows. An empty one has no name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PadFace {
    pub name: Option<String>,
    pub color: u8,
    pub muted: bool,
    pub solo: bool,
    pub chosen: bool,
    /// It is one of several that are chosen.
    pub several: bool,
    /// A pad has been copied.
    pub can_paste: bool,
    pub cut: bool,
    /// The song has no room for another track.
    pub no_room: bool,
    /// For a piece of a sliced loop, whether it plays on past its own end. `None` for
    /// anything else, whose menu does not ask.
    pub plays_on: Option<bool>,
}

/// One of the sixteen.
pub struct DrumPad {
    /// Its place from the bottom left.
    place: usize,
    face: PadFace,
    lit: bool,
    menu: MenuButton,
    /// Where a press began, and whether it has become a drag.
    pressed: Option<([f32; 2], bool)>,
    /// See [`take_holds`](Self::take_holds).
    holds: Vec<bool>,
    /// Shift or Command was held at that press.
    joins: bool,
    /// Option was held at that press.
    copies: bool,
    asked: Option<Asked>,
    shaped: Option<(Option<TextLayout>, f32)>,
    letter: Option<TextLayout>,
}

fn menu_items(face: &PadFace) -> Vec<MenuItem> {
    if face.name.is_none() {
        let paste = face.can_paste.then(|| MenuItem::new(PASTE).line_above());
        return fills().map(|(item, _)| item).chain(paste).collect();
    }
    Choice::ALL
        .iter()
        // The last is only for a piece of a loop, so that the others keep their places.
        .filter(|choice| **choice != Choice::PlayOn || face.plays_on.is_some())
        .map(|choice| {
            let item = MenuItem::new(match choice {
                Choice::Rename => "Rename",
                Choice::Replace => "Replace",
                Choice::Copy => "Copy",
                Choice::Paste => PASTE,
                Choice::Color => "Change colour",
                Choice::Mute if face.muted => "Unmute",
                Choice::Mute => "Mute",
                Choice::Solo if face.solo => "Stop soloing",
                Choice::Solo => "Solo",
                Choice::MoveOut => "Move to its own track",
                Choice::CopyOut => "Copy to its own track",
                Choice::Remove => "Remove",
                Choice::PlayOn => "Play on past its end",
            });
            let item = match choice {
                Choice::PlayOn => item.ticked(face.plays_on == Some(true)).line_above(),
                _ => item,
            };
            // Why they are faint stands where a shortcut would.
            match choice {
                // These are for one pad.
                Choice::Rename | Choice::Replace | Choice::MoveOut | Choice::CopyOut
                    if face.several =>
                {
                    item.disabled()
                }
                Choice::MoveOut | Choice::CopyOut if face.no_room => {
                    item.shortcut("16 tracks").disabled()
                }
                Choice::Paste if !face.can_paste => item.disabled(),
                _ => item,
            }
        })
        .collect()
}

impl DrumPad {
    fn new(place: usize) -> Self {
        let face = PadFace::default();
        let menu = MenuButton::new("Choose a sound", menu_items(&face));
        Self {
            place,
            face,
            lit: false,
            menu,
            pressed: None,
            holds: Vec::new(),
            joins: false,
            copies: false,
            asked: None,
            shaped: None,
            letter: None,
        }
    }

    #[cfg(test)]
    pub fn face(&self) -> &PadFace {
        &self.face
    }

    /// What its menu has.
    #[cfg(test)]
    pub fn listed(&self) -> &[MenuItem] {
        self.menu.items()
    }

    /// How many items its menu has.
    #[cfg(test)]
    pub fn items(&self) -> usize {
        self.menu.items().len()
    }

    #[cfg(test)]
    pub fn is_lit(&self) -> bool {
        self.lit
    }

    /// Returns whether anything changed.
    pub fn show(&mut self, face: PadFace) -> bool {
        if face == self.face {
            return false;
        }
        let items = menu_items(&face);
        if items != self.menu.items() {
            self.menu.set_items(items);
        }
        if face.name != self.face.name {
            self.shaped = None;
        }
        self.face = face;
        true
    }

    /// Returns whether that changed.
    pub fn light(&mut self, lit: bool) -> bool {
        std::mem::replace(&mut self.lit, lit) != lit
    }

    /// When the pointer went down on the pad and came up, since the last call.
    pub fn take_holds(&mut self) -> Vec<bool> {
        std::mem::take(&mut self.holds)
    }

    pub fn take_asked(&mut self) -> Option<Asked> {
        self.asked.take()
    }

    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked = Some(asked);
        ctx.emit(Action::Pressed);
    }

    /// Opens the menu from the keyboard or another button of the mouse.
    fn open_menu(&mut self, ctx: &mut EventCtx) {
        ctx.request_focus();
        let enter = Event::KeyDown {
            key: Key::Enter,
            modifiers: Modifiers::default(),
            repeat: false,
        };
        let _ = self.menu.event(ctx, &enter);
    }
}

impl Widget for DrumPad {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        // This opens the menu's box, and shapes its items.
        self.menu.layout(ctx, max);
        ctx.accept_focus();
        if self.letter.is_none() {
            self.letter = Some(ctx.text.layout(LETTERS[self.place], look::TINY_TEXT, None));
        }
        if self
            .shaped
            .as_ref()
            .is_none_or(|(_, width)| *width != max.w)
        {
            let name = self.face.name.as_deref();
            let name = name.map(|name| shorten(name, look::TINY_TEXT, max.w - 8.0, ctx.text).1);
            self.shaped = Some((name, max.w));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        // While the menu is open, it has everything.
        if self.menu.is_open() {
            return self.menu.event(ctx, event);
        }
        let filled = self.face.name.is_some();
        match *event {
            Event::PointerDown {
                point, modifiers, ..
            } => {
                ctx.request_focus();
                self.joins = modifiers.shift || modifiers.command;
                self.copies = modifiers.word;
                self.pressed = Some((point, false));
                if filled {
                    self.holds.push(true);
                }
                Handled::Yes
            }
            Event::PointerMove { point } => {
                let Some((start, dragging)) = self.pressed else {
                    return Handled::No;
                };
                let far = (point[0] - start[0]).hypot(point[1] - start[1]) > DRAG;
                if filled && (dragging || far) {
                    self.pressed = Some((start, true));
                    self.ask(Asked::Drag(point, self.copies), ctx);
                }
                Handled::Yes
            }
            Event::PointerUp { point } => {
                if self.pressed.is_some() && filled {
                    self.holds.push(false);
                }
                match self.pressed.take() {
                    Some((_, true)) => self.ask(Asked::Drop(Some(point), self.copies), ctx),
                    Some(_) if ctx.contains(point) => {
                        if filled {
                            self.ask(Asked::Press(self.joins), ctx);
                        } else {
                            self.open_menu(ctx);
                        }
                    }
                    _ => {}
                }
                Handled::Yes
            }
            Event::PointerCancel => {
                if self.pressed.is_some() && filled {
                    self.holds.push(false);
                }
                if let Some((_, true)) = self.pressed.take() {
                    self.ask(Asked::Drop(None, false), ctx);
                }
                Handled::Yes
            }
            Event::SecondaryDown { .. } => {
                self.open_menu(ctx);
                Handled::Yes
            }
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat: false,
            } if filled && (modifiers.shift || modifiers.command) => {
                self.ask(Asked::Press(true), ctx);
                Handled::Yes
            }
            // Where Option is Control, it counts as Command too.
            Event::KeyDown {
                key,
                modifiers,
                repeat,
            } if !modifiers.command || modifiers.word => {
                let way = match key {
                    Key::Left => Some(Way::Left),
                    Key::Right => Some(Way::Right),
                    Key::Up => Some(Way::Up),
                    Key::Down => Some(Way::Down),
                    _ => None,
                };
                if let Some(way) = way {
                    let asked = if modifiers.word {
                        Asked::Move(way)
                    } else {
                        Asked::Step(way)
                    };
                    self.ask(asked, ctx);
                    return Handled::Yes;
                }
                match key {
                    Key::Space if filled && !repeat => self.ask(Asked::Play, ctx),
                    Key::Enter if filled && !repeat => self.ask(Asked::Press(false), ctx),
                    Key::Space | Key::Enter if !filled && !repeat => self.open_menu(ctx),
                    Key::Space | Key::Enter => {}
                    _ => return Handled::No,
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let face = &self.face;
        let (back, words) = match &face.name {
            _ if self.lit => (theme.accent(), theme.on_accent()),
            None => (theme.control(), theme.faint_text()),
            Some(_) if face.chosen => (theme.track(face.color), theme.panel()),
            Some(_) => (theme.clip(face.color), theme.text()),
        };
        // Muted pads are faint.
        let back = if face.muted {
            back.mix(theme.panel(), 0.6)
        } else {
            back
        };
        let back = if ctx.hovered() {
            back.mix(theme.text(), 0.08)
        } else {
            back
        };
        if face.chosen && face.several {
            // A line around each of several, besides its brighter colour.
            scene.fill(area, look::RADIUS, theme.text());
            let inner = Rect::new(area.x + 2.0, area.y + 2.0, area.w - 4.0, area.h - 4.0);
            scene.fill(inner, look::RADIUS - 2.0, back);
        } else {
            scene.fill(area, look::RADIUS, back);
        }
        if let Some(letter) = &self.letter {
            let at = Rect::new(area.x + 4.0, area.y + 3.0, area.w, letter.height());
            draw_text(scene, letter, at, words);
        }
        // Marks: soloed, and cut off by another pad.
        let mut x = area.x + area.w - 8.0;
        for (mark, color) in [(face.solo, theme.accent()), (face.cut, words)] {
            if mark {
                scene.fill(Rect::new(x, area.y + 4.0, 4.0, 4.0), 2.0, color);
                x -= 6.0;
            }
        }
        if let Some((Some(name), _)) = &self.shaped {
            let line = Rect::new(
                area.x + 4.0,
                area.y + area.h - name.height() - 4.0,
                area.w - 8.0,
                name.height(),
            );
            draw_text(scene, name, line, words);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        self.menu.paint_popup(ctx, scene);
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.menu.is_open() {
            self.menu.pointer_shape(at)
        } else if self.pressed.is_some_and(|(_, dragging)| dragging) {
            PointerShape::Grabbing
        } else {
            PointerShape::Hand
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        let name = self.face.name.clone();
        Button::new(name.unwrap_or_else(|| "Empty pad".into())).access(node);
    }
}

/// The dials of the whole kit, in the order of [`PadBoard::kit`].
fn kit_dials() -> [Dial; 3] {
    let range = |min: f32, max: f32, default: f32, exponential| DialRange {
        min: min.into(),
        max: max.into(),
        default: default.into(),
        exponential,
        whole: false,
    };
    let (pitch, short, long) = (KitDials::MOST_PITCH, KitDials::SHORTEST, KitDials::LONGEST);
    [
        Dial::new(
            "Pitch",
            range(-pitch, pitch, 0.0, false),
            |v| shown(v, "semitones", true),
            0.0,
        )
        .about("Plays every pad of the kit higher or lower."),
        Dial::new(
            "Length",
            range(short, long, 1.0, true),
            |v| format!("×{v:.2}"),
            1.0,
        )
        .about("Makes every pad of the kit shorter or longer."),
        Dial::new(
            "Punch",
            range(-1.0, 1.0, 0.0, false),
            |v| shown(v * 100.0, "%", true),
            0.0,
        )
        .about("Makes the start of every drum softer or sharper."),
    ]
    .map(Dial::tiny)
}

/// The widgets around the pads.
#[derive(Clone, Copy)]
pub struct PadBoard {
    pub all: WidgetId,
    pub add: WidgetId,
    pub kit_title: WidgetId,
    /// Pitch, Length and Punch of the whole kit.
    pub kit: [WidgetId; 3],
    /// From the bottom left, to the right and up.
    pub pads: [WidgetId; BANK as usize],
    pub before: WidgetId,
    pub after: WidgetId,
    pub range: WidgetId,
    /// Holds all of these.
    pub holder: WidgetId,
}

/// The widget that holds them.
struct Board(PadBoard);

impl PadBoard {
    /// Adds the board below `parent`, and returns it with the widget that holds it.
    pub fn new(tree: &mut Tree, parent: WidgetId, add: Vec<MenuItem>) -> (WidgetId, Self) {
        // The ids come after the board's own, so it is filled in afterwards.
        let holder = tree.add(parent, Board(Self::empty(parent)));
        let all = tree.add(holder, Tool::new(Face::Word, ALL));
        let add = tree.add(holder, MenuButton::new("+ Effect", add));
        let kit_title = tree.add(holder, Label::new(WHOLE_KIT));
        let kit = kit_dials().map(|dial| tree.add(holder, dial));
        // The top line of pads comes first in the order for Tab.
        let mut pads = [holder; BANK as usize];
        let order = (0..ACROSS)
            .rev()
            .flat_map(|line| (0..ACROSS).map(move |i| line * ACROSS + i));
        for place in order {
            pads[place] = tree.add(holder, DrumPad::new(place));
        }
        let before = tree.add(holder, Tool::new(Face::Before, "The sixteen notes below"));
        let range = tree.add(holder, Label::new(""));
        let after = tree.add(holder, Tool::new(Face::After, "The sixteen notes above"));
        let board = Self {
            all,
            add,
            kit_title,
            kit,
            pads,
            before,
            after,
            range,
            holder,
        };
        tree.get_mut::<Board>(holder)
            .expect("this widget is the board")
            .0 = board;
        (holder, board)
    }

    fn empty(id: WidgetId) -> Self {
        Self {
            all: id,
            add: id,
            kit_title: id,
            kit: [id; 3],
            pads: [id; BANK as usize],
            before: id,
            after: id,
            range: id,
            holder: id,
        }
    }

    /// The line above the pads.
    pub fn top(&self, tree: &Tree) -> Rect {
        let area = tree.rect(self.holder);
        Rect { h: TOP, ..area }
    }

    /// The notes of the sixteen that show, as words, and whether there are more on each side.
    pub fn show_range(&self, tree: &mut Tree, bank: u8) -> bool {
        let name = |note| crate::piano_roll::name(note);
        let last = bank.saturating_add(BANK - 1).min(127);
        let text = format!("{} to {}", name(bank), name(last));
        let label = tree.get_mut::<Label>(self.range);
        label.expect("this widget is a label").set(&text)
    }
}

impl Widget for Board {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let PadBoard {
            all,
            add,
            kit_title,
            kit,
            pads,
            before,
            after,
            range,
            holder: _,
        } = self.0;
        let line = Size::new(max.w, look::CONTROL_HEIGHT);
        let size = ctx.layout_child(all, line);
        ctx.place_child(all, SIDE, (TOP - size.h) / 2.0);
        let room = Size::new(max.w - 2.0 * SIDE - size.w, look::CONTROL_HEIGHT);
        let add_size = ctx.layout_child(add, room);
        ctx.place_child(add, max.w - SIDE - add_size.w, (TOP - add_size.h) / 2.0);
        let wide = (max.w - 2.0 * SIDE - GAP * (ACROSS - 1) as f32) / ACROSS as f32;
        // Against the right edge, as "+ Effect" above them is.
        let first = max.w - SIDE - KIT_DIAL * kit.len() as f32;
        let room = Size::new((first - SIDE).max(0.0), KIT);
        let title = ctx.layout_child(kit_title, room);
        ctx.place_child(kit_title, SIDE, TOP + (KIT - title.h) / 2.0);
        for (i, id) in kit.into_iter().enumerate() {
            let size = ctx.layout_child(id, Size::new(KIT_DIAL, KIT));
            ctx.place_child(id, first + KIT_DIAL * i as f32, TOP + (KIT - size.h) / 2.0);
        }
        let above = TOP + KIT;
        let high = (max.h - above - BOTTOM - GAP * (ACROSS - 1) as f32) / ACROSS as f32;
        for (place, id) in pads.into_iter().enumerate() {
            let (column, up) = (place % ACROSS, place / ACROSS);
            let x = SIDE + column as f32 * (wide + GAP);
            let y = above + (ACROSS - 1 - up) as f32 * (high + GAP);
            ctx.layout_child(id, Size::new(wide.max(0.0), high.max(0.0)));
            ctx.place_child(id, x, y);
        }
        let y = max.h - BOTTOM;
        let arrow = Size::new(ARROW, BOTTOM);
        for (id, x) in [(before, SIDE), (after, max.w - SIDE - ARROW)] {
            ctx.layout_child(id, arrow);
            ctx.place_child(id, x, y);
        }
        // Kept clear of the arrows, which it would otherwise cover.
        let room = max.w - 2.0 * (SIDE + ARROW);
        let size = ctx.layout_child(range, Size::new(room.max(0.0), BOTTOM));
        ctx.place_child(range, (max.w - size.w) / 2.0, y + (BOTTOM - size.h) / 2.0);
        max
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}
