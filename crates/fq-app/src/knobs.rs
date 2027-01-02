//! Which knobs and buttons on a MIDI keyboard do what here, and when a knob's turn takes
//! hold.
//!
//! A knob is linked to what a control means, such as "the volume of the chosen track", and not
//! to one widget, so the same knob moves the same control on whichever track is chosen. The
//! links are kept for this computer, in a small file of their own.

use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

use fq_platform::midi::{MidiEvent, MidiMessage, MidiSourceId};

/// Holds the links, one on each line.
const FILE: &str = "knobs.txt";
/// The modulation wheel and the sustain pedal have jobs of their own, so linking one is
/// asked about first.
const ASKED_FIRST: [u8; 2] = [1, 64];
/// Numbers from here up are not knobs. MIDI uses them to tell instruments to stop.
const FIRST_COMMAND: u8 = 120;
/// A knob this close to a control's place has reached it.
const NEAR: f64 = 1.0 / 127.0;
/// A control this close to where a knob left it is still held by that knob.
const SAME: f64 = 1e-3;

/// A knob of a keyboard. The system gives a keyboard the same source each time it connects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knob {
    pub source: MidiSourceId,
    pub channel: u8,
    pub controller: u8,
}

/// A knob or button of a keyboard that sends notes or a controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    pub source: MidiSourceId,
    pub channel: u8,
    /// The note or the controller.
    pub number: u8,
    pub note: bool,
}

impl Button {
    /// Its own number among all buttons and controllers, which is never 0.
    pub fn code(self) -> u64 {
        1 << 63
            | u64::from(self.source.0 as u32) << 16
            | u64::from(self.channel) << 9
            | u64::from(self.note) << 8
            | u64::from(self.number)
    }
}

impl Knob {
    /// The same as a button, which is how a controller that sends a press is linked.
    pub fn button(self) -> Button {
        Button {
            source: self.source,
            channel: self.channel,
            number: self.controller,
            note: false,
        }
    }

    /// Whether it has a job of its own, so that linking it is asked about first.
    pub fn is_asked_first(self) -> bool {
        ASKED_FIRST.contains(&self.controller)
    }
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Play,
    Record,
    Loop,
}

impl Does {
    pub const ALL: [Self; 3] = [Self::Play, Self::Record, Self::Loop];

    pub fn name(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::Record => "Record",
            Self::Loop => "Loop",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Play => "play",
            Self::Record => "record",
            Self::Loop => "loop",
        }
    }
}

/// How a knob says that it moved. The three kinds without ends are the usual ways of
/// sending a turn and how far it went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Not yet seen.
    #[default]
    Auto,
    /// It has two ends, and sends where it is.
    Ends,
    /// 1 is a click up and 127 a click down.
    EndlessA,
    /// 65 is a click up and 63 a click down.
    EndlessB,
    /// 1 is a click up and 65 a click down.
    EndlessC,
}

impl Kind {
    /// Those that can be chosen.
    pub const CHOICES: [Self; 4] = [Self::Ends, Self::EndlessA, Self::EndlessB, Self::EndlessC];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "Not yet seen",
            Self::Ends => "With ends",
            Self::EndlessA => "Endless A",
            Self::EndlessB => "Endless B",
            Self::EndlessC => "Endless C",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Ends => "ends",
            Self::EndlessA => "a",
            Self::EndlessB => "b",
            Self::EndlessC => "c",
        }
    }

    fn read(word: &str) -> Option<Self> {
        let all = [Self::Auto].into_iter().chain(Self::CHOICES);
        all.into_iter().find(|kind| kind.word() == word)
    }

    /// How many steps up, or down if negative, an endless knob's value says.
    pub fn steps(self, value: u8) -> i32 {
        let value = i32::from(value.min(127));
        match self {
            Self::Auto | Self::Ends => 0,
            Self::EndlessA if value < 64 => value,
            Self::EndlessA => value - 128,
            Self::EndlessB => value - 64,
            Self::EndlessC if value < 64 => value,
            Self::EndlessC => 64 - value,
        }
    }
}

/// How many turns, none the same as the one before, say that a knob has ends.
const DIFFERENT: usize = 5;

/// What kind of knob sent these values, or `None` while they could be more than one.
///
/// A knob with ends sends where it is, which is different each time. An endless one sends a
/// small step, which comes again and again.
fn kind_of(seen: &[u8]) -> Option<Kind> {
    let near_zero = |v: &u8| (1..=7).contains(v);
    let under_the_middle = |v: &u8| (57..=63).contains(v);
    let over_the_middle = |v: &u8| (65..=71).contains(v);
    let near_the_top = |v: &u8| *v >= 121;
    let a_step =
        |v: &u8| near_zero(v) || under_the_middle(v) || over_the_middle(v) || near_the_top(v);
    if !seen.iter().all(a_step) {
        return Some(Kind::Ends);
    }
    let repeated = seen.windows(2).any(|pair| pair[0] == pair[1]);
    let [zero, under, over, top] = [
        seen.iter().any(near_zero),
        seen.iter().any(under_the_middle),
        seen.iter().any(over_the_middle),
        seen.iter().any(near_the_top),
    ];
    let kind = match (zero, under, over, top) {
        // Both ways.
        (true, false, false, true) => Kind::EndlessA,
        (false, true, true, false) => Kind::EndlessB,
        (true, false, true, false) => Kind::EndlessC,
        (true, false, false, false) if repeated => Kind::EndlessA,
        (false, false, false, true) if repeated => Kind::EndlessA,
        (false, true, false, false) if repeated => Kind::EndlessB,
        // Up in B, or down in C. A knob is usually turned up first.
        (false, false, true, false) if repeated => Kind::EndlessB,
        _ if seen.len() >= DIFFERENT => Kind::Ends,
        _ => return None,
    };
    Some(kind)
}

/// What the MIDI thread tells the window about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Turned(Turned),
    /// A key that may be a button was pressed this hard.
    Key(Button, u8),
}

/// The most notes and controllers that can be kept from the instruments.
const MOST_TAKEN: usize = 256;

/// Which notes and controllers do something here, so that the instruments do not get them.
/// The window writes this and the MIDI thread reads it, without waiting or memory.
#[derive(Debug)]
pub struct Taken {
    codes: [AtomicU64; MOST_TAKEN],
    /// A button is waited for, so no key plays.
    waiting: AtomicBool,
    /// A knob or a button is waited for, so no control moves a track's level.
    linking: AtomicBool,
}

impl Default for Taken {
    fn default() -> Self {
        Self {
            codes: std::array::from_fn(|_| AtomicU64::new(0)),
            waiting: AtomicBool::new(false),
            linking: AtomicBool::new(false),
        }
    }
}

impl Taken {
    pub fn set(&self, codes: impl Iterator<Item = u64>, waiting: bool) {
        let mut codes = codes;
        for slot in &self.codes {
            slot.store(codes.next().unwrap_or(0), Ordering::Relaxed);
        }
        self.waiting.store(waiting, Ordering::Relaxed);
    }

    /// Real-time safe.
    pub fn holds(&self, button: Button) -> bool {
        let code = button.code();
        let mut codes = self.codes.iter();
        codes.any(|slot| slot.load(Ordering::Relaxed) == code)
    }

    pub fn set_linking(&self, linking: bool) {
        self.linking.store(linking, Ordering::Relaxed);
    }

    /// Real-time safe.
    pub fn is_linking(&self) -> bool {
        self.linking.load(Ordering::Relaxed)
    }

    /// Real-time safe.
    pub fn is_waiting(&self) -> bool {
        self.waiting.load(Ordering::Relaxed)
    }
}

/// How a turn moves its control.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    /// To this place.
    To(f64),
    /// This many arrow-key steps up, or down if negative.
    Step(i32),
}

/// A knob moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turned {
    pub knob: Knob,
    /// From 0 to 127.
    pub value: u8,
}

/// `None` for anything that is not a controller that can be linked. Real-time safe.
pub fn turned(event: MidiEvent) -> Option<Turned> {
    let MidiMessage::ControlChange {
        channel,
        controller,
        value,
    } = event.message
    else {
        return None;
    };
    (controller < FIRST_COMMAND).then_some(Turned {
        knob: Knob {
            source: event.source,
            channel,
            controller,
        },
        value,
    })
}

/// How far along a control a knob's value is, from 0 to 1. The middle of the knob, 64, is
/// exactly the middle of the control, so that pan can come back to the middle.
pub fn place(value: u8) -> f64 {
    let value = f64::from(value.min(127));
    if value <= 64.0 {
        value / 128.0
    } else {
        0.5 + (value - 64.0) / 126.0
    }
}

/// What a knob moves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A control of this type of instrument, by its permanent number.
    Instrument {
        kind: String,
        control: u32,
    },
    /// A control of this type of effect.
    Effect {
        kind: String,
        control: u32,
    },
    PadVolume,
    PadPan,
    TrackVolume,
    TrackPan,
    MainVolume,
    /// How loud files are when they are tried.
    PreviewVolume,
    /// A slider of the Reshape panel, by its name.
    Reshape(String),
}

impl Target {
    /// As in the file. Only a slider's name has spaces, so it comes last.
    fn write(&self) -> String {
        match self {
            Self::Instrument { kind, control } => format!("instrument {kind} {control}"),
            Self::Effect { kind, control } => format!("effect {kind} {control}"),
            Self::PadVolume => "pad_volume".into(),
            Self::PadPan => "pad_pan".into(),
            Self::TrackVolume => "track_volume".into(),
            Self::TrackPan => "track_pan".into(),
            Self::MainVolume => "main_volume".into(),
            Self::PreviewVolume => "preview_volume".into(),
            Self::Reshape(name) => format!("reshape {name}"),
        }
    }

    fn read(text: &str) -> Option<Self> {
        let (what, rest) = text.split_once(' ').unwrap_or((text, ""));
        let device = || {
            let (kind, control) = rest.split_once(' ')?;
            Some((kind.to_owned(), control.parse().ok()?))
        };
        Some(match what {
            "instrument" => device().map(|(kind, control)| Self::Instrument { kind, control })?,
            "effect" => device().map(|(kind, control)| Self::Effect { kind, control })?,
            "reshape" if !rest.is_empty() => Self::Reshape(rest.into()),
            "pad_volume" if rest.is_empty() => Self::PadVolume,
            "pad_pan" if rest.is_empty() => Self::PadPan,
            "track_volume" if rest.is_empty() => Self::TrackVolume,
            "track_pan" if rest.is_empty() => Self::TrackPan,
            "main_volume" if rest.is_empty() => Self::MainVolume,
            "preview_volume" if rest.is_empty() => Self::PreviewVolume,
            _ => return None,
        })
    }
}

struct Link {
    knob: Knob,
    target: Target,
    /// Where the knob was last heard from.
    last: Option<f64>,
    /// Where its latest turn left the control.
    left: Option<f64>,
    kind: Kind,
    /// The user chose the kind, so nothing that is heard changes it.
    chosen: bool,
    /// What it sent while its kind was not known.
    seen: Vec<u8>,
    /// The first of those was the turn that linked it, which moves nothing.
    linked_by_first: bool,
    /// Where the control is when the knob is at its lowest and at its highest.
    range: [f64; 2],
}

impl Link {
    fn new(knob: Knob, target: Target) -> Self {
        Self {
            knob,
            target,
            last: None,
            left: None,
            kind: Kind::Auto,
            chosen: false,
            seen: Vec::new(),
            linked_by_first: false,
            range: [0.0, 1.0],
        }
    }

    /// Where a knob with ends puts the control.
    fn along(&self, value: u8) -> f64 {
        let [low, high] = self.range;
        let place = place(value);
        low * (1.0 - place) + high * place
    }

    fn steps(&self, steps: i32) -> Move {
        let turned_round = self.range[1] < self.range[0];
        Move::Step(if turned_round { -steps } else { steps })
    }

    /// Takes in a turn of a knob whose kind may still be unknown. Returns the steps that
    /// it has now made, if it turns out to be endless.
    fn learn(&mut self, value: u8) -> Option<i32> {
        match self.kind {
            Kind::Auto => {
                self.seen.push(value);
                self.kind = kind_of(&self.seen).unwrap_or(Kind::Auto);
                if matches!(self.kind, Kind::Auto | Kind::Ends) {
                    return None;
                }
                let turns = self.seen.iter().skip(usize::from(self.linked_by_first));
                let steps = turns.map(|v| self.kind.steps(*v)).sum();
                Some(steps)
            }
            Kind::EndlessA | Kind::EndlessB if !self.chosen => {
                // Only C sends both a step near 0 and one just over the middle.
                let other = match self.kind {
                    Kind::EndlessA => 65..=71,
                    _ => 1..=7,
                };
                if other.contains(&value) {
                    self.kind = Kind::EndlessC;
                }
                Some(self.kind.steps(value))
            }
            Kind::Ends => None,
            kind => Some(kind.steps(value)),
        }
    }
}

/// A button and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
    pub button: Button,
    /// What a controller sends when it is pressed. Notes send any loudness.
    pub value: u8,
    pub does: Does,
}

/// Every link. A knob moves one control, and a control has one knob. A button does one
/// thing, and a thing has one button.
#[derive(Default)]
pub struct Links {
    links: Vec<Link>,
    presses: Vec<Press>,
}

impl Links {
    /// Links this knob, which was just heard at `value`. Any other link of the knob or of
    /// the control goes.
    pub fn connect(&mut self, turned: Turned, target: Target) {
        self.links
            .retain(|link| link.knob != turned.knob && link.target != target);
        let button = turned.knob.button();
        self.presses.retain(|press| press.button != button);
        let mut link = Link::new(turned.knob, target);
        link.last = Some(place(turned.value));
        link.linked_by_first = true;
        link.learn(turned.value);
        self.links.push(link);
    }

    /// Links this button, which was just pressed, to `does`.
    pub fn connect_button(&mut self, button: Button, value: u8, does: Does) {
        self.presses
            .retain(|press| press.button != button && press.does != does);
        self.links
            .retain(|link| link.knob.button() != button || button.note);
        self.presses.push(Press {
            button,
            value,
            does,
        });
    }

    /// What this button does, if this is a press of it. A controller also sends its release,
    /// which is not.
    pub fn pressed(&self, button: Button, value: u8) -> Option<Does> {
        let mut presses = self.presses.iter();
        let press = presses.find(|press| press.button == button)?;
        (button.note || press.value == value).then_some(press.does)
    }

    /// Whether this button does something, pressed or not.
    pub fn is_button(&self, button: Button) -> bool {
        self.presses.iter().any(|press| press.button == button)
    }

    pub fn presses(&self) -> &[Press] {
        &self.presses
    }

    pub fn disconnect_button(&mut self, button: Button) -> bool {
        let before = self.presses.len();
        self.presses.retain(|press| press.button != button);
        self.presses.len() != before
    }

    /// Every knob, what it moves, and its kind, in the order they were linked.
    pub fn knobs(&self) -> impl Iterator<Item = (Knob, &Target, Kind)> {
        self.links
            .iter()
            .map(|link| (link.knob, &link.target, link.kind))
    }

    /// The codes of every note and controller that does something here.
    pub fn codes(&self) -> impl Iterator<Item = u64> + '_ {
        // Buttons first, so that they are kept even if the knobs were ever to fill the rest.
        let presses = self.presses.iter().map(|press| press.button.code());
        presses.chain(self.links.iter().map(|link| link.knob.button().code()))
    }

    pub fn kind(&self, target: &Target) -> Option<Kind> {
        let link = self.links.iter().find(|link| link.target == *target)?;
        Some(link.kind)
    }

    pub fn choose_kind(&mut self, target: &Target, kind: Kind) {
        if let Some(link) = self.links.iter_mut().find(|link| link.target == *target) {
            link.kind = kind;
            link.chosen = true;
            link.seen.clear();
            (link.last, link.left) = (None, None);
        }
    }

    /// Where the control is when the knob is at its lowest and highest.
    pub fn range(&self, target: &Target) -> Option<[f64; 2]> {
        let link = self.links.iter().find(|link| link.target == *target)?;
        Some(link.range)
    }

    pub fn set_range(&mut self, target: &Target, [low, high]: [f64; 2]) {
        if let Some(link) = self.links.iter_mut().find(|link| link.target == *target) {
            link.range = [low.clamp(0.0, 1.0), high.clamp(0.0, 1.0)];
            (link.last, link.left) = (None, None);
        }
    }

    /// Returns whether there was a link.
    pub fn disconnect(&mut self, target: &Target) -> bool {
        let before = self.links.len();
        self.links.retain(|link| link.target != *target);
        self.links.len() != before
    }

    pub fn is_linked(&self, target: &Target) -> bool {
        self.links.iter().any(|link| link.target == *target)
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.presses.is_empty()
    }

    pub fn target(&self, knob: Knob) -> Option<&Target> {
        let link = self.links.iter().find(|link| link.knob == knob)?;
        Some(&link.target)
    }

    /// Takes in where a knob is now, while its control is at `at`. Returns how the control
    /// should move, or `None` while a knob with ends has not reached it, so that nothing
    /// jumps. An endless knob moves it at once.
    pub fn turn(&mut self, turned: Turned, at: f64) -> Option<Move> {
        let link = self
            .links
            .iter_mut()
            .find(|link| link.knob == turned.knob)?;
        let to = link.along(turned.value);
        if let Some(steps) = link.learn(turned.value) {
            return (steps != 0).then(|| link.steps(steps));
        }
        if link.kind == Kind::Auto {
            link.last = Some(to);
            return None;
        }
        let held = link.left.is_some_and(|left| (left - at).abs() < SAME);
        // A control that is past an end of the knob's range is reached at that end.
        let [a, b] = link.range;
        let at = at.clamp(a.min(b), a.max(b));
        let reached = (to - at).abs() <= NEAR;
        let passed = link.last.is_some_and(|last| (last - at) * (to - at) <= 0.0);
        link.last = Some(to);
        if !(held || reached || passed) {
            // The knob has moved away from where it left a control, so it holds none.
            link.left = None;
            return None;
        }
        Some(Move::To(to))
    }

    /// The places that a control may go between, when a knob moves it.
    pub fn bounds(&self, knob: Knob) -> [f64; 2] {
        let link = self.links.iter().find(|link| link.knob == knob);
        let [a, b] = link.map_or([0.0, 1.0], |link| link.range);
        [a.min(b), a.max(b)]
    }

    /// Takes in where a knob is now, when it is not to move anything. It has let go of the
    /// control that it held.
    pub fn ignored(&mut self, turned: Turned) {
        if let Some(link) = self.links.iter_mut().find(|link| link.knob == turned.knob) {
            link.last = Some(link.along(turned.value));
            link.left = None;
        }
    }

    /// A keyboard has been unplugged. Where its knobs are when it comes back is not known.
    pub fn unplugged(&mut self, source: MidiSourceId) {
        let links = self.links.iter_mut();
        for link in links.filter(|link| link.knob.source == source) {
            (link.left, link.last) = (None, None);
        }
    }

    /// Notes where a turn left the control, which may not be exactly where it asked.
    pub fn left(&mut self, knob: Knob, at: f64) {
        if let Some(link) = self.links.iter_mut().find(|link| link.knob == knob) {
            link.left = Some(at);
        }
    }

    /// No links if there is no file, and lines that cannot be understood are left out.
    pub fn load(folder: Option<&Path>) -> Self {
        let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
        let mut links = Self::default();
        for line in text.unwrap_or_default().lines() {
            match line.strip_prefix("button ") {
                Some(rest) => links.read_button(rest),
                None => links.read_knob(line),
            };
        }
        links
    }

    /// Takes in a line about a knob, if it can be understood.
    fn read_knob(&mut self, line: &str) -> Option<()> {
        let mut parts = line.splitn(4, ' ');
        let knob = Knob {
            source: MidiSourceId(parts.next()?.parse().ok()?),
            channel: parts.next()?.parse().ok()?,
            controller: parts.next()?.parse().ok()?,
        };
        let rest = parts.next()?;
        // The kind and the range are left out where they are the usual ones.
        let (first, after) = rest.split_once(' ').unwrap_or((rest, ""));
        let (first, chosen) = match first.strip_suffix('!') {
            Some(word) => (word, true),
            None => (first, false),
        };
        let mut link = match Kind::read(first) {
            Some(kind) => {
                let mut parts = after.splitn(3, ' ');
                let low: f64 = parts.next()?.parse().ok()?;
                let high: f64 = parts.next()?.parse().ok()?;
                let mut link = Link::new(knob, Target::read(parts.next()?)?);
                (link.kind, link.chosen) = (kind, chosen);
                link.range = [low.clamp(0.0, 1.0), high.clamp(0.0, 1.0)];
                link
            }
            None => {
                let mut link = Link::new(knob, Target::read(rest)?);
                link.kind = Kind::Ends;
                link
            }
        };
        link.seen = Vec::new();
        self.links
            .retain(|other| other.knob != knob && other.target != link.target);
        self.links.push(link);
        Some(())
    }

    fn read_button(&mut self, line: &str) -> Option<()> {
        let mut parts = line.split(' ');
        let note = match parts.next()? {
            "note" => true,
            "cc" => false,
            _ => return None,
        };
        let button = Button {
            source: MidiSourceId(parts.next()?.parse().ok()?),
            channel: parts.next()?.parse().ok()?,
            number: parts.next()?.parse().ok()?,
            note,
        };
        let value = parts.next()?.parse().ok()?;
        let word = parts.next()?;
        let does = Does::ALL.into_iter().find(|does| does.word() == word)?;
        self.connect_button(button, value, does);
        Some(())
    }

    /// If this fails, the links still work, but are not remembered.
    pub fn save(&self, folder: Option<&Path>) {
        let Some(folder) = folder else { return };
        let file = folder.join(FILE);
        let knobs = self.links.iter().map(|link| {
            let Knob {
                source,
                channel,
                controller,
            } = link.knob;
            let start = format!("{} {channel} {controller}", source.0);
            let target = link.target.write();
            let [low, high] = link.range;
            if link.kind == Kind::Ends && [low, high] == [0.0, 1.0] {
                // As links were first written.
                return format!("{start} {target}\n");
            }
            let mark = if link.chosen { "!" } else { "" };
            let kind = link.kind.word();
            format!("{start} {kind}{mark} {low} {high} {target}\n")
        });
        let buttons = self.presses.iter().map(|press| {
            let button = press.button;
            let sends = if button.note { "note" } else { "cc" };
            format!(
                "button {sends} {} {} {} {} {}\n",
                button.source.0,
                button.channel,
                button.number,
                press.value,
                press.does.word()
            )
        });
        let text: String = knobs.chain(buttons).collect();
        // A crash leaves the old links or the new ones, and never half of them.
        let new = file.with_extension("txt.new");
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &file));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const KNOB: Knob = Knob {
        source: MidiSourceId(-5),
        channel: 2,
        controller: 74,
    };

    fn at(value: u8) -> Turned {
        Turned { knob: KNOB, value }
    }

    fn cutoff() -> Target {
        Target::Instrument {
            kind: "synth".into(),
            control: 12,
        }
    }

    #[test]
    fn commands_cannot_be_linked() {
        let event = |controller| MidiEvent {
            source: MidiSourceId(1),
            time_nanos: 0,
            message: MidiMessage::ControlChange {
                channel: 0,
                controller,
                value: 9,
            },
        };
        let found: Vec<u8> = (0..=127)
            .filter(|controller| turned(event(*controller)).is_some())
            .collect();
        // Sustain and modulation too, but linking those is asked about first.
        let expected: Vec<u8> = (0..120).collect();
        assert_eq!(found, expected);
        let note = MidiEvent {
            message: MidiMessage::NoteOff {
                channel: 0,
                note: 1,
            },
            ..event(7)
        };
        assert_eq!(turned(note), None);
    }

    #[test]
    fn the_ends_and_the_middle_of_a_knob_are_those_of_a_control() {
        assert_eq!([place(0), place(64), place(127)], [0.0, 0.5, 1.0]);
        let places: Vec<f64> = (0..=127).map(place).collect();
        assert!(places.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn nothing_moves_until_the_knob_passes_the_control() {
        for (first, then) in [(10, [30, 60, 70]), (120, [100, 70, 50])] {
            let mut links = Links::default();
            links.connect(at(first), cutoff());
            assert_eq!(links.turn(at(then[0]), 0.5), None);
            assert_eq!(links.turn(at(then[1]), 0.5), None);
            // It went past the middle, so it has hold.
            assert_eq!(links.turn(at(then[2]), 0.5), Some(Move::To(place(then[2]))));
            links.left(KNOB, place(then[2]));
            // And keeps hold, wherever it goes.
            assert_eq!(links.turn(at(0), place(then[2])), Some(Move::To(0.0)));
        }
    }

    #[test]
    fn a_knob_at_the_control_moves_it_at_once_and_loses_it_when_it_is_moved_otherwise() {
        let mut links = Links::default();
        links.connect(at(64), cutoff());
        assert_eq!(links.turn(at(64), 0.5), Some(Move::To(0.5)));
        links.left(KNOB, 0.5);
        // The mouse moved it, or another track is chosen.
        assert_eq!(links.turn(at(66), 0.9), None);
        assert_eq!(links.turn(at(127), 0.9), Some(Move::To(1.0)));
        let other = Knob {
            controller: 75,
            ..KNOB
        };
        assert_eq!(
            links.turn(
                Turned {
                    knob: other,
                    value: 1
                },
                0.0
            ),
            None
        );
    }

    #[test]
    fn a_knob_that_did_not_take_hold_of_another_control_has_let_go_of_the_first() {
        let mut links = Links::default();
        links.connect(at(64), cutoff());
        assert_eq!(links.turn(at(64), 0.5), Some(Move::To(0.5)));
        links.left(KNOB, 0.5);
        // On another track, where it does not reach the control.
        assert_eq!(links.turn(at(20), 0.9), None);
        // Back on the first, it must pass the value again.
        assert_eq!(links.turn(at(10), 0.5), None);
    }

    fn turns(links: &mut Links, values: &[u8], at_place: f64) -> Vec<Option<Move>> {
        values
            .iter()
            .map(|v| links.turn(at(*v), at_place))
            .collect()
    }

    #[test]
    fn the_kind_of_an_endless_knob_is_seen_from_its_first_turns() {
        use Kind::*;
        for (values, kind) in [
            (&[1, 1][..], EndlessA),
            (&[127, 127], EndlessA),
            (&[2, 127], EndlessA),
            (&[65, 65], EndlessB),
            (&[63, 63], EndlessB),
            (&[63, 65], EndlessB),
            (&[1, 65], EndlessC),
            (&[10, 11], Ends),
            (&[0, 0], Ends),
            (&[1, 2, 3, 4, 5], Ends),
            (&[64], Ends),
        ] {
            assert_eq!(kind_of(values), Some(kind), "{values:?}");
        }
        for values in [&[1][..], &[65], &[127, 126], &[1, 2, 3]] {
            assert_eq!(kind_of(values), None, "{values:?}");
        }
    }

    #[test]
    fn each_way_of_sending_a_turn_says_how_far() {
        let all = |kind: Kind, up: u8, down: u8| [kind.steps(up), kind.steps(down)];
        assert_eq!(all(Kind::EndlessA, 3, 125), [3, -3]);
        assert_eq!(all(Kind::EndlessB, 67, 61), [3, -3]);
        assert_eq!(all(Kind::EndlessC, 3, 67), [3, -3]);
    }

    #[test]
    fn an_endless_knob_moves_at_once_and_a_fast_turn_goes_further() {
        let mut links = Links::default();
        links.connect(at(1), cutoff());
        // The control is far from anything that the knob sends.
        assert_eq!(
            turns(&mut links, &[1, 1, 127, 5], 0.9),
            [1, 1, -1, 5].map(|steps| Some(Move::Step(steps)))
        );
        assert_eq!(links.kind(&cutoff()), Some(Kind::EndlessA));
    }

    #[test]
    fn steps_that_were_held_back_are_not_lost() {
        let mut links = Links::default();
        links.connect(at(127), cutoff());
        assert_eq!(turns(&mut links, &[126], 0.5), [None]);
        assert_eq!(turns(&mut links, &[126], 0.5), [Some(Move::Step(-4))]);
    }

    #[test]
    fn a_knob_whose_kind_was_not_seen_before_a_restart_loses_no_step() {
        let folder = folder("unseen");
        let mut links = Links::default();
        links.connect(at(1), cutoff());
        links.save(Some(&folder));
        let mut back = Links::load(Some(&folder));
        assert_eq!(turns(&mut back, &[1], 0.5), [None]);
        assert_eq!(turns(&mut back, &[1], 0.5), [Some(Move::Step(2))]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_knob_seen_as_a_turns_out_to_be_c() {
        let mut links = Links::default();
        links.connect(at(1), cutoff());
        assert_eq!(turns(&mut links, &[1, 65], 0.5)[1], Some(Move::Step(-1)));
        assert_eq!(links.kind(&cutoff()), Some(Kind::EndlessC));
        // Unless the kind was chosen.
        links.choose_kind(&cutoff(), Kind::EndlessA);
        assert_eq!(turns(&mut links, &[65], 0.5), [Some(Move::Step(-63))]);
    }

    #[test]
    fn the_lowest_and_highest_values_hold_a_knob_and_turn_it_round() {
        let mut links = Links::default();
        links.connect(at(0), cutoff());
        links.set_range(&cutoff(), [0.8, 0.2]);
        assert_eq!(links.bounds(KNOB), [0.2, 0.8]);
        assert_eq!(turns(&mut links, &[0], 0.8), [Some(Move::To(0.8))]);
        links.left(KNOB, 0.8);
        assert_eq!(turns(&mut links, &[127], 0.8), [Some(Move::To(0.2))]);
        links.choose_kind(&cutoff(), Kind::EndlessA);
        assert_eq!(turns(&mut links, &[1], 0.5), [Some(Move::Step(-1))]);
    }

    fn button(note: bool, number: u8) -> Button {
        Button {
            source: MidiSourceId(-5),
            channel: 2,
            number,
            note,
        }
    }

    #[test]
    fn a_button_that_sends_a_release_works_once_for_each_press() {
        let mut links = Links::default();
        links.connect_button(button(false, 20), 127, Does::Play);
        let presses: Vec<_> = [127, 0, 127, 0]
            .map(|value| links.pressed(button(false, 20), value))
            .into();
        assert_eq!(presses, [Some(Does::Play), None, Some(Does::Play), None]);
        links.connect_button(button(true, 36), 90, Does::Record);
        assert_eq!(links.pressed(button(true, 36), 3), Some(Does::Record));
    }

    #[test]
    fn a_button_does_one_thing_and_a_thing_has_one_button() {
        let mut links = Links::default();
        links.connect(at(0), cutoff());
        links.connect_button(button(false, KNOB.controller), 127, Does::Play);
        assert!(
            !links.is_linked(&cutoff()),
            "the controller is a button now"
        );
        links.connect_button(button(true, 36), 1, Does::Play);
        assert_eq!(links.presses().len(), 1);
        links.connect_button(button(true, 36), 1, Does::Loop);
        assert_eq!(links.presses().len(), 1);
        links.connect(
            Turned {
                knob: Knob {
                    controller: 36,
                    ..KNOB
                },
                value: 0,
            },
            cutoff(),
        );
        assert_eq!(links.presses().len(), 1, "a note is not a controller");
        assert!(links.disconnect_button(button(true, 36)));
        assert!(!links.disconnect_button(button(true, 36)));
    }

    #[test]
    fn kinds_ranges_and_buttons_come_back() {
        let folder = folder("more");
        let mut links = Links::default();
        links.connect(at(1), cutoff());
        links.choose_kind(&cutoff(), Kind::EndlessB);
        links.set_range(&cutoff(), [0.75, 0.25]);
        links.connect_button(button(true, 36), 90, Does::Record);
        links.connect_button(button(false, 21), 127, Does::Loop);
        links.save(Some(&folder));
        let mut back = Links::load(Some(&folder));
        assert_eq!(back.kind(&cutoff()), Some(Kind::EndlessB));
        assert_eq!(back.range(&cutoff()), Some([0.75, 0.25]));
        assert_eq!(back.presses(), links.presses());
        // It was chosen, so a value of C's does not change it.
        back.turn(at(1), 0.5);
        assert_eq!(back.kind(&cutoff()), Some(Kind::EndlessB));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_knob_moves_one_control_and_a_control_has_one_knob() {
        let other = Knob {
            controller: 75,
            ..KNOB
        };
        let mut links = Links::default();
        links.connect(at(0), cutoff());
        links.connect(at(0), Target::TrackVolume);
        assert_eq!(links.target(KNOB), Some(&Target::TrackVolume));
        assert!(!links.is_linked(&cutoff()));
        links.connect(
            Turned {
                knob: other,
                value: 0,
            },
            Target::TrackVolume,
        );
        assert_eq!(links.target(KNOB), None);
        assert_eq!(links.target(other), Some(&Target::TrackVolume));
        assert!(links.disconnect(&Target::TrackVolume));
        assert!(!links.disconnect(&Target::TrackVolume));
        assert!(links.is_empty());
    }

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-knobs-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn every_kind_of_link_comes_back() {
        let targets = [
            cutoff(),
            Target::Effect {
                kind: "filter".into(),
                control: 2,
            },
            Target::PadVolume,
            Target::PadPan,
            Target::TrackVolume,
            Target::TrackPan,
            Target::MainVolume,
            Target::PreviewVolume,
            Target::Reshape("How many".into()),
        ];
        let folder = folder("saved");
        let mut links = Links::default();
        for (controller, target) in (2..).zip(&targets) {
            let knob = Knob { controller, ..KNOB };
            links.connect(Turned { knob, value: 0 }, target.clone());
        }
        links.save(Some(&folder));
        let back = Links::load(Some(&folder));
        for (controller, target) in (2..).zip(&targets) {
            let knob = Knob { controller, ..KNOB };
            assert_eq!(back.target(knob), Some(target));
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn lines_that_cannot_be_understood_are_left_out() {
        assert!(Links::load(None).is_empty());
        let folder = folder("other");
        assert!(Links::load(Some(&folder)).is_empty());
        fs::create_dir_all(&folder).unwrap();
        let text = "nonsense\n1 2 3\n1 2 3 sideways\n9999999999 0 7 pad_pan\n\
                    1 0 7 instrument synth\n-5 2 74 pad_pan\n";
        fs::write(folder.join(FILE), text).unwrap();
        let links = Links::load(Some(&folder));
        assert_eq!(links.links.len(), 1);
        assert_eq!(links.target(KNOB), Some(&Target::PadPan));
        fs::remove_dir_all(&folder).unwrap();
    }
}
