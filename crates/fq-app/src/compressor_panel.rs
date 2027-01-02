//! The compressor's card: a sentence that says what it does, the picture of the last four
//! seconds, Hear what sets it off, what it listens to, Match loudness, and two lines of dials.

use fq_devices::compressor::{
    ATTACK, AUTO_RELEASE, ID, KEEP_BASS_OUT, KEEP_HIGHS_OUT, LEVEL, LISTEN, RELEASE, STARTS_AT,
    STRENGTH,
};
use fq_devices::effect_presets::effect_presets;
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor, ParameterId};
use fq_model::{Chain, Command, DeviceId, Song, Sound};
use fq_ui::{
    button::Button,
    dial::{ARROW, Dial},
    menu::{MenuButton, MenuItem},
    tree::{Action, LayoutCtx, Size, Tree, WidgetId},
};

use crate::{
    control::{CELL, Cell, Control, dial_range, drop_in, shown},
    label::Label,
    sound_history::{FLOOR_DB, HistoryPicture},
    sound_panel::Shown,
    usual_names::also_called,
};

/// The width of the card, and of the card of a low panel.
const WIDTH: f32 = 416.0;
const LOW_WIDTH: f32 = 624.0;
/// Of the words, the picture and the buttons in a low panel.
const LOW_COLUMN: f32 = 216.0;
const SIDE: f32 = 16.0;
const WORDS: f32 = 20.0;
const BUTTONS: f32 = 28.0;
const GAP: f32 = 8.0;
/// Between one button and the one below it.
const CLOSE: f32 = 4.0;
/// The lowest picture that is still worth having above everything else.
const LEAST_PICTURE: f32 = 76.0;
const DIALS_ACROSS: usize = 5;
/// Both lines of dials.
const DIALS: f32 = 2.0 * CELL + GAP;
/// The most that Match loudness turns Level, up or down, in dB.
const MOST_MATCHED_DB: f64 = 12.0;

const LISTEN_HELP: &str = "Hear only the sound that sets it off";
const MATCH_HELP: &str = "Set Level so that it is as loud as without the compressor";
const NOT_YET: &str = "Play the song first";
const LISTENS_HELP: &str = "Which sound makes it turn this one down, such as a kick drum";
const OWN: &str = "This track";
const DUCK: &str = "Duck to the kick";

/// What a press on one of the buttons asks for.
#[derive(Debug)]
pub enum Press {
    Listen,
    /// Set Level to this.
    Match(Command),
}

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub words: WidgetId,
    pub picture: WidgetId,
    pub listen: WidgetId,
    /// The list of what it can listen to.
    pub source: WidgetId,
    /// What each item of that list stands for.
    sources: Vec<Option<Chain>>,
    pub matching: WidgetId,
    /// Each dial or list, with its name if that is a widget of its own.
    pub cells: Vec<(Option<WidgetId>, WidgetId)>,
    /// Listen is on.
    listening: bool,
    /// The picture holds a sound, so Match loudness can be pressed.
    ready: bool,
}

fn listen_button(on: bool) -> Button {
    let button = Button::new("Hear what sets it off")
        .width(f32::INFINITY)
        .about(LISTEN_HELP);
    if on { button.primary() } else { button }
}

fn match_button(ready: bool) -> Button {
    let button = Button::new("Match loudness").width(f32::INFINITY);
    if ready {
        button.about(MATCH_HELP)
    } else {
        button.about(NOT_YET).disabled()
    }
}

/// A value of Starts at, such as "−20 dB".
fn decibels(value: f64) -> String {
    let text = shown(value, "dB", false);
    text.replace(".0 dB", " dB")
}

/// Such as "3:1", or "1.5:1" below 10 when it is not whole.
fn ratio(value: f64) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    if tenths < 10.0 && tenths.fract() != 0.0 {
        format!("{tenths:.1}:1")
    } else {
        format!("{value:.0}:1")
    }
}

/// With one decimal below 10 ms, such as "0.5 ms".
fn attack(value: f64) -> String {
    if (value * 10.0).round() < 100.0 {
        format!("{value:.1} ms")
    } else {
        shown(value, "ms", false)
    }
}

fn highs(value: f64) -> String {
    if value >= 20_000.0 {
        "Off".into()
    } else {
        shown(value, "Hz", false)
    }
}

/// The name of a track or a pad, as its own and as it reads in the list.
fn names(song: &Song, chain: Chain) -> Option<(String, String)> {
    match chain {
        Chain::Track(id) => {
            let name = song.track(id)?.info().name.clone();
            Some((name.clone(), name))
        }
        Chain::Pad(id) => {
            let (_, track) = (song.tracks()).find(|(_, t)| t.pads().any(|(pad, _)| pad == id))?;
            let name = song.pad(id)?.info().name.clone();
            let listed = format!("{name} on {}", track.info().name);
            Some((name, listed))
        }
    }
}

/// What the effect can listen to, in the order of the list: its own track, the others, and
/// the drum pads.
fn sources(song: &Song, effect: DeviceId) -> Vec<Option<Chain>> {
    let tracks = song.tracks().map(|(id, _)| Chain::Track(id));
    let pads = song.tracks().flat_map(|(_, track)| track.pads());
    let all = tracks.chain(pads.map(|(id, _)| Chain::Pad(id)));
    let others = all.filter(|chain| song.can_listen(effect, *chain));
    [None].into_iter().chain(others.map(Some)).collect()
}

/// Such as "Listens to Kick".
fn listens_to(song: &Song, effect: DeviceId) -> String {
    let link = song.links().get(&effect).copied();
    let name = link.and_then(|chain| names(song, chain));
    let name = name.map_or_else(|| "this track".into(), |(name, _)| name);
    format!("Listens to {name}")
}

/// Choosing "Duck to the kick" also has the compressor listen to the kick, if it listens to
/// its own track and the song has a drum pad or a track with "kick" in its name.
pub fn listen_to_the_kick(song: &Song, edits: &mut Vec<Command>) {
    let duck = effect_presets(ID).iter().find(|p| p.name == DUCK);
    let chosen = edits.iter().find_map(|edit| match *edit {
        Command::SetPreset(effect, Some(preset)) => {
            let is_duck = duck.is_some_and(|duck| duck.id.0 == preset.0);
            let effect_is = song.effect(effect).is_some_and(|e| e.kind() == ID);
            (is_duck && effect_is).then_some(effect)
        }
        _ => None,
    });
    let Some(effect) = chosen else { return };
    if song.links().contains_key(&effect) {
        return;
    }
    let pads = song.tracks().flat_map(|(_, track)| track.pads());
    let pads = pads.map(|(id, _)| Chain::Pad(id));
    let all = pads.chain(song.tracks().map(|(id, _)| Chain::Track(id)));
    let mut kicks = all.filter(|chain| {
        let name = names(song, *chain);
        name.is_some_and(|(name, _)| name.to_lowercase().contains("kick"))
    });
    if let Some(kick) = kicks.find(|kick| song.can_listen(effect, *kick)) {
        edits.push(Command::SetListens(effect, Some(kick)));
    }
}

fn bass(value: f64) -> String {
    if value <= 20.0 {
        "Off".into()
    } else {
        shown(value, "Hz", false)
    }
}

/// How the values of this control read, if not as other controls' do.
fn own_words(id: ParameterId) -> Option<fn(f64) -> String> {
    match id {
        STARTS_AT => Some(decibels),
        STRENGTH => Some(ratio),
        ATTACK => Some(attack),
        KEEP_BASS_OUT => Some(bass),
        KEEP_HIGHS_OUT => Some(highs),
        _ => None,
    }
}

/// What it does, for the line above the picture.
fn says(starts_at: f32, strength: f32) -> String {
    if ratio(strength.into()) == "1:1" {
        "Changes nothing at 1:1".into()
    } else {
        let level = decibels(starts_at.into());
        format!("Turns down what is louder than {level}")
    }
}

/// The Level that makes the sound as loud as it came in, from the energy of both.
pub fn matched([before, after]: [f64; 2]) -> Option<f32> {
    (before > 0.0 && after > 0.0).then(|| {
        let db = 10.0 * (before / after).log10();
        let db = db.clamp(-MOST_MATCHED_DB, MOST_MATCHED_DB);
        ((db * 10.0).round() / 10.0) as f32
    })
}

impl Parts {
    /// Adds the widgets below `card`, and their controls to `shown`.
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        shown: &mut Shown,
    ) -> Self {
        let words = tree.add(card, Label::heading(""));
        let picture = tree.add(card, HistoryPicture::default());
        let listen = tree.add(card, listen_button(false));
        let source = MenuButton::new("Listen to", Vec::new()).about(LISTENS_HELP);
        let source = tree.add(card, source.width(f32::INFINITY));
        let matching = tree.add(card, match_button(false));
        // Listen is a button, and songs never store it.
        let parameters = device.parameters.iter().filter(|p| p.id != LISTEN);
        let cells = parameters.map(|parameter| {
            let (name, control) = cell(tree, card, parameter);
            let id = control.id;
            shown.controls.push(control);
            (name, id)
        });
        Self {
            words,
            picture,
            listen,
            source,
            sources: Vec::new(),
            matching,
            cells: cells.collect(),
            listening: false,
            ready: false,
        }
    }

    /// Makes the words, the picture and Release agree with the sound. The dials are shown
    /// with other devices'. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, shown: &Shown, sound: &Sound, color: u8) -> bool {
        let starts_at = shown.value(sound, STARTS_AT);
        let words = says(starts_at, shown.value(sound, STRENGTH));
        let label = tree.get_mut::<Label>(self.words);
        let mut changed = label.expect("this widget is the sentence").set(&words);
        changed |= picture_of(tree, self.picture).show(starts_at, color);
        let is_auto = shown.value(sound, AUTO_RELEASE) >= 0.5;
        let release = shown.controls.iter().find(|c| c.parameter.id == RELEASE);
        changed |= release.is_some_and(|release| release.set_faint(tree, is_auto));
        changed
    }

    /// Makes the list agree with the song. Returns whether anything changed.
    pub fn show_source(&mut self, tree: &mut Tree, song: &Song, effect: DeviceId) -> bool {
        self.sources = sources(song, effect);
        let link = song.links().get(&effect).copied();
        let items = self.sources.iter().map(|source| {
            let name = source.and_then(|chain| names(song, chain));
            let name = name.map_or_else(|| OWN.into(), |(_, listed)| listed);
            MenuItem::new(name).ticked(*source == link)
        });
        let items: Vec<_> = items.collect();
        let face = listens_to(song, effect);
        let list = tree.get_mut::<MenuButton>(self.source);
        let list = list.expect("this widget is a list");
        let mut changed = false;
        if list.items() != items {
            list.set_items(items);
            changed = true;
        }
        if list.face() != Some(&face) {
            list.set_face(face);
            changed = true;
        }
        changed
    }

    /// The edit that a choice in the list asks for.
    pub fn choose_source(
        &self,
        id: WidgetId,
        action: &Action,
        device: DeviceId,
    ) -> Option<Command> {
        let Action::Chosen(item) = *action else {
            return None;
        };
        (id == self.source).then_some(())?;
        let source = self.sources.get(item)?;
        Some(Command::SetListens(device, *source))
    }

    /// Makes Listen blue while it is on. Returns whether that is a change.
    pub fn set_listening(&mut self, tree: &mut Tree, on: bool) -> bool {
        if self.listening == on {
            return false;
        }
        self.listening = on;
        let button = tree.get_mut::<Button>(self.listen);
        *button.expect("this widget is a button") = listen_button(on);
        true
    }

    /// Lets Match loudness be pressed once the picture holds a sound. Returns whether that is
    /// a change.
    pub fn follow_picture(&mut self, tree: &mut Tree) -> bool {
        let ready = picture_of(tree, self.picture).has_sound();
        if self.ready == ready {
            return false;
        }
        self.ready = ready;
        let button = tree.get_mut::<Button>(self.matching);
        *button.expect("this widget is a button") = match_button(ready);
        true
    }

    /// What a press on a button asks for.
    pub fn press(
        &self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        shown: &Shown,
        device: DeviceId,
    ) -> Option<Press> {
        (*action == Action::Pressed).then_some(())?;
        if id == self.listen {
            return Some(Press::Listen);
        }
        (id == self.matching).then_some(())?;
        let picture = tree.get::<HistoryPicture>(self.picture)?;
        let level = matched(picture.history.energies())?;
        shown.set(LEVEL, level, device).map(Press::Match)
    }

    /// The edit that the picture asks for. `usual` is what Starts at goes back to.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        (shown, sound): (&Shown, &Sound),
        device: DeviceId,
        usual: impl Fn(ParameterId) -> Option<f32>,
    ) -> Option<Command> {
        (id == self.picture).then_some(())?;
        let value = match *action {
            Action::PointMoved(_, [_, y]) => ((FLOOR_DB * (1.0 - y)) * 10.0).round() / 10.0,
            Action::PointReset(_) => usual(STARTS_AT)?,
            Action::PointStepped(_, [_, way]) => {
                let range = dial_range(shown.parameter(STARTS_AT)?)?;
                let value = shown.value(sound, STARTS_AT).into();
                range.stepped(value, f64::from(way) * ARROW) as f32
            }
            _ => return None,
        };
        shown.set(STARTS_AT, value, device)
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        const ROWS: f32 = 3.0 * BUTTONS + 2.0 * CLOSE;
        let stacked = inside - (WORDS + GAP + GAP + ROWS + GAP + DIALS);
        let is_low = stacked < LEAST_PICTURE;
        let (width, column, picture) = if is_low {
            let picture = inside - (WORDS + GAP + GAP + ROWS);
            (LOW_WIDTH, LOW_COLUMN, picture.max(0.0))
        } else {
            (WIDTH, WIDTH - 2.0 * SIDE, stacked)
        };
        let mut y = top;
        drop_in(ctx, self.words, Size::new(column, WORDS), SIDE, y);
        y += WORDS + GAP;
        drop_in(ctx, self.picture, Size::new(column, picture), SIDE, y);
        y += picture + GAP;
        // Each has a line to itself, so that a long name shows.
        for button in [self.listen, self.source, self.matching] {
            drop_in(ctx, button, Size::new(column, BUTTONS), SIDE, y);
            y += BUTTONS + CLOSE;
        }
        let (left, room, mut y) = if is_low {
            // Half the usual space on each side, so that the names of five dials show.
            let left = SIDE + LOW_COLUMN + SIDE / 2.0;
            (left, LOW_WIDTH - left - SIDE / 2.0, top)
        } else {
            (SIDE, column, y + GAP - CLOSE)
        };
        let each = room / DIALS_ACROSS as f32;
        for line in self.cells.chunks(DIALS_ACROSS) {
            for (i, (name, id)) in line.iter().enumerate() {
                let x = left + i as f32 * each;
                let cell = match *name {
                    Some(name) => Cell::Menu { name, id: *id },
                    None => Cell::Dial(*id),
                };
                // Close together, so that the longest name shows with five across.
                let inset = 0.5;
                cell.lay_out(ctx, each - 2.0 * inset, x + inset, y);
            }
            y += CELL + GAP;
        }
        width
    }
}

fn picture_of(tree: &mut Tree, id: WidgetId) -> &mut HistoryPicture {
    let picture = tree.get_mut::<HistoryPicture>(id);
    picture.expect("this widget is the picture")
}

/// A control's widget, and that of its name if it is a list.
fn cell(
    tree: &mut Tree,
    card: WidgetId,
    parameter: &ParameterDescriptor,
) -> (Option<WidgetId>, Control) {
    let own = own_words(parameter.id).zip(dial_range(parameter));
    if let Some((words, range)) = own {
        let about = parameter.help.clone().unwrap_or_default();
        let also = also_called(ID, parameter.id).unwrap_or_default();
        let dial = Dial::new(&*parameter.name, range, words, range.default);
        let id = tree.add(card, dial.about(about).also(also).small());
        return (None, Control::new(id, parameter));
    }
    let (cell, control) = Cell::new(tree, card, ID, parameter);
    let name = match cell {
        Cell::Menu { name, .. } => Some(name),
        _ => None,
    };
    (name, control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_it_does() {
        for (starts_at, strength, expected) in [
            (-20.0, 3.0, "Turns down what is louder than −20 dB"),
            (-23.4, 1.5, "Turns down what is louder than −23.4 dB"),
            (0.0, 20.0, "Turns down what is louder than 0 dB"),
            (-20.0, 1.0, "Changes nothing at 1:1"),
        ] {
            assert_eq!(says(starts_at, strength), expected);
        }
    }

    #[test]
    fn values_read_as_the_ticket_says() {
        for (value, expected) in [(1.0, "1:1"), (1.5, "1.5:1"), (3.0, "3:1"), (20.0, "20:1")] {
            assert_eq!(ratio(value), expected);
        }
        assert_eq!(ratio(2.98), "3:1");
        assert_eq!(ratio(12.4), "12:1");
        for (value, expected) in [(0.1, "0.1 ms"), (9.9, "9.9 ms"), (10.0, "10 ms")] {
            assert_eq!(attack(value), expected);
        }
        assert_eq!(attack(9.97), "10 ms");
        assert_eq!((bass(20.0), bass(21.0)), ("Off".into(), "21 Hz".into()));
    }

    #[test]
    fn match_loudness_gives_back_what_was_taken() {
        assert_eq!(matched([2.0, 1.0]), Some(3.0));
        assert_eq!(matched([1.0, 2.0]), Some(-3.0));
        assert_eq!(matched([1_000.0, 1.0]), Some(12.0));
        assert_eq!(matched([1.0, 1_000.0]), Some(-12.0));
        assert_eq!(matched([0.0, 0.0]), None);
        assert_eq!(matched([1.0, 0.0]), None);
    }
}
