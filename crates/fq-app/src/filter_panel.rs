//! The panel of a filter: a sentence that says what it does, one large picture that is
//! dragged, a row of types and two dials.
//!
//! It gets everything from a [`Description`], and does not know which device it shows.

use fq_devices::{filter, synth};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor, ParameterId, ParameterKind};
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_model::{Command, DeviceId, Sound};
use fq_ui::{
    accesskit,
    button::Button,
    help::Help,
    look,
    tabs::Tabs,
    tree::{
        Action, Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Tree,
        Widget, WidgetId,
    },
};

use crate::{
    control::{CELL, CONTROL_GAP, Cell, Control, drop_in, with_unit},
    pictures::Picture,
    song_area::draw_text,
    sound_panel::Shown,
    usual_names::also_called,
};

/// One type of filter, as its icon and the sentence show it.
pub struct Type {
    /// What it does, before the cutoff, such as "Removes above".
    pub says: &'static str,
    /// The shape of its curve, on a field of [`ICON`], from the top left.
    pub curve: &'static [[f32; 2]],
}

/// What a panel shows of its device.
pub struct Description {
    pub picture: Picture,
    /// The choice of type, whose names are the types'.
    pub kind: ParameterId,
    /// In the order of the choice.
    pub types: &'static [Type],
    pub cutoff: ParameterId,
    pub dials: &'static [ParameterId],
    /// A row of these goes above the sentence, if there is more than one.
    pub tabs: &'static [&'static str],
}

/// The Filter effect.
pub const EFFECT: Description = Description {
    picture: Picture::Filter,
    kind: filter::TYPE,
    types: &[
        Type {
            says: "Removes above",
            curve: &[
                [0.0, 5.0],
                [13.0, 5.0],
                [17.0, 4.0],
                [20.0, 6.0],
                [22.0, 10.0],
                [24.0, 16.0],
            ],
        },
        Type {
            says: "Removes below",
            curve: &[
                [2.0, 16.0],
                [4.0, 10.0],
                [6.0, 6.0],
                [9.0, 4.0],
                [13.0, 5.0],
                [26.0, 5.0],
            ],
        },
        Type {
            says: "Keeps around",
            curve: &[
                [1.0, 15.0],
                [7.0, 13.0],
                [10.0, 9.0],
                [13.0, 2.0],
                [16.0, 9.0],
                [19.0, 13.0],
                [25.0, 15.0],
            ],
        },
    ],
    cutoff: filter::CUTOFF,
    dials: &[filter::CUTOFF, filter::RESONANCE],
    tabs: &[],
};

/// The width of the card, and of the card of a low panel.
const WIDTH: f32 = 340.0;
const LOW_WIDTH: f32 = 600.0;
/// Of the picture in a low panel.
const LOW_PICTURE: f32 = 250.0;
/// Between the card's edge and what it holds.
const SIDE: f32 = 16.0;
const TABS: f32 = 24.0;
const SENTENCE: f32 = 20.0;
/// The height of a button beside it, which has as much room above it as below.
const SIDE_BUTTON: f32 = 24.0;
const TYPES: f32 = 28.0;
/// The height of a row of choices that have their names below them.
pub const NAMED: f32 = 44.0;
const GAP: f32 = 8.0;
/// The lowest picture that is still worth having above everything else.
const LEAST_PICTURE: f32 = 76.0;
/// The size of a type's curve.
const ICON: [f32; 2] = [26.0, 16.0];
/// Between a type's name and what it says.
const SPACE: f32 = 8.0;

/// The widgets of a panel, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub tabs: Option<WidgetId>,
    pub sentence: WidgetId,
    /// A button at the right of the sentence.
    pub side: Option<WidgetId>,
    pub picture: WidgetId,
    /// For the keyboard, one for each point of the picture.
    pub keys: Vec<WidgetId>,
    /// Holds the types, and stands for their control. `None` if there is nothing to choose.
    pub row: Option<WidgetId>,
    /// The room for that row. Without one, the picture has it.
    row_height: f32,
    pub types: Vec<WidgetId>,
    pub dials: Vec<WidgetId>,
}

impl Parts {
    /// Adds the widgets below `card`, and their controls to `shown`.
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        description: &Description,
        shown: &mut Shown,
    ) -> Self {
        let parameter = |id| {
            let mut all = device.parameters.iter();
            all.find(|p| p.id == id)
                .expect("the device has this control")
        };
        let tabs = (description.tabs.len() > 1)
            .then(|| tree.add(card, Tabs::new("What shows", description.tabs).height(TABS)));
        let kind = parameter(description.kind);
        let names = type_names(kind);
        let sentence = tree.add(card, Sentence::new(names.clone()));
        let picture = shown.add_picture(tree, card, description.picture);
        let keys = shown.keys_of(picture);
        let also = also_called(&device.id, kind.id).unwrap_or_default();
        let curves = description.types.iter().map(|kind| kind.curve);
        let choices: Vec<_> = names.iter().map(String::as_str).zip(curves).collect();
        let (row, types) = type_row(tree, card, &choices, Some(also));
        shown.controls.push(Control::new(row, kind));
        sentence_of(tree, sentence).types = types.clone();
        let dials = description.dials.iter().map(|id| {
            let (cell, control) = Cell::new(tree, card, &device.id, parameter(*id));
            shown.controls.push(control);
            match cell {
                Cell::Dial(id) | Cell::Wide(id) | Cell::Main(id) => id,
                Cell::Menu { .. } | Cell::Pair(_) => unreachable!("a panel's dials are numbers"),
            }
        });
        let dials = dials.collect();
        Self {
            tabs,
            sentence,
            side: None,
            picture,
            keys,
            row: Some(row),
            row_height: TYPES,
            types,
            dials,
        }
    }

    /// Adds the widgets of one of several pages, which share `tabs`. Only one of them is in the
    /// card at a time. `choices` have names and curves, and `dials` have names of their own.
    pub fn page(
        tree: &mut Tree,
        card: WidgetId,
        tabs: WidgetId,
        picture: Picture,
        choices: &[(&str, Curve)],
        dials: &[(&str, &ParameterDescriptor)],
        shown: &mut Shown,
    ) -> Self {
        let sentence = tree.add(card, Sentence::new(vec![String::new()]));
        let picture = shown.add_picture(tree, card, picture);
        let keys = shown.keys_of(picture);
        let (row, types) = if choices.is_empty() {
            (None, Vec::new())
        } else {
            let (row, types) = type_row(tree, card, choices, None);
            (Some(row), types)
        };
        let dials = dials.iter().map(|(name, parameter)| {
            let (cell, control) = Cell::named(tree, card, synth::ID, parameter, name);
            shown.controls.push(control);
            cell.id()
        });
        let dials = dials.collect();
        Self {
            tabs: Some(tabs),
            sentence,
            side: None,
            picture,
            keys,
            row,
            row_height: NAMED,
            types,
            dials,
        }
    }

    /// Adds the row of types of a panel whose sentence and picture are there already. The
    /// picture has many points. The dials come later.
    pub fn of_points(
        tree: &mut Tree,
        card: WidgetId,
        sentence: WidgetId,
        (picture, keys): (WidgetId, Vec<WidgetId>),
        choices: &[(&str, Curve)],
    ) -> Self {
        let (row, types) = type_row(tree, card, choices, Some(""));
        sentence_of(tree, sentence).types = types.clone();
        Self {
            tabs: None,
            sentence,
            side: None,
            picture,
            keys,
            row: Some(row),
            row_height: TYPES,
            types,
            dials: Vec::new(),
        }
    }

    /// Makes a page say this above its picture, and have this choice. Returns whether anything
    /// changed.
    pub fn say(&self, tree: &mut Tree, chosen: Option<usize>, says: String) -> bool {
        let widget = tree.get_mut::<Sentence>(self.sentence);
        let widget = widget.expect("this widget is the sentence");
        widget.show(0, vec![says]) | mark_type(tree, &self.types, chosen)
    }

    /// Makes the sentence and the icons agree with the sound. Returns whether anything
    /// changed. The controls and the picture are shown with the device's others.
    pub fn show(
        &self,
        tree: &mut Tree,
        description: &Description,
        shown: &Shown,
        sound: &Sound,
    ) -> bool {
        let chosen = shown.value(sound, description.kind) as usize;
        let cutoff = shown.value(sound, description.cutoff);
        let parameter = shown.parameter(description.cutoff);
        let cutoff = parameter.map_or_else(String::new, |p| with_unit(p)(cutoff.into()));
        let says = description.types.iter();
        let says = says.map(|kind| format!("{} {cutoff}", kind.says));
        let widget = tree.get_mut::<Sentence>(self.sentence);
        let widget = widget.expect("this widget is the sentence");
        let mut changed = widget.show(chosen, says.collect());
        changed |= mark_type(tree, &self.types, Some(chosen));
        changed
    }

    /// The edit that a press on a type asks for.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        description: &Description,
        shown: &Shown,
        effect: DeviceId,
    ) -> Option<Command> {
        let place = self.types.iter().position(|other| *other == id)?;
        (*action == Action::Pressed).then_some(())?;
        shown.set(description.kind, place as f32, effect)
    }

    /// Where the keyboard starts.
    pub fn first(&self) -> Option<WidgetId> {
        self.keys.first().copied()
    }

    /// Whether there is so little room that the picture goes at the side. The tabs are in the
    /// top line of the card then.
    pub fn is_low(&self, inside: f32) -> bool {
        self.picture_height(inside) < LEAST_PICTURE
    }

    /// How high the picture can be with the rest above and below it.
    fn picture_height(&self, inside: f32) -> f32 {
        let tabs = if self.tabs.is_some() { TABS + GAP } else { 0.0 };
        inside - tabs - (SENTENCE + GAP + GAP + self.row_height + GAP + CELL)
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        let is_low = self.is_low(inside);
        let mut stacked = self.picture_height(inside);
        if self.row.is_none() {
            stacked += self.row_height + GAP;
        }
        let (width, left, column) = if is_low {
            let left = SIDE + LOW_PICTURE + SIDE;
            (LOW_WIDTH, left, LOW_WIDTH - left - SIDE)
        } else {
            (WIDTH, SIDE, WIDTH - 2.0 * SIDE)
        };
        if is_low {
            drop_in(ctx, self.picture, Size::new(LOW_PICTURE, inside), SIDE, top);
        }
        let mut y = top;
        if let Some(id) = self.tabs.filter(|_| !is_low) {
            drop_in(ctx, id, Size::new(column, TABS), left, y);
            y += TABS + GAP;
        }
        let mut words = column;
        if let Some(side) = self.side {
            let size = ctx.layout_child(side, Size::new(column, SIDE_BUTTON));
            words -= size.w + GAP;
            let down = (SENTENCE - size.h) / 2.0;
            ctx.place_child(side, left + column - size.w, y + down);
        }
        drop_in(ctx, self.sentence, Size::new(words, SENTENCE), left, y);
        y += SENTENCE + GAP;
        if !is_low {
            drop_in(ctx, self.picture, Size::new(column, stacked), left, y);
            y += stacked + GAP;
        }
        if let Some(row) = self.row {
            drop_in(ctx, row, Size::new(column, self.row_height), left, y);
            y += self.row_height + GAP;
        } else if is_low {
            // Where they are on the pages with a row.
            y += self.row_height + GAP;
        }
        // The dials share the width, with equal room around each.
        let dial = column / self.dials.len().max(1) as f32;
        for (i, id) in self.dials.iter().enumerate() {
            let x = left + i as f32 * dial;
            drop_in(
                ctx,
                *id,
                Size::new(dial - CONTROL_GAP, CELL),
                x + CONTROL_GAP / 2.0,
                y,
            );
        }
        width
    }
}

/// The height of the tabs, wherever they are.
pub const TAB_ROW: f32 = TABS;

/// Lines from the top left of a field of [`ICON`].
pub type Curve = &'static [[f32; 2]];

/// Adds a row with a button for each name and curve. The name shows in a box, which also has the
/// usual name for them all. With `None` for that, the name is below the curve instead. Returns
/// the row and its buttons.
pub fn type_row(
    tree: &mut Tree,
    parent: WidgetId,
    choices: &[(&str, Curve)],
    boxes: Option<&'static str>,
) -> (WidgetId, Vec<WidgetId>) {
    let row = tree.add(parent, TypeRow);
    let buttons = choices.iter().map(|(name, curve)| {
        let mut button = TypeButton::new((*name).to_owned(), curve, boxes.unwrap_or_default());
        button.named = boxes.is_none();
        tree.add(row, button)
    });
    (row, buttons.collect())
}

fn sentence_of(tree: &mut Tree, id: WidgetId) -> &mut Sentence {
    let sentence = tree.get_mut::<Sentence>(id);
    sentence.expect("this widget is the sentence")
}

fn type_button(tree: &mut Tree, id: WidgetId) -> &mut TypeButton {
    let button = tree.get_mut::<TypeButton>(id);
    button.expect("this widget is a type")
}

/// Makes only the chosen one of these buttons look chosen. Returns whether that is a change.
pub fn mark_type(tree: &mut Tree, types: &[WidgetId], chosen: Option<usize>) -> bool {
    let places = types.iter().enumerate();
    places.fold(false, |changed, (place, id)| {
        let is_chosen = chosen == Some(place);
        let button = type_button(tree, *id);
        changed | (std::mem::replace(&mut button.chosen, is_chosen) != is_chosen)
    })
}

/// Makes these buttons look faint, or not. Returns whether that is a change.
pub fn dim_types(tree: &mut Tree, types: &[WidgetId], faint: bool) -> bool {
    types.iter().fold(false, |changed, id| {
        let button = type_button(tree, *id);
        changed | (std::mem::replace(&mut button.faint, faint) != faint)
    })
}

/// The names of the types.
fn type_names(parameter: &ParameterDescriptor) -> Vec<String> {
    match &parameter.kind {
        ParameterKind::Choice { names, .. } => names.iter().map(ToString::to_string).collect(),
        _ => Vec::new(),
    }
}

/// The chosen type's name and what it does. While the pointer is on another type's icon, what
/// that one would do.
pub struct Sentence {
    names: Vec<String>,
    says: Vec<String>,
    chosen: usize,
    /// The icons of the types, in their order.
    types: Vec<WidgetId>,
    shaped: Vec<[TextLayout; 2]>,
    /// The note and the frequency that someone points at, at the right end.
    place: Option<String>,
    shaped_place: Option<TextLayout>,
}

impl Sentence {
    pub fn new(names: Vec<String>) -> Self {
        Self {
            names,
            says: Vec::new(),
            chosen: 0,
            types: Vec::new(),
            shaped: Vec::new(),
            place: None,
            shaped_place: None,
        }
    }

    /// Names a place on the picture, or nothing. Returns whether that is a change.
    pub fn name_place(&mut self, place: Option<String>) -> bool {
        let changed = self.place != place;
        if changed {
            (self.place, self.shaped_place) = (place, None);
        }
        changed
    }

    /// The place that it names.
    #[cfg(test)]
    pub fn place(&self) -> Option<&str> {
        self.place.as_deref()
    }

    /// Has other names too, one for each type, or one that is about none of them. Returns
    /// whether anything changed.
    pub fn show_all(&mut self, names: Vec<String>, chosen: usize, says: Vec<String>) -> bool {
        let is_other = self.names != names;
        if is_other {
            self.names = names;
            self.shaped.clear();
        }
        self.show(chosen, says) | is_other
    }

    fn show(&mut self, chosen: usize, says: Vec<String>) -> bool {
        if (self.chosen, &self.says) == (chosen, &says) {
            return false;
        }
        (self.chosen, self.says) = (chosen, says);
        self.shaped.clear();
        true
    }

    /// Which type it is about, with the pointer on `pointed`.
    fn about(&self, pointed: impl Fn(WidgetId) -> bool) -> usize {
        // It may be about no type at all.
        let mut types = self.types.iter().take(self.says.len());
        let pointed = types.position(|id| pointed(*id));
        pointed.unwrap_or(self.chosen)
    }

    /// The name and what it does, with the pointer on `pointed`.
    #[cfg(test)]
    pub fn says(&self, pointed: Option<WidgetId>) -> [String; 2] {
        let place = self.about(|id| pointed == Some(id));
        [self.names[place].clone(), self.says[place].clone()]
    }
}

impl Widget for Sentence {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.shaped.len() != self.says.len() {
            let both = self.names.iter().zip(&self.says);
            let shaped = both.map(|(name, says)| {
                [
                    ctx.text.layout(name, look::STRONG_TEXT, None),
                    ctx.text.layout(says, look::SMALL_TEXT, None),
                ]
            });
            self.shaped = shaped.collect();
        }
        if let (Some(place), None) = (&self.place, &self.shaped_place) {
            let shaped = ctx.text.layout(place, look::SMALL_TEXT, None);
            self.shaped_place = Some(shaped);
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let place = self.about(|id| ctx.is_hovered(id));
        let Some([name, says]) = self.shaped.get(place) else {
            return;
        };
        let theme = ctx.theme();
        let area = ctx.rect();
        let both = name.width() + SPACE + says.width();
        // Beside Listen the longest have no room for the name, which the marked icon has too.
        let x = if says.width() > 0.0 && both > area.w {
            area.x
        } else {
            draw_text(scene, name, area, theme.text());
            let space = if name.width() > 0.0 { SPACE } else { 0.0 };
            area.x + name.width() + space
        };
        let rest = Rect::new(x, area.y, (area.x + area.w - x).max(0.0), area.h);
        draw_text(scene, says, rest, theme.faint_text());
        if let Some(place) = &self.shaped_place {
            let spare = rest.w - says.width() - place.width();
            if spare >= 2.0 * SPACE {
                let x = area.x + area.w - place.width();
                let end = Rect::new(x, area.y, place.width(), area.h);
                draw_text(scene, place, end, theme.text());
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        if let (Some(name), Some(says)) = (self.names.get(self.chosen), self.says.get(self.chosen))
        {
            node.set_value(if says.is_empty() {
                name.clone()
            } else {
                format!("{name}. {says}")
            });
        }
    }
}

/// Draws a curve with its field at this place.
pub fn draw_curve(scene: &mut Scene, curve: Curve, [left, top]: [f32; 2], color: Color) {
    for ends in curve.windows(2) {
        let place = |[x, y]: [f32; 2]| [left + x, top + y];
        scene.push(Primitive::Line {
            from: place(ends[0]),
            to: place(ends[1]),
            width: 1.5,
            color,
        });
    }
}

/// Lays the icons of the types side by side.
struct TypeRow;

impl Widget for TypeRow {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let types = ctx.children();
        let count = types.len().max(1) as f32;
        let each = (max.w - GAP * (count - 1.0)) / count;
        for (i, id) in types.into_iter().enumerate() {
            let x = i as f32 * (each + GAP);
            drop_in(ctx, id, Size::new(each, max.h), x, 0.0);
        }
        max
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// A drawing of one type's curve, which a press chooses.
pub struct TypeButton {
    name: String,
    curve: &'static [[f32; 2]],
    /// The usual name for the types. Can be empty.
    also: &'static str,
    chosen: bool,
    /// What it belongs to is off.
    faint: bool,
    /// Its name is below its curve.
    named: bool,
    shaped: Option<TextLayout>,
    /// Knows when it is pressed.
    button: Button,
}

impl TypeButton {
    #[cfg(test)]
    pub fn is_chosen(&self) -> bool {
        self.chosen
    }

    fn new(name: String, curve: &'static [[f32; 2]], also: &'static str) -> Self {
        Self {
            button: Button::new(name.clone()),
            name,
            curve,
            also,
            chosen: false,
            faint: false,
            named: false,
            shaped: None,
        }
    }
}

impl Widget for TypeButton {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.named && self.shaped.is_none() {
            let shaped = ctx.text.layout(&self.name, look::SMALL_TEXT, None);
            self.shaped = Some(shaped);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let fill = if self.chosen {
            Some(theme.control())
        } else if ctx.hovered() {
            Some(theme.control_hovered())
        } else {
            None
        };
        if let Some(fill) = fill {
            scene.fill(area, look::RADIUS, fill);
        }
        let color = if self.faint {
            theme.faint_text().mix(theme.panel(), 0.5)
        } else if self.chosen {
            theme.text()
        } else {
            theme.faint_text()
        };
        let name = self.shaped.as_ref().map_or(0.0, TextLayout::height);
        let [left, top] = [
            area.x + (area.w - ICON[0]) / 2.0,
            area.y + (area.h - ICON[1] - name) / 2.0,
        ];
        if let Some(name) = &self.shaped {
            let origin = [area.x + (area.w - name.width()) / 2.0, top + ICON[1]];
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin,
                color,
            });
        }
        draw_curve(scene, self.curve, [left, top], color);
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn help(&self) -> Option<Help> {
        // A name that shows needs no box that says it.
        (!self.named).then(|| Help {
            name: self.name.clone(),
            also: self.also.into(),
            ..Help::default()
        })
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_tabs_shows_only_if_there_is_more_than_one() {
        let device = fq_devices::create(filter::ID).unwrap().descriptor();
        for (tabs, shows) in [
            (&[][..], false),
            (&["Shape"], false),
            (&["Shape", "Character"], true),
        ] {
            let mut tree = Tree::new(TypeRow);
            let (root, mut shown) = (tree.root(), Shown::default());
            let description = Description { tabs, ..EFFECT };
            let parts = Parts::new(&mut tree, root, &device, &description, &mut shown);
            assert_eq!(parts.tabs.is_some(), shows);
        }
    }
}
