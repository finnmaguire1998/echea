//! The cards of the synth: the core, which is always there, and one for each of its panels.

use std::array;

use fq_devices::{controls::*, synth};
use fq_engine::device::ParameterId;
use fq_gfx::{Rect, Scene};
use fq_model::{Command, Sound};
use fq_ui::{
    accesskit,
    graph::{self, Graph},
    icon::Icon,
    look,
    menu::{MenuButton, MenuItem},
    tabs::Tabs,
    tree::{Action, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use crate::{
    card::{self, Body, Card, Header, Name, SIDE, Switch},
    control::{CELL, Cell, Control, drop_in, shown as with_unit, small_slider},
    effect_row::Request,
    filter_panel::{Curve, NAMED, Parts, dim_types, draw_curve, mark_type, type_row},
    label::Label,
    pictures::Picture,
    sound_panel::Shown,
    synth_panels::{
        self, NOTE_SHAPES, Panel, State, WAVE_CONTROLS, WAVE_NAMES, Waves, parameter, value,
    },
    usual_names::also_called,
    wave_button::{WaveButton, WaveChoice},
    wave_now::WaveNow,
};

/// The four waves, on a field of 26 by 16.
const SINE: Curve = &[
    [1.0, 8.0],
    [3.0, 4.6],
    [5.0, 2.6],
    [7.0, 2.0],
    [9.0, 2.6],
    [11.0, 4.6],
    [15.0, 11.4],
    [17.0, 13.4],
    [19.0, 14.0],
    [21.0, 13.4],
    [23.0, 11.4],
    [25.0, 8.0],
];
const TRIANGLE: Curve = &[[1.0, 8.0], [7.0, 2.0], [19.0, 14.0], [25.0, 8.0]];
const FALLING: Curve = &[[2.0, 14.0], [2.0, 2.0], [24.0, 14.0], [24.0, 2.0]];
const SQUARE: Curve = &[
    [2.0, 14.0],
    [2.0, 2.0],
    [13.0, 2.0],
    [13.0, 14.0],
    [24.0, 14.0],
];
const WAVES: [(&str, Curve); 4] = [
    ("Sine", SINE),
    ("Triangle", TRIANGLE),
    ("Saw", FALLING),
    ("Square", SQUARE),
];
/// The sweeps of the filter, and what each does.
const SWEEPS: [(&str, Curve, &str); 4] = [
    ("Sine", SINE, "smooth, up and down"),
    ("Triangle", TRIANGLE, "even, up and down"),
    ("Falling", FALLING, "jumps up, then falls"),
    ("Square", SQUARE, "jumps between two places"),
];
/// In the order of [`NOTE_SHAPES`].
const NOTE_CURVES: [Curve; 5] = [
    &[[2.0, 14.0], [24.0, 14.0]],
    &[
        [2.0, 14.0],
        [3.0, 2.0],
        [6.0, 7.0],
        [10.0, 11.0],
        [16.0, 13.4],
        [24.0, 14.0],
    ],
    &[
        [2.0, 14.0],
        [3.0, 2.0],
        [6.0, 7.0],
        [19.0, 7.0],
        [22.0, 14.0],
    ],
    &[
        [2.0, 14.0],
        [8.0, 11.5],
        [13.0, 6.0],
        [16.0, 2.0],
        [20.0, 3.0],
        [24.0, 14.0],
    ],
    &[
        [2.0, 2.0],
        [4.0, 14.0],
        [8.0, 9.0],
        [14.0, 4.5],
        [24.0, 2.0],
    ],
];

const TABS: [&str; 3] = ["Shape", "Each note", "Movement"];

/// The width of each part of the core, and of a wave and the notes in a low card.
const COLUMN: f32 = 216.0;
/// The width of a wave beside two and three others, so that all of them fit a window.
const NARROW_WAVE: [f32; 2] = [166.0, 154.0];
const LOW_WAVE: f32 = 154.0;
const LOW_NOTE: f32 = 232.0;
/// The width of what pressing a key harder does, and how far down its list and its amount are.
/// It is as high as a dial.
const PRESSED: f32 = 100.0;
const PRESSED_LIST: f32 = 24.0;
const PRESSED_AMOUNT: f32 = 54.0;
/// The widths of Softness, Length, Touch, Level and Bend range in one line of a low card, which
/// has no room to make them equal, and of the last two beside what pressing harder does.
const LOW_DIALS: [f32; 5] = [47.0, 40.0, 41.0, 45.0, 59.0];
const LAST_DIALS: [f32; 2] = [50.0, 62.0];
/// On each side of the lines between the parts, and how thick those are.
const BESIDE: [f32; 2] = [16.0, 12.0];
const LINE: f32 = 1.0;
const TITLE: f32 = 20.0;
const GAP: f32 = 8.0;
const SWITCH: f32 = 20.0;
const MENU: f32 = 24.0;
/// The field of a [`Curve`], and the room that it takes before the name of a shape.
const CURVE: [f32; 2] = [26.0, 16.0];
const SHAPE: f32 = 28.0;
/// The lowest picture of each note that is still worth two lines of dials below it.
const LEAST_PICTURE: f32 = 56.0 + graph::WORDS;
/// From this height, each part has its picture above everything else.
const TALL: f32 = TITLE + GAP + LEAST_PICTURE + 2.0 * (GAP + CELL);
/// The level of a wave in a low card, beside the list of its shapes.
const LOW_LEVEL: f32 = 58.0;

/// On the panels that cannot be for one wave.
const USES_BOTH: &str = "Uses both waves together";

/// How the parts of the core are laid out.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// Two waves, each with its picture above everything else.
    Wide,
    /// More waves, each with a list of shapes in place of the buttons.
    Narrow,
    /// Without the pictures of the waves.
    Low,
}

impl Form {
    fn new(waves: Waves, inside: f32) -> Self {
        if inside < TALL {
            Self::Low
        } else if waves[2..].contains(&true) {
            Self::Narrow
        } else {
            Self::Wide
        }
    }

    /// The width of each wave, and the room on each side of the lines.
    fn widths(self, waves: Waves) -> [f32; 2] {
        match self {
            Self::Wide => [COLUMN, BESIDE[0]],
            Self::Narrow => {
                let is_full = waves.iter().all(|there| *there);
                [NARROW_WAVE[usize::from(is_full)], BESIDE[1]]
            }
            Self::Low => [LOW_WAVE, BESIDE[1]],
        }
    }
}

/// Where a wave starts and ends in a card this high with these waves.
pub fn place_of(wave: usize, waves: Waves, height: f32) -> [f32; 2] {
    let [width, beside] = Form::new(waves, card::inside(height)).widths(waves);
    let before = waves[..wave].iter().filter(|there| **there).count();
    let start = SIDE + before as f32 * (width + 2.0 * beside + LINE);
    [start, start + width]
}

/// The widgets of one wave.
#[derive(Clone)]
pub struct Wave {
    pub title: WidgetId,
    /// Turns it off and on. Wave 1 does not have it.
    pub switch: Option<WidgetId>,
    /// Turns it off or takes it away. Only those that were added have it.
    pub menu: Option<WidgetId>,
    pub picture: WidgetId,
    /// The four shapes as buttons, and as a list where those have no room.
    pub row: WidgetId,
    pub types: Vec<WidgetId>,
    pub list: WidgetId,
    /// A small picture of the shape, before the list.
    pub shape: WidgetId,
    /// Tuning, Fine tuning and Level.
    pub dials: [WidgetId; 3],
}

/// The widgets of the card that is always there.
#[derive(Clone)]
pub struct Core {
    pub waves: [Wave; MOST_WAVES],
    /// Which waves the sound has.
    pub there: Waves,
    pub title: WidgetId,
    pub picture: WidgetId,
    /// Softness, Length, Touch, Level and Bend range.
    pub dials: [WidgetId; 5],
    /// What pressing a key harder changes: its name, its list and how much.
    pub pressure: [WidgetId; 3],
}

/// A small picture of a wave's shape.
struct ShapePicture {
    shape: usize,
    faint: bool,
}

impl ShapePicture {
    /// Returns whether anything changed.
    fn show(&mut self, shape: usize, faint: bool) -> bool {
        let before = (self.shape, self.faint);
        (self.shape, self.faint) = (shape, faint);
        before != (shape, faint)
    }
}

impl Widget for ShapePicture {
    fn layout(&mut self, _: &mut LayoutCtx, _: Size) -> Size {
        Size::new(CURVE[0], CURVE[1])
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, area) = (ctx.theme(), ctx.rect());
        let color = if self.faint {
            theme.faint_text()
        } else {
            theme.text()
        };
        draw_curve(scene, WAVES[self.shape].1, [area.x, area.y], color);
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// Puts something in the middle of this much width.
fn centre(ctx: &mut LayoutCtx, id: WidgetId, max: Size, x: f32, y: f32) {
    let size = ctx.layout_child(id, max);
    ctx.place_child(id, x + (max.w - size.w) / 2.0, y);
}

/// Puts dials of these widths side by side.
fn lay_narrow<const N: usize>(
    ctx: &mut LayoutCtx,
    dials: [WidgetId; N],
    widths: [f32; N],
    [mut x, y]: [f32; 2],
) {
    for (id, width) in dials.into_iter().zip(widths) {
        centre(ctx, id, Size::new(width, CELL), x, y);
        x += width;
    }
}

/// Puts dials side by side, with equal room around each.
fn lay_dials(ctx: &mut LayoutCtx, dials: &[WidgetId], [x, y, width]: [f32; 3]) {
    let each = width / dials.len() as f32;
    for (i, id) in dials.iter().enumerate() {
        centre(ctx, *id, Size::new(each, CELL), x + i as f32 * each, y);
    }
}

impl Wave {
    fn new(tree: &mut Tree, card: WidgetId, place: usize, shown: &mut Shown) -> Self {
        let name = WAVE_NAMES[place];
        let title = tree.add(card, Label::value(name));
        let switch = (place > 0).then(|| tree.add(card, Switch::new(true)));
        let menu = (place > 1).then(|| tree.add(card, more_menu()));
        let picture = shown.add_picture(tree, card, Picture::Wave(place));
        set_wave(tree, picture, place);
        let ids = WAVE_CONTROLS[place];
        let (row, types) = type_row(tree, card, &WAVES, None);
        let items = WAVES.map(|(name, _)| MenuItem::new(name));
        let shape = parameter(ids[0]);
        let about = shape.help.clone().unwrap_or_default();
        let list = MenuButton::choice(name, items.into(), Some(0)).about(about);
        let also = also_called(synth::ID, ids[0]).unwrap_or_default();
        let list = list.also(also);
        let list = tree.add(card, list);
        let faint = false;
        let small = tree.add(card, ShapePicture { shape: 0, faint });
        shown.controls.push(Control::new(list, shape));
        let dials = [ids[1], ids[2], ids[3]].map(|id| {
            let parameter = parameter(id);
            let (cell, control) = Cell::named(tree, card, synth::ID, parameter, &parameter.name);
            shown.controls.push(control);
            cell.id()
        });
        Self {
            title,
            switch,
            menu,
            picture,
            row,
            types,
            list,
            shape: small,
            dials,
        }
    }

    fn lay_out(
        &self,
        ctx: &mut LayoutCtx,
        form: Form,
        [x, top]: [f32; 2],
        [width, inside]: [f32; 2],
    ) {
        let is_low = form == Form::Low;
        // A low card has the level beside the name.
        let end = if is_low { width / 2.0 } else { width };
        let end = if is_low && self.menu.is_some() {
            width - LOW_LEVEL
        } else {
            end
        };
        let menu = self.menu.map_or(0.0, |_| MENU);
        let room = end - menu - self.switch.map_or(0.0, |_| SWITCH);
        drop_in(ctx, self.title, Size::new(room, TITLE), x, top);
        if let Some(switch) = self.switch {
            let size = Size::new(SWITCH, TITLE);
            drop_in(ctx, switch, size, x + room, top);
        }
        if let Some(id) = self.menu {
            drop_in(ctx, id, Size::new(MENU, TITLE), x + end - MENU, top);
        }
        let [tuning, fine, level] = self.dials;
        let last = top + inside - CELL;
        match form {
            Form::Low => {
                // Two lines of two. The first is for the name and the shape.
                // The longest name has to fit.
                let level_at = width - LOW_LEVEL;
                let list = Size::new(level_at + GAP, TITLE + GAP);
                drop_in(ctx, self.list, list, x - GAP, top + TITLE + GAP);
                centre(ctx, level, Size::new(LOW_LEVEL, CELL), x + level_at, top);
                lay_dials(ctx, &[tuning, fine], [x, last, width]);
            }
            Form::Narrow => {
                let level_at = last - GAP - CELL;
                let list = level_at - GAP - look::CONTROL_HEIGHT;
                let picture = top + TITLE + GAP;
                let size = Size::new(width, list - GAP - picture);
                drop_in(ctx, self.picture, size, x, picture);
                let size = Size::new(CURVE[0], CURVE[1]);
                let down = (look::CONTROL_HEIGHT - CURVE[1]) / 2.0;
                drop_in(ctx, self.shape, size, x, list + down);
                let size = Size::new(width - SHAPE, look::CONTROL_HEIGHT);
                drop_in(ctx, self.list, size, x + SHAPE, list);
                lay_dials(ctx, &[level], [x, level_at, width]);
                lay_dials(ctx, &[tuning, fine], [x, last, width]);
            }
            Form::Wide => {
                let row = last - GAP - NAMED;
                let picture = top + TITLE + GAP;
                let size = Size::new(width, row - GAP - picture);
                drop_in(ctx, self.picture, size, x, picture);
                drop_in(ctx, self.row, Size::new(width, NAMED), x, row);
                lay_dials(ctx, &self.dials, [x, last, width]);
            }
        }
    }
}

impl Core {
    fn new(tree: &mut Tree, card: WidgetId, shown: &mut Shown) -> Self {
        let waves = array::from_fn(|place| Wave::new(tree, card, place, shown));
        let title = tree.add(card, Label::value("Each note"));
        let picture = shown.add_picture(tree, card, Picture::Note);
        let dials = [
            ("Softness", SOFTNESS),
            ("Length", LENGTH),
            ("Touch", TOUCH_VOLUME),
            ("Level", OUTPUT_LEVEL),
            ("Bend range", BEND_RANGE),
        ];
        let dials = dials.map(|(name, id)| {
            let (cell, control) = Cell::named(tree, card, synth::ID, parameter(id), name);
            shown.controls.push(control);
            cell.id()
        });
        let changes = parameter(PRESSURE_CHANGES);
        let (cell, control) = Cell::new(tree, card, synth::ID, changes);
        let Cell::Menu { name, id: list } = cell else {
            unreachable!("it is a choice");
        };
        shown.controls.push(control);
        let amount = parameter(PRESSURE_AMOUNT);
        let slider = tree.add(card, small_slider(amount));
        shown.controls.push(Control::new(slider, amount));
        let pressure = [name, list, slider];
        Self {
            waves,
            there: [true, true, false, false],
            title,
            picture,
            dials,
            pressure,
        }
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns the
    /// width of the card.
    pub fn lay_out(
        &self,
        ctx: &mut LayoutCtx,
        top: f32,
        inside: f32,
        lines: &mut Vec<Rect>,
    ) -> f32 {
        let form = Form::new(self.there, inside);
        let is_low = form == Form::Low;
        let [width, beside] = form.widths(self.there);
        let note = if is_low { LOW_NOTE } else { COLUMN };
        let mut x = SIDE;
        // One that is not laid out is hidden.
        let waves = self.waves.iter().zip(self.there);
        for (wave, _) in waves.filter(|(_, there)| *there) {
            wave.lay_out(ctx, form, [x, top], [width, inside]);
            x += width + beside;
            lines.push(Rect::new(x, top, LINE, inside));
            x += LINE + beside;
        }
        let last = top + inside - CELL;
        let [softness, length, touch, level, bend] = self.dials;
        let pressure_at = x + note - PRESSED;
        if is_low {
            // Its picture says what it is.
            let picture = Size::new(note - PRESSED - GAP, last - GAP - top);
            drop_in(ctx, self.picture, picture, x, top);
            self.lay_pressure(ctx, [pressure_at, top]);
            lay_narrow(ctx, self.dials, LOW_DIALS, [x, last]);
        } else {
            drop_in(ctx, self.title, Size::new(note, TITLE), x, top);
            let first = last - GAP - CELL;
            let picture = top + TITLE + GAP;
            let size = Size::new(note, first - GAP - picture);
            drop_in(ctx, self.picture, size, x, picture);
            lay_dials(ctx, &[softness, length, touch], [x, first, note]);
            lay_narrow(ctx, [level, bend], LAST_DIALS, [x, last]);
            self.lay_pressure(ctx, [pressure_at, last]);
        }
        x + note + SIDE
    }

    /// Puts what pressing harder does in place, with its name above and how much below.
    fn lay_pressure(&self, ctx: &mut LayoutCtx, [x, y]: [f32; 2]) {
        let [name, list, amount] = self.pressure;
        let natural = Size::new(f32::INFINITY, CELL);
        for (id, max, down) in [
            (name, natural, 0.0),
            (list, natural, PRESSED_LIST),
            (amount, Size::new(PRESSED - 2.0 * GAP, MENU), PRESSED_AMOUNT),
        ] {
            let size = ctx.layout_child(id, max);
            ctx.place_child(id, x + (PRESSED - size.w) / 2.0, y + down);
        }
    }
}

/// The card of a panel.
pub struct PanelCard {
    pub panel: Panel,
    pub card: WidgetId,
    pub switch: WidgetId,
    pub name: WidgetId,
    /// Which waves it is for, if it can be for some of them.
    pub waves: Option<WaveChoice>,
    pub menu: WidgetId,
}

/// Everything that only the synth has.
pub struct SynthCards {
    /// The card of the core.
    card: WidgetId,
    pub core: Core,
    /// The wave that it makes now, in the top line.
    pub wave: WidgetId,
    /// In the order of [`Panel::ALL`].
    pub panels: [PanelCard; 4],
    pub tabs: WidgetId,
    /// The pages of the Filter.
    pub pages: [Parts; 3],
    /// Which of them shows. It is not part of the song.
    pub page: usize,
}

const TURN_OFF: usize = 0;
const REMOVE: usize = 1;

fn panel_items(on: bool) -> Vec<MenuItem> {
    let switch = if on { "Turn off" } else { "Turn on" };
    vec![MenuItem::new(switch), MenuItem::new("Remove").line_above()]
}

/// The menu of a panel or a wave.
fn more_menu() -> MenuButton {
    let menu = MenuButton::new("Turn on or off, or remove", panel_items(true));
    menu.icon_only(Icon::More)
}

impl PanelCard {
    /// Adds the widgets of its top line.
    fn new(tree: &mut Tree, parent: WidgetId, panel: Panel) -> Self {
        let card = tree.add(parent, Card::default());
        let switch = tree.add(card, Switch::new(true));
        let name = tree.add(card, Name::new(panel.name()));
        let waves = panel.waves().map(|_| WaveChoice::add(tree, card));
        let menu = tree.add(card, more_menu());
        Self {
            panel,
            card,
            switch,
            name,
            waves,
            menu,
        }
    }

    fn fill(&self, tree: &mut Tree, body: Body) {
        let words = match self.waves {
            Some(waves) => waves.two.into(),
            None => vec![tree.add(self.card, Label::new(USES_BOTH))],
        };
        let card = tree.get_mut::<Card>(self.card);
        *card.expect("this widget is a card") = Card {
            header: Header {
                switch: Some(self.switch),
                name: Some(self.name),
                words,
                menu: Some(self.menu),
                ..Header::default()
            },
            body,
            ..Card::default()
        };
    }

    /// Makes its top line agree with whether it is on. Returns whether anything changed.
    fn show(&self, tree: &mut Tree, on: bool) -> bool {
        let name = tree.get_mut::<Name>(self.name);
        let name = name.expect("this widget is a name");
        let changed = name.show(self.panel.name(), on);
        if changed {
            let menu = tree.get_mut::<MenuButton>(self.menu);
            let menu = menu.expect("this widget is a menu");
            menu.set_items(panel_items(on));
        }
        changed | show_switch(tree, self.switch, on)
    }

    /// Makes its buttons for the waves agree with the sound. Without Wave 2 or more, there is
    /// nothing to choose, so they go. Returns whether anything changed.
    fn show_waves(&self, tree: &mut Tree, sound: &Sound, color: u8, faint: bool) -> bool {
        let Some(choice) = self.waves else {
            return false;
        };
        let chosen = synth_panels::chosen_waves(self.panel, sound);
        let there = synth_panels::waves_there(sound);
        let mut changed = false;
        let mut words = Vec::new();
        let (buttons, shows) = if synth_panels::has_more_waves(sound) {
            (&choice.more[..], true)
        } else {
            let wave_2 = synth_panels::wave_state(1, sound);
            (&choice.two[..], wave_2 == State::On)
        };
        for (place, id) in buttons.iter().enumerate().filter(|_| shows) {
            let wave = place.checked_sub(1);
            if wave.is_some_and(|wave| !there[wave]) {
                continue;
            }
            let is_chosen = match (wave, chosen) {
                (None, chosen) => chosen.is_none(),
                (Some(wave), Some(chosen)) => chosen[wave],
                (Some(_), None) => false,
            };
            let button = tree.get_mut::<WaveButton>(*id);
            let button = button.expect("this widget chooses waves");
            changed |= button.show(color, is_chosen, faint);
            words.push(*id);
        }
        let card = tree.get_mut::<Card>(self.card);
        let shown = &mut card.expect("this widget is a card").header.words;
        if *shown != words {
            *shown = words;
            changed = true;
        }
        changed
    }
}

fn show_switch(tree: &mut Tree, id: WidgetId, on: bool) -> bool {
    let switch = tree.get_mut::<Switch>(id);
    let switch = switch.expect("this widget is a switch");
    std::mem::replace(&mut switch.on, on) != on
}

/// Gives a picture the colour of a wave. Returns whether that is a change.
fn set_wave(tree: &mut Tree, id: WidgetId, wave: usize) -> bool {
    let graph = tree.get_mut::<Graph>(id);
    graph.expect("this widget is a picture").set_wave(wave)
}

fn dim_picture(tree: &mut Tree, id: WidgetId, faint: bool) -> bool {
    let graph = tree.get_mut::<Graph>(id);
    graph.expect("this widget is a picture").set_faint(faint)
}

impl SynthCards {
    /// Adds everything below the top line of the core, and the cards of the panels beside it.
    pub fn new(
        tree: &mut Tree,
        parent: WidgetId,
        core_card: WidgetId,
        shown: &mut Shown,
    ) -> (Self, Body) {
        let core = Core::new(tree, core_card, shown);
        let panels = Panel::ALL.map(|panel| PanelCard::new(tree, parent, panel));
        let [movement, filter, spread, slide] = &panels;
        for (panel, ids) in [
            (movement, [VIBRATO, LFO_SPEED, LFO_WAVE]),
            (spread, [THICKNESS, WIDTH, SPREAD]),
        ] {
            fill_with_dials(tree, panel, &ids, shown);
        }
        fill_with_dials(tree, slide, &[GLIDE, ALWAYS_GLIDE], shown);

        let card = filter.card;
        let tabs = tree.add(
            card,
            Tabs::new("What the filter does", &TABS).height(crate::filter_panel::TAB_ROW),
        );
        let notes = NOTE_SHAPES.iter().zip(NOTE_CURVES);
        let notes: Vec<_> = notes.map(|(shape, curve)| (shape.name, curve)).collect();
        let sweeps = SWEEPS.map(|(name, curve, _)| (name, curve));
        let pages = [
            (
                Picture::Kept,
                &[][..],
                &[("Cutoff", CUTOFF), ("Resonance", RESONANCE)][..],
            ),
            (
                Picture::NoteFilter,
                &notes,
                &[
                    ("Amount", SHAPE_AMOUNT),
                    ("Follow pitch", FOLLOW_PITCH),
                    ("Touch", TOUCH_BRIGHTNESS),
                ],
            ),
            (
                Picture::Sweep,
                &sweeps,
                &[("Amount", WOBBLE), ("Speed", SWEEP_SPEED)],
            ),
        ];
        let pages = pages.map(|(picture, choices, dials)| {
            let dials = dials.iter().map(|(name, id)| (*name, parameter(*id)));
            let dials: Vec<_> = dials.collect();
            Parts::page(tree, card, tabs, picture, choices, &dials, shown)
        });
        filter.fill(tree, Body::Panel(Box::new(pages[0].clone())));

        // The pictures need every control, and so does a ready-made sound. Those without a
        // dial or a list stand here for the card.
        for parameter in synth_panels::parameters() {
            if shown.parameter(parameter.id).is_none() {
                shown.controls.push(Control::new(core_card, parameter));
            }
        }
        let body = Body::Core(Box::new(core.clone()));
        let cards = Self {
            card: core_card,
            core,
            wave: tree.add(core_card, WaveNow::default()),
            panels,
            tabs,
            pages,
            page: 0,
        };
        (cards, body)
    }

    /// The page of the Filter that shows.
    pub fn filter_page(&self) -> &Parts {
        &self.pages[self.page]
    }

    /// The card of a panel.
    pub fn panel(&self, panel: Panel) -> &PanelCard {
        &self.panels[panel as usize]
    }

    /// Where the keyboard starts in a panel.
    pub fn first(&self, panel: Panel, shown: &Shown) -> Option<WidgetId> {
        let id = match panel {
            Panel::Movement => VIBRATO,
            Panel::Filter => return self.pages[self.page].first(),
            Panel::Spread => THICKNESS,
            Panel::Slide => GLIDE,
        };
        let mut controls = shown.controls.iter();
        let control = controls.find(|control| control.parameter.id == id);
        control.map(|control| control.id)
    }

    /// Makes everything that is not a dial, a list or a picture agree with the sound, of which
    /// `view` is the [view](synth_panels::view). `color` is the place of the track's colour.
    /// Returns whether anything changed.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        (sound, view): (&Sound, &Sound),
        color: u8,
        shown: &Shown,
    ) -> bool {
        let wave = tree.get_mut::<WaveNow>(self.wave);
        let mut changed = wave.expect("this widget is a wave").set_color(color);
        let there = synth_panels::waves_there(sound);
        if self.core.there != there {
            self.core.there = there;
            let card = tree.get_mut::<Card>(self.card);
            let card = card.expect("this widget is a card");
            card.body = Body::Core(Box::new(self.core.clone()));
            changed = true;
        }
        for place in 0..MOST_WAVES {
            changed |= self.show_wave(tree, place, sound, shown);
        }

        let states = Panel::ALL.map(|panel| synth_panels::state(panel, sound));
        for (panel, state) in self.panels.iter().zip(states) {
            changed |= panel.show(tree, state == State::On);
            changed |= panel.show_waves(tree, sound, color, state == State::Off);
        }
        let [movement, filter, spread, slide] = states.map(|state| state == State::Off);
        let apart = spread || !synth_panels::hears_pair(sound);
        let mut dim = |ids: &[ParameterId], faint| {
            let found = shown.controls.iter();
            for control in found.filter(|control| ids.contains(&control.parameter.id)) {
                changed |= control.set_faint(tree, faint);
            }
        };
        dim(&[VIBRATO, LFO_SPEED, LFO_WAVE], movement);
        dim(&[THICKNESS], spread);
        dim(&[WIDTH, SPREAD], apart);
        dim(&[GLIDE, ALWAYS_GLIDE], slide);
        let of_filter = [
            CUTOFF,
            RESONANCE,
            SHAPE_AMOUNT,
            FOLLOW_PITCH,
            TOUCH_BRIGHTNESS,
            WOBBLE,
            SWEEP_SPEED,
        ];
        dim(&of_filter, filter);
        let is_ignored = value(sound, PRESSURE_CHANGES) == PRESSURE_NOTHING;
        dim(&[PRESSURE_AMOUNT], is_ignored);
        let wave = synth_panels::only_wave(Panel::Filter, sound).unwrap_or(0);
        for page in &self.pages {
            changed |= set_wave(tree, page.picture, wave);
            changed |= dim_picture(tree, page.picture, filter);
            changed |= dim_types(tree, &page.types, filter);
        }
        changed | self.show_pages(tree, view)
    }

    /// Makes a wave agree with the sound, apart from its dials, its list and its picture.
    fn show_wave(&self, tree: &mut Tree, place: usize, sound: &Sound, shown: &Shown) -> bool {
        let wave = &self.core.waves[place];
        let shape = value(sound, WAVE_CONTROLS[place][0]) as usize;
        let is_off = synth_panels::wave_state(place, sound) == State::Off;
        let mut changed = mark_type(tree, &wave.types, Some(shape));
        let picture = tree.get_mut::<ShapePicture>(wave.shape);
        let picture = picture.expect("this widget is a picture of a shape");
        changed |= picture.show(shape, is_off);
        if let Some(switch) = wave.switch {
            changed |= show_switch(tree, switch, !is_off);
        }
        if let Some(menu) = wave.menu.and_then(|id| tree.get_mut::<MenuButton>(id)) {
            let items = panel_items(!is_off);
            if menu.items() != items {
                menu.set_items(items);
                changed = true;
            }
        }
        if let Some(title) = tree.get_mut::<Label>(wave.title) {
            changed |= title.set_faint(is_off);
        }
        changed |= dim_picture(tree, wave.picture, is_off);
        changed |= dim_types(tree, &wave.types, is_off);
        let own = WAVE_CONTROLS[place];
        let own = shown
            .controls
            .iter()
            .filter(|c| own.contains(&c.parameter.id));
        own.fold(changed, |changed, control| {
            changed | control.set_faint(tree, is_off)
        })
    }

    /// The sentences, choices and dots of the Filter.
    fn show_pages(&self, tree: &mut Tree, view: &Sound) -> bool {
        let says = |id: ParameterId, unit| with_unit(value(view, id).into(), unit, false);
        let [shape, note, sweep] = &self.pages;
        let keeps = format!("Removes above {}", says(CUTOFF, "Hz"));
        let mut changed = shape.say(tree, None, keeps);
        let times = format!(
            "Attack {}  Decay {}  Sustain {:.0}%  Release {}",
            says(FILTER_ATTACK, "ms"),
            says(FILTER_DECAY, "ms"),
            value(view, FILTER_SUSTAIN),
            says(FILTER_RELEASE, "ms"),
        );
        changed |= note.say(tree, synth_panels::note_shape_of(view), times);
        let chosen = (value(view, SWEEP_WAVE) as usize).saturating_sub(1);
        let sweeps = value(view, WOBBLE) > 0.0;
        let what = match SWEEPS.get(chosen) {
            Some((name, _, says)) if sweeps => format!("{name}: {says}"),
            _ => "Turn Amount up to start".into(),
        };
        changed |= sweep.say(tree, Some(chosen), what);
        let marked = [false, value(view, SHAPE_AMOUNT) != 0.0, sweeps];
        let tabs = tree.get_mut::<Tabs>(self.tabs);
        changed | tabs.expect("this widget has the tabs").set_dots(&marked)
    }

    /// Shows another page of the Filter. Returns whether the widget is its tabs.
    pub fn follow_tab(&mut self, tree: &mut Tree, id: WidgetId, action: &Action) -> bool {
        let Action::Selected(page) = *action else {
            return false;
        };
        if id != self.tabs || page >= self.pages.len() {
            return false;
        }
        self.page = page;
        let card = tree.get_mut::<Card>(self.panel(Panel::Filter).card);
        let card = card.expect("this widget is a card");
        card.body = Body::Panel(Box::new(self.pages[page].clone()));
        true
    }

    /// What an action asks for, if the widget is in the top line of a panel or a wave.
    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<Request> {
        let of_panel = self.panels.iter().find_map(|panel| match *action {
            Action::Pressed if id == panel.name => Some(Request::ShowPanel(panel.panel)),
            Action::Pressed if id == panel.switch => Some(Request::SwitchPanel(panel.panel)),
            Action::Chosen(TURN_OFF) if id == panel.menu => Some(Request::SwitchPanel(panel.panel)),
            Action::Chosen(REMOVE) if id == panel.menu => Some(Request::RemovePanel(panel.panel)),
            _ => None,
        });
        let mut waves = self.core.waves.iter().enumerate();
        of_panel.or_else(|| {
            waves.find_map(|(place, wave)| match *action {
                Action::Pressed if wave.switch == Some(id) => Some(Request::SwitchWave(place)),
                Action::Chosen(TURN_OFF) if wave.menu == Some(id) => {
                    Some(Request::SwitchWave(place))
                }
                Action::Chosen(REMOVE) if wave.menu == Some(id) => Some(Request::RemoveWave(place)),
                _ => None,
            })
        })
    }

    /// The sound after an action, if the widget is one of the synth's. `usual` is the value that
    /// the ready-made sound has for each control.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        sound: &Sound,
        shown: &Shown,
        usual: impl Fn(ParameterId) -> f32,
    ) -> Option<Sound> {
        let mut after = sound.clone();
        if *action == Action::Pressed {
            let place = |types: &[WidgetId]| types.iter().position(|other| *other == id);
            let [_, note, sweep] = &self.pages;
            let waves = self.panels.iter().find_map(|panel| {
                let wave = panel.waves.as_ref()?.place_of(id)?;
                Some((panel.panel, wave))
            });
            let mut all = self.core.waves.iter().zip(WAVE_CONTROLS);
            let of_wave = all.find_map(|(wave, [id, ..])| Some((id, place(&wave.types)?)));
            if let Some((panel, wave)) = waves {
                synth_panels::press_wave(&mut after, panel, wave);
            } else if let Some((control, shape)) = of_wave {
                synth_panels::turn(&mut after, control, shape as f32);
            } else if let Some(shape) = place(&note.types) {
                synth_panels::choose_note_shape(&mut after, shape);
            } else {
                let shape = place(&sweep.types)?;
                synth_panels::turn(&mut after, SWEEP_WAVE, shape as f32 + 1.0);
            }
        } else if let Action::PointReset(point) = *action {
            for control in shown.picture(id)?.resets(point) {
                synth_panels::put_back(&mut after, control, &usual);
            }
        } else {
            let view = synth_panels::view(sound);
            let any = fq_model::DeviceId::new(0);
            let edits = shown.respond(id, action, &view, any, |_| 0.0);
            if edits.is_empty() {
                return None;
            }
            for edit in edits {
                if let Command::SetControl(_, control, to) = edit {
                    let control = ParameterId(control.0);
                    let to = to.unwrap_or(parameter(control).default_value());
                    synth_panels::turn(&mut after, control, to);
                }
            }
        }
        synth_panels::keep(sound, &mut after);
        Some(after)
    }
}

fn fill_with_dials(tree: &mut Tree, panel: &PanelCard, ids: &[ParameterId], shown: &mut Shown) {
    let cells = ids.iter().map(|id| {
        let parameter = parameter(*id);
        let (cell, control) = Cell::named(tree, panel.card, synth::ID, parameter, &parameter.name);
        shown.controls.push(control);
        cell
    });
    let body = Body::Controls {
        cells: cells.collect(),
        pictures: Vec::new(),
        blocks: Vec::new(),
        more: false,
    };
    panel.fill(tree, body);
}
