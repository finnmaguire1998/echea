//! The first card of a drum pad: its name, mute, solo, volume, pan and what cuts it off.
//!
//! With several pads chosen it is their only card. It then has what can be changed for all
//! of them: mute, solo, volume, pan and the sound controls that every one of them has.

use fq_devices::{one_drum, sampler};
use fq_engine::device::{ParameterDescriptor, ParameterId};
use fq_model::{Command, Pad, PadId, PadInfo, Track, TrackInfo};
use fq_ui::{
    dial::{Dial, DialRange},
    menu::{MenuButton, MenuItem},
    text_field::TextField,
    tree::{Action, Tree, WidgetId},
};

use crate::{
    card::{Body, Card, Header, Name},
    control::{Cell, Control, dial_range, shown},
    label::Label,
    sound::known_instrument,
    tool::{Face, Tool},
    track_list::short_name,
};

const NOTHING: &str = "Nothing";

pub struct PadCard {
    pub card: WidgetId,
    pub title: WidgetId,
    /// "Mute" and "Unmute". Only the one that would change something shows.
    pub mute: [WidgetId; 2],
    /// "Solo" and "Stop soloing".
    pub solo: [WidgetId; 2],
    pub volume: WidgetId,
    pub pan: WidgetId,
    pub name: WidgetId,
    pub cut_by: WidgetId,
    /// The other pads, in the order of the menu.
    others: Vec<PadId>,
    /// The labels of `name` and `cut_by`.
    labels: [WidgetId; 2],
    /// Every sound control that a pad can have, once for each that works the same.
    shared: Vec<Shared>,
    /// Which of them show, by place in `shared`.
    showing: Vec<usize>,
}

/// A sound control that several pads can be given together.
struct Shared {
    cell: Cell,
    parameter: ParameterDescriptor,
    /// The kinds of instrument that have it, each with its id there.
    of: Vec<(&'static str, ParameterId)>,
}

impl Shared {
    /// The control as it is on a pad of this kind, if it has it.
    fn on(&self, kind: &str) -> Option<Control> {
        let (_, id) = self.of.iter().find(|(other, _)| *other == kind)?;
        let parameter = ParameterDescriptor {
            id: *id,
            ..self.parameter.clone()
        };
        Some(Control::new(self.cell.id(), &parameter))
    }
}

/// Adds a widget for each sound control that a pad can have.
fn shared_controls(tree: &mut Tree, card: WidgetId) -> Vec<Shared> {
    let mut shared: Vec<Shared> = Vec::new();
    let kinds = one_drum::IDS.iter().map(|(_, id)| *id);
    for kind in kinds.chain([sampler::ID]) {
        let device = known_instrument(kind).expect("this version has it");
        for parameter in &device.descriptor().parameters {
            let mut parameter = parameter.clone();
            // The card has a Volume of its own.
            if parameter.name == "Volume" {
                parameter.name = "Sound level".into();
            }
            let same = shared.iter_mut().find(|other| {
                other.parameter.name == parameter.name && other.parameter.kind == parameter.kind
            });
            if let Some(same) = same {
                same.of.push((kind, parameter.id));
                continue;
            }
            let (cell, _) = Cell::new(tree, card, kind, &parameter);
            let of = vec![(kind, parameter.id)];
            shared.push(Shared {
                cell,
                parameter,
                of,
            });
        }
    }
    shared
}

/// Where the values were when a movement of one widget of the card began.
#[derive(Default)]
pub struct Start(Option<(WidgetId, Vec<(PadId, f64)>)>);

impl Start {
    /// The next change begins a new movement.
    pub fn forget(&mut self) {
        self.0 = None;
    }

    /// The values of the pads as this movement of `id` began. `now` says what they are, and
    /// is asked when it begins.
    fn of(&mut self, id: WidgetId, now: impl FnOnce() -> Vec<(PadId, f64)>) -> &[(PadId, f64)] {
        if self.0.as_ref().is_none_or(|(other, _)| *other != id) {
            self.0 = Some((id, now()));
        }
        self.0.as_ref().map_or(&[], |(_, values)| values)
    }
}

fn volume_range() -> DialRange {
    DialRange {
        min: TrackInfo::SILENT_DB.into(),
        max: TrackInfo::LOUDEST_DB.into(),
        default: 0.0,
        exponential: false,
        whole: false,
    }
}

fn pan_range() -> DialRange {
    DialRange {
        min: -100.0,
        max: 100.0,
        default: 0.0,
        exponential: false,
        whole: true,
    }
}

fn pan_words(value: f64) -> String {
    match value.round() as i32 {
        0 => "Middle".into(),
        left if left < 0 => format!("Left {}", -left),
        right => format!("Right {right}"),
    }
}

impl PadCard {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let card = tree.add(parent, Card::default());
        let title = tree.add(card, Name::new(""));
        let mut word = |label| tree.add(card, Tool::new(Face::Word, label));
        let mute = [word("Mute"), word("Unmute")];
        let solo = [word("Solo"), word("Stop soloing")];
        let volume = tree.add(
            card,
            Dial::new("Volume", volume_range(), |v| shown(v, "dB", true), 0.0)
                .about("How loud this drum is."),
        );
        let pan = Dial::new("Pan", pan_range(), pan_words, 0.0);
        let pan = tree.add(card, pan.about("Where this drum sits, from left to right."));
        let name_label = tree.add(card, Label::new("Name"));
        let name = tree.add(card, TextField::new("Name", "").bare());
        let cut_label = tree.add(card, Label::new("Cut off by"));
        let cut_by = tree.add(card, MenuButton::new(NOTHING, Vec::new()));
        let shared = shared_controls(tree, card);
        let widget = tree.get_mut::<Card>(card).expect("this widget is a card");
        widget.header = Header {
            name: Some(title),
            words: vec![mute[0], solo[0]],
            ..Header::default()
        };
        let mut this = Self {
            card,
            title,
            mute,
            solo,
            volume,
            pan,
            name,
            cut_by,
            others: Vec::new(),
            labels: [name_label, cut_label],
            shared,
            showing: Vec::new(),
        };
        this.show_cells(tree, Vec::new(), false);
        this
    }

    /// Puts below the top line what is for one pad, or for several. Returns whether that is
    /// a change.
    fn show_cells(&mut self, tree: &mut Tree, showing: Vec<usize>, several: bool) -> bool {
        let widget = tree.get_mut::<Card>(self.card);
        let widget = widget.expect("this widget is a card");
        let [name, cut_by] = self.labels;
        let mut cells = vec![Cell::Main(self.volume), Cell::Main(self.pan)];
        if several {
            cells.extend(showing.iter().map(|place| match self.shared[*place].cell {
                Cell::Main(id) => Cell::Main(id),
                Cell::Dial(id) => Cell::Dial(id),
                Cell::Menu { name, id } => Cell::Menu { name, id },
                Cell::Wide(id) => Cell::Wide(id),
                Cell::Pair(ids) => Cell::Pair(ids),
            }));
        } else {
            cells.push(Cell::Menu {
                name,
                id: self.name,
            });
            cells.push(Cell::Menu {
                name: cut_by,
                id: self.cut_by,
            });
        }
        let ids = |cells: &[Cell]| cells.iter().map(Cell::id).collect::<Vec<_>>();
        let changed = match &widget.body {
            Body::Controls { cells: old, .. } => ids(old) != ids(&cells),
            _ => true,
        };
        if changed {
            widget.body = Body::Controls {
                pictures: Vec::new(),
                cells,
                blocks: Vec::new(),
                more: false,
            };
        }
        self.showing = showing;
        changed
    }

    /// The widget of every sound control that several pads can share, shown or not.
    #[cfg(test)]
    pub fn shared_widgets(&self) -> impl Iterator<Item = WidgetId> {
        self.shared.iter().map(|shared| shared.cell.id())
    }

    /// The names and widgets of the sound controls that several pads show.
    #[cfg(test)]
    pub fn shared_shown(&self) -> Vec<(String, WidgetId)> {
        let showing = self.showing.iter().map(|place| &self.shared[*place]);
        showing
            .map(|shared| (shared.parameter.name.to_string(), shared.cell.id()))
            .collect()
    }

    /// Makes the card agree with this pad of the track. Returns whether anything changed.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        track: &Track,
        (id, pad): (PadId, &Pad),
        solo: bool,
    ) -> bool {
        let info = pad.info();
        let mut changed = self.show_cells(tree, Vec::new(), false);
        let title = tree.get_mut::<Name>(self.title);
        changed |= title
            .expect("this widget is a name")
            .show(&info.name, !info.muted);
        let dial = tree.get_mut::<Dial>(self.volume);
        changed |= dial
            .expect("this widget is a dial")
            .set_value(info.volume_db.into());
        let dial = tree.get_mut::<Dial>(self.pan);
        changed |= dial
            .expect("this widget is a dial")
            .set_value(f64::from(info.pan) * 100.0);
        let others: Vec<_> = track.pads().filter(|(other, _)| *other != id).collect();
        self.others = others.iter().map(|(other, _)| *other).collect();
        let items: Vec<_> = others
            .iter()
            .map(|(other, pad)| {
                MenuItem::new(pad.info().name.clone()).ticked(info.cut_by.contains(other))
            })
            .collect();
        let cutting: Vec<_> = others
            .iter()
            .filter(|(other, _)| info.cut_by.contains(other))
            .map(|(_, pad)| pad.info().name.as_str())
            .collect();
        let words = match cutting[..] {
            [] => NOTHING.to_owned(),
            [one] => one.to_owned(),
            _ => format!("{} pads", cutting.len()),
        };
        let menu = tree.get_mut::<MenuButton>(self.cut_by);
        let menu = menu.expect("this widget is a menu");
        if menu.items() != items {
            menu.set_items(items);
            changed = true;
        }
        if menu.shown()[0] != words {
            menu.set_label(words);
            changed = true;
        }
        changed | self.show_words(tree, info.muted, solo)
    }

    /// The buttons of the top line, for pads that are muted or soloed or not.
    fn show_words(&self, tree: &mut Tree, muted: bool, solo: bool) -> bool {
        let mut changed = false;
        let words = vec![self.mute[usize::from(muted)], self.solo[usize::from(solo)]];
        let card = tree.get_mut::<Card>(self.card);
        let card = card.expect("this widget is a card");
        if card.header.words != words {
            card.header.words = words;
            changed = true;
        }
        changed
    }

    /// Makes the card agree with several pads. The dials show the first one's values.
    /// `solo` is whether all of them are soloed. Returns whether anything changed.
    pub fn show_several(&mut self, tree: &mut Tree, pads: &[(PadId, &Pad)], solo: bool) -> bool {
        let Some((_, first)) = pads.first() else {
            return false;
        };
        let muted = pads.iter().all(|(_, pad)| pad.info().muted);
        let showing: Vec<_> = self
            .shared
            .iter()
            .enumerate()
            .filter(|(_, shared)| pads.iter().all(|(_, pad)| shared.on(pad.kind()).is_some()))
            .map(|(place, _)| place)
            .collect();
        let mut changed = self.show_cells(tree, showing, true);
        let title = tree.get_mut::<Name>(self.title);
        changed |= title
            .expect("this widget is a name")
            .show(&format!("{} pads", pads.len()), !muted);
        let info = first.info();
        let pan = f64::from(info.pan) * 100.0;
        for (id, value) in [(self.volume, info.volume_db.into()), (self.pan, pan)] {
            let dial = tree.get_mut::<Dial>(id).expect("this widget is a dial");
            changed |= dial.set_value(value);
        }
        for place in &self.showing {
            if let Some(control) = self.shared[*place].on(first.kind()) {
                changed |= control.show(tree, first.instrument().1, false).1;
            }
        }
        changed | self.show_words(tree, muted, solo)
    }

    /// The sound dials that show for several pads, each with its id on a pad of this kind.
    pub fn shared_dials<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = Control> + 'a {
        let shown = self.showing.iter().map(|place| &self.shared[*place]);
        shown.filter_map(move |shared| shared.on(kind))
    }

    /// The edits that an action asks for, to several pads. A dial moves each from where it
    /// was as far as it moved the first.
    pub fn respond_several(
        &self,
        id: WidgetId,
        action: &Action,
        pads: &[(PadId, &Pad)],
        start: &mut Start,
    ) -> Vec<Command> {
        let change = |change: &dyn Fn(usize, &mut PadInfo)| {
            let edits = pads.iter().enumerate().filter_map(|(i, (pad, found))| {
                let mut new = found.info().clone();
                change(i, &mut new);
                (new != *found.info()).then_some(Command::ChangePad(*pad, new))
            });
            edits.collect()
        };
        match *action {
            Action::Pressed if self.mute.contains(&id) => {
                let muted = !pads.iter().all(|(_, pad)| pad.info().muted);
                change(&|_, new| new.muted = muted)
            }
            Action::ValueChanged(value) if id == self.volume || id == self.pan => {
                let is_volume = id == self.volume;
                let (range, of): (_, fn(&PadInfo) -> f64) = if is_volume {
                    (volume_range(), |info| info.volume_db.into())
                } else {
                    (pan_range(), |info| (f64::from(info.pan) * 100.0).round())
                };
                let from = start.of(id, || {
                    let values = pads.iter().map(|(pad, found)| (*pad, of(found.info())));
                    values.collect()
                });
                let Some((_, first)) = from.first().copied() else {
                    return Vec::new();
                };
                change(&|i, new| {
                    let Some((_, own)) = from.get(i) else {
                        return;
                    };
                    let value = range.moved_as(*own, first, value);
                    if is_volume {
                        new.volume_db = value as f32;
                    } else {
                        new.pan = (value / 100.0) as f32;
                    }
                })
            }
            _ => self.turn_several(id, action, pads, start),
        }
    }

    /// The same for the sound controls.
    fn turn_several(
        &self,
        id: WidgetId,
        action: &Action,
        pads: &[(PadId, &Pad)],
        start: &mut Start,
    ) -> Vec<Command> {
        let shown = self.showing.iter().map(|place| &self.shared[*place]);
        let Some(shared) = shown.into_iter().find(|shared| shared.cell.id() == id) else {
            return Vec::new();
        };
        let each = pads.iter().filter_map(|(pad, found)| {
            let control = shared.on(found.kind())?;
            let (device, sound) = found.instrument();
            Some((*pad, control, device, sound))
        });
        match *action {
            Action::Chosen(item) => each
                .map(|(_, control, device, _)| control.set(item as f32, device))
                .collect(),
            Action::ValueChanged(value) => {
                let Some(range) = dial_range(&shared.parameter) else {
                    return Vec::new();
                };
                let from = start.of(id, || {
                    let values = each
                        .clone()
                        .map(|(pad, control, _, sound)| (pad, control.value(sound).into()));
                    values.collect()
                });
                let Some((_, first)) = from.first().copied() else {
                    return Vec::new();
                };
                each.zip(from)
                    .map(|((_, control, device, _), (_, own))| {
                        control.set(range.moved_as(*own, first, value) as f32, device)
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// The edit that an action asks for, to the pad with these settings.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        pad: PadId,
        info: &PadInfo,
    ) -> Option<Command> {
        let mut new = info.clone();
        match *action {
            Action::ValueChanged(value) if id == self.volume => new.volume_db = value as f32,
            Action::ValueChanged(value) if id == self.pan => new.pan = (value / 100.0) as f32,
            Action::Pressed if self.mute.contains(&id) => new.muted = !new.muted,
            Action::Chosen(item) if id == self.cut_by => {
                let other = *self.others.get(item)?;
                if !new.cut_by.remove(&other) {
                    new.cut_by.insert(other);
                }
            }
            _ => return None,
        }
        (new != *info).then_some(Command::ChangePad(pad, new))
    }
}

/// What to call the pad in a message.
pub fn pad_name(info: &PadInfo) -> String {
    short_name(&TrackInfo {
        name: info.name.clone(),
        color: info.color,
        volume_db: info.volume_db,
        pan: info.pan,
        muted: info.muted,
    })
}
