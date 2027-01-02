//! The first card of a drum pad: its name, mute, solo, volume, pan and what cuts it off.

use fq_model::{Command, Pad, PadId, PadInfo, Track, TrackInfo};
use fq_ui::{
    dial::{Dial, DialRange},
    menu::{MenuButton, MenuItem},
    text_field::TextField,
    tree::{Action, Tree, WidgetId},
};

use crate::{
    card::{Body, Card, Header, Name},
    control::{Cell, shown},
    label::Label,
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
        let range = DialRange {
            min: TrackInfo::SILENT_DB.into(),
            max: TrackInfo::LOUDEST_DB.into(),
            default: 0.0,
            exponential: false,
            whole: false,
        };
        let volume = tree.add(
            card,
            Dial::new("Volume", range, |v| shown(v, "dB", true), 0.0)
                .about("How loud this drum is."),
        );
        let range = DialRange {
            min: -100.0,
            max: 100.0,
            default: 0.0,
            exponential: false,
            whole: true,
        };
        let pan = Dial::new("Pan", range, pan_words, 0.0);
        let pan = tree.add(card, pan.about("Where this drum sits, from left to right."));
        let name_label = tree.add(card, Label::new("Name"));
        let name = tree.add(card, TextField::new("Name", "").bare());
        let cut_label = tree.add(card, Label::new("Cut off by"));
        let cut_by = tree.add(card, MenuButton::new(NOTHING, Vec::new()));
        let widget = tree.get_mut::<Card>(card).expect("this widget is a card");
        widget.header = Header {
            name: Some(title),
            words: vec![mute[0], solo[0]],
            ..Header::default()
        };
        widget.body = Body::Controls {
            pictures: Vec::new(),
            cells: vec![
                Cell::Main(volume),
                Cell::Main(pan),
                Cell::Menu {
                    name: name_label,
                    id: name,
                },
                Cell::Menu {
                    name: cut_label,
                    id: cut_by,
                },
            ],
            blocks: Vec::new(),
            more: false,
        };
        Self {
            card,
            title,
            mute,
            solo,
            volume,
            pan,
            name,
            cut_by,
            others: Vec::new(),
        }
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
        let title = tree.get_mut::<Name>(self.title);
        let mut changed = title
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
        let words = vec![
            self.mute[usize::from(info.muted)],
            self.solo[usize::from(solo)],
        ];
        let card = tree.get_mut::<Card>(self.card);
        let card = card.expect("this widget is a card");
        if card.header.words != words {
            card.header.words = words;
            changed = true;
        }
        changed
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
