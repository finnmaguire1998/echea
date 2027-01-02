//! The effects of a track: what each is called, what can be done with it, and its card.
//!
//! Nothing here changes the song. It turns what people do into [`Request`]s.

use fq_devices::{
    arpeggiator, cloud, compressor, crush, drive, echo,
    effect_presets::{EffectPreset, effect_presets},
    equaliser, filter, halo, limiter, metal, motion, pulse, reverb, smear,
    soften_s::{self, HEAR_WHAT_GOES},
    tone, utility,
};
use fq_engine::device::{Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId};
use fq_model::{Command, ControlId, DeviceId, Effect, PresetId, Sound, Track};
use fq_ui::{
    icon::Icon,
    menu::{MenuButton, MenuItem},
    tree::{Action, Tree, WidgetId},
};

use crate::{
    card::{Body, Card, Header, Name, Switch},
    cloud_picture::CloudPicture,
    compressor_panel::{self, Press},
    control::{Cell, Control},
    dimming::Dimming,
    equaliser_panel::{self, Followed},
    filter_panel::{self, Parts},
    label::Label,
    level::Level,
    limiter_panel,
    pictures::Picture,
    soften_panel,
    sound_history::HistoryPicture,
    sound_panel::Shown,
    synth_panels::Panel,
};

const UNKNOWN: &str = "This version of Echea cannot play this effect. It is kept in your song.";
pub const FULL: &str = "A track can have 8 effects for now.";
/// Says the same as [`Song::MOST_ECHOES_AND_REVERBS`].
pub const SONG_FULL: &str = "A song can have 128 Echoes, Reverbs, Clouds, Halos and Smears.";
/// Three lines of three. With more controls than this, two lists that follow each other share
/// the room of one, from the last, so that the card is no wider.
const MOST_CELLS: usize = 9;
/// What the list calls a setting that this version does not have.
const UNKNOWN_SETTING: &str = "Unknown setting";

/// What "+ Effect" has, in its order: the name and type of each effect.
pub const EFFECTS: [(&str, &str); 17] = [
    ("Echo", echo::ID),
    ("Filter", filter::ID),
    ("Utility", utility::ID),
    ("Tone", tone::ID),
    ("Reverb", reverb::ID),
    ("Crush", crush::ID),
    ("Drive", drive::ID),
    ("Compressor", compressor::ID),
    ("Limiter", limiter::ID),
    ("Equaliser", equaliser::ID),
    ("Soften S", soften_s::ID),
    ("Cloud", cloud::ID),
    ("Halo", halo::ID),
    ("Smear", smear::ID),
    ("Motion", motion::ID),
    ("Pulse", pulse::ID),
    ("Metal", metal::ID),
];

/// What can be done with an effect. An effect's menu has these, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Turns it off or on.
    Switch,
    /// Puts a copy just after it.
    Duplicate,
    /// Keeps it, to paste on a track.
    Copy,
    /// Keeps the whole row.
    CopyAll,
    Earlier,
    Later,
    Remove,
}

impl Choice {
    pub const ALL: [Self; 7] = [
        Self::Switch,
        Self::Duplicate,
        Self::Copy,
        Self::CopyAll,
        Self::Earlier,
        Self::Later,
        Self::Remove,
    ];

    /// What a menu calls it, and whether it can be done to the effect at `place` out of
    /// `count`, which is on or off. `room` is whether the song has room for another like it,
    /// and `on_pad` whether the row is a drum pad's, whose effects are not copied.
    pub fn item(
        self,
        (place, count): (usize, usize),
        on: bool,
        (room, on_pad): (bool, bool),
    ) -> (&'static str, bool) {
        match self {
            Self::Switch if on => ("Turn off", true),
            Self::Switch => ("Turn on", true),
            Self::Duplicate => ("Duplicate", count < Track::MOST_EFFECTS && room),
            Self::Copy => ("Copy", !on_pad),
            Self::CopyAll => ("Copy all effects", !on_pad),
            Self::Earlier => ("Move earlier", place > 0),
            Self::Later => ("Move later", place + 1 < count),
            Self::Remove => ("Remove", true),
        }
    }
}

/// What someone asked for. Effects are given by their place on the track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// Choose the instrument.
    ShowInstrument,
    /// Choose this effect.
    Show(usize),
    Do(usize, Choice),
    /// Puts the first effect at the place of the second.
    Move(usize, usize),
    /// An effect of this type.
    Add(&'static str),
    /// What was copied, after the other effects of the track.
    Paste,
    /// Bring this panel of the synth into view.
    ShowPanel(Panel),
    AddPanel(Panel),
    /// Turns it off or on.
    SwitchPanel(Panel),
    RemovePanel(Panel),
    /// The first wave of the synth that is missing.
    AddWave,
    /// Bring the wave at this place into view.
    ShowWave(usize),
    /// Turns it off or on.
    SwitchWave(usize),
    RemoveWave(usize),
}

/// What changes the notes before the instrument plays them. Its card is the first one.
pub const ON_NOTES: (&str, &str) = ("Arpeggiator", arpeggiator::ID);

/// Where the effect on notes is in its row, if it has one.
pub fn on_notes(effects: &Row) -> Option<usize> {
    let mut effects = effects.iter();
    effects.position(|(_, effect)| effect.kind() == arpeggiator::ID)
}

/// Where the effect at this place of the row is among those that can change places with it,
/// and how many those are. The one on notes is always alone.
pub fn standing(effects: &Row, place: usize) -> (usize, usize) {
    match on_notes(effects) {
        Some(notes) if notes == place => (0, 1),
        Some(notes) => (place - usize::from(notes < place), effects.len() - 1),
        None => (place, effects.len()),
    }
}

/// An effect of this type, or `None` if this version has none.
fn known_effect(kind: &str) -> Option<Box<dyn Device>> {
    fq_devices::create(kind).filter(|device| {
        let kind = device.descriptor().kind;
        matches!(kind, DeviceKind::Effect | DeviceKind::Notes)
    })
}

/// What the Filter effect is called after a synth, which has a Filter of its own.
pub const TRACK_FILTER: &str = "Track filter";

/// What each effect on a track is called. The second echo is "Echo 2".
pub fn names(effects: &Row, after_synth: bool) -> Vec<String> {
    let kinds: Vec<_> = effects.iter().map(|(_, effect)| effect.kind()).collect();
    let names = kinds.iter().enumerate().map(|(place, kind)| {
        let Some(effect) = known_effect(kind) else {
            return "Unknown effect".into();
        };
        let descriptor = effect.descriptor();
        let name = if after_synth && *kind == filter::ID {
            TRACK_FILTER
        } else {
            &descriptor.name
        };
        match kinds[..place].iter().filter(|other| *other == kind).count() {
            0 => name.to_string(),
            before => format!("{name} {}", before + 1),
        }
    });
    names.collect()
}

/// The effects that show, in their order: those of a track, or of one pad.
pub type Row<'a> = [(DeviceId, &'a Effect)];

/// Where an effect is in its row.
pub fn place_of(effects: &Row, id: DeviceId) -> Option<usize> {
    effects.iter().position(|(other, _)| *other == id)
}

/// The ready-made settings of a card whose menu has them, with a tick at the chosen one, and
/// then "Put everything back".
fn setting_items(
    presets: &[EffectPreset],
    chosen: Option<usize>,
    has_points: bool,
) -> Vec<MenuItem> {
    let settings = presets
        .iter()
        .enumerate()
        .map(|(place, preset)| MenuItem::new(preset.name).ticked(chosen == Some(place)));
    let (add, put_back) = (MenuItem::new(equaliser_panel::ADD), MenuItem::new(PUT_BACK));
    let others = if has_points {
        vec![add.line_above(), put_back]
    } else {
        vec![put_back.line_above()]
    };
    settings.chain(others).collect()
}

/// One for each of [`Choice::ALL`]. Those that cannot be used now are faint.
fn menu_items(at: (usize, usize), on: bool, room: (bool, bool)) -> Vec<MenuItem> {
    let items = Choice::ALL.map(|choice| {
        let (name, can) = choice.item(at, on, room);
        let item = MenuItem::new(name);
        if can { item } else { item.disabled() }
    });
    items.into()
}

/// The item of a filter's menu after its ready-made settings.
const PUT_BACK: &str = "Put everything back";

/// The card of one effect. When the effect goes, another of the same kind can have it.
pub struct EffectCard {
    /// The same as [`Effect::kind`], or `None` for all those that this version does not have.
    kind: Option<String>,
    /// Whose card it is. `None` if it does not show.
    pub effect: Option<DeviceId>,
    pub card: WidgetId,
    pub switch: WidgetId,
    pub name: WidgetId,
    pub menu: WidgetId,
    /// The ready-made settings. `None` for an effect that this version does not have.
    pub list: Option<WidgetId>,
    presets: &'static [EffectPreset],
    pub meter: WidgetId,
    pub shown: Shown,
    /// The one large panel of a filter, which has no list of its own.
    pub panel: Option<Parts>,
    /// A compressor's picture and buttons.
    pub compressor: Option<compressor_panel::Parts>,
    /// A limiter's picture.
    pub limiter: Option<limiter_panel::Parts>,
    /// The picture and button of Soften S.
    pub soften: Option<soften_panel::Parts>,
    /// The picture of a cloud.
    pub cloud: Option<WidgetId>,
    /// The picture of Motion, which moves with its sweep.
    pub motion: Option<WidgetId>,
    /// What Motion was last shown with, to move its picture.
    last_shown: Option<(Sound, u8)>,
    /// Dims the picture of an Echo or a Reverb while it makes way.
    pub dimming: Option<Dimming>,
    /// The effect is on.
    pub on: bool,
    /// The panel of an equaliser, which has its settings in the menu too.
    pub points: Option<equaliser_panel::Panel>,
}

impl EffectCard {
    /// Adds the widgets below `parent`, in the order that Tab follows.
    fn new(tree: &mut Tree, parent: WidgetId, device: Option<&DeviceDescriptor>) -> Self {
        let card = tree.add(parent, Card::default());
        let switch = tree.add(card, Switch::new(true));
        // The one on notes stays before the instrument, and makes no sound to measure.
        let on_notes = device.is_some_and(|device| device.kind == DeviceKind::Notes);
        let name = Name::new("");
        let name = if on_notes { name } else { name.that_moves() };
        let name = tree.add(card, name);
        let presets = device.map_or(&[][..], |device| effect_presets(&device.id));
        let description = device
            .filter(|device| &*device.id == filter::ID)
            .map(|_| &filter_panel::EFFECT);
        // A panel has its settings in the menu.
        let has_points = device.is_some_and(|device| &*device.id == equaliser::ID);
        let list = (!presets.is_empty() && description.is_none() && !has_points).then(|| {
            let items = presets.iter().map(|preset| MenuItem::new(preset.name));
            let list = MenuButton::choice(UNKNOWN_SETTING, items.collect(), None);
            tree.add(card, list)
        });
        let menu = MenuButton::new(
            "Turn on or off, duplicate, copy, move or remove",
            Vec::new(),
        );
        let menu = tree.add(card, menu.icon_only(Icon::More));
        let mut shown = Shown::default();
        let mut limiter = None;
        let (mut panel, mut points) = (None, None);
        let (mut compressor, mut soften) = (None, None);
        let (mut cloud, mut dimming) = (None, None);
        let mut motion = None;
        let body = match (device, description) {
            (Some(device), Some(description)) => {
                let parts = Parts::new(tree, card, device, description, &mut shown);
                panel = Some(parts.clone());
                Body::Panel(Box::new(parts))
            }
            (Some(device), None) if has_points => {
                let panel = equaliser_panel::Panel::new(tree, card, device, &mut shown);
                let parts = panel.parts.clone();
                points = Some(panel);
                Body::Panel(Box::new(parts))
            }
            (Some(device), None) if &*device.id == compressor::ID => {
                let parts = compressor_panel::Parts::new(tree, card, device, &mut shown);
                compressor = Some(parts.clone());
                Body::Compressor(Box::new(parts))
            }
            (Some(device), None) if &*device.id == limiter::ID => {
                let parts = limiter_panel::Parts::new(tree, card, device, &mut shown);
                limiter = Some(parts.clone());
                Body::Limiter(Box::new(parts))
            }
            (Some(device), None) if &*device.id == soften_s::ID => {
                let parts = soften_panel::Parts::new(tree, card, device, &mut shown);
                soften = Some(parts.clone());
                Body::Soften(Box::new(parts))
            }
            (Some(device), None) => {
                let picture = match &*device.id {
                    arpeggiator::ID => Some(Picture::Steps),
                    echo::ID => Some(Picture::Echo),
                    tone::ID => Some(Picture::Bands),
                    reverb::ID => Some(Picture::Room),
                    halo::ID => Some(Picture::Layers),
                    smear::ID => Some(Picture::Hit),
                    motion::ID => Some(Picture::Motion),
                    pulse::ID => Some(Picture::Pulse),
                    metal::ID => Some(Picture::Metal),
                    _ => None,
                };
                let pictures = picture.map(|picture| shown.add_picture(tree, card, picture));
                if let Some(Picture::Echo | Picture::Room) = picture {
                    dimming = pictures.map(Dimming::new);
                }
                if let Some(Picture::Motion) = picture {
                    motion = pictures;
                }
                let mut pictures: Vec<_> = pictures.into_iter().collect();
                if &*device.id == cloud::ID {
                    let picture = tree.add(card, CloudPicture::default());
                    cloud = Some(picture);
                    pictures.push(picture);
                }
                // Tone's three dials are the reason to have it, so they are large.
                let large = &*device.id == tone::ID;
                let cells = device.parameters.iter().map(|parameter| {
                    let (cell, control) = if large && parameter.main {
                        Cell::main(tree, card, &device.id, parameter, &parameter.name)
                    } else {
                        Cell::new(tree, card, &device.id, parameter)
                    };
                    shown.controls.push(control);
                    cell
                });
                let mut cells: Vec<_> = cells.collect();
                for first in (0..cells.len()).rev() {
                    if cells.len() > MOST_CELLS {
                        Cell::pair(&mut cells, first);
                    }
                }
                Body::Controls {
                    cells,
                    pictures,
                    blocks: Vec::new(),
                    more: false,
                }
            }
            (None, _) => Body::Message(tree.add(card, Label::new(UNKNOWN))),
        };
        let meter = tree.add(card, Level::default());
        let widget = tree.get_mut::<Card>(card);
        *widget.expect("this widget is a card") = Card {
            header: Header {
                switch: Some(switch),
                name: Some(name),
                list,
                menu: Some(menu),
                ..Header::default()
            },
            body,
            meter: (!on_notes).then_some(meter),
            ..Card::default()
        };
        Self {
            kind: device.map(|device| device.id.to_string()),
            effect: None,
            card,
            switch,
            name,
            menu,
            list,
            presets,
            meter,
            shown,
            panel,
            compressor,
            limiter,
            soften,
            cloud,
            motion,
            last_shown: None,
            dimming,
            on: true,
            points,
        }
    }

    /// Gives every effect of the row a card, and returns their places in `cards`. An effect
    /// keeps the card that it has.
    pub fn deal(cards: &mut Vec<Self>, tree: &mut Tree, parent: WidgetId, row: &Row) -> Vec<usize> {
        for card in cards.iter_mut() {
            let effects = || row.iter().map(|(id, _)| *id);
            card.effect = card.effect.filter(|id| effects().any(|other| other == *id));
        }
        let mut places = Vec::new();
        for &(id, effect) in row {
            let device = known_effect(effect.kind()).map(|device| device.descriptor());
            let kind = device.as_ref().map(|_| effect.kind());
            let fits = |card: &Self| card.kind.as_deref() == kind;
            let own = cards
                .iter()
                .position(|card| card.effect == Some(id) && fits(card));
            // One that is still to come may own a card already, so only free ones will do.
            let free = || {
                cards
                    .iter()
                    .position(|card| card.effect.is_none() && fits(card))
            };
            let place = own.or_else(free).unwrap_or_else(|| {
                cards.push(Self::new(tree, parent, device.as_deref()));
                cards.len() - 1
            });
            if cards[place].effect != Some(id) {
                // What another effect sounded like says nothing about this one.
                let meter = tree.get_mut::<Level>(cards[place].meter);
                meter.expect("this widget is a meter").clear();
                cards[place].forget_picture(tree);
                if let Some(points) = &mut cards[place].points {
                    points.forget();
                }
            }
            cards[place].effect = Some(id);
            places.push(place);
        }
        places
    }

    /// Makes the card agree with its effect. `place` is where that is on the track, out of
    /// `count`. `room` is whether the song has room for a copy of it, and whether the row is a
    /// drum pad's. Returns whether anything changed.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        effect: &Effect,
        name: &str,
        (place, count): (usize, usize),
        (color, lit): (u8, bool),
        room: (bool, bool),
    ) -> bool {
        let on = effect.is_on();
        self.on = on;
        let widget = tree.get_mut::<Name>(self.name);
        let mut changed = widget.expect("this widget is a name").show(name, on);
        let switch = tree.get_mut::<Switch>(self.switch);
        let switch = switch.expect("this widget is a switch");
        changed |= std::mem::replace(&mut switch.on, on) != on;
        let mut items = menu_items((place, count), on, room);
        if self.settings_in_menu() > 0 {
            let chosen = self.place_of(effect.sound().preset());
            let mut first = items.remove(0);
            first = first.line_above();
            items.insert(0, first);
            let settings = setting_items(self.presets, chosen, self.points.is_some());
            items.splice(0..0, settings);
        }
        let menu = tree.get_mut::<MenuButton>(self.menu);
        let menu = menu.expect("this widget is a menu");
        if menu.items() != items {
            menu.set_items(items);
            changed = true;
        }
        if let Some(list) = self.list {
            let item = self.place_of(effect.sound().preset());
            let list = tree.get_mut::<MenuButton>(list);
            let list = list.expect("this widget is a list");
            if list.chosen() != item {
                list.set_chosen(item);
                changed = true;
            }
        }
        let card = tree.get_mut::<Card>(self.card);
        let card = card.expect("this widget is a card");
        changed |= std::mem::replace(&mut card.lit, lit) != lit;
        changed |= self.shown.show(tree, effect.sound(), color);
        if self.motion.is_some() {
            self.last_shown = Some((effect.sound().clone(), color));
        }
        changed |= self.show_unused(tree, effect.kind(), effect.sound());
        if let Some(panel) = &self.panel {
            let description = &filter_panel::EFFECT;
            changed |= panel.show(tree, description, &self.shown, effect.sound());
        }
        if let Some(parts) = &self.compressor {
            changed |= parts.show(tree, &self.shown, effect.sound(), color);
        }
        if let Some(parts) = &self.limiter {
            changed |= parts.show(tree, &self.shown, effect.sound(), color);
        }
        if let Some(points) = &mut self.points {
            changed |= points.show(tree, &self.shown, effect.sound(), color);
            let card = tree.get_mut::<Card>(self.card);
            card.expect("this widget is a card").body = Body::Panel(Box::new(points.parts.clone()));
        }
        if let Some(parts) = &self.soften {
            changed |= parts.show(tree, &self.shown, effect.sound(), color);
        }
        if let Some(picture) = self.cloud {
            let picture = tree.get_mut::<CloudPicture>(picture);
            changed |= picture.expect("this widget is the picture").show(color);
        }
        changed
    }

    /// Moves the picture of Motion to where its sweep is. Returns whether it changed.
    pub fn show_sweep(&mut self, tree: &mut Tree, sweep: f32) -> bool {
        if self.shown.sweep == sweep {
            return false;
        }
        self.shown.sweep = sweep;
        let Some((sound, color)) = &self.last_shown else {
            return false;
        };
        self.shown.show(tree, sound, *color)
    }

    /// Makes the controls that do nothing at the moment look faint.
    fn show_unused(&self, tree: &mut Tree, kind: &str, sound: &Sound) -> bool {
        let value = |id| self.shown.value(sound, id);
        let is_used = |id: ParameterId| match kind {
            motion::ID => {
                let mode = value(motion::MODE);
                let is_free = value(motion::TIME) == 0.0;
                motion::is_used(mode, id) && (id != motion::SPEED || is_free)
            }
            pulse::ID => id != pulse::SPEED || value(pulse::TIME) == 0.0,
            metal::ID => metal::is_used(value, id),
            _ => true,
        };
        let controls = self.shown.controls.iter();
        controls.fold(false, |changed, control| {
            changed | control.set_faint(tree, !is_used(control.parameter.id))
        })
    }

    /// The picture of what was heard, if it has one.
    pub fn heard_picture(&self) -> Option<WidgetId> {
        let compressor = self.compressor.as_ref().map(|parts| parts.picture);
        let limiter = || self.limiter.as_ref().map(|parts| parts.picture);
        let soften = || self.soften.as_ref().map(|parts| parts.picture);
        compressor.or_else(limiter).or_else(soften)
    }

    /// Empties the picture of what was heard, if it has one, and lights up one that was dim.
    /// Returns whether that is a change.
    pub fn forget_picture(&mut self, tree: &mut Tree) -> bool {
        if let Some(dimming) = &mut self.dimming {
            return dimming.rest(tree);
        }
        if let Some(picture) = self.cloud {
            let picture = tree.get_mut::<CloudPicture>(picture);
            return picture.expect("this widget is the picture").clear();
        }
        let Some(picture) = self.heard_picture() else {
            return false;
        };
        let picture = tree.get_mut::<HistoryPicture>(picture);
        let had = picture.expect("this widget is the picture").clear();
        self.follow_picture(tree) || had
    }

    /// Makes what depends on the picture agree with it. Returns whether that is a change.
    pub fn follow_picture(&mut self, tree: &mut Tree) -> bool {
        let parts = self.compressor.as_mut();
        let changed = parts.is_some_and(|parts| parts.follow_picture(tree));
        let limiter = self.limiter.as_ref();
        changed | limiter.is_some_and(|parts| parts.follow_picture(tree))
    }

    /// Makes the button blue that lets people hear only a part of the sound, while that is on.
    /// Returns whether that is a change.
    pub fn set_listening(&mut self, tree: &mut Tree, on: bool) -> bool {
        if let Some(parts) = &mut self.compressor {
            return parts.set_listening(tree, on);
        }
        if let Some(points) = &mut self.points {
            return points.set_listening(tree, on);
        }
        let parts = self.soften.as_mut();
        parts.is_some_and(|parts| parts.set_listening(tree, on))
    }

    /// What a press on a button of a compressor or of Soften S asks for.
    pub fn press(
        &self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        effect: DeviceId,
    ) -> Option<Press> {
        if let Some(parts) = &self.compressor {
            return parts.press(tree, id, action, &self.shown, effect);
        }
        let hear = self.soften.as_ref()?.hear;
        (id == hear && *action == Action::Pressed).then_some(Press::Listen(HEAR_WHAT_GOES))
    }

    /// How many items of the menu come before [`Choice::ALL`].
    fn settings_in_menu(&self) -> usize {
        let others = match (&self.panel, &self.points) {
            (Some(_), _) => 1,
            (None, Some(_)) => 2,
            (None, None) => return 0,
        };
        self.presets.len() + others
    }

    /// Where the keyboard starts in this card.
    pub fn first(&self) -> Option<WidgetId> {
        if let Some(parts) = &self.compressor {
            return Some(parts.picture);
        }
        if let Some(parts) = &self.limiter {
            return Some(parts.picture);
        }
        if let Some(parts) = &self.soften {
            return Some(parts.hear);
        }
        match (&self.panel, &self.points) {
            (Some(panel), _) => panel.first(),
            (None, Some(points)) => Some(points.first()),
            (None, None) => self.controls().first().map(|control| control.id),
        }
    }

    /// What an action asks for, if the widget is in the top line of this card.
    pub fn asked(&self, place: usize, id: WidgetId, action: &Action) -> Option<Request> {
        match action {
            Action::Pressed if id == self.name => Some(Request::Show(place)),
            Action::Pressed if id == self.switch => Some(Request::Do(place, Choice::Switch)),
            Action::Chosen(item) if id == self.menu => {
                let item = item.checked_sub(self.settings_in_menu())?;
                Some(Request::Do(place, *Choice::ALL.get(item)?))
            }
            _ => None,
        }
    }

    /// The edits that an action asks for, if the widget is one of the controls.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        (sound, effect): (&Sound, DeviceId),
    ) -> Vec<Command> {
        if let Action::Chosen(item) = *action
            && Some(id) == self.list
        {
            return self.choose(effect, item);
        }
        if let Action::Chosen(item) = *action
            && id == self.menu
            && item < self.settings_in_menu()
        {
            // "Put everything back" is the first setting, which has no values.
            let item = if item < self.presets.len() { item } else { 0 };
            return self.choose(effect, item);
        }
        if let Some(panel) = &self.panel {
            let description = &filter_panel::EFFECT;
            let edit = panel.respond(id, action, description, &self.shown, effect);
            if let Some(edit) = edit {
                return vec![edit];
            }
        }
        let preset = self.place_of(sound.preset());
        let preset = preset.and_then(|place| self.presets.get(place));
        let usual = |parameter: &ParameterDescriptor| {
            let mut values = preset.into_iter().flat_map(|preset| preset.values);
            let value = values.find(|(id, _)| *id == parameter.id);
            value.map_or(parameter.default_value(), |(_, value)| *value)
        };
        if let Some(parts) = &self.compressor {
            let shown = (&self.shown, sound);
            let edit = parts.respond(id, action, shown, effect, |id| {
                self.shown.parameter(id).map(usual)
            });
            if let Some(edit) = edit {
                return vec![edit];
            }
        }
        if let Some(parts) = &self.limiter {
            let shown = (&self.shown, sound);
            let edit = parts.respond(id, action, shown, effect, |id| {
                self.shown.parameter(id).map(usual)
            });
            if let Some(edit) = edit {
                return vec![edit];
            }
        }
        let shown = &self.shown;
        shown.respond(id, action, sound, effect, |control| {
            usual(&control.parameter)
        })
    }

    /// What an action on the points of an equaliser asks for. `None` if it is about something
    /// else. Show the song afterwards, even if there are no edits.
    pub fn follow_points(
        &mut self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        (sound, effect): (&Sound, DeviceId),
    ) -> Option<Followed> {
        let points = self.points.as_mut()?;
        let now = (&self.shown, sound);
        if id == self.menu && *action == Action::Chosen(self.presets.len()) {
            return Some(points.add_beside(tree, now, effect));
        }
        points.follow(id, action, (tree, now.0, now.1), effect)
    }

    /// Where a setting is in the list, if this version has it. A new effect has the first.
    fn place_of(&self, preset: Option<PresetId>) -> Option<usize> {
        let Some(id) = preset else { return Some(0) };
        let mut presets = self.presets.iter();
        presets.position(|preset| preset.id.0 == id.0)
    }

    /// The edits that choose a setting. What it does not list goes back to its default, and
    /// goes first, so that a song full of values has room for the setting's.
    fn choose(&self, effect: DeviceId, place: usize) -> Vec<Command> {
        let Some(preset) = self.presets.get(place) else {
            return Vec::new();
        };
        let listed = |id| preset.values.iter().any(|(other, _)| *other == id);
        let ids = self.shown.controls.iter();
        let ids = ids.map(|control| control.parameter.id);
        let clear = ids.filter(|id| !listed(*id)).map(|id| (id, None));
        let set = preset.values.iter().map(|(id, value)| (*id, Some(*value)));
        let edits = clear.chain(set);
        let edits = edits.map(|(id, value)| Command::SetControl(effect, ControlId(id.0), value));
        let name = Command::SetPreset(effect, (place > 0).then_some(PresetId(preset.id.0)));
        edits.chain([name]).collect()
    }

    pub fn controls(&self) -> &[Control] {
        &self.shown.controls
    }
}
